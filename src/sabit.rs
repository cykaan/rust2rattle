//! Tip parametresine bağlı sabit → `const fn` (`rust2rattle port`): Rattle "a constant can't depend on a generic
//! parameter" der ama aynı değeri döndüren genel bir `const fn`'i kabul eder (fonksiyonlarda bu denetim yok).
//! `impl<T> Lazy<T> { pub const INIT: Self = Lazy(..); }` için `pub const fn __r2r_INIT() -> Self { Lazy(..) }`
//! eklenir; crate'teki her `Lazy::INIT` / `Self::INIT` (makro gövdeleri dahil) `Lazy::__r2r_INIT()` olur. Değer
//! derleme anında hesaplanır, anlam aynı. Asıl sabit Rust'ta API için durur, Rattle derlemesinde kapanır (lazy_static,
//! lock_api). Trait sabitlerine dokunulmaz. Derlenmezse geri alınır.

use super::*;
use syn::spanned::Spanned;

pub(crate) fn run(root: &Path) -> Vec<String> {
    let mut crates = Vec::new();
    find_crates(root, &mut crates);
    let crate_dirs: HashSet<PathBuf> = crates.iter().map(|c| c.dir.clone()).collect();
    let mut out = vec![];
    for c in &crates {
        let mut files = Vec::new();
        rust_files(&c.dir.join("src"), &crate_dirs, &mut files);
        let originals: Vec<(PathBuf, String)> = files
            .iter()
            .filter(|f| !is_shell(&f.display().to_string()))
            .filter_map(|f| Some((f.clone(), fs::read_to_string(f).ok()?)))
            .collect();
        // (dosya, tip adı, sabit adı)
        let mut found: Vec<(PathBuf, String, String)> = vec![];
        let mut texts: Vec<(PathBuf, String)> = originals.clone();
        for (f, text) in texts.iter_mut() {
            let Ok(ast) = syn::parse_file(text) else { continue };
            let mut edits: Vec<(usize, String)> = vec![]; // (satır, eklenecek) — sabitin önüne
            collect(&ast.items, &mut |imp: &syn::ItemImpl, k: &syn::ImplItemConst| {
                let ty = match &*imp.self_ty {
                    syn::Type::Path(p) => p.path.segments.last().map(|s| s.ident.to_string()),
                    _ => None,
                };
                let Some(ty) = ty else { return };
                let start = k.attrs.first().map_or(k.span().start().line, |a| a.span().start().line).min(k.const_token.span.start().line);
                let attrs: String = k
                    .attrs
                    .iter()
                    .filter(|a| !a.path().is_ident("doc"))
                    .map(|a| quote::ToTokens::to_token_stream(a).to_string() + " ")
                    .collect();
                let vis = quote::ToTokens::to_token_stream(&k.vis).to_string();
                let kty = quote::ToTokens::to_token_stream(&k.ty).to_string();
                let expr = quote::ToTokens::to_token_stream(&k.expr).to_string();
                let name = k.ident.to_string();
                edits.push((
                    start,
                    format!(
                        "#[cfg(not(feature = \"rattle\"))]\n__R2R_CONST_HERE__\n// rattle-tr: Rattle tip parametresine bağlı sabiti kabul etmiyor; aynı değer `const fn` ile (rust2rattle).\n#[doc(hidden)]\n#[allow(non_snake_case)]\n{attrs}{vis} const fn __r2r_{name}() -> {kty} {{\n    {expr}\n}}\n"
                    ),
                ));
                found.push((f.clone(), ty, name));
            });
            if edits.is_empty() {
                continue;
            }
            let mut ls: Vec<String> = text.lines().map(String::from).collect();
            edits.sort_by_key(|(l, _)| std::cmp::Reverse(*l));
            for (line, block) in &edits {
                // Sabitin kendi satırları `__R2R_CONST_HERE__` yerinde kalır: önüne `cfg`, ardına `const fn`.
                let indent: String = ls[line - 1].chars().take_while(|c| c.is_whitespace()).collect();
                let mut parts = block.split("__R2R_CONST_HERE__\n");
                let before = parts.next().unwrap_or("");
                let after = parts.next().unwrap_or("");
                // Sabitin bittiği satır: `;` ile biten ilk satır.
                let mut end = line - 1;
                while end < ls.len() && !ls[end].trim_end().ends_with(';') {
                    end += 1;
                }
                let after_lines: Vec<String> = after.lines().map(|l| format!("{indent}{l}")).collect();
                ls.splice(end + 1..end + 1, after_lines);
                let before_lines: Vec<String> = before.lines().map(|l| format!("{indent}{l}")).collect();
                ls.splice(line - 1..line - 1, before_lines);
            }
            *text = ls.join("\n") + "\n";
        }
        if found.is_empty() {
            continue;
        }
        // Kullanımlar: `Tip::AD`, `Tip::<..>::AD`, `Self::AD` → `..::__r2r_AD()`.
        let names: HashSet<&str> = found.iter().map(|(_, _, n)| n.as_str()).collect();
        let types: HashSet<&str> = found.iter().map(|(_, t, _)| t.as_str()).collect();
        for (_, text) in texts.iter_mut() {
            *text = rewrite_uses(text, &types, &names);
        }
        for (f, t) in &texts {
            fs::write(f, t).ok();
        }
        crate::kapat::ensure_rattle_feature(&c.dir.join("Cargo.toml"));
        if std::env::var("R2R_GERI_ALMA").is_err() && !checks_ok(root, &c.pkg) {
            for (f, t) in &originals {
                fs::write(f, t).ok();
            }
            out.push(format!("{}: tipe bağlı sabitler `const fn`'e çevrilemedi (derlenmedi), dokunulmadı", c.name));
            continue;
        }
        let list: Vec<String> = found.iter().map(|(_, t, n)| format!("{t}::{n}")).collect();
        out.push(format!("{}: tipe bağlı sabit Rattle'da `const fn` ({})", c.name, list.join(", ")));
    }
    out
}

