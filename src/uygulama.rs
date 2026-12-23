//! Uygulamaların ikinci gerçek Rattle denemesinde (ölçüm 9: Tellforge, fl0wers) çıkan kalıplar. Yalnız programlarda.
//!
//! - İki programın paylaştığı `#[path = "../../öteki/src/x.rs"] mod x;`: Rattle kökün klasöründen çıkan dosyayı
//!   okumaz; dosya bu crate'in `src/`'ine kopyalanır.
//! - Uzun `json!([{..}, ..])`: Rattle'da makro derinliği 128'dir (`recursion_limit` okunmaz); makronun kendi açılımı
//!   gibi doğrudan `Value` kuran koda çevrilir, yapraklar `json!`'de kalır.
//! - `Box::leak(s.into_boxed_str())`: `Box<str>` Rattle'da `leak` edilemez; `String::leak` ikisinde de var.
//! - `env!("CARGO_MANIFEST_DIR")` ile kaynak klasörünü okuyan test: Bazel'de öyle bir klasör yok, Rattle'da kapanır.

use super::*;
use crate::soyut::{Edit, apply, each_crate};
use proc_macro2::{Delimiter, TokenStream, TokenTree};
use syn::spanned::Spanned;

/// Programlar kütüphaneye ayrılmadan önce: ortak modül dosyaları kopyalanır.
pub(crate) fn copy_shared(root: &Path) -> Vec<String> {
    let mut crates = Vec::new();
    find_crates(root, &mut crates);
    let mut out = vec![];
    for c in crates.iter().filter(|c| c.dir.join("src/main.rs").exists()) {
        let src = c.dir.join("src");
        for file in ["main.rs", "lib.rs"].map(|f| src.join(f)) {
            let Ok(before) = fs::read_to_string(&file) else { continue };
            let Ok(ast) = syn::parse_file(&before) else { continue };
            let (mut edits, mut made) = (vec![], vec![]);
            for i in &ast.items {
                let syn::Item::Mod(m) = i else { continue };
                let Some((at, path)) = m.attrs.iter().find_map(outside_path) else { continue };
                let new = src.join(format!("{}.rs", m.ident));
                let taken = new.exists() || src.join(m.ident.to_string()).exists();
                let Ok(text) = fs::read_to_string(src.join(&path)) else { continue };
                if m.content.is_some() || taken || !stands_alone(&text) {
                    continue;
                }
                let end = at.end + usize::from(before[at.end..].starts_with('\n'));
                edits.push((at.start..end, String::new()));
                made.push((new, format!("// rust2rattle: `{path}`'in kopyası; Rattle crate klasörünün dışındaki dosyayı okumaz.\n{text}")));
            }
            if made.is_empty() {
                continue;
            }
            let n = made.len();
            for (p, t) in &made {
                fs::write(p, t).ok();
            }
            fs::write(&file, apply(&before, edits)).ok();
            if port::cargo_ok(root, &c.pkg, &["--all-targets"]) {
                out.push(format!("`{}`: başka crate'in klasöründen alınan {n} modül dosyası `src/`'e kopyalandı", c.name));
            } else {
                fs::write(&file, &before).ok();
                for (p, _) in &made {
                    fs::remove_file(p).ok();
                }
                out.push(format!("DİKKAT: `{}`: `#[path]` ile dışarıdan alınan {n} modül kopyalanınca derlenmedi", c.name));
            }
        }
    }
    out
}

/// `#[path = "../../x.rs"]`: özniteliğin yeri ve yol, `src/`'ten çıkıyorsa.
fn outside_path(a: &syn::Attribute) -> Option<(std::ops::Range<usize>, String)> {
    let syn::Meta::NameValue(n) = &a.meta else { return None };
    let syn::Expr::Lit(syn::ExprLit { lit: syn::Lit::Str(s), .. }) = &n.value else { return None };
    (n.path.is_ident("path") && s.value().starts_with("../")).then(|| (a.span().byte_range(), s.value()))
}

/// Kopyalanınca anlamı değişmeyen dosya: kendi alt dosyası ya da göreli gömülü dosyası yok.
fn stands_alone(text: &str) -> bool {
    syn::parse_file(text).is_ok_and(|a| !a.items.iter().any(|i| matches!(i, syn::Item::Mod(m) if m.content.is_none())))
        && !["include!(", "include_str!(", "include_bytes!("].iter().any(|m| text.contains(m))
        && !text.contains("#![")
}

