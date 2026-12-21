//! `static mut` → kilitli küresel (`rust2rattle port`): Rattle'da `static mut` yok. Her `static mut X: T = e;`
//! Rust'ta aynen kalır; Rattle derlemesinde yerine `static X__R2R: Mutex<T> = Mutex::new(e);` gelir. Kullanımlar
//! (atama, okuma, `+=`, metot çağrısı) `__r2r_X!()` makrosuna yönlenir: Rust'ta `X`'in kendisine, Rattle'da
//! `(*X__R2R.lock().unwrap())`'e açılır; yani aynı yere yazılır, aynı değer okunur. Kilit, `static mut`'ın
//! kendisinin vermediği eşzamanlılık güvencesini de ekler (doğru bir programda davranış aynı).
//!
//! Dokunulmayanlar: aynı ifadede iki kez kullanılan (kilit kendini bekler), başka dosyadan kullanılan, satır içi
//! modülde tanımlı ya da `&X` / `addr_of!(X)` ile adresi alınan küreseller. Sonuç `cargo check --features rattle`
//! (testleri derleniyorsa onlar da) ile denenir; derlenmezse o dosya eski hâline döner.

use super::*;
use syn::spanned::Spanned;
use syn::visit::Visit;

pub(crate) fn run(root: &Path) -> Vec<String> {
    let mut crates = Vec::new();
    find_crates(root, &mut crates);
    let crate_dirs: HashSet<PathBuf> = crates.iter().map(|c| c.dir.clone()).collect();
    let mut out = vec![];
    for c in &crates {
        let mut files = Vec::new();
        rust_files(&c.dir.join("src"), &crate_dirs, &mut files);
        let src = c.dir.join("src");
        let all_texts: Vec<(PathBuf, String)> = files
            .iter()
            .filter(|f| !is_shell(&f.display().to_string()))
            .filter_map(|f| Some((f.clone(), fs::read_to_string(f).ok()?)))
            .collect();
        for (f, text) in &all_texts {
            if !text.contains("static mut ") {
                continue;
            }
            let Ok(ast) = syn::parse_file(text) else { continue };
            let statics: Vec<&syn::ItemStatic> = ast
                .items
                .iter()
                .filter_map(|i| match i {
                    syn::Item::Static(s)
                        if matches!(s.mutability, syn::StaticMutability::Mut(_))
                            && !crate::uyum::off_in_rattle(&s.attrs) =>
                    {
                        Some(s)
                    }
                    _ => None,
                })
                .collect();
            if statics.is_empty() {
                continue;
            }
            let Some(modpath) = module_path(&src, f) else { continue };
            let lib_before = fs::read_to_string(c.dir.join("src/lib.rs")).unwrap_or_default();
            let mut new_text = text.clone();
            let mut done = vec![];
            for s in statics {
                let name = s.ident.to_string();
                // Başka dosyada geçiyorsa dokunma.
                if all_texts.iter().any(|(g, t)| g != f && crate::ayikla::word_hits(t, &name).len() > 0) {
                    continue;
                }
                let Ok(cur) = syn::parse_file(&new_text) else { break };
                let mut v = Uses { name: name.clone(), spans: vec![], bad: false, stmt_counts: vec![] };
                v.visit_file(&cur);
                if v.bad || v.spans.is_empty() || v.stmt_counts.iter().any(|&n| n > 1) {
                    continue;
                }
                let Some(rewritten) = rewrite(&new_text, &cur, s, &name, &modpath, &v.spans) else { continue };
                new_text = rewritten;
                done.push(name);
            }
            if done.is_empty() {
                continue;
            }
            fs::write(f, &new_text).ok();
            ensure_std_for_rattle(&c.dir.join("src/lib.rs"));
            crate::kapat::ensure_rattle_feature(&c.dir.join("Cargo.toml"));
            if std::env::var("R2R_GERI_ALMA").is_err() && !rattle_check_ok(root, &c.pkg) {
                fs::write(f, text).ok();
                fs::write(c.dir.join("src/lib.rs"), &lib_before).ok();
                out.push(format!(
                    "{} {}: `static mut` {} kilitli küresele çevrilemedi (derlenmedi), dokunulmadı",
                    c.name,
                    f.strip_prefix(root).unwrap_or(f).display(),
                    done.join(", ")
                ));
                continue;
            }
            out.push(format!(
                "{} {}: `static mut` {} Rattle'da kilitli küresel (`Mutex`)",
                c.name,
                f.strip_prefix(root).unwrap_or(f).display(),
                done.join(", ")
            ));
        }
    }
    out
}

