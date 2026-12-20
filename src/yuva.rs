//! `ManuallyDrop` + `ptr::read(&*x)` → güvenli yuva (`rust2rattle port`): Rattle'da `ptr::read` elle kanıt istiyor.
//! Rattle derlemesinde `ManuallyDrop` yerine aynı arayüzlü `__r2r_md::ManuallyDrop` gelir: değeri `Option`'da tutar,
//! kendisi atılırken içeriği bırakır (`mem::forget`) — asıl `ManuallyDrop` gibi içeriği kendiliğinden atmaz.
//! `ptr::read(&*x)` Rattle'da değeri yuvadan çıkarır (`read_out(&mut x)`); Rust'ta aynı `ptr::read`. scopeguard'ın
//! elle sürümünün genel hâli.
//!
//! Temkin: yalnız `ManuallyDrop`'u düz kullanan dosyalarda (ham işaretçi dönüşümü, `transmute`, `union`, `.cast`
//! geçmeyen; yuvanın bellek düzeni asıl tipinkinden farklı). Rust'ta iki yolda derlenmezse geri alınır.

use super::*;
use syn::spanned::Spanned;

const MOD: &str = "__r2r_md";

pub(crate) fn run(root: &Path) -> Vec<String> {
    let mut crates = Vec::new();
    find_crates(root, &mut crates);
    let crate_dirs: HashSet<PathBuf> = crates.iter().map(|c| c.dir.clone()).collect();
    let mut out = vec![];
    'crates: for c in &crates {
        let lib = c.dir.join("src/lib.rs");
        let Ok(lib_text) = fs::read_to_string(&lib) else { continue };
        if lib_text.contains(&format!("mod {MOD}")) {
            continue;
        }
        let mut files = Vec::new();
        rust_files(&c.dir.join("src"), &crate_dirs, &mut files);
        let texts: Vec<(PathBuf, String)> = files
            .iter()
            .filter(|f| !is_shell(&f.display().to_string()))
            .filter_map(|f| Some((f.clone(), fs::read_to_string(f).ok()?)))
            .collect();
        let code = |t: &str| t.lines().filter(|l| !l.trim_start().starts_with("//")).collect::<Vec<_>>().join("\n");
        let md_files: Vec<&(PathBuf, String)> = texts.iter().filter(|(_, t)| code(t).contains("ManuallyDrop")).collect();
        if md_files.is_empty() || !md_files.iter().any(|(_, t)| code(t).contains("ptr::read(&*")) {
            continue;
        }
        for (_, t) in &md_files {
            let c = code(t);
            if ["as *const", "as *mut", "transmute", "union ", ".cast", "addr_of"].iter().any(|m| c.contains(m)) {
                continue 'crates;
            }
        }
        let originals: Vec<(PathBuf, String)> = md_files.iter().map(|(f, t)| (f.clone(), t.clone())).collect();
        let mut n_reads = 0;
        let mut ok = true;
        for (f, t) in &originals {
            let Some((nt, n)) = rewrite(t) else {
                ok = false;
                break;
            };
            n_reads += n;
            fs::write(f, nt).ok();
        }
        let lib_now = fs::read_to_string(&lib).unwrap_or_default();
        if ok {
            let at = header_end(&lib_now);
            let mut l = lib_now.clone();
            l.insert_str(at, &module());
            fs::write(&lib, l).ok();
            crate::kapat::ensure_rattle_feature(&c.dir.join("Cargo.toml"));
        }
        if !ok || (std::env::var("R2R_GERI_ALMA").is_err() && !checks_ok(root, &c.pkg)) {
            for (f, t) in &originals {
                fs::write(f, t).ok();
            }
            if originals.iter().all(|(f, _)| f != &lib) {
                fs::write(&lib, &lib_now).ok();
            }
            out.push(format!("{}: `ManuallyDrop` yuvası uygulanamadı (derlenmedi), dokunulmadı", c.name));
            continue;
        }
        out.push(format!(
            "{}: `ManuallyDrop` Rattle'da güvenli yuva ({} dosya, {n_reads} `ptr::read(&*..)` yuvadan çıkarma)",
            c.name,
            originals.len()
        ));
    }
    out
}

