//! serde'nin `#[derive(Serialize, Deserialize)]`'ını düz Rust'a açar. Rattle'da proc makro yok; türetmenin
//! ürettiği kodu derleyicinin kendisi gösteriyor (`-Zunpretty=expanded`). Oradan yalnız serde'nin
//! bloklarını (`const _: () = { extern crate serde as _serde; ... }`) alıp kaynakta türün hemen arkasına
//! yazar, türetmeden `Serialize`/`Deserialize`'ı ve `#[serde(...)]` özniteliklerini kaldırır. Açılan kod
//! Rust'ta da aynen derlenir.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use proc_macro2::LineColumn;
use quote::ToTokens;
use syn::spanned::Spanned;

/// Satır başlarının bayt konumları.
fn line_starts(t: &str) -> Vec<usize> {
    let mut v = vec![0];
    v.extend(t.match_indices('\n').map(|(i, _)| i + 1));
    v
}

fn offset(starts: &[usize], t: &str, lc: LineColumn) -> usize {
    let s = starts[lc.line - 1];
    t[s..]
        .char_indices()
        .nth(lc.column)
        .map_or(t.len(), |(i, _)| s + i)
}

/// Açılmış metinde, modül yolu + tür adı → serde blokları (metin olarak).
type Blocks = HashMap<(Vec<String>, String), Vec<String>>;

/// Öğenin fonksiyon gövdelerinde tanımlanan öğeler, gövdenin adıyla (`fn f`, `impl T for X::f`): türetme orada da
/// olabilir (`fn oku() { #[derive(Deserialize)] enum Satır { .. } .. }`).
fn local_items(item: &syn::Item) -> Vec<(String, Vec<syn::Item>)> {
    struct Local(Vec<syn::Item>);
    impl<'a> syn::visit::Visit<'a> for Local {
        fn visit_item(&mut self, i: &'a syn::Item) {
            self.0.push(i.clone());
        }
    }
    let of = |name: String, b: &syn::Block| {
        let mut v = Local(vec![]);
        syn::visit::Visit::visit_block(&mut v, b);
        (!v.0.is_empty()).then_some((name, v.0))
    };
    match item {
        syn::Item::Fn(f) => of(format!("fn {}", f.sig.ident), &f.block).into_iter().collect(),
        syn::Item::Impl(i) => {
            let of_trait = i.trait_.as_ref().map(|(_, p, _)| p.to_token_stream().to_string());
            let head = format!("impl {} for {}", of_trait.unwrap_or_default(), i.self_ty.to_token_stream());
            i.items
                .iter()
                .filter_map(|x| match x {
                    syn::ImplItem::Fn(f) => of(format!("{head}::{}", f.sig.ident), &f.block),
                    _ => None,
                })
                .collect()
        }
        syn::Item::Trait(tr) => tr
            .items
            .iter()
            .filter_map(|x| match x {
                syn::TraitItem::Fn(f) => of(format!("trait {}::{}", tr.ident, f.sig.ident), f.default.as_ref()?),
                _ => None,
            })
            .collect(),
        _ => vec![],
    }
}

