//! `include_str!("dosya")` ve `include_bytes!("dosya")`: dosyanın metni bir sabite yazılır; Rust'ta sabit yine dosyayı okur.
//!
//! Rattle `include_str!`'yi yalnız kökün klasöründeki (`src/`) dosyada okur. Test modülünde bu yüzden yalnız oradan
//! dışarı çıkan yol ile `include_bytes!` yazılır (ölçüm 7: Tellforge `include_str!("../../../games/..")`).

use super::*;
use syn::spanned::Spanned;

/// Bundan büyük dosya kaynağa yazılmaz (engel olarak kalır).
const MAX: u64 = 256 * 1024;

pub(crate) fn run(root: &Path) -> Vec<String> {
    let mut crates = Vec::new();
    find_crates(root, &mut crates);
    let crate_dirs: HashSet<PathBuf> = crates.iter().map(|c| c.dir.clone()).collect();
    let mut out = vec![];
    for c in &crates {
        let mut files = Vec::new();
        rust_files(&c.dir.join("src"), &crate_dirs, &mut files);
        files.sort();
        let mut n = 0;
        for f in files.iter().filter(|f| !is_shell(&f.display().to_string())) {
            let Ok(text) = fs::read_to_string(f) else {
                continue;
            };
            let dir = f.parent().unwrap_or(&c.dir);
            let read = |p: &str, from_manifest: bool| -> Option<Vec<u8>> {
                let p = if from_manifest {
                    c.dir.join(p.trim_start_matches('/'))
                } else {
                    dir.join(p)
                };
                (fs::metadata(&p).ok()?.len() <= MAX)
                    .then(|| fs::read(&p).ok())
                    .flatten()
            };
            let src = fs::canonicalize(c.dir.join("src")).unwrap_or_default();
            let inside = |p: &str| fs::canonicalize(dir.join(p)).is_ok_and(|p| p.starts_with(&src));
            if let Some((new, k)) = rewrite(&text, &read, &inside) {
                fs::write(f, new).ok();
                n += k;
            }
        }
        if n > 0 {
            kapat::ensure_rattle_feature(&c.dir.join("Cargo.toml"));
            out.push(format!(
                "`{}`: {n} gömülü dosya (`include_str!`/`include_bytes!`) Rattle derlemesinde sabit metin (Rust'ta yine dosyadan)",
                c.name
            ));
        }
    }
    out
}

struct Finder {
    depth: usize,
    in_test: bool,
    found: Vec<Call>,
}

struct Call {
    at: std::ops::Range<usize>,
    args: proc_macro2::TokenStream,
    /// Kaç iç modülün içinde.
    depth: usize,
    bytes: bool,
    test: bool,
}

impl<'ast> Visit<'ast> for Finder {
    fn visit_item_mod(&mut self, m: &'ast syn::ItemMod) {
        let before = self.in_test;
        self.in_test |= m
            .attrs
            .iter()
            .any(|a| a.path().is_ident("cfg") && quote_tokens(a).contains("test"));
        self.depth += 1;
        visit::visit_item_mod(self, m);
        self.depth -= 1;
        self.in_test = before;
    }
    fn visit_expr_macro(&mut self, e: &'ast syn::ExprMacro) {
        let name = e.mac.path.segments.last().map(|s| s.ident.to_string()).unwrap_or_default();
        if name == "include_str" || name == "include_bytes" {
            let end = match &e.mac.delimiter {
                syn::MacroDelimiter::Paren(d) => d.span.close(),
                syn::MacroDelimiter::Brace(d) => d.span.close(),
                syn::MacroDelimiter::Bracket(d) => d.span.close(),
            };
            let r = e.mac.path.span().byte_range().start..end.byte_range().end;
            self.found.push(Call {
                at: r,
                args: e.mac.tokens.clone(),
                depth: self.depth,
                bytes: name == "include_bytes",
                test: self.in_test,
            });
        }
    }
}