/// `src/a/b.rs` → `crate::a::b`; `lib.rs`/`main.rs` → `crate`; `x/mod.rs` → `crate::x`.
fn module_path(src: &Path, f: &Path) -> Option<String> {
    let rel = f.strip_prefix(src).ok()?;
    let mut parts: Vec<String> = rel.iter().map(|p| p.to_string_lossy().to_string()).collect();
    let last = parts.pop()?;
    let stem = last.strip_suffix(".rs")?.to_string();
    if !(parts.is_empty() && (stem == "lib" || stem == "main")) && stem != "mod" {
        parts.push(stem);
    }
    if parts.iter().any(|p| p.contains('.') || p.contains('-')) {
        return None;
    }
    Some(std::iter::once("crate".to_string()).chain(parts).collect::<Vec<_>>().join("::"))
}

struct Uses {
    name: String,
    /// Yol ifadesi olarak her geçiş (başlangıç, bitiş).
    spans: Vec<(proc_macro2::LineColumn, proc_macro2::LineColumn)>,
    bad: bool,
    /// Her deyimdeki kullanım sayısı.
    stmt_counts: Vec<usize>,
}

impl<'ast> Visit<'ast> for Uses {
    fn visit_stmt(&mut self, s: &'ast syn::Stmt) {
        let before = self.spans.len();
        syn::visit::visit_stmt(self, s);
        self.stmt_counts.push(self.spans.len() - before);
    }
    fn visit_expr(&mut self, e: &'ast syn::Expr) {
        match e {
            syn::Expr::Path(p) if p.qself.is_none() && p.path.is_ident(&self.name) => {
                self.spans.push((e.span().start(), e.span().end()));
                return;
            }
            // Adresi alınıyorsa (`&X`, `&mut X`, `&raw X`) kilit bekçisinin ömrü yetmez.
            syn::Expr::Reference(r)
                if matches!(&*r.expr, syn::Expr::Path(p) if p.path.is_ident(&self.name)) =>
            {
                self.bad = true;
            }
            syn::Expr::RawAddr(r) if matches!(&*r.expr, syn::Expr::Path(p) if p.path.is_ident(&self.name)) => {
                self.bad = true;
            }
            _ => {}
        }
        syn::visit::visit_expr(self, e);
    }
    fn visit_macro(&mut self, m: &'ast syn::Macro) {
        // `addr_of!(X)`, `ptr::addr_of_mut!(X)` ya da makro içinde geçiş: güvenle yeniden yazılamaz.
        if crate::ayikla::word_hits(&m.tokens.to_string(), &self.name).len() > 0 {
            self.bad = true;
        }
    }
}