/// İçe aktarmayı ikiye ayırır, `ptr::read(&*e)`'leri makroya yönlendirir. Döner: (metin, okuma sayısı).
fn rewrite(text: &str) -> Option<(String, usize)> {
    let mut lines: Vec<String> = vec![];
    let mut imported = false;
    for line in text.lines() {
        let l = line.trim();
        if l == "use std::mem::ManuallyDrop;" || l == "use core::mem::ManuallyDrop;" || l == "use alloc::mem::ManuallyDrop;" {
            let indent: String = line.chars().take_while(|c| c.is_whitespace()).collect();
            lines.push(format!("{indent}#[cfg(not(feature = \"rattle\"))]"));
            lines.push(line.to_string());
            lines.push(format!("{indent}#[cfg(feature = \"rattle\")]"));
            lines.push(format!("{indent}use crate::{MOD}::ManuallyDrop;"));
            imported = true;
        } else {
            lines.push(line.to_string());
        }
    }
    let joined = lines.join("\n") + if text.ends_with('\n') { "\n" } else { "" };
    // Tam yolla (`core::mem::ManuallyDrop::new`) kullanım varsa içe aktarma yetmez: dokunma.
    let code: String = joined.lines().filter(|l| !l.trim_start().starts_with("//")).collect::<Vec<_>>().join("\n");
    if code.contains("mem::ManuallyDrop::") || code.contains("mem::ManuallyDrop<") {
        return None;
    }
    let has_md = code.contains("ManuallyDrop");
    if has_md && !imported && !code.contains(&format!("{MOD}::ManuallyDrop")) {
        // `ManuallyDrop` başka bir yoldan (glob, `super::*`) geliyorsa bu dosyada yalnız okumalar yönlenir.
    }
    let ast = syn::parse_file(&joined).ok()?;
    let mut v = Reads(vec![]);
    syn::visit::Visit::visit_file(&mut v, &ast);
    let starts = crate::ayikla::line_starts_pub(&joined);
    let mut edits: Vec<(usize, usize, String)> = v
        .0
        .iter()
        .filter_map(|(s, e, inner)| {
            Some((
                crate::ayikla::byte_at_pub(&joined, &starts, *s)?,
                crate::ayikla::byte_at_pub(&joined, &starts, *e)?,
                format!("__r2r_md_read!({inner})"),
            ))
        })
        .collect();
    let n = edits.len();
    edits.sort_by_key(|(a, _, _)| std::cmp::Reverse(*a));
    let mut t = joined;
    for (a, b, new) in &edits {
        t.replace_range(*a..*b, new);
    }
    Some((t, n))
}

/// `ptr::read(&*e)` çağrıları: (başlangıç, bitiş, e).
struct Reads(Vec<(proc_macro2::LineColumn, proc_macro2::LineColumn, String)>);

impl<'ast> syn::visit::Visit<'ast> for Reads {
    fn visit_expr_call(&mut self, c: &'ast syn::ExprCall) {
        if let syn::Expr::Path(p) = &*c.func
            && p.path.segments.len() >= 2
            && p.path.segments.last().is_some_and(|s| s.ident == "read")
            && p.path.segments[p.path.segments.len() - 2].ident == "ptr"
            && c.args.len() == 1
            && let syn::Expr::Reference(r) = &c.args[0]
            && r.mutability.is_none()
            && let syn::Expr::Unary(u) = &*r.expr
            && matches!(u.op, syn::UnOp::Deref(_))
        {
            let inner = quote::ToTokens::to_token_stream(&*u.expr).to_string();
            self.0.push((c.span().start(), c.span().end(), inner));
            return;
        }
        syn::visit::visit_expr_call(self, c);
    }
}