/// Kendi (trait'siz), tip parametreli impl'lerdeki, tipi ya da değeri tipe bağlı sabitler.
fn collect<'a>(items: &'a [syn::Item], f: &mut dyn FnMut(&'a syn::ItemImpl, &'a syn::ImplItemConst)) {
    for item in items {
        match item {
            syn::Item::Impl(imp) if imp.trait_.is_none() && !crate::uyum::off_in_rattle(&imp.attrs) => {
                let params: Vec<String> = imp.generics.type_params().map(|p| p.ident.to_string()).collect();
                if params.is_empty() {
                    continue;
                }
                for ii in &imp.items {
                    let syn::ImplItem::Const(k) = ii else { continue };
                    if crate::uyum::off_in_rattle(&k.attrs) {
                        continue;
                    }
                    let ty = quote::ToTokens::to_token_stream(&k.ty).to_string();
                    let ex = quote::ToTokens::to_token_stream(&k.expr).to_string();
                    let dep = |t: &str| {
                        params.iter().any(|p| crate::ayikla::word_hits(t, p).len() > 0)
                            || crate::ayikla::word_hits(t, "Self").len() > 0
                    };
                    // Bir sınırın sabitini olduğu gibi aktarmak (`T::X`) Rattle'da zaten olur.
                    let forward = matches!(&k.expr, syn::Expr::Path(p) if p.path.segments.len() == 2);
                    if (dep(&ty) || dep(&ex)) && !forward {
                        f(imp, k);
                    }
                }
            }
            syn::Item::Mod(m) => {
                if let Some((_, inner)) = &m.content {
                    collect(inner, f);
                }
            }
            _ => {}
        }
    }
}

