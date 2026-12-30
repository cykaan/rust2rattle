//! Proc makroları düz Rust'a açar. Rattle'ın Rust lehçesinde proc makro yok; sık kullanılan iki tanesi
//! burada aynı anlamdaki elle yazılmış koda çevriliyor, böylece onları kullanan crate Rattle'a girebiliyor:
//!
//! - `thiserror::Error` türetmesi → `Display`, `Error` (ve `#[from]` için `From`) uygulamaları,
//! - `#[deprecate_until(...)]` → `#[deprecated(...)]` (sürüm sınırı denetimi düşer; o yalnız yazara uyarı).
//!
//! Açılan kod Rust'ta da aynen derlenir; açtıktan sonra crate artık bu iki crate'e bağlı değildir.

use std::fs;
use std::path::{Path, PathBuf};

use proc_macro2::LineColumn;
use quote::ToTokens;
use syn::spanned::Spanned;

/// Bir dosyada yapılacak değişiklik: `[from, to)` bayt aralığı yerine metin.
struct Edit {
    from: usize,
    to: usize,
    text: String,
}

fn offset(line_starts: &[usize], text: &str, lc: LineColumn) -> usize {
    let start = line_starts[lc.line - 1];
    // `column` karakter sayısı; bayta çevir.
    text[start..].char_indices().nth(lc.column).map(|(i, _)| start + i).unwrap_or(text.len())
}

fn line_starts(text: &str) -> Vec<usize> {
    let mut v = vec![0];
    v.extend(text.match_indices('\n').map(|(i, _)| i + 1));
    v
}

fn path_is(p: &syn::Path, names: &[&str]) -> bool {
    let s: Vec<String> = p.segments.iter().map(|s| s.ident.to_string()).collect();
    names.iter().any(|n| s.join("::") == *n)
}

/// `#[error(...)]` içeriği.
enum Message {
    Transparent,
    /// Biçim dizgisi ve ek argümanlar (Rust kodu olarak, alan kısaltmaları çözülmüş).
    Format(String, Vec<String>),
}

