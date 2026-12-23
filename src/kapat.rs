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

/// Rattle'da dilimde `const`, metinde değil: `split_at` (quick-xml'in `trim_xml_start`'ı).
fn text_non_const_fns(rattle: &Path) -> HashSet<String> {
    let text = fs::read_to_string(rattle.join("rattle/library/core/src/str.rt")).unwrap_or_default();
    let consts = const_fn_names(&text);
    text.lines()
        .filter_map(|l| l.trim_start().strip_prefix("pub fn "))
        .map(|l| l.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect::<String>())
        .filter(|n| !n.is_empty() && !consts.contains(n))
        .collect()
}

/// `start` satırındaki fonksiyonun parametrelerinde metin var, dilim yok.
fn takes_text(text: &str, start: usize) -> bool {
    let sig: String = text.lines().skip(start - 1).take(12).filter(|l| !l.trim_start().starts_with("//")).collect::<Vec<_>>().join(" ");
    let Some(i) = sig.find("fn ") else { return false };
    let sig = sig[i..].split("->").next().unwrap_or("").split('{').next().unwrap_or("");
    sig.split(|c: char| !(c.is_alphanumeric() || c == '_')).any(|w| w == "str") && !sig.contains("&[") && !sig.contains(" [")
}

/// Rattle derlemesi için yukarıdaki iki değişikliği yapar; ne yapıldığını satır satır verir.
pub(crate) fn gate(root: &Path, rattle: &Path, available: &HashSet<String>) -> Vec<String> {
    let lib_const = library_const_fns(rattle);
    let text_only = text_non_const_fns(rattle);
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
        // `const`'suz kalan fonksiyonu çağıran `const fn` de `const` kalamaz (`trim_xml` → `trim_xml_start`).
        loop {
            let mut lost = HashSet::new();
            for (_, text, ast) in &parsed {
                let mut fns = Fns(vec![]);
                fns.visit_file(ast);
                for (is_const, name, start, _, calls) in fns.0 {
                    let bad = |n: &String| !own_const.contains(n) && (!lib_const.contains(n) || text_only.contains(n) && takes_text(text, start));
                    if is_const && own_const.contains(&name) && calls.iter().any(bad) {
                        lost.insert(name);
                    }
                }
            }
            // Aynı adlı başka bir `const fn` kitaplıkta varsa ad `const` sayılmaya devam eder; yalnız kendi adları düşer.
            if lost.is_empty() {
                break;
            }
            own_const.retain(|n| !lost.contains(n));
        }
        // `use pretty_assertions::..` satırları kapandıysa (`ayikla::drop_pretty_assertions`) test std makrosuyla açık kalır.
        let mut missing = missing;
        if parsed.iter().any(|(_, t, _)| t.contains("rattle-tr: std'nin makrosu yeter")) {
            missing.remove("pretty_assertions");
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
                    .filter(|n| !own_const.contains(*n) && (!lib_const.contains(*n) || text_only.contains(*n) && takes_text(text, start)))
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
        let n = captures_index(root, rattle, &c.dir, &c.pkg);
        if n > 0 {
            out.push(format!(
                "{} `caps[..]` → `caps.get(..)`/`caps.name(..)` ({n} yerde): Rattle'daki regex'te `Captures` `str` ile dizinlenemiyor",
                c.name
            ));
        }
    }
    out
}

/// Bir yeniden yazım: dosya, bayt aralığı, yeni metin.
type Rewrite = (PathBuf, usize, usize, String);

