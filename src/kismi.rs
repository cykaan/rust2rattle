//! Kısmi taşıma (`rust2rattle port --kismi`): uyum denetiminin engel bulduğu her öğe (fonksiyon, metot,
//! impl, sabit …) Rattle derlemesinde kapatılır: `#[cfg(not(feature = "rattle"))]`. Sonra
//! `cargo check --features rattle` çalışır; kapanan öğeyi kullanan başka öğeler hata verirse onlar da kapanır,
//! hata kalmayana kadar. Rust derlemesi değişmez. Crate Rattle'a eksik bir API ile girer: kapanan öğeyi
//! kullanan kod Rattle'da açık bir derleme hatası alır. Kapananların listesi rapora yazılır.

use super::*;
use std::sync::atomic::{AtomicBool, Ordering};
use syn::spanned::Spanned;

/// `--kismi` verildi mi.
pub(crate) static ON: AtomicBool = AtomicBool::new(false);

pub(crate) fn on() -> bool {
    ON.load(Ordering::Relaxed)
}

const MARK: &str = "#[cfg(not(feature = \"rattle\"))] // rattle-tr: kısmi taşıma";

/// Döner: rapor satırları.
pub(crate) fn run(root: &Path, rattle: &Path, available: &HashSet<String>) -> Vec<String> {
    let wanted = |_: &Crate| true;
    close(root, rattle, available, &wanted, vec![], HashSet::new(), false)
}

/// `rust2rattle close <crate>`: girdiden okunan her `dosya:satır ileti` (Rattle'ın derleyicisinin ya da kanıtlayıcısının
/// takıldığı yer) için oradaki öğeyi Rattle derlemesinde kapatır, sonra ona bağlı olanları da. Döner: rapor satırları.
pub(crate) fn close_at(root: &Path, input: &str) -> Vec<String> {
    let targets: Vec<(PathBuf, usize, String)> = input
        .lines()
        .filter_map(|l| {
            let (at, why) = l.trim().split_once(' ')?;
            let (file, line) = at.rsplit_once(':')?;
            Some((root.join(file), line.parse().ok()?, format!("Rattle: {}", why.trim())))
        })
        .collect();
    let (mut report, mut touched) = (vec![], HashSet::new());
    if gate(root, &targets, &mut report, &mut touched, false) == 0 {
        return report;
    }
    for _ in 0..40 {
        let errs = rattle_errors(root, &|_: &Crate| true, false);
        if errs.is_empty() || gate(root, &errs, &mut report, &mut touched, false) == 0 {
            break;
        }
    }
    crate::kapat::ensure_rattle_feature(&root.join("Cargo.toml"));
    report
}

/// `cfg` koşulunun x86-64 Linux'taki değeri; özellikler gibi buradan bilinemeyen için `None`.
fn on_linux(m: &syn::Meta) -> Option<bool> {
    let name = m.path().get_ident()?.to_string();
    match m {
        syn::Meta::Path(_) => match name.as_str() {
            "unix" => Some(true),
            "windows" => Some(false),
            _ => None,
        },
        syn::Meta::NameValue(v) => {
            let value = quote::ToTokens::to_token_stream(&v.value).to_string();
            let here = match name.as_str() {
                "target_os" => "linux",
                "target_arch" => "x86_64",
                "target_family" => "unix",
                "target_pointer_width" => "64",
                "target_endian" => "little",
                _ => return None,
            };
            Some(value.trim_matches('"') == here)
        }
        syn::Meta::List(l) => {
            let parts = l.parse_args_with(syn::punctuated::Punctuated::<syn::Meta, syn::Token![,]>::parse_terminated).ok()?;
            let all: Vec<Option<bool>> = parts.iter().map(on_linux).collect();
            match name.as_str() {
                "not" => all.first()?.map(|x| !x),
                "all" if all.contains(&Some(false)) => Some(false),
                "all" => all.iter().all(|x| *x == Some(true)).then_some(true),
                "any" if all.contains(&Some(true)) => Some(true),
                "any" => all.iter().all(|x| *x == Some(false)).then_some(false),
                _ => None,
            }
        }
    }
}

/// Yalnız başka bir işletim sisteminde ya da işlemcide derlenen öğe.
fn elsewhere(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|a| a.path().is_ident("cfg") && a.parse_args::<syn::Meta>().is_ok_and(|m| on_linux(&m) == Some(false)))
}