/// `{0}` → `{_0}`: thiserror'da sayı alan sırası; açılan kodda alan `_0` adıyla bağlı.
fn rename_positional(fmt: &str) -> String {
    let b = fmt.as_bytes();
    let mut out = String::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'{' && i + 1 < b.len() && b[i + 1] == b'{' {
            out.push_str("{{");
            i += 2;
            continue;
        }
        if b[i] == b'{' && i + 1 < b.len() && b[i + 1].is_ascii_digit() {
            out.push_str("{_");
            i += 1;
            continue;
        }
        let ch = fmt[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// Ek argümanlarda `.0` → `_0`, `.alan` → `alan` (thiserror'ın alan kısaltması).
fn rename_args(arg: &str) -> String {
    // Belirteçlerin yazımı `. 0 + 1`, `self . x` gibi boşluklu; önce noktaların çevresini sıkıştır.
    let arg = arg.replace(" . ", ".").replace(". ", ".").replace(" .", ".");
    let mut out = String::new();
    let mut prev_ident = false;
    let mut chars = arg.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '.' && !prev_ident {
            match chars.peek() {
                Some(d) if d.is_ascii_digit() => {
                    out.push('_');
                    continue;
                }
                Some(d) if d.is_alphabetic() || *d == '_' => continue,
                _ => {}
            }
        }
        prev_ident = c.is_alphanumeric() || c == '_' || c == ')' || c == ']';
        out.push(c);
    }
    out
}

fn message(attrs: &[syn::Attribute]) -> Option<Message> {
    let a = attrs.iter().find(|a| a.path().is_ident("error"))?;
    let syn::Meta::List(l) = &a.meta else {
        return None;
    };
    let toks: Vec<proc_macro2::TokenTree> = l.tokens.clone().into_iter().collect();
    if let [proc_macro2::TokenTree::Ident(i)] = toks.as_slice()
        && i == "transparent"
    {
        return Some(Message::Transparent);
    }
    let lit: syn::LitStr = syn::parse2(toks.first()?.clone().into_token_stream()).ok()?;
    // Virgülle ayrılmış ek argümanlar.
    let mut args = vec![];
    let mut cur = proc_macro2::TokenStream::new();
    for t in toks.into_iter().skip(1) {
        if let proc_macro2::TokenTree::Punct(p) = &t
            && p.as_char() == ','
        {
            if !cur.is_empty() {
                args.push(rename_args(&cur.to_string()));
            }
            cur = proc_macro2::TokenStream::new();
            continue;
        }
        cur.extend([t]);
    }
    if !cur.is_empty() {
        args.push(rename_args(&cur.to_string()));
    }
    Some(Message::Format(rename_positional(&lit.value()), args))
}

/// Bir varyantın (ya da yapının) alanları için desen ve alan adları.
struct Shape {
    /// Hata iletileri için okunur ad (`Self::V`).
    path: String,
    named: bool,
    /// (bağlanan ad, tür, `#[from]` mı, `#[source]`/`source` adı mı)
    fields: Vec<(String, String, bool, bool)>,
}

fn shape(path: &str, fields: &syn::Fields) -> Shape {
    let mut out = vec![];
    for (i, f) in fields.iter().enumerate() {
        let name = f.ident.as_ref().map_or(format!("_{i}"), |x| x.to_string());
        let from = f.attrs.iter().any(|a| a.path().is_ident("from"));
        let source = from || f.attrs.iter().any(|a| a.path().is_ident("source")) || f.ident.as_ref().is_some_and(|x| x == "source");
        out.push((name, f.ty.to_token_stream().to_string().replace(" :: ", "::"), from, source));
    }
    Shape { path: path.to_string(), named: matches!(fields, syn::Fields::Named(_)), fields: out }
}

impl Shape {
    /// Yalnız `used` alanları bağlayan desen (öbürleri `_`): kullanılmayan değişken uyarısı çıkmasın,
    /// `#[allow]` gerekmesin (bazı crate'ler onu da yasaklıyor).
    fn binding(&self, used: &dyn Fn(&str) -> bool) -> String {
        if self.fields.is_empty() {
            return self.path.clone();
        }
        let bound: Vec<&str> = self.fields.iter().map(|f| f.0.as_str()).filter(|n| used(n)).collect();
        if self.named {
            if bound.is_empty() {
                format!("{} {{ .. }}", self.path)
            } else if bound.len() == self.fields.len() {
                format!("{} {{ {} }}", self.path, bound.join(", "))
            } else {
                format!("{} {{ {}, .. }}", self.path, bound.join(", "))
            }
        } else {
            let parts: Vec<&str> = self.fields.iter().map(|f| if used(&f.0) { f.0.as_str() } else { "_" }).collect();
            format!("{}({})", self.path, parts.join(", "))
        }
    }
}

/// `name` biçim dizgisinde (`{name}`, `{name:?}`) ya da ek argümanlarda geçiyor mu.
fn mentions(fmt: &str, args: &[String], name: &str) -> bool {
    let word = |t: &str| {
        t.match_indices(name).any(|(i, _)| {
            let before = t[..i].chars().last();
            let after = t[i + name.len()..].chars().next();
            !before.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '.') && !after.is_some_and(|c| c.is_alphanumeric() || c == '_')
        })
    };
    fmt.contains(&format!("{{{name}}}")) || fmt.contains(&format!("{{{name}:")) || args.iter().any(|a| word(a))
}