fn rewrite_uses(text: &str, types: &HashSet<&str>, names: &HashSet<&str>) -> String {
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        if line.trim_start().starts_with("//") || line.contains("const fn __r2r_") {
            out.push_str(line);
            continue;
        }
        let mut l = line.to_string();
        for name in names {
            let mut res = String::new();
            let mut rest = l.as_str();
            loop {
                let hits = crate::ayikla::word_hits(rest, name);
                let Some((before, after)) = hits.into_iter().find(|(b, _)| {
                    let b = b.trim_end();
                    b.ends_with("::") && {
                        let pre = b[..b.len() - 2].trim_end();
                        // `Tip`, `Tip::<..>` ya da `Self` hemen önce.
                        let pre = if pre.ends_with('>') {
                            match pre.rfind("::<") {
                                Some(i) => &pre[..i],
                                None => pre,
                            }
                        } else {
                            pre
                        };
                        let last: String = pre.chars().rev().take_while(|c| c.is_alphanumeric() || *c == '_').collect::<String>().chars().rev().collect();
                        last == "Self" || types.contains(last.as_str())
                    }
                }) else {
                    res.push_str(rest);
                    break;
                };
                // `before`/`after` `rest`'in dilimleri: ad `before`'un hemen ardında.
                let at = before.len();
                res.push_str(&rest[..at]);
                res.push_str(&format!("__r2r_{name}()"));
                // Ad zaten `( ..)` ile çağrılmıyor (sabit); `after` adın sonrası.
                rest = after;
            }
            l = res;
        }
        out.push_str(&l);
    }
    out
}

pub(crate) fn checks_ok(root: &Path, pkg: &str) -> bool {
    let spec = pkg_spec(root, pkg);
    let run = |extra: &[&str]| {
        std::process::Command::new(std::env::var("RUST2RATTLE_CARGO").unwrap_or_else(|_| "cargo".into()))
            .args(["check", "-q", "-p", &spec])
            .args(extra)
            .current_dir(root)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    };
    run(&[]) && run(&["--features", "rattle"]) && (!run(&["--tests"]) || run(&["--tests", "--features", "rattle"]))
}