/// Crate'in işlevlerinden (testler hariç) kaçı Rattle derlemesinde kapalı: (kapalı, hepsi).
/// Üçüncüsü kapalı makro çağrısı ve tanımı sayısı: ürettikleri işlevler ilk ikisinde yok.
pub(crate) fn share(dir: &Path) -> (usize, usize, usize) {
    struct V(bool, usize, usize, usize);
    impl V {
        fn inside(&mut self, attrs: &[syn::Attribute], visit: impl FnOnce(&mut Self)) {
            let old = self.0;
            self.0 |= off(attrs);
            visit(self);
            self.0 = old;
        }
        fn count(&mut self) {
            self.1 += self.0 as usize;
            self.2 += 1;
        }
    }
    impl<'a> Visit<'a> for V {
        fn visit_item(&mut self, i: &'a syn::Item) {
            let attrs = attrs_of(i);
            // Bizim yardımcılarımız ve yalnız Rattle'da açık ikizler crate'in kendi kodu değil; testler sayılmaz.
            let skip = elsewhere(attrs)
                || attrs.iter().any(|a| {
                    let t = quote::ToTokens::to_token_stream(a).to_string().replace(' ', "");
                    t.contains("cfg(test)")
                        || t.contains("cfg(all(test")
                        || t == "#[test]"
                        || t.starts_with("#[cfg(feature=\"rattle\"")
                        || t.starts_with("#[cfg(all(feature=\"rattle\"")
                })
                || matches!(i, syn::Item::Mod(m) if m.ident.to_string().starts_with("__r2r"));
            if !skip {
                self.inside(attrs, |v| {
                    if matches!(i, syn::Item::Fn(_)) {
                        v.count();
                    }
                    if matches!(i, syn::Item::Macro(_)) {
                        v.3 += v.0 as usize;
                    }
                    syn::visit::visit_item(v, i);
                });
            }
        }
        fn visit_impl_item_fn(&mut self, f: &'a syn::ImplItemFn) {
            if elsewhere(&f.attrs) {
                return;
            }
            self.inside(&f.attrs, |v| v.count());
        }
        fn visit_trait_item_fn(&mut self, f: &'a syn::TraitItemFn) {
            if f.default.is_some() {
                self.inside(&f.attrs, |v| v.count());
            }
        }
        fn visit_block(&mut self, _: &'a syn::Block) {}
    }
    let mut files = Vec::new();
    rust_files_all(&dir.join("src"), &HashSet::new(), &mut files);
    let mut v = V(false, 0, 0, 0);
    let (mut closed, mut absent): (Vec<PathBuf>, Vec<PathBuf>) = (vec![], vec![]);
    let asts: Vec<(PathBuf, syn::File)> = files.into_iter().filter_map(|f| Some((f.clone(), syn::parse_file(&fs::read_to_string(&f).ok()?).ok()?))).collect();
    for (f, ast) in &asts {
        let stem = f.file_stem().and_then(|s| s.to_str()).unwrap_or("");
        let base = if matches!(stem, "lib" | "main" | "mod") { f.parent().unwrap_or(dir).to_path_buf() } else { f.with_extension("") };
        for i in &ast.items {
            if let syn::Item::Mod(m) = i
                && m.content.is_none()
                && (off(&m.attrs) || elsewhere(&m.attrs))
            {
                let closed = if elsewhere(&m.attrs) { &mut absent } else { &mut closed };
                closed.extend([base.join(format!("{}.rs", m.ident)), base.join(m.ident.to_string())]);
            }
        }
    }
    for (f, ast) in asts.iter().filter(|(f, _)| !absent.iter().any(|c| f == c || f.starts_with(c))) {
        v.0 = closed.iter().any(|c| f == c || f.starts_with(c));
        v.visit_file(ast);
    }
    (v.1, v.2, v.3)
}

/// Programların çekirdeği (`program`): Rattle'a kabuk girmez, köprü de kurulmaz. Programda kabuk çekirdeği çağırır,
/// çekirdek kabuğu değil; kabuğa ya da Rattle'da olmayan bir kütüphaneye dokunan öğeler Rattle'da kapanır, kalan
/// çekirdek Rattle'a kendi başına girer. Rust programı değişmez.
pub(crate) fn core_only(root: &Path, rattle: &Path, available: &HashSet<String>) -> Vec<String> {
    let mut crates = Vec::new();
    find_crates(root, &mut crates);
    let crate_dirs: HashSet<PathBuf> = crates.iter().map(|c| c.dir.clone()).collect();
    let programs: Vec<&Crate> = crates.iter().filter(|c| crate::program::is_program(&c.dir)).collect();
    if programs.is_empty() {
        return vec![];
    }
    let (mut report, mut touched) = (vec![], HashSet::new());
    for c in &programs {
        let missing: HashSet<String> = c.external.iter().filter(|e| !available.contains(*e)).cloned().collect();
        let mut files = Vec::new();
        rust_files(&c.dir.join("src"), &crate_dirs, &mut files);
        files.sort();
        let mut targets = vec![];
        for f in files.iter().filter(|f| !is_shell(&f.display().to_string()) && !f.ends_with("src/main.rs")) {
            let Ok(ast) = fs::read_to_string(f).map_err(|_| ()).and_then(|t| syn::parse_file(&t).map_err(|_| ())) else {
                continue;
            };
            for (n, l) in fs::read_to_string(f).unwrap_or_default().lines().enumerate() {
                if l.trim() == MARK {
                    report.push(format!("kısmi: {}:{} alan ya da kol Rattle'da kapalı (dış kütüphane tipi)", f.strip_prefix(root).unwrap_or(f).display(), n + 1));
                }
            }
            targets.extend(outside_lines(&ast, &missing).into_iter().map(|(l, why)| (f.clone(), l, why)));
        }
        gate(root, &targets, &mut report, &mut touched, true);
    }
    let names: HashSet<String> = programs.iter().map(|c| c.name.clone()).collect();
    let wanted = |c: &Crate| names.contains(&c.name);
    let mut report = close(root, rattle, available, &wanted, report, touched, true);
    for c in programs {
        report.extend(gate_unwired_tests(root, c));
    }
    report
}

/// Kapıya (`kapi`) çarpan birim testleri: gerçek kabuğu (git, ağ) isteyen test Rattle'da çalışamaz, kapanır.
/// Yalnız "kapı bağlı değil" diye düşenler; başka sebeple düşen test açık kalır ki görünsün.
fn gate_unwired_tests(root: &Path, c: &Crate) -> Vec<String> {
    let src = c.dir.join("src");
    let mut files = Vec::new();
    rust_files_all(&src, &HashSet::new(), &mut files);
    // Kapı, crate'in bağlandığı kendi kütüphanesinde de olabilir (fl0wers-cli → fl0wers-core): o da `rattle` ile kurulur.
    let gated_parts = gated_parts(root, c);
    if gated_parts.is_empty() && !files.iter().any(|f| crate::kapi::is_gate(&f.display().to_string())) {
        return vec![];
    }
    let features = std::iter::once("rattle".to_string()).chain(gated_parts.iter().map(|p| format!("{p}/rattle"))).collect::<Vec<_>>().join(",");
    let Ok(o) = std::process::Command::new(std::env::var("RUST2RATTLE_CARGO").unwrap_or_else(|_| "cargo".into()))
        .args(["test", "-q", "--lib", "--features", &features, "-p", &pkg_spec(root, &c.pkg)])
        .current_dir(root)
        .stderr(std::process::Stdio::null())
        .output()
    else {
        return vec![];
    };
    let out = String::from_utf8_lossy(&o.stdout);
    let names = unwired(&out);
    let mut n = 0;
    for f in files.iter().filter(|f| !is_shell(&f.display().to_string())) {
        let Ok(text) = fs::read_to_string(f) else { continue };
        let Ok(ast) = syn::parse_file(&text) else { continue };
        let module = crate::turet::module_path(&src, f);
        let mut at = vec![];
        test_lines(&ast.items, &module, &names, &mut at);
        if at.is_empty() {
            continue;
        }
        n += at.len();
        at.sort_by_key(|l| std::cmp::Reverse(*l));
        let mut ls: Vec<String> = text.lines().map(String::from).collect();
        for l in at {
            let indent: String = ls[l - 1].chars().take_while(|c| c.is_whitespace()).collect();
            ls.insert(l - 1, format!("{indent}{} // rattle-tr: gerçek kabuğu ister", cfg_only()));
        }
        let _ = fs::write(f, ls.join("\n") + "\n");
    }
    if n == 0 { vec![] } else { vec![format!("`{}`: gerçek kabuğu isteyen {n} test Rattle'da kapalı", c.name)] }
}

/// `path = ..` ile bağlanılan, içinde kapı olan crate'lerin `Cargo.toml`'daki adları.
fn gated_parts(root: &Path, c: &Crate) -> Vec<String> {
    let manifest: toml::Table = fs::read_to_string(c.dir.join("Cargo.toml")).ok().and_then(|t| t.parse().ok()).unwrap_or_default();
    let Some(deps) = manifest.get("dependencies").and_then(|d| d.as_table()) else { return vec![] };
    let workspace: toml::Table = fs::read_to_string(root.join("Cargo.toml")).ok().and_then(|t| t.parse().ok()).unwrap_or_default();
    let shared = workspace.get("workspace").and_then(|w| w.get("dependencies"));
    deps.iter()
        .filter(|(name, d)| {
            let dir = match d.get("path").and_then(|p| p.as_str()) {
                Some(p) => c.dir.join(p),
                None if d.get("workspace").is_some() => match shared.and_then(|s| s.get(name.as_str())?.get("path")?.as_str()) {
                    Some(p) => root.join(p),
                    None => return false,
                },
                None => return false,
            };
            let mut files = Vec::new();
            rust_files_all(&dir.join("src"), &HashSet::new(), &mut files);
            files.iter().any(|f| crate::kapi::is_gate(&f.display().to_string()))
        })
        .map(|(name, _)| name.clone())
        .collect()
}

/// Test çıktısında "kapı bağlı değil" diye düşen testlerin yolları (`git::tests::x`).
fn unwired(out: &str) -> HashSet<String> {
    out.split("\n---- ").skip(1).filter(|b| b.contains("kapı bağlı değil")).filter_map(|b| b.split(" stdout ----").next().map(String::from)).collect()
}

fn test_lines(items: &[syn::Item], module: &[String], names: &HashSet<String>, out: &mut Vec<usize>) {
    for i in items {
        match i {
            syn::Item::Fn(f) if names.contains(&[module, &[f.sig.ident.to_string()]].concat().join("::")) => {
                out.push(first_line(&f.attrs, f.span()));
            }
            syn::Item::Mod(m) => {
                if let Some((_, inner)) = &m.content {
                    test_lines(inner, &[module, &[m.ident.to_string()]].concat(), names, out);
                }
            }
            _ => {}
        }
    }
}

/// Kabuğu bağlayan satırlar ve Rattle'da olmayan kütüphanelerin (`missing`) anıldığı satırlar.
fn outside_lines(ast: &syn::File, missing: &HashSet<String>) -> Vec<(usize, String)> {
    let mut out = vec![];
    // Kabuk Rattle'da kapıya bağlıysa (`kapi`) açık kalır.
    let gated = ast.items.iter().any(|i| matches!(i, syn::Item::Mod(m) if m.ident == "kabuk" && m.attrs.iter().any(|a| quote_tokens(a).contains("_kapi.rs"))));
    for i in ast.items.iter().filter(|_| !gated) {
        let shell = match i {
            syn::Item::Mod(m) => m.ident == "kabuk",
            syn::Item::Use(u) => matches!(&u.tree, syn::UseTree::Path(p) if p.ident == "kabuk"),
            _ => false,
        };
        if shell {
            out.push((i.span().start().line, "kabuk".to_string()));
        }
    }
    // `impl ::kök::X`'te `impl` yolun parçası değil; `crate::kök::x`'te `crate` öyle.
    fn path_ident(k: &str) -> bool {
        ["crate", "self", "super", "Self"].contains(&k) || syn::parse_str::<syn::Ident>(k).is_ok()
    }
    fn walk(ts: proc_macro2::TokenStream, missing: &HashSet<String>, out: &mut Vec<(usize, String)>) {
        use proc_macro2::TokenTree as T;
        let v: Vec<T> = ts.into_iter().collect();
        for (n, t) in v.iter().enumerate() {
            match t {
                T::Group(g) => walk(g.stream(), missing, out),
                // `kök::..`: önünde `::` varsa bile kök odur; `a::kök::..` değil.
                T::Ident(id) if missing.contains(&id.to_string()) => {
                    let colon = |k: Option<&T>| matches!(k, Some(T::Punct(p)) if p.as_char() == ':');
                    let used = matches!(v.get(n.wrapping_sub(1)), Some(T::Ident(k)) if k == "use");
                    let inner = n >= 3 && colon(v.get(n - 1)) && colon(v.get(n - 2)) && matches!(&v[n - 3], T::Ident(k) if path_ident(&k.to_string()));
                    if !inner && (used || (colon(v.get(n + 1)) && colon(v.get(n + 2)))) {
                        out.push((id.span().start().line, format!("`{id}` Rattle'da yok")));
                    }
                }
                _ => {}
            }
        }
    }
    walk(quote::ToTokens::to_token_stream(ast), missing, &mut out);
    out
}

/// Programın tiplerinde, dış kütüphane tipinde olan alanlar ve enum kolları (`at: toml::Value`): yalnız kendileri
/// Rattle'da kapanır; yoksa tip bütün olarak kabuğa gider, onu kullanan her şeyi de götürürdü. Kapanan alana dokunan
/// kod Rattle'da derlenmez, `close` onu kapatır. Tipte başka alan kalmıyorsa ya da düzeni sabitse (`repr`) dokunulmaz.
/// Değiştiyse yeni metin.
pub(crate) fn gate_fields(ctx: &CrateCtx, text: &str, ast: &syn::File, imports: &HashMap<String, Vec<String>>, globs: &[String]) -> Option<String> {
    struct V<'a> {
        ctx: &'a CrateCtx<'a>,
        imports: &'a HashMap<String, Vec<String>>,
        globs: &'a [String],
        at: Vec<proc_macro2::LineColumn>,
    }
    impl V<'_> {
        fn pick<'x>(&mut self, attrs: &[syn::Attribute], parts: Vec<(&'x [syn::Attribute], Vec<&'x syn::Type>, proc_macro2::Span)>) {
            if attrs.iter().any(|a| a.path().is_ident("repr")) {
                return;
            }
            let live = parts.iter().filter(|(a, ..)| !off(a)).count();
            let out: Vec<_> = parts
                .iter()
                .filter(|(a, types, _)| {
                    let mut b = BodyVisitor::new(self.ctx, self.imports, self.globs, None);
                    types.iter().for_each(|t| b.visit_type(t));
                    !off(a) && !b.reasons.is_empty()
                })
                .map(|(a, _, s)| a.first().map_or(s.start(), |x| x.span().start().min(s.start())))
                .collect();
            if out.len() < live {
                self.at.extend(out);
            }
        }
    }
    impl<'x> Visit<'x> for V<'_> {
        fn visit_item_struct(&mut self, s: &'x syn::ItemStruct) {
            let parts = s.fields.iter().map(|f| (&f.attrs[..], vec![&f.ty], f.span())).collect();
            self.pick(&s.attrs, parts);
        }
        fn visit_item_enum(&mut self, e: &'x syn::ItemEnum) {
            let parts = e.variants.iter().map(|v| (&v.attrs[..], v.fields.iter().map(|f| &f.ty).collect(), v.span())).collect();
            self.pick(&e.attrs, parts);
        }
    }
    let mut v = V { ctx, imports, globs, at: vec![] };
    v.visit_file(ast);
    if v.at.is_empty() {
        return None;
    }
    v.at.sort();
    let t = crate::kabukla::Text::new(text);
    let mut new = text.to_string();
    for at in v.at.iter().rev() {
        let i = t.at(*at);
        let own_line = text[..i].rfind('\n').map_or(text[..i].trim().is_empty(), |n| text[n..i].trim().is_empty());
        // Aynı satırda birkaç alan varsa satır yorumu ötekileri yutardı.
        let mark = if own_line { format!("{MARK}\n{}", " ".repeat(at.column)) } else { format!("{} ", cfg_only()) };
        new.insert_str(i, &mark);
    }
    Some(new)
}

