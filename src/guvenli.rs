//! Ham işaretçiye gerek duymayan `unsafe` kodun Rattle derlemesindeki güvenli karşılığı. Rattle'ın kanıtı güvenli kodu
//! kendi yapar, `unsafe`'te elle kanıt (proofs/) ister; bu yerler kalkınca crate kanıtlı hedef alır.
//!
//! - `unreachable_unchecked()` → Rattle'da `unreachable!()`: ulaşılırsa tanımsız davranış yerine durur.
//! - Bilinen gövdeler (`KNOWN`): kaynakta metin birebir aynıysa değişir, değilse dokunulmaz. Rust'ta kod olduğu gibi kalır;
//!   tek istisna, komut sayısı değişmeyen `skip_to_escape`.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use syn::visit::Visit;

struct Known {
    krate: &'static str,
    /// Boşsa bütün dosyalar.
    file: &'static str,
    what: &'static str,
    /// (eski, yeni) çiftleri: her eskisi geçmeli, geçtiği her yer değişir.
    swaps: &'static [(&'static str, &'static str)],
}

const KNOWN: [Known; 7] = [
    Known {
        krate: "winnow",
        file: "",
        what: "denetimsiz dilim yöntemi Rattle'da kapalı (crate içinde çağıranı yok)",
        swaps: &[(" unsafe fn next_slice_unchecked(", " #[cfg(not(feature = \"rattle\"))] unsafe fn next_slice_unchecked("), (" unsafe fn peek_slice_unchecked(", " #[cfg(not(feature = \"rattle\"))] unsafe fn peek_slice_unchecked(")],
    },
    Known {
        krate: "winnow",
        file: "src/stream/mod.rs",
        what: "`Bytes` ve `BStr` Rattle'da kapalı: dilimi kendi tipine `transmute` ile çeviriyorlar",
        swaps: &[
            ("mod bstr;", "#[cfg(not(feature = \"rattle\"))]\nmod bstr;"),
            ("mod bytes;", "#[cfg(not(feature = \"rattle\"))]\nmod bytes;"),
            ("pub use bstr::BStr;", "#[cfg(not(feature = \"rattle\"))]\npub use bstr::BStr;"),
            ("pub use bytes::Bytes;", "#[cfg(not(feature = \"rattle\"))]\npub use bytes::Bytes;"),
        ],
    },
    Known {
        krate: "winnow",
        file: "src/lib.rs",
        what: "`Bytes` ve `BStr`'ın dışa açılışı Rattle'da kapalı",
        swaps: &[
            ("pub use stream::BStr;", "#[cfg(not(feature = \"rattle\"))]\npub use stream::BStr;"),
            ("pub use stream::Bytes;", "#[cfg(not(feature = \"rattle\"))]\npub use stream::Bytes;"),
        ],
    },
    Known {
        krate: "zmij",
        file: "src/lib.rs",
        what: "ondalık sayı yazımı Rattle'da ham işaretçisiz (hesap aynı)",
        swaps: &[
            ("        let m = unsafe { *POW10_MINOR.as_ptr().add(((i + 10) % STRIDE) as usize) };", "        let m = POW10_MINOR[((i + 10) % STRIDE) as usize];"),
            ("        let h = unsafe { *POW10_MAJOR.as_ptr().add(((i + 10) / STRIDE) as usize) };", "        let h = POW10_MAJOR[((i + 10) / STRIDE) as usize];"),
            ("((unsafe { *POW10_FIXUPS.as_ptr().add((i >> 5) as usize) } >> (i & 31)) & 1)", "((POW10_FIXUPS[(i >> 5) as usize] >> (i & 31)) & 1)"),
            ("    #[inline]\n    unsafe fn get_unchecked(&self, dec_exp: i32) -> uint128 {", "    #[cfg(not(feature = \"rattle\"))]\n    #[inline]\n    fn at(&self, dec_exp: i32) -> uint128 {\n        unsafe { self.get_unchecked(dec_exp) }\n    }\n\n    #[cfg(feature = \"rattle\")]\n    #[inline]\n    fn at(&self, dec_exp: i32) -> uint128 {\n        let i = dec_exp + 293;\n        if Self::COMPRESS {\n            return Self::compute(i as u32);\n        }\n        let i = i as usize;\n        if Self::SPLIT_TABLES {\n            uint128 { hi: self.data[Self::NUM_POW10S - i - 1], lo: self.data[Self::NUM_POW10S * 2 - i - 1] }\n        } else {\n            uint128 { hi: self.data[i * 2], lo: self.data[i * 2 + 1] }\n        }\n    }\n\n    #[cfg(not(feature = \"rattle\"))]\n    #[inline]\n    unsafe fn get_unchecked(&self, dec_exp: i32) -> uint128 {"),
            ("unsafe { d.pow10_significands.get_unchecked(-dec_exp - 1) }", "d.pow10_significands.at(-dec_exp - 1)"),
            ("        unsafe { self.get_unchecked(dec_exp) }\n    }\n}", "        self.at(dec_exp)\n    }\n}"),
            ("    unsafe fn get_entry(", "    #[cfg(not(feature = \"rattle\"))]\n    unsafe fn get_entry("),
            ("unsafe fn digits2(", "#[cfg(not(feature = \"rattle\"))]\nunsafe fn digits2("),
            ("unsafe fn write_exp_float_simd_32(", "#[cfg(not(feature = \"rattle\"))]\nunsafe fn write_exp_float_simd_32("),
            ("    unsafe fn write_exp_float_simd(", "    #[cfg(not(feature = \"rattle\"))]\n    unsafe fn write_exp_float_simd("),
            ("        *unsafe {\n            d.exp_shifts\n                .data\n                .get_unchecked((bin_exp + i64::from(f64::EXP_OFFSET)) as usize)\n        }\n", "        let at = (bin_exp + i64::from(f64::EXP_OFFSET)) as usize;\n        #[cfg(not(feature = \"rattle\"))]\n        {\n            *unsafe { d.exp_shifts.data.get_unchecked(at) }\n        }\n        #[cfg(feature = \"rattle\")]\n        {\n            d.exp_shifts.data[at]\n        }\n"),
            ("    #[cfg(not(miri))]\n    #[allow(unused_unsafe)]\n    unsafe {\n        // Force 32-bit", "    #[cfg(all(not(miri), not(feature = \"rattle\")))]\n    #[allow(unused_unsafe)]\n    unsafe {\n        // Force 32-bit"),
            ("unsafe fn write<Float>(value: Float, mut buffer: *mut u8) -> *mut u8\n", "#[cfg(not(feature = \"rattle\"))]\nunsafe fn write<Float>(value: Float, mut buffer: *mut u8) -> *mut u8\n"),
            ("    bytes: [MaybeUninit<u8>; BUFFER_SIZE],\n", "    #[cfg(not(feature = \"rattle\"))]\n    bytes: [MaybeUninit<u8>; BUFFER_SIZE],\n    #[cfg(feature = \"rattle\")]\n    bytes: [u8; WIDE],\n"),
            ("        let bytes = [MaybeUninit::<u8>::uninit(); BUFFER_SIZE];\n", "        #[cfg(not(feature = \"rattle\"))]\n        let bytes = [MaybeUninit::<u8>::uninit(); BUFFER_SIZE];\n        #[cfg(feature = \"rattle\")]\n        let bytes = [0; WIDE];\n"),
            ("        unsafe {\n            let end = f.write", "        #[cfg(feature = \"rattle\")]\n        {\n            let len = f.write_to_zmij_buffer(&mut self.bytes);\n            match str::from_utf8(&self.bytes[..len]) {\n                Ok(text) => text,\n                Err(_) => unreachable!(),\n            }\n        }\n        #[cfg(not(feature = \"rattle\"))]\n        unsafe {\n            let end = f.write"),
            ("        unsafe fn write_to_zmij_buffer(self, buffer: *mut u8) -> *mut u8;", "        #[cfg(not(feature = \"rattle\"))]\n        unsafe fn write_to_zmij_buffer(self, buffer: *mut u8) -> *mut u8;\n        #[cfg(feature = \"rattle\")]\n        fn write_to_zmij_buffer(self, buffer: &mut [u8; crate::WIDE]) -> usize;"),
            ("        unsafe fn write_to_zmij_buffer(self, buffer: *mut u8) -> *mut u8 {", "        #[cfg(feature = \"rattle\")]\n        fn write_to_zmij_buffer(self, buffer: &mut [u8; crate::WIDE]) -> usize {\n            crate::write(self, buffer)\n        }\n\n        #[cfg(not(feature = \"rattle\"))]\n        unsafe fn write_to_zmij_buffer(self, buffer: *mut u8) -> *mut u8 {"),
            ("/// Safe API for formatting floating point numbers to text.\n", concat!(include_str!("guvenli/zmij_yaz.rs"), "/// Safe API for formatting floating point numbers to text.\n")),
        ],
    },
    Known {
        krate: "serde_json",
        file: "src/ser.rs",
        what: "`format_escaped_str_contents`: Rattle'da parçalar eldeki metinden kesilir, UTF-8 yeniden denetlenmez",
        swaps: &[
            ("    let mut bytes = value.as_bytes();\n", "    let mut bytes = value.as_bytes();\n    #[cfg(feature = \"rattle\")]\n    let mut text = value;\n"),
            (
                "        let string_run = unsafe { str::from_utf8_unchecked(string_run) };\n",
                "        #[cfg(not(feature = \"rattle\"))]\n        let string_run = unsafe { str::from_utf8_unchecked(string_run) };\n        #[cfg(feature = \"rattle\")]\n        let string_run = {\n            let (run, after) = text.split_at(string_run.len());\n            text = &after[1..];\n            run\n        };\n",
            ),
            (
                "    let string_run = unsafe { str::from_utf8_unchecked(bytes) };\n    if",
                "    #[cfg(not(feature = \"rattle\"))]\n    let string_run = unsafe { str::from_utf8_unchecked(bytes) };\n    #[cfg(feature = \"rattle\")]\n    let string_run = text;\n    if",
            ),
        ],
    },
    Known {
        krate: "serde_json",
        file: "src/read.rs",
        what: "`skip_to_escape`: işaretçi farkı yerine parça sırası",
        swaps: &[
            ("for chunk in rest.chunks_exact(STEP) {", "for (at, chunk) in rest.chunks_exact(STEP).enumerate() {"),
            (
                "// SAFETY: chunk is in-bounds for slice\n                self.index = unsafe { chunk.as_ptr().offset_from(self.slice.as_ptr()) } as usize\n                    + masked.trailing_zeros() as usize / 8;",
                "self.index += at * STEP + masked.trailing_zeros() as usize / 8;",
            ),
        ],
    },
    Known {
        krate: "serde_json",
        file: "src/read.rs",
        what: "`push_wtf8_codepoint`: Rattle'da baytlar `push` ile",
        swaps: &[(
            "#[inline]\nfn push_wtf8_codepoint(n: u32, scratch: &mut Vec<u8>) {",
            "#[cfg(feature = \"rattle\")]\n#[inline]\nfn push_wtf8_codepoint(n: u32, scratch: &mut Vec<u8>) {\n    let last = (n & 0b0011_1111) as u8 | 0b1000_0000;\n    let next = |shift: u32| ((n >> shift) & 0b0011_1111) as u8 | 0b1000_0000;\n    match n {\n        0..=0x7F => scratch.push(n as u8),\n        0x80..=0x7FF => {\n            scratch.push((n >> 6) as u8 | 0b1100_0000);\n            scratch.push(last);\n        }\n        0x800..=0xFFFF => {\n            scratch.push((n >> 12) as u8 | 0b1110_0000);\n            scratch.push(next(6));\n            scratch.push(last);\n        }\n        0x1_0000..=0x10_FFFF => {\n            scratch.push((n >> 18) as u8 | 0b1111_0000);\n            scratch.push(next(12));\n            scratch.push(next(6));\n            scratch.push(last);\n        }\n        0x11_0000.. => unreachable!(),\n    }\n}\n\n#[cfg(not(feature = \"rattle\"))]\n#[inline]\nfn push_wtf8_codepoint(n: u32, scratch: &mut Vec<u8>) {",
        )],
    },
];