pub(crate) fn run(root: &Path) -> Vec<String> {
    let mut out = vec![];
    let rules: [(fn(&str) -> Vec<Edit>, &str); 3] = [
        (leaked_strings, "`Box::leak(..into_boxed_str())` `String::leak` oldu"),
        (long_json, "uzun `json!` doğrudan `Value` kuran koda açıldı"),
        (source_dir_tests, "kaynak klasörünü okuyan test öğesi Rattle'da kapalı"),
    ];
    for (find, what) in rules {
        out.extend(each_crate(root, |before, li, attempt| {
            let dir = before[li].0.parent()?.parent()?;
            crate::program::is_program(dir).then_some(())?;
            crate::esit::each_edit(before, attempt, find, what)
        }));
    }
    out
}

fn leaked_strings(text: &str) -> Vec<Edit> {
    struct V<'t>(&'t str, Vec<Edit>);
    impl<'a> Visit<'a> for V<'_> {
        fn visit_expr_call(&mut self, e: &'a syn::ExprCall) {
            if let syn::Expr::Path(p) = &*e.func
                && crate::soyut::toks(&p.path).replace(' ', "").ends_with("Box::leak")
                && let Some(syn::Expr::MethodCall(m)) = e.args.first()
                && m.method == "into_boxed_str"
            {
                let s = &self.0[m.receiver.span().byte_range()];
                self.1.push((e.span().byte_range(), format!("{s}.leak()")));
            }
            visit::visit_expr_call(self, e);
        }
    }
    let Ok(ast) = syn::parse_file(text) else { return vec![] };
    let mut v = V(text, vec![]);
    v.visit_file(&ast);
    v.1
}

/// Bundan çok parçası (token ağacı) olan `json!` açılır; her parça en çok bir tur ister, sınır 128.
const LONG: usize = 100;

fn long_json(text: &str) -> Vec<Edit> {
    struct V<'t>(&'t str, Vec<Edit>);
    impl<'a> Visit<'a> for V<'_> {
        fn visit_macro(&mut self, m: &'a syn::Macro) {
            if m.path.segments.last().is_some_and(|s| s.ident == "json") && count(&m.tokens) > LONG {
                let path = crate::soyut::toks(&m.path).replace(' ', "");
                let json = Json { text: self.0, path: &path };
                let at = m.path.span().byte_range().start..m.delimiter.span().close().byte_range().end;
                if let Some(new) = json.value(&m.tokens.clone().into_iter().collect::<Vec<_>>()) {
                    self.1.push((at, new));
                }
            }
        }
    }
    let Ok(ast) = syn::parse_file(text) else { return vec![] };
    let mut v = V(text, vec![]);
    v.visit_file(&ast);
    v.1
}

fn count(t: &TokenStream) -> usize {
    t.clone().into_iter().map(|t| 1 + if let TokenTree::Group(g) = &t { count(&g.stream()) } else { 0 }).sum()
}

struct Json<'t> {
    text: &'t str,
    path: &'t str,
}

impl Json<'_> {
    fn source(&self, t: &[TokenTree]) -> Option<&str> {
        self.text.get(t.first()?.span().byte_range().start..t.last()?.span().byte_range().end)
    }

    fn value(&self, t: &[TokenTree]) -> Option<String> {
        if let [TokenTree::Group(g)] = t
            && count(&g.stream()) > 8
        {
            let inner: Vec<TokenTree> = g.stream().into_iter().collect();
            let parts = inner.split(|t| punct(t, ',')).filter(|p| !p.is_empty());
            match g.delimiter() {
                Delimiter::Bracket => {
                    let v: Option<Vec<String>> = parts.map(|p| self.value(p)).collect();
                    return Some(format!("::serde_json::Value::Array(vec![\n{}\n])", v?.join(",\n")));
                }
                Delimiter::Brace => {
                    let mut s = String::from("::serde_json::Value::Object({\nlet mut r2r_m = ::serde_json::Map::new();\n");
                    for p in parts {
                        let colon = p.iter().position(|t| punct(t, ':'))?;
                        // `a::b: ..` gibi yollu anahtar: hangi iki nokta olduğu belirsiz.
                        if p.get(colon + 1).is_some_and(|t| punct(t, ':')) {
                            return None;
                        }
                        let (key, value) = (self.source(&p[..colon])?, self.value(&p[colon + 1..])?);
                        s.push_str(&format!("let _ = r2r_m.insert(({key}).into(), {value});\n"));
                    }
                    return Some(s + "r2r_m\n})");
                }
                _ => {}
            }
        }
        Some(format!("{}!({})", self.path, self.source(t)?))
    }
}