/// `"yol"` ya da `concat!(env!("CARGO_MANIFEST_DIR"), "/yol")`; ikincide `true`.
fn target(args: &proc_macro2::TokenStream) -> Option<(String, bool)> {
    if let Ok(s) = syn::parse2::<syn::LitStr>(args.clone()) {
        return Some((s.value(), false));
    }
    let m = syn::parse2::<syn::Macro>(args.clone()).ok()?;
    if !m.path.is_ident("concat") {
        return None;
    }
    let args = m
        .parse_body_with(
            syn::punctuated::Punctuated::<syn::Expr, syn::Token![,]>::parse_terminated,
        )
        .ok()?;
    let mut args = args.iter();
    let (Some(syn::Expr::Macro(dir)), Some(syn::Expr::Lit(p)), None) =
        (args.next(), args.next(), args.next())
    else {
        return None;
    };
    let dir = dir.mac.path.is_ident("env")
        && dir.mac.tokens.to_string().trim_end_matches([',', ' ']) == "\"CARGO_MANIFEST_DIR\"";
    match &p.lit {
        syn::Lit::Str(p) if dir => Some((p.value(), true)),
        _ => None,
    }
}

/// Yeni metin ve kaç dosyanın yazıldığı.
fn rewrite(
    text: &str,
    read: &dyn Fn(&str, bool) -> Option<Vec<u8>>,
    inside: &dyn Fn(&str) -> bool,
) -> Option<(String, usize)> {
    if !text.contains("include_str!") && !text.contains("include_bytes!") {
        return None;
    }
    let ast = syn::parse_file(text).ok()?;
    let mut v = Finder {
        depth: 0,
        in_test: false,
        found: vec![],
    };
    v.visit_file(&ast);
    let mut names: Vec<(String, bool)> = vec![];
    let (mut edits, mut consts) = (vec![], String::new());
    for Call { at: r, args, depth, bytes, test } in v.found {
        let Some((path, from_manifest)) = target(&args) else {
            continue;
        };
        if test && !bytes && !from_manifest && inside(&path) {
            continue;
        }
        let call = text[r.clone()].to_string();
        let n = match names.iter().position(|c| c.0 == call && c.1 == test) {
            Some(n) => n,
            None => {
                let Some(body) = read(&path, from_manifest) else {
                    continue;
                };
                let (ty, value) = if bytes {
                    let text: String = body.iter().flat_map(|b| std::ascii::escape_default(*b)).map(char::from).collect();
                    (format!("&[u8; {}]", body.len()), format!("b\"{text}\""))
                } else {
                    let Ok(text) = String::from_utf8(body) else { continue };
                    ("&str".to_string(), format!("{text:?}"))
                };
                let n = names.len();
                let only = if test { "#[cfg(test)]\n" } else { "" };
                consts.push_str(&format!(
                    "\n{only}#[cfg(not(feature = \"rattle\"))]\nconst __R2R_METIN_{n}: {ty} = {call};\n{only}#[cfg(feature = \"rattle\")]\nconst __R2R_METIN_{n}: {ty} = {value};\n"
                ));
                names.push((call, test));
                n
            }
        };
        edits.push((r, format!("{}__R2R_METIN_{n}", "super::".repeat(depth))));
    }
    if edits.is_empty() {
        return None;
    }
    let mut new = text.to_string();
    for (r, to) in edits.into_iter().rev() {
        new.replace_range(r, &to);
    }
    let at = new.find(incelt::FOOTER).unwrap_or(new.len());
    new.insert_str(at, &consts);
    Some((new, names.len()))
}

/// Kanıt 10.000 parçadan uzun sabiti kabul etmez (`MAX_PROVED_ELEMENTS`; Tellforge'un 17 KB'lık varlık tablosu).
const PART: usize = 8000;

/// Uzun gömülü metin Rattle'da parçalardan bir kez birleştirilir: `__R2R_METIN_0` sabiti `__r2r_metin_0()` olur, onunla
/// kurulan `static T: &str` ise `LazyLock<&'static str>`. Rust'ta fonksiyon yine dosyayı okur. Sabit bağlamda kullanılan kalır.
pub(crate) fn split_long(root: &Path) -> Vec<String> {
    crate::soyut::each_crate(root, |before, _, attempt| {
        crate::esit::each_edit(before, attempt, long_texts, "uzun gömülü metin düzenlemesi: Rattle'da parçalardan birleşir (kanıt sınırı)")
    })
}