fn cfg_only() -> &'static str {
    MARK.split(" //").next().unwrap_or(MARK)
}

fn close(
    root: &Path,
    rattle: &Path,
    available: &HashSet<String>,
    wanted: &dyn Fn(&Crate) -> bool,
    mut report: Vec<String>,
    mut touched: HashSet<PathBuf>,
    core: bool,
) -> Vec<String> {
    let names: HashSet<String> = {
        let mut crates = Vec::new();
        find_crates(root, &mut crates);
        crates.iter().filter(|c| wanted(c)).map(|c| c.name.clone()).collect()
    };
    // 1. Engeller.
    for _ in 0..8 {
        let mut targets = vec![];
        for (_, f) in check_results(root, Some(rattle), available).into_iter().filter(|(n, _)| names.contains(n)) {
            for (at, what) in f.blockers {
                if let Some((file, line)) = at.rsplit_once(':')
                    && let Ok(line) = line.parse::<usize>()
                {
                    targets.push((root.join(file), line, what));
                }
            }
        }
        if targets.is_empty() || gate(root, &targets, &mut report, &mut touched, core) == 0 {
            break;
        }
    }
    // 2. Kapananlara bağlı olanlar: Rust derleyicisinin `rattle` özelliğiyle verdiği hatalar.
    for _ in 0..12 {
        let errs = rattle_errors(root, wanted, core);
        if errs.is_empty() || gate(root, &errs, &mut report, &mut touched, core) == 0 {
            break;
        }
    }
    let mut crates = Vec::new();
    find_crates(root, &mut crates);
    for c in &crates {
        if touched.iter().any(|f| f.starts_with(&c.dir)) {
            crate::kapat::ensure_rattle_feature(&c.dir.join("Cargo.toml"));
        }
    }
    report
}