/// Türetilen tür için `Display`, `Error`, `From` uygulamaları. Açılamıyorsa neden.
fn expand_error(ident: &syn::Ident, generics: &syn::Generics, arms: &[(Shape, Option<Message>, String)], error_path: &str) -> Result<String, String> {
    let (ig, tg, wc) = generics.split_for_impl();
    let tidy = |t: String| t.replace(" :: ", "::").replace(" <", "<").replace("< ", "<").replace(" >", ">");
    // Boşsa hiç, doluysa önünde boşlukla: `impl<T> X<T> where ...` ya da `impl X`.
    let (ig, tg, wc) =
        (tidy(ig.to_token_stream().to_string()), tidy(tg.to_token_stream().to_string()), wc.map(|w| format!(" {}", tidy(w.to_token_stream().to_string()))).unwrap_or_default());
    let mut display = String::new();
    let mut source = String::new();
    let mut sources = 0;
    let mut froms = String::new();
    for (sh, msg, ctor) in arms {
        match msg {
            None => return Err(format!("`{}` için `#[error(...)]` yok", sh.path)),
            Some(Message::Transparent) => {
                let [(f, _, _, _)] = sh.fields.as_slice() else {
                    return Err("`#[error(transparent)]` tek alan ister".into());
                };
                let pat = sh.binding(&|_| true);
                display += &format!("            {pat} => ::core::fmt::Display::fmt({f}, f),\n");
                source += &format!("            {pat} => {error_path}::source({f}),\n");
                sources += 1;
            }
            Some(Message::Format(fmt, args)) => {
                let extra: String = args.iter().map(|a| format!(", {a}")).collect();
                let pat = sh.binding(&|n| mentions(fmt, args, n));
                display += &format!("            {pat} => write!(f, {fmt:?}{extra}),\n");
                if let Some((f, _, _, _)) = sh.fields.iter().find(|f| f.3) {
                    let pat = sh.binding(&|n| n == f);
                    source += &format!("            {pat} => ::core::option::Option::Some({f}),\n");
                    sources += 1;
                }
            }
        }
        if let Some((f, ty, _, _)) = sh.fields.iter().find(|f| f.2) {
            if sh.fields.len() != 1 {
                return Err("`#[from]` yalnız tek alanlı varyantta açılıyor".into());
            }
            let build = if sh.named { format!("{ctor} {{ {f}: s }}") } else { format!("{ctor}(s)") };
            froms += &format!("\n\nimpl{ig} ::core::convert::From<{ty}> for {ident}{tg}{wc} {{\n    fn from(s: {ty}) -> Self {{\n        {build}\n    }}\n}}");
        }
    }
    let source_fn = if source.is_empty() {
        String::new()
    } else {
        // Her kolun kaynağı varsa `_` kolu erişilmez olurdu.
        let rest = if sources < arms.len() { "            _ => ::core::option::Option::None,\n" } else { "" };
        format!("\n    fn source(&self) -> ::core::option::Option<&(dyn {error_path} + 'static)> {{\n        match self {{\n{source}{rest}        }}\n    }}\n")
    };
    Ok(format!(
        "\n\n// rust2rattle: thiserror'ın `Error` türetmesi açıldı (Rattle'da proc makro yok).\nimpl{ig} ::core::fmt::Display for {ident}{tg}{wc} {{\n    fn fmt(&self, f: &mut ::core::fmt::Formatter<'_>) -> ::core::fmt::Result {{\n        match self {{\n{display}        }}\n    }}\n}}\n\nimpl{ig} {error_path} for {ident}{tg}{wc} {{{source_fn}}}{froms}"
    ))
}

/// Türetme listesinden `Error`'ı çıkarıp kalan `#[derive(...)]` metni; listede yoksa `None`.
fn derive_without_error(a: &syn::Attribute, thiserror_imported: bool) -> Option<String> {
    if !a.path().is_ident("derive") {
        return None;
    }
    let paths = a.parse_args_with(syn::punctuated::Punctuated::<syn::Path, syn::Token![,]>::parse_terminated).ok()?;
    let is_err = |p: &syn::Path| path_is(p, &["thiserror::Error"]) || (thiserror_imported && p.is_ident("Error"));
    if !paths.iter().any(is_err) {
        return None;
    }
    let rest: Vec<String> = paths.iter().filter(|p| !is_err(p)).map(|p| p.to_token_stream().to_string().replace(' ', "")).collect();
    Some(if rest.is_empty() { String::new() } else { format!("#[derive({})]", rest.join(", ")) })
}