fn module() -> String {
    format!(
        "\n// rust2rattle: Rattle'da `ManuallyDrop` + `ptr::read` yerine güvenli yuva (aynı davranış: içerik kendiliğinden\n\
         // atılmaz; `ptr::read(&*x)` değeri yuvadan çıkarır). Rust'ta asıl `ManuallyDrop` ve `ptr::read`.\n\
         // Her Rust sürümünde (2015 dahil) aynı yol: `::__r2r_core`.\n\
         extern crate core as __r2r_core;\n\
         #[cfg(not(feature = \"rattle\"))]\n\
         macro_rules! __r2r_md_read {{\n    ($e:expr) => {{\n        ::__r2r_core::ptr::read(&*$e)\n    }};\n}}\n\
         #[cfg(feature = \"rattle\")]\n\
         macro_rules! __r2r_md_read {{\n    ($e:expr) => {{\n        crate::{MOD}::read_out(&mut $e)\n    }};\n}}\n\
         #[cfg(feature = \"rattle\")]\n#[doc(hidden)]\n#[allow(dead_code)]\npub(crate) mod {MOD} {{\n\
         \x20   use ::__r2r_core::ops::{{Deref, DerefMut}};\n\n\
         \x20   /// `core::mem::ManuallyDrop`'un güvenli karşılığı.\n\
         \x20   pub struct ManuallyDrop<T>(Option<T>);\n\n\
         \x20   impl<T> ManuallyDrop<T> {{\n\
         \x20       #[inline]\n        pub const fn new(value: T) -> ManuallyDrop<T> {{\n            ManuallyDrop(Some(value))\n        }}\n\n\
         \x20       #[inline]\n        pub fn into_inner(slot: ManuallyDrop<T>) -> T {{\n            let mut slot = slot;\n            read_out(&mut slot)\n        }}\n\n\
         \x20       #[inline]\n        pub unsafe fn take(slot: &mut ManuallyDrop<T>) -> T {{\n            read_out(slot)\n        }}\n\n\
         \x20       #[inline]\n        pub unsafe fn drop(slot: &mut ManuallyDrop<T>) {{\n            ::__r2r_core::mem::drop(slot.0.take());\n        }}\n\
         \x20   }}\n\n\
         \x20   impl<T> Drop for ManuallyDrop<T> {{\n        fn drop(&mut self) {{\n            if let Some(value) = self.0.take() {{\n                ::__r2r_core::mem::forget(value);\n            }}\n        }}\n    }}\n\n\
         \x20   impl<T> Deref for ManuallyDrop<T> {{\n        type Target = T;\n\n        fn deref(&self) -> &T {{\n            match &self.0 {{\n                Some(value) => value,\n                None => unreachable!(),\n            }}\n        }}\n    }}\n\n\
         \x20   impl<T> DerefMut for ManuallyDrop<T> {{\n        fn deref_mut(&mut self) -> &mut T {{\n            match &mut self.0 {{\n                Some(value) => value,\n                None => unreachable!(),\n            }}\n        }}\n    }}\n\n\
         \x20   impl<T: Clone> Clone for ManuallyDrop<T> {{\n        fn clone(&self) -> Self {{\n            ManuallyDrop(self.0.clone())\n        }}\n    }}\n\n\
         \x20   /// `ptr::read(&*x)`: değer yuvadan çıkar (yuva bir daha okunmaz; asıl kodda da öyle).\n\
         \x20   #[inline]\n    pub fn read_out<T>(slot: &mut ManuallyDrop<T>) -> T {{\n        match slot.0.take() {{\n            Some(value) => value,\n            None => unreachable!(),\n        }}\n    }}\n\
         }}\n\n"
    )
}

fn header_end(t: &str) -> usize {
    let Ok(f) = syn::parse_file(t) else { return 0 };
    let last = f.attrs.iter().map(|a| a.span().end().line).max().unwrap_or(0);
    t.split_inclusive('\n').take(last).map(str::len).sum()
}

fn checks_ok(root: &Path, pkg: &str) -> bool {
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