pub(crate) fn run(root: &Path) -> Vec<String> {
    let mut crates = Vec::new();
    crate::find_crates(root, &mut crates);
    let dirs: HashSet<PathBuf> = crates.iter().map(|c| c.dir.clone()).collect();
    let mut out = vec![];
    for c in &crates {
        let mut files = Vec::new();
        crate::rust_files(&c.dir.join("src"), &dirs, &mut files);
        let mut touched = false;
        for f in files.iter().filter(|f| !crate::is_shell(&f.display().to_string())) {
            let Ok(old) = fs::read_to_string(f) else { continue };
            let (mut new, n) = unreachable(&old);
            let name = f.strip_prefix(&c.dir).unwrap_or(f);
            let mut notes = vec![];
            if n > 0 {
                notes.push(format!("{n} `unreachable_unchecked` Rattle'da denetimli"));
            }
            for k in KNOWN.iter().filter(|k| k.krate == c.name && (k.file.is_empty() || name == Path::new(k.file))) {
                if k.swaps.iter().all(|(a, _)| new.contains(a)) {
                    for (a, b) in k.swaps {
                        new = new.replace(a, b);
                    }
                    notes.push(k.what.to_string());
                }
            }
            if new != old && fs::write(f, new).is_ok() {
                touched = true;
                out.extend(notes.into_iter().map(|t| format!("{} {}: {t}", c.name, name.display())));
            }
        }
        if touched {
            crate::kapat::ensure_rattle_feature(&c.dir.join("Cargo.toml"));
        }
    }
    out
}