fn collect(
    text: &str,
    items: &[syn::Item],
    path: &mut Vec<String>,
    starts: &[usize],
    out: &mut Blocks,
) {
    let mut last: Option<String> = None;
    for item in items {
        for (name, inner) in local_items(item) {
            path.push(name);
            collect(text, &inner, path, starts, out);
            path.pop();
        }
        match item {
            syn::Item::Struct(s) => last = Some(s.ident.to_string()),
            syn::Item::Enum(e) => last = Some(e.ident.to_string()),
            syn::Item::Union(u) => last = Some(u.ident.to_string()),
            syn::Item::Impl(i) if is_clap_impl(i) => {
                let a = i.attrs.first().map_or(i.span().start(), |x| x.span().start());
                let code = &text[offset(starts, text, a)..offset(starts, text, i.span().end())];
                if let syn::Type::Path(p) = &*i.self_ty
                    && let Some(s) = p.path.segments.last()
                {
                    out.entry((path.clone(), format!("{CLAP}{}", s.ident))).or_default().push(plain_clap(code));
                }
            }
            syn::Item::Const(c) if c.ident == "_" => {
                let (a, b) = (
                    offset(starts, text, c.span().start()),
                    offset(starts, text, c.span().end()),
                );
                let body = &text[a..b];
                if let Some(ty) = &last
                    && body.contains("extern crate serde as _serde")
                {
                    // `#[doc(hidden)] #[allow(..)]` öznitelikleri de alınsın.
                    let first = c
                        .attrs
                        .first()
                        .map_or(c.span().start(), |x| x.span().start());
                    let a = offset(starts, text, first);
                    // Açılmış çıktıda iç içe modül girintisi var; ilk satırın sütunu kadar geri al.
                    let pad = " ".repeat(first.column);
                    let code: Vec<&str> = text[a..b].lines().collect();
                    let code = code
                        .iter()
                        .enumerate()
                        .map(|(i, l)| {
                            if i == 0 {
                                l
                            } else {
                                l.strip_prefix(pad.as_str()).unwrap_or(l)
                            }
                        })
                        .collect::<Vec<_>>()
                        .join("\n");
                    out.entry((path.clone(), ty.clone()))
                        .or_default()
                        .push(code);
                }
            }
            syn::Item::Mod(m) => {
                if let Some((_, inner)) = &m.content {
                    path.push(m.ident.to_string());
                    collect(text, inner, path, starts, out);
                    path.pop();
                }
            }
            _ => {}
        }
    }
}

/// Derleyiciye crate'i açtırır (testlerle ve testsiz; ikisinin birleşimi).
fn expanded(root: &Path, pkg: &str, features: &[String]) -> Result<Blocks, String> {
    let mut blocks = Blocks::new();
    let spec = crate::pkg_spec(root, pkg);
    for test in [false, true] {
        let joined = features.join(",");
        let mut args = vec!["rustc", "-q", "-p", spec.as_str(), "--lib"];
        if !joined.is_empty() {
            args.extend(["--features", joined.as_str()]);
        }
        if test {
            args.extend(["--profile", "test"]);
        }
        args.extend(["--", "-Zunpretty=expanded"]);
        let out = std::process::Command::new(
            std::env::var("RUST2RATTLE_CARGO").unwrap_or_else(|_| "cargo".into()),
        )
        .args(&args)
        // Kararlı derleyicide de `-Z` çalışsın.
        .env("RUSTC_BOOTSTRAP", "1")
        .current_dir(root)
        .output()
        .map_err(|e| e.to_string())?;
        if !out.status.success() {
            return Err(format!(
                "derleyici crate'i açamadı: {}",
                String::from_utf8_lossy(&out.stderr)
                    .lines()
                    .take(3)
                    .collect::<Vec<_>>()
                    .join(" / ")
            ));
        }
        // serde_derive'ın eski yardımcı makrosu `r#try` ayrılmış addır; derleyici çıktısında işareti düşüyor.
        let text = String::from_utf8_lossy(&out.stdout).replace("macro_rules! try ", "macro_rules! r#try ");
        let ast = syn::parse_file(&text).map_err(|e| format!("açılmış kod okunamadı: {e}"))?;
        let starts = line_starts(&text);
        let mut b = Blocks::new();
        collect(&text, &ast.items, &mut vec![], &starts, &mut b);
        for (k, v) in b {
            blocks.entry(k).or_insert(v);
        }
    }
    Ok(blocks)
}

/// clap bloklarının anahtar öneki (aynı türün serde bloklarıyla karışmasın).
const CLAP: &str = "clap ";
const CLAP_DERIVES: [&str; 4] = ["Parser", "Args", "Subcommand", "ValueEnum"];
const CLAP_ATTRS: [&str; 6] = ["command", "arg", "group", "value", "clap", "structopt"];

/// `#[automatically_derived] impl clap::FromArgMatches for Cli`.
fn is_clap_impl(i: &syn::ItemImpl) -> bool {
    i.attrs.iter().any(|a| a.path().is_ident("automatically_derived")) && i.trait_.as_ref().is_some_and(|(_, p, _)| p.segments.first().is_some_and(|s| s.ident == "clap"))
}