/// `cargo check --features rattle` hataları: (dosya, satır, ileti). Kabuk/köprü dosyaları ve bulunamayan
/// modül dosyaları (köprünün `.rt`'si Rust'ta yok) sayılmaz.
fn rattle_errors(root: &Path, wanted: &dyn Fn(&Crate) -> bool, core: bool) -> Vec<(PathBuf, usize, String)> {
    let mut crates = Vec::new();
    find_crates(root, &mut crates);
    let mut out = vec![];
    let cargo = || std::process::Command::new(std::env::var("RUST2RATTLE_CARGO").unwrap_or_else(|_| "cargo".into()));
    for c in crates.iter().filter(|c| wanted(c)) {
        crate::kapat::ensure_rattle_feature(&c.dir.join("Cargo.toml"));
        let spec = crate::pkg_spec(root, &c.pkg);
        // Testler Rattle'sız derleniyorsa onlar da denetlenir (port'un son sınaması `--tests` ile).
        // `--lib --profile test`: `[lib] test = false` olsa da kütüphanenin birim testleri (Rattle'ın test hedefi
        // onları derler; itertools).
        // Programda yalnız kütüphane: `main.rs` ve `tests/` Rattle'a girmez, kapanan öğeleri kullanabilir.
        let which: &[&str] = if core { &["--lib", "--profile", "test"] } else { &["--tests", "--lib", "--profile", "test"] };
        let tests_ok = cargo()
            .args(["check", "-q"])
            .args(which)
            .args(["-p", &spec])
            .current_dir(root)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        let mut args = vec!["check", "-q", "--message-format=json", "--features", "rattle", "-p", &spec];
        if tests_ok {
            args.extend(which);
        } else if core {
            args.push("--lib");
        }
        let Ok(o) = cargo().args(&args).current_dir(root).stderr(std::process::Stdio::null()).output() else {
            continue;
        };
        for line in String::from_utf8_lossy(&o.stdout).lines() {
            let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else { continue };
            if v["reason"] != "compiler-message" || v["message"]["level"] != "error" {
                continue;
            }
            if v["message"]["code"]["code"] == "E0583" {
                continue;
            }
            let msg = v["message"]["message"].as_str().unwrap_or("").to_string();
            let Some(spans) = v["message"]["spans"].as_array() else { continue };
            for s in spans.iter().filter(|s| s["is_primary"] == true) {
                let file = s["file_name"].as_str().unwrap_or("");
                let path = if Path::new(file).is_absolute() { PathBuf::from(file) } else { root.join(file) };
                if !path.starts_with(root) || is_shell(&path.display().to_string()) || file.contains("kopru") {
                    continue;
                }
                if let Some(l) = s["line_start"].as_u64() {
                    out.push((path, l as usize, format!("Rust: {msg}")));
                }
            }
        }
    }
    settled(out)
}