fn unreachable(text: &str) -> (String, usize) {
    let (mut new, mut n) = (text.to_string(), 0);
    for p in ["core::hint::", "std::hint::", "hint::", ""] {
        let from = format!("unsafe {{ {p}unreachable_unchecked() }}");
        let to = format!(
            "{{ #[cfg(not(feature = \"rattle\"))] {{ unsafe {{ {p}unreachable_unchecked () }} }} #[cfg(feature = \"rattle\")] {{ unreachable!() }} }}"
        );
        n += new.matches(&from).count();
        new = new.replace(&from, &to);
    }
    (new, n)
}

/// Kendisi `unsafe` istemeyen argüman: yol, alan, başvuru, dilim. `*x` ve çağrı içerenler sayılmaz.
fn plain(e: &syn::Expr) -> bool {
    match e {
        syn::Expr::Path(_) | syn::Expr::Lit(_) => true,
        syn::Expr::Field(f) => plain(&f.base),
        syn::Expr::Reference(r) => plain(&r.expr),
        syn::Expr::Index(i) => plain(&i.expr) && plain(&i.index),
        syn::Expr::Range(r) => r.start.iter().chain(&r.end).all(|e| plain(e)),
        _ => false,
    }
}

/// `#[cfg(..)]` Rattle derlemesinde kesin kapalı mı.
fn off(attrs: &[syn::Attribute], on: &[String]) -> bool {
    attrs.iter().filter(|a| a.path().is_ident("cfg")).any(|a| {
        a.parse_args::<syn::Meta>().is_ok_and(|m| crate::cfg_value(&m, on) == Some(false))
    })
}