/// Açılmış makroların iç yolları: `value_parser!` `::clap_builder`'ı, `format!` `::alloc`'un gizli işlevini yazar.
fn plain_clap(code: &str) -> String {
    code.replace("::clap_builder::", "::clap::").replace("::alloc::__export::must_use(", "::core::convert::identity(").replace("::alloc::", "::std::")
}

/// `#[derive(.. Parser ..)]`: öznitelik ve kalan türetmeler. `imported`: dosya adları `use clap::..` ile alıyor.
fn clap_derive(a: &syn::Attribute, imported: bool) -> Option<Vec<String>> {
    let syn::Meta::List(l) = &a.meta else { return None };
    if !l.path.is_ident("derive") {
        return None;
    }
    let paths = syn::parse::Parser::parse2(syn::punctuated::Punctuated::<syn::Path, syn::Token![,]>::parse_terminated, l.tokens.clone()).ok()?;
    let ours = |p: &syn::Path| {
        let s: Vec<String> = p.segments.iter().map(|s| s.ident.to_string()).collect();
        CLAP_DERIVES.contains(&s.last().map_or("", |s| s)) && (s.len() == 1 && imported || s.len() == 2 && s[0] == "clap")
    };
    paths.iter().any(ours).then(|| paths.iter().filter(|p| !ours(p)).map(|p| p.to_token_stream().to_string().replace(' ', "")).collect())
}

/// clap'in türetmelerini (`Parser`, `Args`, `Subcommand`, `ValueEnum`) açar: komut satırı kodu da Rattle'a girer.
pub(crate) fn expand_clap(root: &Path, dir: &Path, pkg: &str) -> Result<(usize, Vec<String>), String> {
    let manifest = fs::read_to_string(dir.join("Cargo.toml")).map_err(|e| e.to_string())?;
    if !manifest.contains("clap") {
        return Ok((0, vec![]));
    }
    let src = dir.join("src");
    let mut files = vec![];
    rs_files(&src, &mut files);
    files.retain(|f| fs::read_to_string(f).is_ok_and(|t| t.contains("clap::") && CLAP_DERIVES.iter().any(|d| t.contains(d)) && t.contains("derive(")));
    if files.is_empty() {
        return Ok((0, vec![]));
    }
    let blocks = expanded(root, pkg, &[])?;
    let (mut n, mut missing) = (0, vec![]);
    for f in files {
        let text = fs::read_to_string(&f).map_err(|e| e.to_string())?;
        let Ok(ast) = syn::parse_file(&text) else { continue };
        let starts = line_starts(&text);
        let mut edits = vec![];
        clap_walk(&text, &starts, &ast.items, &mut module_path(&src, &f), &blocks, &mut edits, &mut missing, &f);
        n += edits.iter().filter(|e| e.from == e.to).count();
        edits.sort_by_key(|e| std::cmp::Reverse((e.from, e.to)));
        let mut out = text;
        for e in &edits {
            out.replace_range(e.from..e.to, &e.text);
        }
        if !edits.is_empty() {
            fs::write(&f, out).map_err(|e| e.to_string())?;
        }
    }
    if n > 0 && missing.is_empty() && !derives_left(dir, &src) {
        let toml = dir.join("Cargo.toml");
        let new = without_derive(&manifest);
        if new != manifest {
            fs::write(&toml, new).map_err(|e| e.to_string())?;
            // `tests/`'te ya da makroda başka bir türetme kaldıysa özellik geri gelir.
            if !crate::port::cargo_ok(root, pkg, &["--all-targets"]) {
                fs::write(&toml, &manifest).map_err(|e| e.to_string())?;
            }
        }
    }
    Ok((n, missing))
}

/// Kabukta kalan ya da makro içindeki türetmeler.
fn derives_left(dir: &Path, src: &Path) -> bool {
    let mut files = vec![];
    rs_files(src, &mut files);
    rs_files(&dir.join("tests"), &mut files);
    files.iter().filter_map(|f| fs::read_to_string(f).ok()).any(|t| t.contains("clap") && t.split("derive(").skip(1).any(|d| CLAP_DERIVES.iter().any(|n| d.split(')').next().unwrap_or("").split(|c: char| !c.is_alphanumeric()).any(|w| w == *n))))
}