/// Bulunamayan bir tip, onunla ilgisi olmayan yerde de "type annotations needed" dedirtir (indexmap: `usize::from(a <= b)`).
/// Öteki hatalar sürdükçe bunlar yüzünden öğe kapanmaz.
fn settled(all: Vec<(PathBuf, usize, String)>) -> Vec<(PathBuf, usize, String)> {
    let vague = |why: &str| why.starts_with("Rust: type annotations needed");
    if all.iter().all(|(_, _, why)| vague(why)) { all } else { all.into_iter().filter(|(_, _, why)| !vague(why)).collect() }
}

/// Hedef satırları içeren öğelerin önüne `MARK` koyar. Döner: yeni kapanan öğe sayısı.
fn gate(root: &Path, targets: &[(PathBuf, usize, String)], report: &mut Vec<String>, touched: &mut HashSet<PathBuf>, core: bool) -> usize {
    let mut by_file: std::collections::BTreeMap<&PathBuf, Vec<(usize, &str)>> = Default::default();
    for (f, l, w) in targets {
        by_file.entry(f).or_default().push((*l, w.as_str()));
    }
    let mut total = 0;
    for (f, lines) in by_file {
        let Ok(text) = fs::read_to_string(f) else { continue };
        let Ok(ast) = syn::parse_file(&text) else { continue };
        // (öznitelik dahil ilk satır, ad, neden)
        let mut inserts: Vec<(usize, String, String)> = vec![];
        // Bir `use`'da yalnız bazı adlar bulunamıyorsa: (ilk satır, son satır, kalan adların Rattle'a özel satırları).
        let mut narrowed: Vec<(usize, usize, Vec<String>)> = vec![];
        for (line, why) in lines {
            // Tip başka dosyada kapandıysa (prodash'ın `Item`'ı) `Drop`'unun temizleyeceği bir şey kalmaz.
            let gone = why.contains("cannot find type") || why.contains("is in scope");
            if let Some((start, name)) = enclosing(&ast.items, line, core).or_else(|| if gone { orphan_drop(&ast.items, line) } else { None })
                && !inserts.iter().any(|(s, _, _)| *s == start)
            {
                if let Some(u) = use_at(&ast.items, line) {
                    narrowed.push((start, u.span().end().line, remaining_uses(u, why)));
                }
                inserts.push((start, name, why.to_string()));
            }
        }
        if inserts.is_empty() {
            continue;
        }
        let mut ls: Vec<String> = text.lines().map(String::from).collect();
        inserts.sort_by_key(|(s, _, _)| std::cmp::Reverse(*s));
        for (start, name, why) in &inserts {
            let indent: String = ls[start - 1].chars().take_while(|c| c.is_whitespace()).collect();
            let own = narrowed.iter().find(|(s, _, _)| s == start);
            if let Some((_, end, _)) = own
                && ls[start - 1].trim() == RATTLE_USE
            {
                // Bizim yazdığımız satırın adı da kapandı: satır silinir.
                ls.drain(start - 1..*end);
                continue;
            }
            let rest = own.map_or(&[][..], |(_, _, r)| r);
            ls.insert(start - 1, format!("{indent}{MARK}"));
            for r in rest.iter().rev() {
                ls.insert(start - 1, format!("{indent}{r}"));
                ls.insert(start - 1, format!("{indent}{RATTLE_USE}"));
            }
            if !rest.is_empty() {
                report.push(format!("kısmi: {}:{start} `use`'un bir kısmı Rattle'da kapalı ({why})", f.strip_prefix(root).unwrap_or(f).display()));
                continue;
            }
            report.push(format!("kısmi: {}:{start} `{name}` Rattle'da kapalı ({why})", f.strip_prefix(root).unwrap_or(f).display()));
        }
        total += inserts.len();
        let _ = fs::write(f, ls.join("\n") + "\n");
        touched.insert(f.clone());
    }
    total
}

const RATTLE_USE: &str = "#[cfg(feature = \"rattle\")]";

/// `line`'daki `use` (satır içi modüllerin içi dahil).
fn use_at(items: &[syn::Item], line: usize) -> Option<&syn::ItemUse> {
    items.iter().find_map(|i| match i {
        syn::Item::Use(u) if (first_line(&u.attrs, u.span())..=u.span().end().line).contains(&line) => Some(u),
        syn::Item::Mod(m) => use_at(&m.content.as_ref()?.1, line),
        _ => None,
    })
}

/// "unresolved import(s) `a::b`, `a::c`" iletisinin saymadığı adlar, her biri kendi `use` satırıyla. İleti başka
/// türdense, `use` koşulluysa ya da `*` taşıyorsa boş: satır bütün kapanır.
fn remaining_uses(u: &syn::ItemUse, why: &str) -> Vec<String> {
    if !why.starts_with("Rust: unresolved import") || !u.attrs.is_empty() {
        return vec![];
    }
    let file = syn::File { shebang: None, attrs: vec![], items: vec![syn::Item::Use(u.clone())] };
    if !super::imports(&file).1.is_empty() {
        return vec![];
    }
    let gone: Vec<&str> = why.split('`').skip(1).step_by(2).collect();
    let vis = quote::ToTokens::to_token_stream(&u.vis).to_string();
    let lead = if u.leading_colon.is_some() { "::" } else { "" };
    crate::incelt::use_names(&file)
        .into_iter()
        .filter(|(_, path)| !gone.contains(&path.join("::").as_str()))
        .map(|(n, path)| {
            let alias = if path.last() == Some(&n) { String::new() } else { format!(" as {n}") };
            format!("{vis} use {lead}{}{alias};", path.join("::")).trim_start().to_string()
        })
        .collect()
}