/// `on`: Rattle derlemesinde açık özellikler. Crate'in o derlemeye giren dosyalarında elle kanıt isteyen `unsafe` var mı.
pub(crate) fn crate_needs_proof(files: &[PathBuf], on: &[String]) -> bool {
    let texts: Vec<(&PathBuf, String)> = files.iter().filter_map(|f| Some((f, fs::read_to_string(f).ok()?))).collect();
    // Kapalı `mod x;`'in dosyası ya da klasörü (zmij'in x86 komutları).
    let mut closed: Vec<PathBuf> = vec![];
    for (f, t) in &texts {
        let Ok(ast) = syn::parse_file(t) else { continue };
        let dir = f.parent().unwrap_or(Path::new("."));
        let stem = f.file_stem().and_then(|s| s.to_str()).unwrap_or("");
        let base = if matches!(stem, "lib" | "main" | "mod") { dir.to_path_buf() } else { dir.join(stem) };
        for i in &ast.items {
            if let syn::Item::Mod(m) = i
                && m.content.is_none()
                && off(&m.attrs, on)
                && !m.attrs.iter().any(|a| a.path().is_ident("path"))
            {
                closed.push(base.join(format!("{}.rs", m.ident)));
                closed.push(base.join(m.ident.to_string()));
            }
        }
    }
    texts.iter().any(|(f, t)| !closed.iter().any(|c| *f == c || f.starts_with(c)) && needs_proof(t, on))
}