/// `use thiserror::Error as ThisError;`: satır kalkar, `derive`'daki takma adın yerine tam yol yazılır.
fn without_alias(text: String) -> String {
    let Some(at) = text.find("use thiserror::Error as ").filter(|at| text[..*at].ends_with('\n') || *at == 0) else { return text };
    let rest = &text[at + "use thiserror::Error as ".len()..];
    let Some((name, _)) = rest.split_once(';').filter(|(n, _)| !n.is_empty() && n.chars().all(|c| c.is_alphanumeric() || c == '_')) else { return text };
    let (line, name) = (format!("use thiserror::Error as {name};"), name.to_string());
    let mut out = String::new();
    let without = text.replacen(&line, "", 1);
    let mut left = without.as_str();
    while let Some((before, list)) = left.split_once("derive(") {
        let (inside, after) = list.split_once(')').unwrap_or((list, ""));
        let names: Vec<&str> = inside.split(',').map(|n| if n.trim() == name { "thiserror::Error" } else { n.trim() }).filter(|n| !n.is_empty()).collect();
        out.push_str(&format!("{before}derive({})", names.join(", ")));
        left = after;
    }
    out.push_str(left);
    out
}

struct Expander<'a> {
    text: &'a str,
    starts: Vec<usize>,
    edits: Vec<Edit>,
    thiserror: bool,
    deprecate_until: bool,
    error_path: &'a str,
    problems: Vec<String>,
}

impl Expander<'_> {
    fn span(&self, s: proc_macro2::Span) -> (usize, usize) {
        (offset(&self.starts, self.text, s.start()), offset(&self.starts, self.text, s.end()))
    }

    fn replace(&mut self, s: proc_macro2::Span, text: String) {
        let (from, to) = self.span(s);
        self.edits.push(Edit { from, to, text });
    }

    fn attrs(&mut self, attrs: &[syn::Attribute]) {
        for a in attrs {
            if self.deprecate_until && (a.path().is_ident("deprecate_until") || path_is(a.path(), &["deprecate_until::deprecate_until"])) {
                let (mut note, mut since) = (None, None);
                let _ = a.parse_nested_meta(|m| {
                    let v: syn::LitStr = m.value()?.parse()?;
                    if m.path.is_ident("note") {
                        note = Some(v.value());
                    } else if m.path.is_ident("since") {
                        since = Some(v.value());
                    }
                    Ok(())
                });
                let mut parts = vec![];
                if let Some(s) = since {
                    parts.push(format!("since = {s:?}"));
                }
                if let Some(n) = note {
                    parts.push(format!("note = {n:?}"));
                }
                self.replace(a.span(), format!("#[deprecated({})]", parts.join(", ")));
            }
        }
    }

    /// Türetme `Error` içeriyorsa açar.
    fn error_item(
        &mut self,
        attrs: &[syn::Attribute],
        ident: &syn::Ident,
        generics: &syn::Generics,
        item_span: proc_macro2::Span,
        arms: Vec<(Shape, Option<Message>, String)>,
        inner_attrs: Vec<&syn::Attribute>,
    ) {
        let Some((derive, new_derive)) = attrs.iter().find_map(|a| derive_without_error(a, self.thiserror).map(|d| (a, d))) else {
            return;
        };
        match expand_error(ident, generics, &arms, self.error_path) {
            Ok(code) => {
                self.replace(derive.span(), new_derive);
                for a in attrs.iter().chain(inner_attrs) {
                    if ["error", "from", "source", "backtrace"].iter().any(|n| a.path().is_ident(n)) {
                        self.replace(a.span(), String::new());
                    }
                }
                let (_, end) = self.span(item_span);
                self.edits.push(Edit { from: end, to: end, text: code });
            }
            Err(e) => self.problems.push(format!("`{ident}`: {e}")),
        }
    }

    fn items(&mut self, items: &[syn::Item]) {
        for item in items {
            match item {
                syn::Item::Use(u) => {
                    let t = u.tree.to_token_stream().to_string().replace(' ', "");
                    if (self.thiserror && t == "thiserror::Error") || (self.deprecate_until && t == "deprecate_until::deprecate_until") {
                        self.replace(u.span(), String::new());
                    }
                }
                syn::Item::Enum(e) => {
                    self.attrs(&e.attrs);
                    let mut arms = vec![];
                    let mut inner = vec![];
                    for v in &e.variants {
                        let ctor = format!("{}::{}", e.ident, v.ident);
                        arms.push((shape(&format!("Self::{}", v.ident), &v.fields), message(&v.attrs), ctor));
                        inner.extend(v.attrs.iter());
                        inner.extend(v.fields.iter().flat_map(|f| f.attrs.iter()));
                    }
                    self.error_item(&e.attrs, &e.ident, &e.generics, e.span(), arms, inner);
                }
                syn::Item::Struct(s) => {
                    self.attrs(&s.attrs);
                    let ctor = s.ident.to_string();
                    let arms = vec![(shape("Self", &s.fields), message(&s.attrs), ctor)];
                    let inner: Vec<&syn::Attribute> = s.fields.iter().flat_map(|f| f.attrs.iter()).collect();
                    self.error_item(&s.attrs, &s.ident, &s.generics, s.span(), arms, inner);
                }
                syn::Item::Fn(f) => self.attrs(&f.attrs),
                syn::Item::Mod(m) => {
                    self.attrs(&m.attrs);
                    if let Some((_, items)) = &m.content {
                        self.items(items);
                    }
                }
                syn::Item::Impl(i) => {
                    self.attrs(&i.attrs);
                    for ii in &i.items {
                        match ii {
                            syn::ImplItem::Fn(f) => self.attrs(&f.attrs),
                            syn::ImplItem::Const(c) => self.attrs(&c.attrs),
                            _ => {}
                        }
                    }
                }
                syn::Item::Trait(t) => {
                    self.attrs(&t.attrs);
                    for ti in &t.items {
                        if let syn::TraitItem::Fn(f) = ti {
                            self.attrs(&f.attrs);
                        }
                    }
                }
                syn::Item::Const(c) => self.attrs(&c.attrs),
                syn::Item::Static(s) => self.attrs(&s.attrs),
                syn::Item::Type(t) => self.attrs(&t.attrs),
                _ => {}
            }
        }
    }
}