fn rewrite(
    text: &str,
    _ast: &syn::File,
    s: &syn::ItemStatic,
    name: &str,
    modpath: &str,
    uses: &[(proc_macro2::LineColumn, proc_macro2::LineColumn)],
) -> Option<String> {
    let starts = crate::ayikla::line_starts_pub(text);
    let mac = format!("__r2r_{}", name.to_lowercase());
    let mut edits: Vec<(usize, usize, String)> = uses
        .iter()
        .filter_map(|(a, b)| {
            Some((
                crate::ayikla::byte_at_pub(text, &starts, *a)?,
                crate::ayikla::byte_at_pub(text, &starts, *b)?,
                format!("{mac}!()"),
            ))
        })
        .collect();
    if edits.len() != uses.len() {
        return None;
    }
    // Bildirim: Rust'ta aynen; Rattle'da kilitli küresel ve iki makro.
    let item_start_line = s.attrs.first().map_or(s.span().start().line, |a| a.span().start().line).min(s.static_token.span.start().line);
    let item_end_line = s.span().end().line;
    let ls = *starts.get(item_start_line - 1)?;
    let le = starts.get(item_end_line).copied().unwrap_or(text.len());
    let original = &text[ls..le];
    let indent: String = original.chars().take_while(|c| c.is_whitespace()).collect();
    let ty = quote::ToTokens::to_token_stream(&*s.ty).to_string();
    let init = quote::ToTokens::to_token_stream(&*s.expr).to_string();
    let decl = format!(
        "{indent}#[cfg(not(feature = \"rattle\"))]\n{orig}\
         {indent}// rattle-tr: Rattle'da `static mut` yok; aynı değer kilitli bir küreselde (rust2rattle).\n\
         {indent}#[cfg(feature = \"rattle\")]\n\
         {indent}static {name}__R2R: ::__r2r_std::sync::Mutex<{ty}> = ::__r2r_std::sync::Mutex::new({init});\n\
         {indent}#[cfg(not(feature = \"rattle\"))]\n\
         {indent}macro_rules! {mac} {{\n{indent}    () => {{\n{indent}        {modpath}::{name}\n{indent}    }};\n{indent}}}\n\
         {indent}#[cfg(feature = \"rattle\")]\n\
         {indent}macro_rules! {mac} {{\n{indent}    () => {{\n{indent}        (*{modpath}::{name}__R2R.lock().unwrap())\n{indent}    }};\n{indent}}}\n",
        orig = if original.ends_with('\n') { original.to_string() } else { format!("{original}\n") }
    );
    // Makrolar kullanımdan önce tanımlı olmalı (`macro_rules` metin sırasıyla görünür): bildirim dosyanın başına,
    // iç özniteliklerden ve `use`'lardan sonra taşınır.
    edits.push((ls, le, String::new()));
    edits.sort_by_key(|(a, _, _)| std::cmp::Reverse(*a));
    let mut t = text.to_string();
    for (a, b, new) in &edits {
        t.replace_range(*a..*b, new);
    }
    let at = header_end(&t);
    t.insert_str(at, &format!("\n{decl}\n"));
    Some(t)
}

/// Dosyanın iç özniteliklerinin (`#![..]`, `//!` belgeleri) bittiği yer: ilk öğeden önce, onların hemen sonrası.
pub(crate) fn header_end(t: &str) -> usize {
    let Ok(f) = syn::parse_file(t) else { return 0 };
    let last = f.attrs.iter().map(|a| a.span().end().line).max().unwrap_or(0);
    t.split_inclusive('\n').take(last).map(str::len).sum()
}

/// Rattle derlemesi `Mutex` için `std`'yi `__r2r_std` adıyla bağlar (`no_std` crate'te de, `core as std` diyende de).
pub(crate) fn ensure_std_for_rattle(lib: &Path) {
    let Ok(t) = fs::read_to_string(lib) else { return };
    if t.contains("// rust2rattle: kilitli küreseller için std") {
        return;
    }
    let at = header_end(&t);
    let mut nt = t.clone();
    nt.insert_str(at, "// rust2rattle: kilitli küreseller için std (Rattle derlemesi; crate'in kendi `std` adıyla çakışmasın diye ayrı ad).\n#[cfg(feature = \"rattle\")]\nextern crate std as __r2r_std;\n");
    let _ = fs::write(lib, nt);
}

fn rattle_check_ok(root: &Path, pkg: &str) -> bool {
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
    if !run(&["--features", "rattle"]) || !run(&[]) {
        return false;
    }
    // Testler Rattle'sız derleniyorsa Rattle'lı da derlenmeli.
    !run(&["--tests"]) || run(&["--tests", "--features", "rattle"])
}
