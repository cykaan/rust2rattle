//! Rattle derlemesinde kapatılan ya da değiştirilen küçük parçalar (Rust derlemesi aynen kalır):
//!
//! - Rattle'ın kütüphanesinde `const` olmayan bir şeyi çağıran `const fn`: Rattle derlemesinde aynı
//!   gövdeyle `const`'suz bir ikizi kullanılır (Rattle: "only a `const fn` can be called here").
//! - Rattle'da bulunmayan bir test bağımlılığını (`[dev-dependencies]`, ör. itertools) kullanan
//!   `#[cfg(test)]` modülü Rattle derlemesinde kapanır.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use syn::spanned::Spanned;
use syn::visit::{self, Visit};

use super::*;

/// Rattle'ın kütüphanesindeki (ve çevrilmiş kütüphanelerdeki) `const fn` adları.
pub(crate) fn library_const_fns(rattle: &Path) -> HashSet<String> {
    fn walk(d: &Path, out: &mut HashSet<String>) {
        let Ok(es) = fs::read_dir(d) else { return };
        for e in es.flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, out);
            } else if p.extension().is_some_and(|x| x == "rt" || x == "rs") {
                let t = fs::read_to_string(&p).unwrap_or_default();
                out.extend(const_fn_names(&t));
            }
        }
    }
    let mut out = HashSet::new();
    walk(&rattle.join("rattle/library"), &mut out);
    walk(&rattle.join("kutuphaneler"), &mut out);
    out
}

/// Metindeki `const fn ad` / `const unsafe fn ad` adları.
fn const_fn_names(t: &str) -> Vec<String> {
    let mut out = vec![];
    let mut rest = t;
    while let Some(i) = rest.find("const ") {
        let before = rest[..i].chars().last();
        rest = &rest[i + 6..];
        if before.is_some_and(|c| c.is_alphanumeric() || c == '_') {
            continue;
        }
        let r = rest.trim_start();
        let r = r.strip_prefix("unsafe ").map_or(r, str::trim_start);
        let Some(r) = r.strip_prefix("fn ") else {
            continue;
        };
        let name: String = r
            .trim_start()
            .chars()
            .take_while(|c| c.is_alphanumeric() || *c == '_')
            .collect();
        if !name.is_empty() {
            out.push(name);
        }
    }
    out
}

/// Bir gövdede çağrılan fonksiyon ve metot adları (yapıcılar hariç).
struct Calls(Vec<String>);