/// Açılabilen proc makro crate'leri (Cargo adlarıyla).
pub(crate) const EXPANDED: &[&str] = &["thiserror", "deprecate-until"];

fn rs_files(d: &Path, out: &mut Vec<PathBuf>) {
    let Ok(es) = fs::read_dir(d) else { return };
    for e in es.flatten() {
        let p = e.path();
        if p.ends_with(crate::getir::DIR) || p.is_symlink() {
            continue;
        }
        if p.is_dir() {
            rs_files(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

/// Bir crate'in (`dir`, içinde `Cargo.toml`) proc makrolarını açar. Değişen dosyalar ve açılamayanlar.
pub(crate) fn expand_crate(dir: &Path) -> Result<(Vec<String>, Vec<String>), String> {
    let manifest = fs::read_to_string(dir.join("Cargo.toml")).map_err(|e| e.to_string())?;
    let mut doc: toml::Table = manifest.parse().map_err(|e: toml::de::Error| e.to_string())?;
    let has = |n: &str| doc.get("dependencies").and_then(|d| d.as_table()).is_some_and(|d| d.contains_key(n));
    let (thiserror, deprecate_until) = (has("thiserror"), has("deprecate-until"));
    if !thiserror && !deprecate_until {
        return Ok((vec![], vec![]));
    }
    let lib = dir.join("src/lib.rs");
    let no_std = fs::read_to_string(&lib).is_ok_and(|t| t.contains("#![no_std]"));
    let error_path = if no_std { "::core::error::Error" } else { "::std::error::Error" };
    let mut files = vec![];
    rs_files(&dir.join("src"), &mut files);
    files.sort();
    let (mut changed, mut problems) = (vec![], vec![]);
    for f in files {
        let text = without_alias(fs::read_to_string(&f).map_err(|e| e.to_string())?);
        let Ok(ast) = syn::parse_file(&text) else {
            continue;
        };
        let mut x = Expander { text: &text, starts: line_starts(&text), edits: vec![], thiserror, deprecate_until, error_path, problems: vec![] };
        x.attrs(&ast.attrs);
        x.items(&ast.items);
        problems.extend(x.problems.iter().map(|p| format!("{}: {p}", f.display())));
        if x.edits.is_empty() {
            continue;
        }
        let mut edits = x.edits;
        // Tek başına satırda duran silinen öznitelik/`use` satırıyla birlikte gitsin (boş satır kalmasın).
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
        fs::write(&f, out).map_err(|e| e.to_string())?;
        changed.push(f.display().to_string());
    }
    // Açılan crate'ler bağımlılıktan çıkar (açılamayan kullanım kaldıysa kalır).
    let mut left = String::new();
    let mut all = vec![];
    rs_files(&dir.join("src"), &mut all);
    for f in &all {
        left += &fs::read_to_string(f).unwrap_or_default();
    }
    let mut removed = false;
    if let Some(d) = doc.get_mut("dependencies").and_then(|d| d.as_table_mut()) {
        for (n, code) in [("thiserror", "thiserror::"), ("deprecate-until", "deprecate_until")] {
            if d.contains_key(n) && !left.contains(code) {
                d.remove(n);
                removed = true;
            }
        }
    }
    if removed {
        // Biçimi korumak için yalnız bağımlılık satırlarını sil.
        let kept: String = manifest
            .lines()
            .filter(|l| {
                let k = l.split('=').next().unwrap_or("").trim();
                !((k == "thiserror" || k == "deprecate-until") && !doc["dependencies"].as_table().is_some_and(|d| d.contains_key(k)))
            })
            .map(|l| format!("{l}\n"))
            .collect();
        fs::write(dir.join("Cargo.toml"), kept).map_err(|e| e.to_string())?;
        changed.push(dir.join("Cargo.toml").display().to_string());
    }
    Ok((changed, problems))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takma_adli_thiserror() {
        let t = without_alias("use std::error::Error;\nuse thiserror::Error as E;\n#[derive(Debug, E)]\nstruct A;\n#[derive(Clone)]\nstruct B;\n".into());
        assert_eq!(t, "use std::error::Error;\n\n#[derive(Debug, thiserror::Error)]\nstruct A;\n#[derive(Clone)]\nstruct B;\n");
        assert_eq!(without_alias("use thiserror::Error;\n".into()), "use thiserror::Error;\n");
    }

    #[test]
    fn thiserror_acilir() {
        let d = std::env::temp_dir().join(format!("r2r-makro-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(d.join("src")).unwrap();
        fs::write(d.join("Cargo.toml"), "[package]\nname = \"m\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\nthiserror = \"2\"\ndeprecate-until = \"1\"\n")
            .unwrap();
        fs::write(
            d.join("src/lib.rs"),
            r#"use deprecate_until::deprecate_until;
use thiserror::Error;

#[derive(Debug, Error, PartialEq)]
pub enum E {
    #[error("boş")]
    Bos,
    #[error("satır {0}, sütun {col}")]
    Yer { _0: usize, col: usize },
    #[error("{} kez", .0 + 1)]
    Sayi(u32),
    #[error(transparent)]
    Io(#[from] std::fmt::Error),
}

#[deprecate_until(note = "yenisini kullan", since = "1.0.0", remove = "> 1.x")]
pub fn eski() {}
"#,
        )
        .unwrap();
        let (changed, problems) = expand_crate(&d).unwrap();
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(changed.len(), 2);
        let t = fs::read_to_string(d.join("src/lib.rs")).unwrap();
        assert!(t.contains("#[derive(Debug, PartialEq)]"), "{t}");
        assert!(t.contains("#[deprecated(since = \"1.0.0\", note = \"yenisini kullan\")]"), "{t}");
        assert!(t.contains("impl ::core::convert::From<std::fmt::Error> for E {"), "{t}");
        assert!(!t.contains("use thiserror") && !t.contains("#[error"), "{t}");
        assert!(t.contains("write!(f, \"{} kez\", _0 + 1)"), "{t}");
        let c = fs::read_to_string(d.join("Cargo.toml")).unwrap();
        assert!(!c.contains("thiserror") && !c.contains("deprecate-until"), "{c}");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn konum_ve_arguman() {
        assert_eq!(rename_positional("{0} ve {{0}} {1:?}"), "{_0} ve {{0}} {_1:?}");
        assert_eq!(rename_args(".0 + 1"), "_0 + 1");
        assert_eq!(rename_args("self.x"), "self.x");
        assert_eq!(rename_args(".name.len()"), "name.len()");
    }
}