/// `cargo check` çıktısında (JSON) `pick` ile seçilen hataların birincil aralıkları ve metinleri.
fn error_spans(
    root: &Path,
    pkg: &str,
    pick: &dyn Fn(&str, &str) -> bool,
) -> Vec<(PathBuf, usize, usize)> {
    let spec = crate::pkg_spec(root, pkg);
    let out = std::process::Command::new(
        std::env::var("RUST2RATTLE_CARGO").unwrap_or_else(|_| "cargo".into()),
    )
    .args([
        "check",
        "-q",
        "--tests",
        "--message-format=json",
        "-p",
        &spec,
        "--features",
        "regex/rattle",
    ])
    .current_dir(root)
    .stderr(std::process::Stdio::null())
    .output();
    let Ok(out) = out else { return vec![] };
    let mut v = vec![];
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        let Ok(j) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        let Some(m) = j.get("message") else { continue };
        let text = m.get("message").and_then(|x| x.as_str()).unwrap_or("");
        let code = m
            .get("code")
            .and_then(|c| c.get("code"))
            .and_then(|c| c.as_str())
            .unwrap_or("");
        if !pick(code, text) {
            continue;
        }
        let Some(span) = m.get("spans").and_then(|s| s.as_array()).and_then(|s| {
            s.iter()
                .find(|x| x.get("is_primary") == Some(&serde_json::Value::Bool(true)))
        }) else {
            continue;
        };
        if let (Some(f), Some(a), Some(b)) = (
            span.get("file_name").and_then(|x| x.as_str()),
            span.get("byte_start").and_then(|x| x.as_u64()),
            span.get("byte_end").and_then(|x| x.as_u64()),
        ) {
            v.push((root.join(f), a as usize, b as usize));
        }
    }
    v.sort();
    v.dedup();
    v
}

fn apply(rewrites: Vec<Rewrite>) {
    let mut by_file: std::collections::BTreeMap<PathBuf, Vec<(usize, usize, String)>> =
        Default::default();
    for (f, a, b, t) in rewrites {
        by_file.entry(f).or_default().push((a, b, t));
    }
    for (f, mut es) in by_file {
        let Ok(mut t) = fs::read_to_string(&f) else {
            continue;
        };
        es.sort_by_key(|e| std::cmp::Reverse(e.0));
        for (a, b, new) in es {
            t.replace_range(a..b, &new);
        }
        let _ = fs::write(&f, t);
    }
}

/// `[from, to)` bir dizinleme ifadesinin köşeli parantez kısmıysa ifadenin tamamının aralığı.
fn index_expr_at(text: &str, from: usize, to: usize) -> Option<(usize, usize)> {
    struct Find {
        starts: Vec<usize>,
        text_len: usize,
        want: (usize, usize),
        found: Option<(usize, usize)>,
        text: String,
    }
    impl Find {
        fn off(&self, lc: proc_macro2::LineColumn) -> usize {
            let start = self.starts[lc.line - 1];
            self.text[start..]
                .char_indices()
                .nth(lc.column)
                .map_or(self.text_len, |(i, _)| start + i)
        }
    }
    impl<'a> Visit<'a> for Find {
        fn visit_expr_index(&mut self, e: &'a syn::ExprIndex) {
            let br = e.bracket_token.span;
            let (o, c) = (self.off(br.open().start()), self.off(br.close().end()));
            if (o, c) == self.want || (o <= self.want.0 && self.want.1 <= c && self.found.is_none())
            {
                self.found = Some((self.off(e.span().start()), c));
            }
            visit::visit_expr_index(self, e);
        }
    }
    let ast = syn::parse_file(text).ok()?;
    let mut starts = vec![0];
    starts.extend(text.match_indices('\n').map(|(i, _)| i + 1));
    let mut f = Find {
        starts,
        text_len: text.len(),
        want: (from, to),
        found: None,
        text: text.to_string(),
    };
    f.visit_file(&ast);
    f.found
}

/// `x[i]` metnini taban ve dizine ayırır (sondaki `]`'ye eşleşen `[`).
fn split_index(t: &str) -> Option<(&str, &str)> {
    let t = t.trim();
    let body = t.strip_suffix(']')?;
    let mut depth = 0i32;
    for (i, c) in body.char_indices().rev() {
        match c {
            ']' => depth += 1,
            '[' if depth == 0 => return Some((body[..i].trim(), body[i + 1..].trim())),
            '[' => depth -= 1,
            _ => {}
        }
    }
    None
}