fn long_texts(text: &str) -> Vec<crate::soyut::Edit> {
    #[derive(Default)]
    struct Uses {
        in_fn: Vec<(String, std::ops::Range<usize>)>,
        statics: Vec<(String, std::ops::Range<usize>, String)>,
        elsewhere: HashSet<String>,
        body: usize,
    }
    fn name(p: &syn::Path) -> Option<String> {
        let n = p.segments.last()?.ident.to_string();
        n.starts_with("__R2R_METIN_").then_some(n)
    }
    impl<'a> Visit<'a> for Uses {
        fn visit_item_static(&mut self, s: &'a syn::ItemStatic) {
            if let syn::Expr::Path(p) = &*s.expr
                && let Some(n) = name(&p.path)
            {
                let at = s.span().byte_range();
                let (attrs, vis, id) = (s.attrs.iter().map(quote_tokens).collect::<Vec<_>>().join("\n"), quote::ToTokens::to_token_stream(&s.vis), &s.ident);
                let call = quote::ToTokens::to_token_stream(&p.path).to_string().replace(' ', "").replace(&n, &n.to_lowercase());
                self.statics.push((n, at, format!("{attrs}\n#[cfg(feature = \"rattle\")]\n{vis} static {id}: std::sync::LazyLock<&'static str> = std::sync::LazyLock::new(|| {call}());\n")));
            } else {
                let before = std::mem::take(&mut self.body);
                visit::visit_item_static(self, s);
                self.body = before;
            }
        }
        fn visit_item_const(&mut self, c: &'a syn::ItemConst) {
            let before = std::mem::take(&mut self.body);
            visit::visit_item_const(self, c);
            self.body = before;
        }
        fn visit_item_fn(&mut self, f: &'a syn::ItemFn) {
            let before = self.body;
            self.body = usize::from(f.sig.constness.is_none());
            visit::visit_item_fn(self, f);
            self.body = before;
        }
        fn visit_impl_item_fn(&mut self, f: &'a syn::ImplItemFn) {
            let before = self.body;
            self.body = usize::from(f.sig.constness.is_none());
            visit::visit_impl_item_fn(self, f);
            self.body = before;
        }
        fn visit_expr_path(&mut self, p: &'a syn::ExprPath) {
            if let Some(n) = name(&p.path) {
                if self.body > 0 {
                    self.in_fn.push((n, p.span().byte_range()));
                } else {
                    self.elsewhere.insert(n);
                }
            }
        }
        fn visit_macro(&mut self, m: &'a syn::Macro) {
            for w in m.tokens.to_string().split(|c: char| !(c.is_alphanumeric() || c == '_')) {
                if w.starts_with("__R2R_METIN_") {
                    self.elsewhere.insert(w.to_string());
                }
            }
        }
    }
    if !text.contains("__R2R_METIN_") {
        return vec![];
    }
    let Ok(ast) = syn::parse_file(text) else { return vec![] };
    let mut uses = Uses::default();
    uses.visit_file(&ast);
    let mut out = vec![];
    for i in &ast.items {
        let syn::Item::Const(c) = i else { continue };
        let n = c.ident.to_string();
        let attrs: String = c.attrs.iter().map(quote_tokens).collect();
        if !n.starts_with("__R2R_METIN_") || attrs.contains("test") || uses.elsewhere.contains(&n) {
            continue;
        }
        let low = n.to_lowercase();
        // Rust'taki ikiz (`not(feature = "rattle")`) dosyayı okur; uzunluk Rattle'dakinden bilinir.
        let long = ast.items.iter().any(|o| {
            matches!(o, syn::Item::Const(o) if o.ident == c.ident && matches!(&*o.expr, syn::Expr::Lit(syn::ExprLit { lit: syn::Lit::Str(s), .. }) if s.value().len() > PART))
        });
        if !long {
            continue;
        }
        let new = match &*c.expr {
            syn::Expr::Lit(syn::ExprLit { lit: syn::Lit::Str(s), .. }) => {
                let pushes: String = parts(&s.value()).iter().map(|p| format!("        s.push_str({p:?});\n")).collect();
                format!(
                    "#[cfg(feature = \"rattle\")]\nfn {low}() -> &'static str {{\n    static BUTUN: std::sync::OnceLock<String> = std::sync::OnceLock::new();\n    BUTUN.get_or_init(|| {{\n        let mut s = String::new();\n{pushes}        s\n    }})\n}}"
                )
            }
            e => format!("#[cfg(not(feature = \"rattle\"))]\nfn {low}() -> &'static str {{\n    {}\n}}", &text[e.span().byte_range().start..c.semi_token.span.byte_range().start]),
        };
        out.push((c.span().byte_range().start..c.semi_token.span.byte_range().end, new));
        if attrs.contains("not") {
            for (_, r) in uses.in_fn.iter().filter(|u| u.0 == n) {
                out.push((r.end..r.end, "()".to_string()));
                out.push((r.start..r.end, text[r.clone()].replace(&n, &low)));
            }
            for (_, r, twin) in uses.statics.iter().filter(|u| u.0 == n) {
                // Rust'ta `static` değişmez: değeri doğrudan dosya.
                let file = text[c.expr.span().byte_range().start..c.semi_token.span.byte_range().start].to_string();
                let old = text[r.clone()].to_string();
                let path = old.rfind('=').map_or(old.len(), |i| i + 1);
                out.push((r.clone(), format!("{twin}#[cfg(not(feature = \"rattle\"))]\n{} {file};", &old[..path])));
            }
        }
    }
    out
}