/// Rattle derlemesinde açık kalan ve elle kanıt isteyen `unsafe` var mı. `cfg` ile Rattle'da kapalı kod ve yalnız
/// denetimli UTF-8 yardımcısını çağıran blok sayılmaz.
fn needs_proof(text: &str, on: &[String]) -> bool {
    struct V<'o>(bool, &'o [String]);
    impl<'a> Visit<'a> for V<'_> {
        fn visit_item(&mut self, i: &'a syn::Item) {
            let attrs = match i {
                syn::Item::Fn(x) => &x.attrs,
                syn::Item::Impl(x) => &x.attrs,
                syn::Item::Mod(x) => &x.attrs,
                syn::Item::Trait(x) => &x.attrs,
                syn::Item::Macro(x) => &x.attrs,
                syn::Item::Const(x) => &x.attrs,
                syn::Item::Static(x) => &x.attrs,
                _ => return syn::visit::visit_item(self, i),
            };
            if !off(attrs, self.1) {
                syn::visit::visit_item(self, i);
            }
        }
        fn visit_impl_item_fn(&mut self, i: &'a syn::ImplItemFn) {
            if !off(&i.attrs, self.1) {
                syn::visit::visit_impl_item_fn(self, i);
            }
        }
        fn visit_trait_item_fn(&mut self, i: &'a syn::TraitItemFn) {
            if !off(&i.attrs, self.1) {
                syn::visit::visit_trait_item_fn(self, i);
            }
        }
        fn visit_local(&mut self, i: &'a syn::Local) {
            if !off(&i.attrs, self.1) {
                syn::visit::visit_local(self, i);
            }
        }
        fn visit_field_value(&mut self, i: &'a syn::FieldValue) {
            if !off(&i.attrs, self.1) {
                syn::visit::visit_field_value(self, i);
            }
        }
        fn visit_stmt_macro(&mut self, i: &'a syn::StmtMacro) {
            if !off(&i.attrs, self.1) {
                syn::visit::visit_stmt_macro(self, i);
            }
        }
        fn visit_expr_block(&mut self, i: &'a syn::ExprBlock) {
            if !off(&i.attrs, self.1) {
                syn::visit::visit_expr_block(self, i);
            }
        }
        fn visit_item_impl(&mut self, i: &'a syn::ItemImpl) {
            self.0 |= i.unsafety.is_some();
            syn::visit::visit_item_impl(self, i);
        }
        fn visit_signature(&mut self, s: &'a syn::Signature) {
            self.0 |= s.unsafety.is_some();
            syn::visit::visit_signature(self, s);
        }
        fn visit_expr_unsafe(&mut self, e: &'a syn::ExprUnsafe) {
            if off(&e.attrs, self.1) {
                return;
            }
            let checked = match e.block.stmts.as_slice() {
                [syn::Stmt::Expr(syn::Expr::Call(c), None)] => {
                    matches!(&*c.func, syn::Expr::Path(p) if p.path.segments.iter().any(|s| s.ident == crate::ayikla::MOD)) && c.args.iter().all(plain)
                }
                _ => false,
            };
            self.0 |= !checked;
            syn::visit::visit_expr_unsafe(self, e);
        }
        fn visit_macro(&mut self, m: &'a syn::Macro) {
            // Makronun içi çözümlenmez: `unsafe` geçiyorsa sayılır.
            fn has(ts: proc_macro2::TokenStream) -> bool {
                ts.into_iter().any(|t| match t {
                    proc_macro2::TokenTree::Ident(i) => i == "unsafe",
                    proc_macro2::TokenTree::Group(g) => has(g.stream()),
                    _ => false,
                })
            }
            self.0 |= has(m.tokens.clone());
        }
    }
    let Ok(ast) = syn::parse_file(text) else { return text.contains("unsafe") };
    // `#![cfg(..)]` ile kapalı dosya.
    if off(&ast.attrs, on) {
        return false;
    }
    let mut v = V(false, on);
    v.visit_file(&ast);
    v.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unchecked_becomes_checked_only_in_rattle() {
        let (t, n) = unreachable("fn f(x: u8) -> u8 { match x { 0 => 1, _ => unsafe { hint::unreachable_unchecked() }, } }");
        assert_eq!(n, 1);
        assert!(syn::parse_file(&t).is_ok(), "{t}");
        assert!(!needs_proof(&t, &[]), "{t}");
    }

    #[test]
    fn what_still_needs_a_proof() {
        assert!(needs_proof("fn f(p: *const u8) -> u8 { unsafe { *p } }", &[]));
        assert!(needs_proof("unsafe impl Send for A {}", &[]));
        let gated = "fn f() { #[cfg(feature = \"unsafe\")] unsafe { x() } }";
        assert!(!needs_proof(gated, &[]) && needs_proof(gated, &["unsafe".to_string()]));
        assert!(needs_proof("macro_rules! m { () => { unsafe { x() } } }", &[]));
        assert!(!needs_proof("#[cfg(not(feature = \"rattle\"))] unsafe fn f() {} fn g() {}", &[]));
        assert!(needs_proof("#[cfg(feature = \"rattle\")] unsafe fn f() {}", &[]));
        assert!(!needs_proof("fn f(b: &[u8]) -> &str { unsafe { crate::__r2r_utf8::str_(b) } }", &[]));
        assert!(needs_proof("fn f(b: *const [u8]) -> &str { unsafe { crate::__r2r_utf8::str_(&*b); } }", &[]));
        // Argümanı da `unsafe` isteyen çağrı güvenli sayılmaz.
        assert!(needs_proof("fn f(b: *const [u8]) -> &str { unsafe { crate::__r2r_utf8::str_(&*b) } }", &[]));
        assert!(!needs_proof("// unsafe {\nfn f() {}", &[]));
    }
}