/// Trait'in `Self`'e bağlı varsayılan sabitleri (`const NUM_SIG_BITS: i32 = Self::MANTISSA_DIGITS as i32 - 1;`):
/// Rattle'da "a constant can't depend on a generic parameter" (zmij). Rattle derlemesinde varsayılan kalkar,
/// trait'i uygulayan her impl'e aynı ifade yazılır (orada `Self` somut tip: `f32`, `f64`). Yalnız crate dışına
/// açık olmayan trait'ler (dışarıdaki impl'ler bozulmasın). Derlenmezse geri alınır.
pub(crate) fn materialize_trait_defaults(root: &Path) -> Vec<String> {
    let mut crates = Vec::new();
    find_crates(root, &mut crates);
    let crate_dirs: HashSet<PathBuf> = crates.iter().map(|c| c.dir.clone()).collect();
    let mut out = vec![];
    for c in &crates {
        let mut files = Vec::new();
        rust_files(&c.dir.join("src"), &crate_dirs, &mut files);
        let texts: Vec<(PathBuf, String)> = files
            .iter()
            .filter(|f| !is_shell(&f.display().to_string()))
            .filter_map(|f| fs::read_to_string(f).ok().map(|t| (f.clone(), t)))
            .collect();
        // trait adı → [(sabit adı, tip, ifade)]
        let mut defaults: HashMap<String, Vec<(String, String, String)>> = HashMap::new();
        // (dosya, satır) → trait öğesinin değiştirilecek satır aralığı
        let mut trait_edits: Vec<(PathBuf, usize, usize, String)> = vec![];
        for (f, t) in &texts {
            let Ok(ast) = syn::parse_file(t) else { continue };
            for item in &ast.items {
                let syn::Item::Trait(tr) = item else { continue };
                if !matches!(tr.vis, syn::Visibility::Inherited) && !quote::ToTokens::to_token_stream(&tr.vis).to_string().contains("crate") {
                    continue;
                }
                for ti in &tr.items {
                    let syn::TraitItem::Const(tc) = ti else { continue };
                    let Some((_, e)) = &tc.default else { continue };
                    let es = quote::ToTokens::to_token_stream(e).to_string();
                    if !es.contains("Self ::") {
                        continue;
                    }
                    let ty = quote::ToTokens::to_token_stream(&tc.ty).to_string();
                    defaults.entry(tr.ident.to_string()).or_default().push((tc.ident.to_string(), ty.clone(), es.clone()));
                    let start = tc.attrs.first().map_or(tc.const_token.span.start().line, |a| a.span().start().line);
                    let attrs: String = tc.attrs.iter().map(|a| quote::ToTokens::to_token_stream(a).to_string() + " ").collect();
                    trait_edits.push((
                        f.clone(),
                        start.min(tc.const_token.span.start().line),
                        tc.span().end().line,
                        format!(
                            "{attrs}#[cfg(feature = \"rattle\")] const {}: {ty};\n#[cfg(not(feature = \"rattle\"))]",
                            tc.ident
                        ),
                    ));
                }
            }
        }
        if defaults.is_empty() {
            continue;
        }
        // impl'ler: eksik sabitleri ekle
        let mut impl_edits: Vec<(PathBuf, usize, String)> = vec![];
        let mut n_impls = 0;
        for (f, t) in &texts {
            let Ok(ast) = syn::parse_file(t) else { continue };
            for item in &ast.items {
                let syn::Item::Impl(im) = item else { continue };
                let Some((_, path, _)) = &im.trait_ else { continue };
                let Some(name) = path.segments.last().map(|s| s.ident.to_string()) else { continue };
                let Some(ds) = defaults.get(&name) else { continue };
                let have: HashSet<String> = im
                    .items
                    .iter()
                    .filter_map(|it| if let syn::ImplItem::Const(c) = it { Some(c.ident.to_string()) } else { None })
                    .collect();
                let add: Vec<String> = ds
                    .iter()
                    .filter(|(n, _, _)| !have.contains(n))
                    .map(|(n, ty, e)| format!("    #[cfg(feature = \"rattle\")] const {n}: {ty} = {e};"))
                    .collect();
                if add.is_empty() {
                    continue;
                }
                n_impls += 1;
                let open = im.brace_token.span.open().start().line;
                impl_edits.push((f.clone(), open, format!("    // rattle-tr: trait'in `Self`'e bağlı varsayılan sabitleri burada (rust2rattle).\n{}", add.join("\n"))));
            }
        }
        // Uygula (dosya dosya, sondan başa)
        let mut new_texts: HashMap<PathBuf, Vec<String>> =
            texts.iter().map(|(f, t)| (f.clone(), t.lines().map(String::from).collect())).collect();
        let mut all: Vec<(PathBuf, usize, Option<usize>, String)> = trait_edits
            .into_iter()
            .map(|(f, s, _e, txt)| (f, s, None, txt))
            .chain(impl_edits.into_iter().map(|(f, l, txt)| (f, l, Some(0), txt)))
            .collect();
        all.sort_by(|a, b| b.1.cmp(&a.1));
        for (f, line, kind, txt) in all {
            let Some(ls) = new_texts.get_mut(&f) else { continue };
            match kind {
                None => ls.insert(line - 1, txt),  // trait: yeni bildirim + asıl öğeye cfg
                Some(_) => ls.insert(line, txt),   // impl: açılış parantezinden sonra
            }
        }
        for (f, ls) in &new_texts {
            fs::write(f, ls.join("\n") + "\n").ok();
        }
        crate::kapat::ensure_rattle_feature(&c.dir.join("Cargo.toml"));
        if std::env::var("R2R_GERI_ALMA").is_err() && !checks_ok(root, &c.pkg) {
            for (f, t) in &texts {
                fs::write(f, t).ok();
            }
            out.push(format!("{}: trait'in `Self`'e bağlı varsayılan sabitleri impl'lere taşınamadı (derlenmedi), dokunulmadı", c.name));
            continue;
        }
        let k: usize = defaults.values().map(Vec::len).sum();
        out.push(format!("{}: trait'te `Self`'e bağlı {k} varsayılan sabit Rattle'da {n_impls} impl'e taşındı", c.name));
    }
    out
}