/// `clap = { .., features = ["derive", "env"] }` ya da `[dependencies.clap]` altındaki `features`'tan `derive`'ı çıkarır.
fn without_derive(manifest: &str) -> String {
    let mut table = false;
    let mut out = String::new();
    for l in manifest.split_inclusive('\n') {
        let t = l.trim_start();
        if t.starts_with('[') {
            table = t.trim_end().ends_with("dependencies.clap]");
        }
        let ours = t.starts_with("clap ") || t.starts_with("clap=") || table && t.starts_with("features");
        if ours && l.contains("\"derive\"") {
            out.push_str(&l.replace("\"derive\", ", "").replace("\"derive\",", "").replace(", \"derive\"", "").replace("\"derive\"", ""));
        } else {
            out.push_str(l);
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn clap_walk(text: &str, starts: &[usize], items: &[syn::Item], module: &mut Vec<String>, blocks: &Blocks, edits: &mut Vec<Edit>, missing: &mut Vec<String>, path: &Path) {
    let imported = items.iter().any(|i| matches!(i, syn::Item::Use(u) if u.to_token_stream().to_string().replace(' ', "").contains("useclap::")));
    let range = |s: proc_macro2::Span| (offset(starts, text, s.start()), offset(starts, text, s.end()));
    for item in items {
        let (attrs, ident, inner): (&[syn::Attribute], String, Vec<&syn::Attribute>) = match item {
            syn::Item::Struct(s) => (&s.attrs, s.ident.to_string(), s.fields.iter().flat_map(|f| &f.attrs).collect()),
            syn::Item::Enum(e) => (&e.attrs, e.ident.to_string(), e.variants.iter().flat_map(|v| v.attrs.iter().chain(v.fields.iter().flat_map(|f| &f.attrs))).collect()),
            syn::Item::Mod(m) => {
                if let Some((_, inner)) = &m.content {
                    module.push(m.ident.to_string());
                    clap_walk(text, starts, inner, module, blocks, edits, missing, path);
                    module.pop();
                }
                continue;
            }
            _ => continue,
        };
        let Some((derive, rest)) = attrs.iter().find_map(|a| Some((a, clap_derive(a, imported)?))) else { continue };
        let Some(code) = blocks.get(&(module.clone(), format!("{CLAP}{ident}"))) else {
            missing.push(format!("{}: `{ident}`: açılmış kodda clap bloğu bulunamadı", path.display()));
            continue;
        };
        let (from, to) = range(derive.span());
        edits.push(Edit { from, to, text: if rest.is_empty() { String::new() } else { format!("#[derive({})]", rest.join(", ")) } });
        for a in attrs.iter().chain(inner).filter(|a| CLAP_ATTRS.iter().any(|n| a.path().is_ident(n))) {
            let (from, to) = range(a.span());
            edits.push(Edit { from, to, text: String::new() });
        }
        let (_, end) = range(item.span());
        edits.push(Edit { from: end, to: end, text: format!("\n\n// rust2rattle: clap türetmesi açıldı (Rattle'da proc makro yok).\n{}", code.join("\n\n")) });
    }
}

fn is_serde_trait(p: &syn::Path) -> bool {
    let s: Vec<String> = p.segments.iter().map(|s| s.ident.to_string()).collect();
    matches!(
        s.join("::").as_str(),
        "Serialize" | "Deserialize" | "serde::Serialize" | "serde::Deserialize"
    )
}

/// `#[derive(.. Serialize ..)]` ya da `#[cfg_attr(KOŞUL, derive(.. Serialize ..))]`: öznitelik, kalan
/// türetmeler ve (varsa) koşul.
fn serde_derive(a: &syn::Attribute) -> Option<(&syn::Attribute, Vec<String>, Option<String>)> {
    let list = |ts: proc_macro2::TokenStream| {
        syn::parse::Parser::parse2(
            syn::punctuated::Punctuated::<syn::Path, syn::Token![,]>::parse_terminated,
            ts,
        )
        .ok()
    };
    let (paths, cond) = if a.path().is_ident("derive") {
        let syn::Meta::List(l) = &a.meta else {
            return None;
        };
        (list(l.tokens.clone())?, None)
    } else if a.path().is_ident("cfg_attr") {
        let (cond, inner) = cfg_attr_parts(a)?;
        let [syn::Meta::List(l)] = inner.as_slice() else {
            return None;
        };
        if !l.path.is_ident("derive") {
            return None;
        }
        (list(l.tokens.clone())?, Some(cond))
    } else {
        return None;
    };
    if !paths.iter().any(is_serde_trait) {
        return None;
    }
    let rest = paths
        .iter()
        .filter(|p| !is_serde_trait(p))
        .map(|p| p.to_token_stream().to_string().replace(' ', ""))
        .collect();
    Some((a, rest, cond))
}

/// `cfg_attr(KOŞUL, a, b)` → (KOŞUL metni, [a, b]).
fn cfg_attr_parts(a: &syn::Attribute) -> Option<(String, Vec<syn::Meta>)> {
    let syn::Meta::List(l) = &a.meta else {
        return None;
    };
    let mut toks = l.tokens.clone().into_iter().peekable();
    let mut cond = proc_macro2::TokenStream::new();
    for t in toks.by_ref() {
        if let proc_macro2::TokenTree::Punct(p) = &t
            && p.as_char() == ','
        {
            break;
        }
        cond.extend([t]);
    }
    let rest: proc_macro2::TokenStream = toks.collect();
    let metas = syn::parse::Parser::parse2(
        syn::punctuated::Punctuated::<syn::Meta, syn::Token![,]>::parse_terminated,
        rest,
    )
    .ok()?;
    Some((cond.to_string(), metas.into_iter().collect()))
}

/// `#[serde(..)]` ya da yalnız serde öznitelikleri taşıyan `#[cfg_attr(KOŞUL, serde(..))]`.
fn is_serde_attr(a: &syn::Attribute) -> bool {
    a.path().is_ident("serde")
        || (a.path().is_ident("cfg_attr")
            && cfg_attr_parts(a).is_some_and(|(_, m)| {
                !m.is_empty() && m.iter().all(|m| m.path().is_ident("serde"))
            }))
}

/// Koşullardaki `feature = "x"` adları: crate o özelliklerle açılmalı.
fn cond_features(text: &str, out: &mut Vec<String>) {
    let Ok(ast) = syn::parse_file(text) else {
        return;
    };
    struct V<'o>(&'o mut Vec<String>);
    impl<'a> syn::visit::Visit<'a> for V<'_> {
        fn visit_attribute(&mut self, a: &'a syn::Attribute) {
            if let Some((_, _, Some(c))) = serde_derive(a) {
                let mut rest = c.as_str();
                while let Some(i) = rest.find("feature = \"") {
                    rest = &rest[i + 11..];
                    if let Some(j) = rest.find('"') {
                        let f = rest[..j].to_string();
                        if !self.0.contains(&f) {
                            self.0.push(f);
                        }
                    }
                }
            }
        }
    }
    syn::visit::Visit::visit_file(&mut V(out), &ast);
}

/// Bir dosyanın modül yolu (`src/a/b.rs` → `a::b`, `mod.rs` ve `lib.rs` klasörüdür).
pub(crate) fn module_path(src: &Path, file: &Path) -> Vec<String> {
    let rel = file.strip_prefix(src).unwrap_or(file);
    let mut parts: Vec<String> = rel
        .iter()
        .map(|c| c.to_string_lossy().to_string())
        .collect();
    if let Some(last) = parts.pop() {
        let stem = last.trim_end_matches(".rs").to_string();
        if stem != "mod" && stem != "lib" {
            parts.push(stem);
        }
    }
    parts
}

struct Edit {
    from: usize,
    to: usize,
    text: String,
}

/// Bir dosyadaki serde türetmelerini açar; değiştiyse `true`. `missing`: bloğu bulunamayan türler.
fn file(
    path: &Path,
    module: &[String],
    blocks: &Blocks,
    missing: &mut Vec<String>,
) -> Result<bool, String> {
    let text = fs::read_to_string(path).map_err(|e| e.to_string())?;
    let Ok(ast) = syn::parse_file(&text) else {
        return Ok(false);
    };
    let starts = line_starts(&text);
    let mut edits = vec![];
    walk(
        &text,
        &starts,
        &ast.items,
        &mut module.to_vec(),
        blocks,
        &mut edits,
        missing,
        path,
    );
    if edits.is_empty() {
        return Ok(false);
    }
    // Tek başına satırda kalan silinen öznitelik satırıyla gitsin.
    for e in edits.iter_mut().filter(|e| e.text.is_empty()) {
        let ls = text[..e.from].rfind('\n').map_or(0, |i| i + 1);
        let le = text[e.to..].find('\n').map_or(text.len(), |i| e.to + i + 1);
        if text[ls..e.from].trim().is_empty() && text[e.to..le].trim().is_empty() {
            e.from = ls;
            e.to = le;
        }
    }
    edits.sort_by_key(|e| (std::cmp::Reverse(e.from), std::cmp::Reverse(e.to)));
    let mut out = text.clone();
    for e in edits {
        out.replace_range(e.from..e.to, &e.text);
    }
    let out = drop_unused_imports(&out);
    fs::write(path, out).map_err(|e| e.to_string())?;
    Ok(true)
}

/// Türetme kalkınca kullanılmaz olan `use serde::{Serialize, Deserialize}` adlarını siler.
fn drop_unused_imports(text: &str) -> String {
    let Ok(ast) = syn::parse_file(text) else {
        return text.to_string();
    };
    let starts = line_starts(text);
    let mut edits = vec![];
    for item in &ast.items {
        let syn::Item::Use(u) = item else { continue };
        let syn::UseTree::Path(p) = &u.tree else {
            continue;
        };
        if p.ident != "serde" {
            continue;
        }
        let names: Vec<String> = match &*p.tree {
            syn::UseTree::Name(n) => vec![n.ident.to_string()],
            syn::UseTree::Group(g) => g
                .items
                .iter()
                .map(|t| t.to_token_stream().to_string().replace(' ', ""))
                .collect(),
            _ => continue,
        };
        let (a, b) = (
            offset(&starts, text, u.span().start()),
            offset(&starts, text, u.span().end()),
        );
        let elsewhere = |n: &str| {
            let rest = format!("{}{}", &text[..a], &text[b..]);
            rest.match_indices(n).any(|(i, _)| {
                let before = rest[..i].chars().last();
                let after = rest[i + n.len()..].chars().next();
                // `_serde::Serialize` gibi yolla yazılan, içe aktarmayı kullanmaz.
                !before.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == ':')
                    && !after.is_some_and(|c| c.is_alphanumeric() || c == '_')
            })
        };
        // Trait'in metodu tip üzerinden çağrılıyorsa (`Satır::deserialize(d)`) adı geçmese de trait gerekli.
        let method = |n: &str| match n {
            "Deserialize" => text
                .match_indices("::deserialize(")
                .any(|(i, _)| !text[..i].ends_with("Deserialize") && !text[..i].ends_with('>')),
            _ => text.contains(".serialize("),
        };
        let keep: Vec<&String> = names
            .iter()
            .filter(|n| !(matches!(n.as_str(), "Serialize" | "Deserialize") && !elsewhere(n) && !method(n)))
            .collect();
        if keep.len() == names.len() {
            continue;
        }
        let vis = u.vis.to_token_stream().to_string();
        let vis = if vis.is_empty() {
            String::new()
        } else {
            format!("{vis} ")
        };
        let new = match keep.as_slice() {
            [] => String::new(),
            [one] => format!("{vis}use serde::{one};"),
            many => format!(
                "{vis}use serde::{{{}}};",
                many.iter()
                    .map(|s| s.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        };
        // Hepsi gidiyorsa öznitelikleriyle (ör. `#[cfg(..)]`) birlikte; yoksa yalnız `use` kısmı.
        let a = if keep.is_empty() {
            u.attrs
                .first()
                .map_or(a, |x| offset(&starts, text, x.span().start()))
        } else if u.vis.to_token_stream().is_empty() {
            offset(&starts, text, u.use_token.span.start())
        } else {
            offset(&starts, text, u.vis.span().start())
        };
        edits.push((a, b, new));
    }
    let mut out = text.to_string();
    for (a, b, new) in edits.into_iter().rev() {
        out.replace_range(a..b, &new);
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn walk(
    text: &str,
    starts: &[usize],
    items: &[syn::Item],
    module: &mut Vec<String>,
    blocks: &Blocks,
    edits: &mut Vec<Edit>,
    missing: &mut Vec<String>,
    path: &Path,
) {
    let off = |lc| offset(starts, text, lc);
    for item in items {
        for (name, inner) in local_items(item) {
            module.push(name);
            walk(text, starts, &inner, module, blocks, edits, missing, path);
            module.pop();
        }
        let (attrs, ident, inner): (&[syn::Attribute], String, Vec<&syn::Attribute>) = match item {
            syn::Item::Struct(s) => (
                &s.attrs,
                s.ident.to_string(),
                s.fields.iter().flat_map(|f| f.attrs.iter()).collect(),
            ),
            syn::Item::Enum(e) => (
                &e.attrs,
                e.ident.to_string(),
                e.variants
                    .iter()
                    .flat_map(|v| {
                        v.attrs
                            .iter()
                            .chain(v.fields.iter().flat_map(|f| f.attrs.iter()))
                    })
                    .collect(),
            ),
            syn::Item::Mod(m) => {
                if let Some((_, inner)) = &m.content {
                    module.push(m.ident.to_string());
                    walk(text, starts, inner, module, blocks, edits, missing, path);
                    module.pop();
                }
                continue;
            }
            _ => continue,
        };
        let Some((derive, rest, cond)) = attrs.iter().find_map(serde_derive) else {
            continue;
        };
        let Some(code) = blocks.get(&(module.clone(), ident.clone())) else {
            missing.push(format!("{}: `{ident}`", path.display()));
            continue;
        };
        let s = derive.span();
        let kept = match (&cond, rest.is_empty()) {
            (_, true) => String::new(),
            (None, false) => format!("#[derive({})]", rest.join(", ")),
            (Some(c), false) => format!("#[cfg_attr({c}, derive({}))]", rest.join(", ")),
        };
        edits.push(Edit {
            from: off(s.start()),
            to: off(s.end()),
            text: kept,
        });
        for a in attrs.iter().chain(inner) {
            if is_serde_attr(a) {
                let s = a.span();
                edits.push(Edit {
                    from: off(s.start()),
                    to: off(s.end()),
                    text: String::new(),
                });
            }
        }
        let end = off(item.span().end());
        let code: Vec<String> = code
            .iter()
            .map(|c| match &cond {
                // Türetme bir koşula bağlıysa açılan kod da.
                Some(k) => format!("#[cfg({k})]\n{c}"),
                None => c.clone(),
            })
            .map(|c| {
                // `extern crate ..;` ardından gelen boş `;` satırı gereksiz noktalı virgül uyarısı verir.
                let mut c = c.replace("extern crate serde as _serde;", "use ::serde as _serde;");
                if let Some(i) = c.find("use ::serde as _serde;") {
                    let rest = &c[i + "use ::serde as _serde;".len()..];
                    let trimmed = rest.trim_start_matches([' ', '\n']);
                    if let Some(after) = trimmed.strip_prefix(';') {
                        let cut = c.len() - rest.len();
                        c = format!("{}{}", &c[..cut], after);
                    }
                }
                c
            })
            .collect();
        edits.push(Edit {
            from: end,
            to: end,
            text: format!(
                "\n\n// rust2rattle: serde türetmesi açıldı (Rattle'da proc makro yok).\n{}",
                code.join("\n\n")
            ),
        });
    }
}

/// Crate'teki (`dir`, `pkg`) serde türetmelerini açar. Değişen dosyalar ve açılamayanlar.
pub(crate) fn expand_serde(
    root: &Path,
    dir: &Path,
    pkg: &str,
) -> Result<(Vec<String>, Vec<String>), String> {
    let manifest = fs::read_to_string(dir.join("Cargo.toml")).map_err(|e| e.to_string())?;
    if !manifest.contains("serde") {
        return Ok((vec![], vec![]));
    }
    let src = dir.join("src");
    let mut files = vec![];
    rs_files(&src, &mut files);
    let uses: Vec<PathBuf> = files
        .into_iter()
        // Kabuk Rust'ta kalır (Rattle'da yerine köprü girer): türetmeleri açmaya gerek yok.
        .filter(|f| f.file_stem().is_none_or(|s| s != "kabuk"))
        .filter(|f| {
            fs::read_to_string(f)
                .is_ok_and(|t| t.contains("Serialize") || t.contains("Deserialize"))
        })
        .collect();
    if uses.is_empty() {
        return Ok((vec![], vec![]));
    }
    let mut features = vec![];
    for f in &uses {
        cond_features(&fs::read_to_string(f).unwrap_or_default(), &mut features);
    }
    let blocks = expanded(root, pkg, &features)?;
    let (mut changed, mut missing) = (vec![], vec![]);
    for f in uses {
        if file(&f, &module_path(&src, &f), &blocks, &mut missing)? {
            changed.push(f.display().to_string());
        }
    }
    Ok((
        changed,
        missing
            .into_iter()
            .map(|m| format!("{m}: açılmış kodda serde bloğu bulunamadı"))
            .collect(),
    ))
}

fn rs_files(d: &Path, out: &mut Vec<PathBuf>) {
    let Ok(es) = fs::read_dir(d) else { return };
    for e in es.flatten() {
        let p = e.path();
        if p.is_dir() {
            rs_files(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modul_yolu() {
        let s = Path::new("/p/src");
        assert!(module_path(s, Path::new("/p/src/lib.rs")).is_empty());
        assert_eq!(module_path(s, Path::new("/p/src/a/b.rs")), ["a", "b"]);
        assert_eq!(module_path(s, Path::new("/p/src/a/mod.rs")), ["a"]);
    }

    #[test]
    fn clap_turetmesi() {
        let a: syn::Attribute = syn::parse_quote!(#[derive(Parser, Debug)]);
        assert_eq!(clap_derive(&a, true), Some(vec!["Debug".to_string()]));
        assert_eq!(clap_derive(&a, false), None);
        assert_eq!(without_derive("clap = { version = \"4\", features = [\"derive\", \"env\"] }\nx = [\"derive\"]\n"), "clap = { version = \"4\", features = [\"env\"] }\nx = [\"derive\"]\n");
        let open = "struct C; #[automatically_derived] impl clap::Args for C { fn a() { ::clap_builder::b(); } } impl clap::Args for D {}";
        let mut blocks = Blocks::new();
        collect(open, &syn::parse_file(open).unwrap().items, &mut vec![], &line_starts(open), &mut blocks);
        assert_eq!(blocks.len(), 1);
        assert!(blocks[&(vec![], "clap C".to_string())][0].contains("::clap::b()"));
    }

    #[test]
    fn fonksiyonun_icindeki_turetme_acilir() {
        let src = "use serde::Deserialize;\nfn f(d: D) -> u8 {\n    #[derive(Deserialize)]\n    enum S { A }\n    S::deserialize(d)\n}\n";
        let open = "fn f(d: D) -> u8 {\n    enum S { A }\n    const _: () = { extern crate serde as _serde; };\n    S::deserialize(d)\n}\n";
        let mut blocks = Blocks::new();
        collect(open, &syn::parse_file(open).unwrap().items, &mut vec![], &line_starts(open), &mut blocks);
        let dir = std::env::temp_dir().join("r2r-turet-yerel");
        fs::create_dir_all(&dir).unwrap();
        let f = dir.join("a.rs");
        fs::write(&f, src).unwrap();
        let mut missing = vec![];
        assert!(file(&f, &[], &blocks, &mut missing).unwrap());
        assert!(missing.is_empty(), "{missing:?}");
        let new = fs::read_to_string(&f).unwrap();
        assert!(!new.contains("derive"), "{new}");
        assert!(new.contains("const _: () = { use ::serde as _serde; };\n    S::deserialize(d)"), "{new}");
        assert!(new.starts_with("use serde::Deserialize;"), "{new}");
        fs::remove_dir_all(dir).ok();
    }
}