impl<'a> Visit<'a> for Calls {
    fn visit_expr_method_call(&mut self, m: &'a syn::ExprMethodCall) {
        self.0.push(m.method.to_string());
        visit::visit_expr_method_call(self, m);
    }
    fn visit_expr_call(&mut self, c: &'a syn::ExprCall) {
        if let syn::Expr::Path(p) = &*c.func
            && let Some(s) = p.path.segments.last()
        {
            let n = s.ident.to_string();
            // `Some(..)`, `Point(..)`: tuple yapıcıları çağrı değil.
            if !n.starts_with(|c: char| c.is_uppercase()) {
                self.0.push(n);
            }
        }
        visit::visit_expr_call(self, c);
    }
    fn visit_item(&mut self, _: &'a syn::Item) {}
}

/// Dosyadaki bütün fonksiyonlar: (const mı, ad, ilk satır (öznitelik dahil), son satır, gövdede çağrılanlar).
struct Fns(Vec<(bool, String, usize, usize, Vec<String>)>);

impl Fns {
    fn add(
        &mut self,
        attrs: &[syn::Attribute],
        sig: &syn::Signature,
        block: &syn::Block,
        span: proc_macro2::Span,
    ) {
        let mut calls = Calls(vec![]);
        calls.visit_block(block);
        let start = attrs.first().map_or(span, |a| a.span()).start().line;
        let end = block.brace_token.span.close().end().line;
        self.0.push((
            sig.constness.is_some(),
            sig.ident.to_string(),
            start,
            end,
            calls.0,
        ));
    }
}

impl<'a> Visit<'a> for Fns {
    fn visit_item_fn(&mut self, f: &'a syn::ItemFn) {
        self.add(&f.attrs, &f.sig, &f.block, f.span());
        visit::visit_item_fn(self, f);
    }
    fn visit_impl_item_fn(&mut self, f: &'a syn::ImplItemFn) {
        self.add(&f.attrs, &f.sig, &f.block, f.span());
        visit::visit_impl_item_fn(self, f);
    }
}

/// `#[cfg(test)]` satır içi modüller: (öznitelik satırı, içinde kök olarak geçen adlar).
struct TestMods(Vec<(usize, HashSet<String>)>);

struct Roots(HashSet<String>);

impl<'a> Visit<'a> for Roots {
    fn visit_use_tree(&mut self, t: &'a syn::UseTree) {
        match t {
            syn::UseTree::Path(p) => {
                self.0.insert(p.ident.to_string());
            }
            syn::UseTree::Name(n) => {
                self.0.insert(n.ident.to_string());
            }
            _ => visit::visit_use_tree(self, t),
        }
    }
    fn visit_path(&mut self, p: &'a syn::Path) {
        if let Some(s) = p.segments.first() {
            self.0.insert(s.ident.to_string());
        }
        visit::visit_path(self, p);
    }
}

impl<'a> Visit<'a> for TestMods {
    fn visit_item_mod(&mut self, m: &'a syn::ItemMod) {
        let test = m
            .attrs
            .iter()
            .find(|a| a.path().is_ident("cfg") && quote_tokens(a).replace(' ', "") == "test");
        if let (Some(a), Some((_, items))) = (test, &m.content) {
            let mut r = Roots(HashSet::new());
            for i in items {
                r.visit_item(i);
            }
            self.0.push((a.span().start().line, r.0));
        }
        visit::visit_item_mod(self, m);
    }
}

/// Crate'in yalnız testte kullandığı bağımlılıklar (`[dev-dependencies]`'te olup `[dependencies]`'te
/// olmayan), Rust'taki adlarıyla.
fn dev_only(manifest: &Path) -> HashSet<String> {
    let Ok(doc) = fs::read_to_string(manifest)
        .unwrap_or_default()
        .parse::<toml::Table>()
    else {
        return HashSet::new();
    };
    let keys = |k: &str| -> HashSet<String> {
        doc.get(k)
            .and_then(|d| d.as_table())
            .map(|t| t.keys().map(|n| n.replace('-', "_")).collect())
            .unwrap_or_default()
    };
    keys("dev-dependencies")
        .difference(&keys("dependencies"))
        .cloned()
        .collect()
}

/// Rattle derlemesi için yukarıdaki iki değişikliği yapar; ne yapıldığını satır satır verir.
pub(crate) fn gate(root: &Path, rattle: &Path, available: &HashSet<String>) -> Vec<String> {
    let lib_const = library_const_fns(rattle);
    let mut crates = Vec::new();
    find_crates(root, &mut crates);
    let crate_dirs: HashSet<PathBuf> = crates.iter().map(|c| c.dir.clone()).collect();
    let mut out = vec![];
    for c in crates.iter().filter(|c| c.dir.join("src/lib.rs").exists()) {
        let missing: HashSet<String> = dev_only(&c.dir.join("Cargo.toml"))
            .into_iter()
            .filter(|d| !available.contains(d))
            .collect();
        let mut files = Vec::new();
        rust_files(&c.dir.join("src"), &crate_dirs, &mut files);
        let parsed: Vec<(PathBuf, String, syn::File)> = files
            .into_iter()
            .filter(|f| !is_shell(&f.display().to_string()))
            .filter_map(|f| {
                let t = fs::read_to_string(&f).ok()?;
                let a = syn::parse_file(&t).ok()?;
                Some((f, t, a))
            })
            .collect();
        // Projenin kendi `const fn`'leri de sabit bağlamda çağrılabilir.
        let mut own_const = HashSet::new();
        for (_, t, _) in &parsed {
            own_const.extend(const_fn_names(t));
        }
        let mut touched = false;
        for (f, text, ast) in &parsed {
            let rel = f.strip_prefix(root).unwrap_or(f).display().to_string();
            let mut fns = Fns(vec![]);
            fns.visit_file(ast);
            let mut tests = TestMods(vec![]);
            tests.visit_file(ast);
            let mut ls: Vec<String> = text.lines().map(String::from).collect();
            // Sondan başa: satır numaraları kaymasın.
            let mut edits: Vec<(usize, Edit)> = vec![];
            for (is_const, name, start, end, calls) in fns.0 {
                if !is_const
                    || text
                        .lines()
                        .nth(start.saturating_sub(2))
                        .is_some_and(|l| l.contains("feature = \"rattle\""))
                {
                    continue;
                }
                let bad: Vec<&String> = calls
                    .iter()
                    .filter(|n| !lib_const.contains(*n) && !own_const.contains(*n))
                    .collect();
                if bad.is_empty() {
                    continue;
                }
                out.push(format!(
                    "{} {rel}:{start} `const fn {name}`: Rattle'da `const` değil (`{}` çağırıyor), Rattle derlemesinde `const`'suz ikizi",
                    c.name,
                    bad.iter().map(|s| s.as_str()).collect::<Vec<_>>().join("`, `")
                ));
                edits.push((start, Edit::ConstTwin(end)));
            }
            for (line, roots) in tests.0 {
                let mut uses: Vec<&String> =
                    roots.iter().filter(|r| missing.contains(*r)).collect();
                if uses.is_empty() {
                    continue;
                }
                uses.sort();
                out.push(format!(
                    "{} {rel}:{line} test modülü Rattle derlemesinde kapalı: `{}` Rattle'da yok (yalnız testte kullanılıyor)",
                    c.name,
                    uses.iter().map(|s| s.as_str()).collect::<Vec<_>>().join("`, `")
                ));
                edits.push((line, Edit::TestOff));
            }
            if edits.is_empty() {
                continue;
            }
            edits.sort_by_key(|e| std::cmp::Reverse(e.0));
            for (start, e) in edits {
                match e {
                    Edit::TestOff => {
                        let l = &mut ls[start - 1];
                        *l = l.replacen("#[cfg(test)]", "#[cfg(all(test, not(feature = \"rattle\")))] // rattle-tr: test bağımlılığı Rattle'da yok", 1);
                    }
                    Edit::ConstTwin(end) => {
                        let body: Vec<String> = ls[start - 1..end].to_vec();
                        let indent: String =
                            body[0].chars().take_while(|c| c.is_whitespace()).collect();
                        let mut twin = body.clone();
                        if let Some(l) = twin
                            .iter_mut()
                            .find(|l| l.contains("const fn") || l.contains("const unsafe fn"))
                        {
                            *l = l.replacen("const ", "", 1);
                        }
                        let mut new = vec![format!("{indent}#[cfg(not(feature = \"rattle\"))]")];
                        new.extend(body);
                        new.push(format!("{indent}// rattle-tr: Rattle'da gövdesi `const` değil; aynı fonksiyon `const`'suz."));
                        new.push(format!("{indent}#[cfg(feature = \"rattle\")]"));
                        new.extend(twin);
                        ls.splice(start - 1..end, new);
                    }
                }
            }
            let _ = fs::write(f, ls.join("\n") + "\n");
            touched = true;
        }
        if touched {
            ensure_rattle_feature(&c.dir.join("Cargo.toml"));
        }
    }
    out
}

enum Edit {
    TestOff,
    /// `const fn`'in son satırı.
    ConstTwin(usize),
}

/// Cargo.toml'a `rattle = []` özelliği (yoksa).
pub(crate) fn ensure_rattle_feature(manifest: &Path) {
    let Ok(m) = fs::read_to_string(manifest) else {
        return;
    };
    let has = m
        .parse::<toml::Table>()
        .ok()
        .is_some_and(|d| d.get("features").and_then(|f| f.get("rattle")).is_some());
    if has {
        return;
    }
    let m = match m.find("\n[features]\n") {
        Some(i) => format!(
            "{}\n[features]\nrattle = []\n{}",
            &m[..i],
            &m[i + "\n[features]\n".len()..]
        ),
        None => format!("{}\n\n[features]\nrattle = []\n", m.trim_end()),
    };
    let _ = fs::write(manifest, m);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn const_adlari() {
        assert_eq!(
            const_fn_names(
                "pub const fn a() {}\nconst unsafe fn b() {}\nconst X: u8 = 1;\nfn const_c() {}"
            ),
            ["a", "b"]
        );
    }
}