fn attrs_of(item: &syn::Item) -> &[syn::Attribute] {
    match item {
        syn::Item::Const(i) => &i.attrs,
        syn::Item::Enum(i) => &i.attrs,
        syn::Item::Fn(i) => &i.attrs,
        syn::Item::Impl(i) => &i.attrs,
        syn::Item::Macro(i) => &i.attrs,
        syn::Item::Mod(i) => &i.attrs,
        syn::Item::Static(i) => &i.attrs,
        syn::Item::Struct(i) => &i.attrs,
        syn::Item::Trait(i) => &i.attrs,
        syn::Item::Type(i) => &i.attrs,
        syn::Item::Union(i) => &i.attrs,
        syn::Item::Use(i) => &i.attrs,
        _ => &[],
    }
}

fn first_line(attrs: &[syn::Attribute], span: proc_macro2::Span) -> usize {
    attrs.first().map_or(span.start().line, |a| a.span().start().line).min(span.start().line)
}

fn off(attrs: &[syn::Attribute]) -> bool {
    crate::uyum::off_in_rattle(attrs)
}

/// `line`'ı içeren en uygun öğe: satır içi modülün içine inilir; kendi (trait'siz) impl'inin metodu tek başına,
/// trait impl'i bütün olarak kapanır. Zaten kapalıysa `None`.
fn enclosing(items: &[syn::Item], line: usize, core: bool) -> Option<(usize, String)> {
    for item in items {
        let span = item.span();
        let attrs = attrs_of(item);
        let start = first_line(attrs, span);
        if line < start || line > span.end().line {
            continue;
        }
        if off(attrs) {
            return None;
        }
        match item {
            syn::Item::Mod(m) if m.content.is_some() => {
                let (_, inner) = m.content.as_ref()?;
                return enclosing(inner, line, core);
            }
            // Programda tip, kapanan bir tipte tek alanı yüzünden bütün kapanmaz: alan kapanır.
            syn::Item::Struct(s) if core && s.fields.iter().filter(|f| !off(&f.attrs)).count() > 1 => {
                for f in &s.fields {
                    let from = first_line(&f.attrs, f.span());
                    if (from..=f.span().end().line).contains(&line) && from > start {
                        let name = f.ident.as_ref().map_or("0".into(), |i| i.to_string());
                        return (!off(&f.attrs)).then(|| (from, format!("{}.{name}", s.ident)));
                    }
                }
                return Some((start, describe(item)));
            }
            syn::Item::Impl(i) if i.trait_.is_none() => {
                for ii in &i.items {
                    let (a, sp, name) = match ii {
                        syn::ImplItem::Fn(f) => (&f.attrs, f.span(), f.sig.ident.to_string()),
                        syn::ImplItem::Const(c) => (&c.attrs, c.span(), c.ident.to_string()),
                        syn::ImplItem::Type(t) => (&t.attrs, t.span(), t.ident.to_string()),
                        _ => continue,
                    };
                    let s = first_line(a, sp);
                    if line >= s && line <= sp.end().line {
                        if off(a) {
                            return None;
                        }
                        let ty = quote::ToTokens::to_token_stream(&i.self_ty).to_string().replace(' ', "");
                        return Some((s, format!("{ty}::{name}")));
                    }
                }
                return Some((start, describe(item)));
            }
            // `Drop` tek başına kapanırsa derleme bozulmaz ama değerler temizlenmeden kalır: sessiz bir davranış
            // değişikliği. Onun yerine tipin kendisi kapanır; tipi kullananlar derleme hatasıyla zincirde kapanır.
            syn::Item::Impl(i) if is_drop(i) => {
                // Tip zaten kapalıysa `Drop` da kapanır (artık temizleyeceği bir şey yok).
                return drop_owner(items, i).or_else(|| owner_off(items, i).then(|| (start, describe(item))));
            }
            // Trait'te varsayılan gövdeli metot tek başına kapanır (itertools'un `next_array`'i); gövdesiz metot
            // kapanırsa impl'ler bozulur, o yüzden onda trait'in tamamı kapanır.
            syn::Item::Trait(t) => {
                for ti in &t.items {
                    let syn::TraitItem::Fn(f) = ti else { continue };
                    let s = first_line(&f.attrs, f.span());
                    if line >= s && line <= f.span().end().line {
                        if off(&f.attrs) {
                            return None;
                        }
                        if f.default.is_some() {
                            return Some((s, format!("{}::{}", t.ident, f.sig.ident)));
                        }
                    }
                }
                return Some((start, describe(item)));
            }
            _ => return Some((start, describe(item))),
        }
    }
    None
}

/// `line`'da başlayan, açık `impl Drop`.
fn orphan_drop(items: &[syn::Item], line: usize) -> Option<(usize, String)> {
    items.iter().find_map(|i| match i {
        syn::Item::Mod(m) => orphan_drop(&m.content.as_ref()?.1, line),
        syn::Item::Impl(x) if is_drop(x) && !off(&x.attrs) && x.impl_token.span.start().line == line => Some((first_line(&x.attrs, x.span()), describe(i))),
        _ => None,
    })
}

fn is_drop(i: &syn::ItemImpl) -> bool {
    i.trait_.as_ref().and_then(|(_, p, _)| p.segments.last()).is_some_and(|s| s.ident == "Drop")
}

/// `impl Drop for X`'in X'i aynı öğe listesinde tanımlıysa onun yeri; değilse impl'in kendisi kapanmaz (`None`).
fn drop_owner(items: &[syn::Item], i: &syn::ItemImpl) -> Option<(usize, String)> {
    let syn::Type::Path(tp) = &*i.self_ty else { return None };
    let name = tp.path.segments.last()?.ident.to_string();
    for it in items {
        let (ident, attrs) = match it {
            syn::Item::Struct(s) => (&s.ident, &s.attrs),
            syn::Item::Enum(e) => (&e.ident, &e.attrs),
            syn::Item::Union(u) => (&u.ident, &u.attrs),
            _ => continue,
        };
        if *ident == name {
            if off(attrs) {
                return None;
            }
            return Some((first_line(attrs, it.span()), format!("{name} (`Drop`'u kapanacağına tip kapandı)")));
        }
    }
    None
}