fn punct(t: &TokenTree, c: char) -> bool {
    matches!(t, TokenTree::Punct(p) if p.as_char() == c)
}

/// `#[cfg(test)]` modüllerinde `CARGO_MANIFEST_DIR` okuyan fonksiyonlar ve onları çağıranlar.
fn source_dir_tests(text: &str) -> Vec<Edit> {
    if !text.contains("CARGO_MANIFEST_DIR") {
        return vec![];
    }
    fn fns<'a>(items: &'a [syn::Item], test: bool, out: &mut Vec<&'a syn::ItemFn>) {
        for i in items {
            match i {
                syn::Item::Fn(f) if test => out.push(f),
                syn::Item::Mod(m) => {
                    let test = test || m.attrs.iter().any(|a| a.path().is_ident("cfg") && crate::quote_tokens(a).contains("test"));
                    if let Some((_, inner)) = &m.content {
                        fns(inner, test, out);
                    }
                }
                _ => {}
            }
        }
    }
    let Ok(ast) = syn::parse_file(text) else { return vec![] };
    let mut all = vec![];
    fns(&ast.items, false, &mut all);
    let body = |f: &syn::ItemFn| crate::soyut::toks(&f.block);
    let mut closed: HashSet<String> = HashSet::new();
    loop {
        let n = closed.len();
        for f in &all {
            let b = body(f);
            let calls = |c: &String| b.split(|x: char| !(x.is_alphanumeric() || x == '_')).any(|w| w == c);
            if b.contains("CARGO_MANIFEST_DIR") || closed.iter().any(calls) {
                closed.insert(f.sig.ident.to_string());
            }
        }
        if closed.len() == n {
            break;
        }
    }
    let off = |a: &syn::Attribute| a.path().is_ident("cfg") && crate::quote_tokens(a).contains("rattle");
    all.iter()
        .filter(|f| closed.contains(&f.sig.ident.to_string()) && !f.attrs.iter().any(off))
        .map(|f| {
            let at = f.span().byte_range().start;
            (at..at, "#[cfg(not(feature = \"rattle\"))] // rattle-tr: kaynak klasörünü okur\n    ".to_string())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metin_sizdirma() {
        let t = "fn f(s: String) -> &'static str { Box::leak(s.into_boxed_str()) }\nfn g(b: Box<u8>) { Box::leak(b); }\n";
        let new = apply(t, leaked_strings(t));
        assert!(new.contains("{ s.leak() }") && new.contains("Box::leak(b)"), "{new}");
    }

    #[test]
    fn uzun_json_acilir() {
        let big: String = (0..30).map(|i| format!("\"k{i}\": {{\"a\": {i}, \"b\": [1, null, x + 1], \"c\": f(1, 2)}}, ")).collect();
        let t = format!("fn f() -> Value {{ let s = json!({{\"a\": 1}}); json!([{{{big}}}]) }}\n");
        let new = apply(&t, long_json(&t));
        assert!(new.contains("let s = json!({\"a\": 1});"), "{new}");
        assert!(new.contains("::serde_json::Value::Array(vec![\n::serde_json::Value::Object({"), "{new}");
        assert!(new.contains("(\"c\").into(), json!(f(1, 2))") && new.contains("json!([1, null, x + 1])"), "{new}");
        assert!(syn::parse_file(&new).is_ok());
        assert!(long_json(&new).is_empty());
    }

    #[test]
    fn kaynak_klasoru_testi_kapanir() {
        let t = "fn a() { env!(\"CARGO_MANIFEST_DIR\"); }\n#[cfg(test)]\nmod tests {\n    fn yol() -> &'static str { env!(\"CARGO_MANIFEST_DIR\") }\n    #[test]\n    fn x() { yol(); }\n    #[test]\n    fn y() {}\n}\n";
        let new = apply(t, source_dir_tests(t));
        assert_eq!(new.matches("kaynak klasörünü okur").count(), 2, "{new}");
        assert!(new.starts_with("fn a()") && new.contains("    #[test]\n    fn y"), "{new}");
        assert!(source_dir_tests(&new).is_empty());
    }
}