fn parts(text: &str) -> Vec<&str> {
    let (mut out, mut rest) = (vec![], text);
    while !rest.is_empty() {
        let mut end = PART.min(rest.len());
        while !rest.is_char_boundary(end) {
            end -= 1;
        }
        out.push(&rest[..end]);
        rest = &rest[end..];
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dosya_metni_sabit_olur() {
        let read = |p: &str, m: bool| (p != "yok").then(|| if p == "x.bin" { vec![0, b'"', 255] } else { format!("{p} \"{m}\"\n").into_bytes() });
        let src = "const A: [&str; 2] = [include_str!(\"a.txt\"), include_str!(\"a.txt\")];\nmod ic {\n    pub fn f() -> &'static str { include_str!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/b\")) }\n}\nconst Y: &str = include_str!(\"yok\");\n#[cfg(test)]\nmod t { const T: &str = include_str!(\"t\"); }\n";
        let (new, n) = rewrite(src, &read, &|_| true).unwrap();
        assert_eq!(n, 2);
        assert!(new.starts_with("const A: [&str; 2] = [__R2R_METIN_0, __R2R_METIN_0];\n"));
        assert!(new.contains("{ super::__R2R_METIN_1 }"));
        assert!(new.contains("const Y: &str = include_str!(\"yok\");"));
        assert!(new.contains("const T: &str = include_str!(\"t\");"));
        assert!(new.contains(
            "#[cfg(not(feature = \"rattle\"))]\nconst __R2R_METIN_0: &str = include_str!(\"a.txt\");"
        ));
        assert!(new.contains("const __R2R_METIN_0: &str = \"a.txt \\\"false\\\"\\n\";"));
        assert!(new.contains("const __R2R_METIN_1: &str = \"/b \\\"true\\\"\\n\";"));
        assert!(syn::parse_file(&new).is_ok());
        let (new, _) = rewrite("const B: &[u8] = include_bytes!(\"x.bin\");\n", &read, &|_| true).unwrap();
        assert!(new.contains("const __R2R_METIN_0: &[u8; 3] = b\"\\x00\\\"\\xff\";"), "{new}");
        assert!(rewrite("fn a() {}", &read, &|_| true).is_none());
        // Testte `src/` dışına çıkan yol yazılır, sabit de yalnız testte vardır.
        let (new, n) = rewrite(src, &read, &|_| false).unwrap();
        assert_eq!(n, 3);
        assert!(new.contains("const T: &str = super::__R2R_METIN_2;"), "{new}");
        assert!(new.contains("#[cfg(test)]\n#[cfg(feature = \"rattle\")]\nconst __R2R_METIN_2: &str = \"t "), "{new}");
    }

    #[test]
    fn uzun_metin_parcalanir() {
        let long = "ş".repeat(9000);
        let src = format!("static T: &str = __R2R_METIN_0;\nfn f() -> usize {{ __R2R_METIN_0.len() }}\nfn g() -> usize {{ __R2R_METIN_1.len() }}\n#[cfg(not(feature = \"rattle\"))]\nconst __R2R_METIN_0: &str = include_str!(\"a.txt\");\n#[cfg(feature = \"rattle\")]\nconst __R2R_METIN_0: &str = {long:?};\n#[cfg(not(feature = \"rattle\"))]\nconst __R2R_METIN_1: &str = include_str!(\"b\");\n#[cfg(feature = \"rattle\")]\nconst __R2R_METIN_1: &str = \"kisa\";\n");
        let new = crate::soyut::apply(&src, long_texts(&src));
        assert!(syn::parse_file(&new).is_ok(), "{new}");
        assert!(new.contains("static T: std::sync::LazyLock<&'static str>") && new.contains("static T: &str = include_str!(\"a.txt\");"), "{}", &new[..600]);
        assert!(new.contains("{ __r2r_metin_0().len() }") && new.contains("{ __R2R_METIN_1.len() }"));
        assert_eq!(new.matches("s.push_str(").count(), 3);
        assert_eq!(parts(&long).concat(), long);
        assert!(long_texts(&new).is_empty());
    }
}