fn describe(item: &syn::Item) -> String {
    match item {
        syn::Item::Fn(f) => f.sig.ident.to_string(),
        syn::Item::Const(c) => c.ident.to_string(),
        syn::Item::Static(s) => s.ident.to_string(),
        syn::Item::Struct(s) => s.ident.to_string(),
        syn::Item::Enum(e) => e.ident.to_string(),
        syn::Item::Trait(t) => t.ident.to_string(),
        syn::Item::Type(t) => t.ident.to_string(),
        syn::Item::Mod(m) => format!("mod {}", m.ident),
        syn::Item::Use(_) => "use …".into(),
        syn::Item::Macro(m) => format!("{}!", m.mac.path.segments.last().map(|s| s.ident.to_string()).unwrap_or_default()),
        syn::Item::Impl(i) => {
            let ty = quote::ToTokens::to_token_stream(&i.self_ty).to_string().replace(' ', "");
            match &i.trait_ {
                Some((_, p, _)) => format!("impl {} for {ty}", p.segments.last().map(|s| s.ident.to_string()).unwrap_or_default()),
                None => format!("impl {ty}"),
            }
        }
        _ => "öğe".into(),
    }
}

/// `impl Drop for X`'in X'i aynı listede tanımlı ve Rattle'da kapalı mı.
fn owner_off(items: &[syn::Item], i: &syn::ItemImpl) -> bool {
    let syn::Type::Path(tp) = &*i.self_ty else { return false };
    let Some(name) = tp.path.segments.last().map(|s| s.ident.to_string()) else { return false };
    items.iter().any(|it| match it {
        syn::Item::Struct(s) => s.ident == name && off(&s.attrs),
        syn::Item::Enum(e) => e.ident == name && off(&e.attrs),
        syn::Item::Union(u) => u.ident == name && off(&u.attrs),
        _ => false,
    })
}

/// Rattle'ın özellik listesiyle (`extra`) kütüphanenin testleri derlenmiyorsa, hatası yalnız test amaçlı bir öğede
/// (`#[test]`, `#[cfg(test)]` ya da test modülünün içi) olanlar Rattle derlemesinde kapanır (hashbrown'ın
/// `#[cfg(test)] use ..AllocError`'ı). Kütüphanenin kendisine dokunulmaz. Döner: rapor satırları.
pub(crate) fn gate_test_errors(root: &Path, pkg: &str, extra: &[&str]) -> Vec<String> {
    let spec = pkg_spec(root, pkg);
    let mut report = vec![];
    for _ in 0..8 {
        let Ok(o) = std::process::Command::new(std::env::var("RUST2RATTLE_CARGO").unwrap_or_else(|_| "cargo".into()))
            .args(["check", "-q", "--message-format=json", "--lib", "--profile", "test", "-p", &spec])
            .args(extra)
            .current_dir(root)
            .stderr(std::process::Stdio::null())
            .output()
        else {
            break;
        };
        let mut targets: Vec<(PathBuf, usize, String)> = vec![];
        for line in String::from_utf8_lossy(&o.stdout).lines() {
            let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else { continue };
            if v["reason"] != "compiler-message" || v["message"]["level"] != "error" {
                continue;
            }
            let msg = v["message"]["message"].as_str().unwrap_or("").to_string();
            for s in v["message"]["spans"].as_array().into_iter().flatten().filter(|s| s["is_primary"] == true) {
                let file = s["file_name"].as_str().unwrap_or("");
                let path = if Path::new(file).is_absolute() { PathBuf::from(file) } else { root.join(file) };
                if path.starts_with(root)
                    && !is_shell(&path.display().to_string())
                    && let Some(l) = s["line_start"].as_u64()
                {
                    targets.push((path, l as usize, format!("Rust (Rattle özellikleriyle): {msg}")));
                }
            }
        }
        if targets.is_empty() {
            break;
        }
        let mut n = 0;
        let mut by_file: std::collections::BTreeMap<PathBuf, Vec<(usize, String)>> = Default::default();
        for (f, l, w) in targets {
            by_file.entry(f).or_default().push((l, w));
        }
        for (f, lines) in by_file {
            let Ok(text) = fs::read_to_string(&f) else { continue };
            let Ok(ast) = syn::parse_file(&text) else { continue };
            let mut inserts: Vec<(usize, String, String)> = vec![];
            for (line, why) in lines {
                // `src/tests.rs` gibi yalnız testlerin yaşadığı dosyada her öğe test amaçlıdır.
                let whole_test = f.ancestors().find(|a| a.ends_with("src")).is_some_and(|src| crate::ayikla::test_file(src, &f));
                if let Some((start, name)) = enclosing_test(&ast.items, line, whole_test)
                    && !inserts.iter().any(|(s, _, _)| *s == start)
                {
                    inserts.push((start, name, why));
                }
            }
            if inserts.is_empty() {
                continue;
            }
            let mut ls: Vec<String> = text.lines().map(String::from).collect();
            inserts.sort_by_key(|(s, _, _)| std::cmp::Reverse(*s));
            for (start, name, why) in &inserts {
                let indent: String = ls[start - 1].chars().take_while(|c| c.is_whitespace()).collect();
                ls.insert(start - 1, format!("{indent}#[cfg(not(feature = \"rattle\"))] // rattle-tr: test öğesi Rattle'ın özellikleriyle derlenmiyor"));
                report.push(format!("test: {}:{start} `{name}` Rattle'da kapalı ({why})", f.strip_prefix(root).unwrap_or(&f).display()));
            }
            n += inserts.len();
            let _ = fs::write(&f, ls.join("\n") + "\n");
        }
        if n == 0 {
            break;
        }
    }
    report
}

fn is_test_attrs(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|a| {
        a.path().is_ident("test")
            || (a.path().is_ident("cfg")
                && a.parse_args::<syn::Meta>()
                    .is_ok_and(|m| quote::ToTokens::to_token_stream(&m).to_string().split(|c: char| !c.is_alphanumeric() && c != '_').any(|w| w == "test")))
    })
}

/// `line`'ı içeren, yalnız test amaçlı en dar öğe (test modülünün içindeyse modülün öğesi).
fn enclosing_test(items: &[syn::Item], line: usize, in_test: bool) -> Option<(usize, String)> {
    for item in items {
        let span = item.span();
        let attrs = attrs_of(item);
        let start = first_line(attrs, span);
        if line < start || line > span.end().line {
            continue;
        }
        if off(attrs) {
            return None;
        }
        let test = in_test || is_test_attrs(attrs);
        if let syn::Item::Mod(m) = item
            && let Some((_, inner)) = &m.content
        {
            // Test modülünün içinde en dar öğe; içte bulunamazsa (başlıkta) modülün kendisi.
            return enclosing_test(inner, line, test).or_else(|| test.then(|| (start, describe(item))));
        }
        return test.then(|| (start, describe(item)));
    }
    None
}