/// Rattle'daki regex'te (regex-lite) `Captures` `str` döndüren `Index` uygulayamıyor (Rattle'da
/// `Index::Output` boyutlu olmalı). Crate'in `caps[i]`/`caps["ad"]` yazımlarını, iki regex'te de olan
/// `caps.get(i)`/`caps.name("ad")` biçimine çevirir; Rust derlemesi aynı kalır. Yerleri derleyici
/// bulur: denetim geçici olarak Rattle'daki regex'le (`[patch]`, `regex/rattle`) yapılır, sonra
/// `Cargo.toml`/`Cargo.lock` eski hâline döner.
fn captures_index(root: &Path, rattle: &Path, dir: &Path, pkg: &str) -> usize {
    let ours = rattle.join("kutuphaneler/regex");
    let uses_regex = fs::read_to_string(dir.join("Cargo.toml"))
        .ok()
        .and_then(|m| m.parse::<toml::Table>().ok())
        .is_some_and(|d| d.get("dependencies").and_then(|x| x.get("regex")).is_some());
    if !uses_regex || !ours.join("Cargo.toml").exists() {
        return 0;
    }
    let manifest = root.join("Cargo.toml");
    let lock = root.join("Cargo.lock");
    let (Ok(old_manifest), old_lock) = (fs::read_to_string(&manifest), fs::read_to_string(&lock))
    else {
        return 0;
    };
    if old_manifest.contains("[patch.crates-io]") {
        return 0; // shortcut: kullanıcının kendi `[patch]`'i varsa dokunma; o zaman elle.
    }
    let patched = format!(
        "{}\n\n[patch.crates-io]\nregex = {{ path = {:?} }}\n",
        old_manifest.trim_end(),
        ours.display().to_string()
    );
    if fs::write(&manifest, patched).is_err() {
        return 0;
    }
    // Kilit dosyası asıl regex'e sabitler; yama tutsun diye geçici olarak kalkar (sonda geri gelir).
    let _ = fs::remove_file(&lock);
    let mut done = 0;
    let indexing = |code: &str, text: &str| code == "E0608" && text.contains("Captures");
    for _ in 0..4 {
        let spans = error_spans(root, pkg, &indexing);
        if spans.is_empty() {
            break;
        }
        let mut rw = vec![];
        for (f, a, b) in spans {
            let Ok(t) = fs::read_to_string(&f) else {
                continue;
            };
            // Derleyici yalnız `[..]`'yı işaretler; tabanı da kapsayan ifadeyi koddan bul.
            let Some((a, b)) = index_expr_at(&t, a, b) else {
                continue;
            };
            let Some((base, idx)) = split_index(&t[a..b]) else {
                continue;
            };
            let method = if idx.starts_with('"') { "name" } else { "get" };
            let simple = base
                .chars()
                .all(|c| c.is_alphanumeric() || c == '_' || c == '.');
            let base = if simple {
                base.to_string()
            } else {
                format!("({base})")
            };
            rw.push((
                f,
                a,
                b,
                format!("(*{base}.{method}({idx}).unwrap().as_str())"),
            ));
        }
        done += rw.len();
        apply(rw);
    }
    // Dizin bir değişkense türünü bilmeden `get` yazıldı; `&str` çıktıysa `name` olmalı.
    let mismatch = |code: &str, _: &str| code == "E0308";
    for _ in 0..4 {
        let mut rw = vec![];
        for (f, a, b) in error_spans(root, pkg, &mismatch) {
            let Ok(t) = fs::read_to_string(&f) else {
                continue;
            };
            let before = &t[..a];
            if before.ends_with(".get(") {
                rw.push((f, a - 5, a - 1, ".name".to_string()));
            }
            let _ = b;
        }
        if rw.is_empty() {
            break;
        }
        apply(rw);
    }
    let _ = fs::write(&manifest, old_manifest);
    match old_lock {
        Ok(l) => {
            let _ = fs::write(&lock, l);
        }
        Err(_) => {
            let _ = fs::remove_file(&lock);
        }
    }
    done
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
    fn dizin_ayirma() {
        assert_eq!(split_index("&caps[1]"), Some(("&caps", "1")));
        assert_eq!(split_index("m.c[v[0]]"), Some(("m.c", "v[0]")));
        assert_eq!(split_index("caps[\"ad\"]"), Some(("caps", "\"ad\"")));
    }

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
