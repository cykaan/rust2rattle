//! `include_str!("dosya")` ve `include_bytes!("dosya")`: Rattle'da yok. Dosyanın metni bir sabite yazılır; Rust'ta sabit yine dosyayı okur.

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
            if let Some((new, k)) = rewrite(&text, &read) {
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
    /// Çağrının yeri, makronun içi, kaç iç modülün içinde.
    found: Vec<(std::ops::Range<usize>, proc_macro2::TokenStream, usize, bool)>,
}

impl<'ast> Visit<'ast> for Finder {
    fn visit_item_mod(&mut self, m: &'ast syn::ItemMod) {
        // Test modülü Rattle'da ayrı derlenir; metni oraya taşımaya gerek yok.
        if m.attrs
            .iter()
            .any(|a| a.path().is_ident("cfg") && quote_tokens(a).contains("test"))
        {
            return;
        }
        self.depth += 1;
        visit::visit_item_mod(self, m);
        self.depth -= 1;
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
            self.found.push((r, e.mac.tokens.clone(), self.depth, name == "include_bytes"));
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
fn rewrite(text: &str, read: &dyn Fn(&str, bool) -> Option<Vec<u8>>) -> Option<(String, usize)> {
    if !text.contains("include_str!") && !text.contains("include_bytes!") {
        return None;
    }
    let ast = syn::parse_file(text).ok()?;
    let mut v = Finder {
        depth: 0,
        found: vec![],
    };
    v.visit_file(&ast);
    let mut names: Vec<String> = vec![];
    let (mut edits, mut consts) = (vec![], String::new());
    for (r, args, depth, bytes) in v.found {
        let Some((path, from_manifest)) = target(&args) else {
            continue;
        };
        let call = text[r.clone()].to_string();
        let n = match names.iter().position(|c| *c == call) {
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
                consts.push_str(&format!(
                    "\n#[cfg(not(feature = \"rattle\"))]\nconst __R2R_METIN_{n}: {ty} = {call};\n#[cfg(feature = \"rattle\")]\nconst __R2R_METIN_{n}: {ty} = {value};\n"
                ));
                names.push(call);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dosya_metni_sabit_olur() {
        let read = |p: &str, m: bool| (p != "yok").then(|| if p == "x.bin" { vec![0, b'"', 255] } else { format!("{p} \"{m}\"\n").into_bytes() });
        let src = "const A: [&str; 2] = [include_str!(\"a.txt\"), include_str!(\"a.txt\")];\nmod ic {\n    pub fn f() -> &'static str { include_str!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/b\")) }\n}\nconst Y: &str = include_str!(\"yok\");\n#[cfg(test)]\nmod t { const T: &str = include_str!(\"t\"); }\n";
        let (new, n) = rewrite(src, &read).unwrap();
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
        let (new, _) = rewrite("const B: &[u8] = include_bytes!(\"x.bin\");\n", &read).unwrap();
        assert!(new.contains("const __R2R_METIN_0: &[u8; 3] = b\"\\x00\\\"\\xff\";"), "{new}");
        assert!(rewrite("fn a() {}", &read).is_none());
    }
}