#[cfg(test)]
mod tests {
    #[test]
    fn baska_sistem() {
        let on = |t: &str| super::elsewhere(&syn::parse_str::<syn::ItemFn>(&format!("#[cfg({t})] fn f() {{}}")).unwrap().attrs);
        assert!(on("windows") && on("all(unix, any(target_os = \"macos\", target_os = \"ios\"))") && on("not(unix)"));
        assert!(!on("feature = \"std\"") && !on("all(unix, not(any(target_os = \"macos\")))") && !on("not(feature = \"rattle\")"));
    }

    #[test]
    fn sahipsiz_drop() {
        let a = syn::parse_file("use super::Item;\nimpl Drop for Item {\n    fn drop(&mut self) { f() }\n}\n").unwrap();
        assert_eq!(super::enclosing(&a.items, 2, false), None);
        assert_eq!(super::orphan_drop(&a.items, 2).unwrap().0, 2);
        assert_eq!(super::orphan_drop(&a.items, 3), None);
    }

    #[test]
    fn kapali_islev_payi() {
        let d = std::env::temp_dir().join(format!("r2r-pay-{}", std::process::id()));
        std::fs::create_dir_all(d.join("src")).unwrap();
        std::fs::write(d.join("src/lib.rs"), "fn a() {}\n#[cfg(not(feature = \"rattle\"))]\nfn b() {}\nstruct S;\nimpl S { fn c() {} }\n#[cfg(not(feature = \"rattle\"))]\nimpl S { fn d() {} fn e() {} }\n#[cfg(test)]\nmod t { fn x() {} }\n").unwrap();
        assert_eq!(super::share(&d), (3, 5, 0));
        std::fs::remove_dir_all(&d).ok();
    }

    use super::*;

    #[test]
    fn use_yalniz_eksik_adi_kaybeder() {
        let ast = syn::parse_file("mod t {\n    use super::{a, b::{self, c as d}, e};\n}\n").unwrap();
        let u = use_at(&ast.items, 2).unwrap();
        assert_eq!(remaining_uses(u, "Rust: unresolved imports `super::a`, `super::b::c`"), ["use super::b;", "use super::e;"]);
        assert!(remaining_uses(u, "kabuk").is_empty());
    }

    #[test]
    fn disari_dokunan_satirlar() {
        let ast = syn::parse_file(
            "use clap::Parser;\nuse std::fmt;\nfn a() { b::ureq::x(); }\nfn c() { ureq::get(1); }\nfn d(ureq: u8) -> u8 { ureq }\nimpl ::ureq::T for u8 {}\npub use kabuk::*;\nmod kabuk;\nuse ureq;\n",
        )
        .unwrap();
        let missing: HashSet<String> = ["clap", "ureq"].iter().map(|s| s.to_string()).collect();
        let mut l: Vec<usize> = outside_lines(&ast, &missing).into_iter().map(|(l, _)| l).collect();
        l.sort();
        assert_eq!(l, [1, 4, 6, 7, 8, 9]);
    }

    #[test]
    fn yalniz_dis_alan_kapanir() {
        let c = Crate { name: "p".into(), pkg: "p".into(), web: false, dir: PathBuf::new(), external: HashSet::from(["toml".to_string()]) };
        let ctx = CrateCtx { c: &c, local_macros: HashSet::new(), local_types: HashSet::new(), ext_fields: HashMap::new(), enabled: vec![], from_deps: HashSet::new() };
        let src = "struct A {\n    a: u8,\n    /// Yer.\n    at: toml::Value,\n}\nstruct B(toml::Value);\nstruct C(u8, toml::Value);\n#[repr(C)]\nstruct D { a: u8, b: toml::Value }\nenum E {\n    X,\n    Y(toml::Value),\n}\n";
        let ast = syn::parse_file(src).unwrap();
        let new = gate_fields(&ctx, src, &ast, &HashMap::new(), &[]).unwrap();
        assert_eq!(
            new,
            format!(
                "struct A {{\n    a: u8,\n    {MARK}\n    /// Yer.\n    at: toml::Value,\n}}\nstruct B(toml::Value);\nstruct C(u8, {} toml::Value);\n#[repr(C)]\nstruct D {{ a: u8, b: toml::Value }}\nenum E {{\n    X,\n    {MARK}\n    Y(toml::Value),\n}}\n",
                cfg_only()
            )
        );
        let again = syn::parse_file(&new).unwrap();
        assert!(gate_fields(&ctx, &new, &again, &HashMap::new(), &[]).is_none());
        // Alanın satırındaki hata yalnız alanı, tipin başındaki hata tipi kapatır.
        assert_eq!(enclosing(&ast.items, 2, true).unwrap().1, "A.a");
        assert_eq!(enclosing(&ast.items, 2, false).unwrap().1, "A");
        assert_eq!(enclosing(&ast.items, 1, true).unwrap().1, "A");
    }

    #[test]
    fn kapiya_carpan_test_bulunur() {
        let out = "running 3 tests\n\n---- git::tests::a stdout ----\nthread panicked:\nkapı bağlı değil: git\n\n---- git::tests::b stdout ----\nassertion failed\n\nfailures:\n";
        let names = unwired(out);
        assert_eq!(names, HashSet::from(["git::tests::a".to_string()]));
        let ast = syn::parse_file("mod tests {\n    #[test]\n    fn a() {}\n    #[test]\n    fn b() {}\n}\n").unwrap();
        let mut at = vec![];
        test_lines(&ast.items, &["git".to_string()], &names, &mut at);
        assert_eq!(at, [2]);
    }

    #[test]
    fn belirsiz_tip_ancak_tek_basina_sayilir() {
        let e = |why: &str| (PathBuf::from("a.rs"), 1, format!("Rust: {why}"));
        let vague = e("type annotations needed for `u8`");
        assert_eq!(settled(vec![vague.clone(), e("cannot find type `A`")]), [e("cannot find type `A`")]);
        assert_eq!(settled(vec![vague.clone()]), [vague]);
    }
}
