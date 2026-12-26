//! rand_chacha'nın çekirdeği (`guts.rs`) hesabı ppv-lite86'nın işlemciye göre seçilen vektör türleriyle, bir `Machine`
//! trait'i üzerinden yazar. Rattle bu trait'in kendine dönen ilişkili tiplerini (`type u32x4: u32x4<Self>`) almıyor.
//! Rattle derlemesinde aynı ChaCha hesabı düz `u32`'lerle yapılır; üretilen sayılar aynıdır. ppv-lite86 orada gerekmez.

use crate::dilim::Texts;
use crate::sargi::start_of;
use crate::soyut::{Edit, apply, each_crate, toks, words};
use std::collections::HashSet;
use std::fs;
use std::path::Path;
use syn::spanned::Spanned;

const OFF: &str = "#[cfg(not(feature = \"rattle\"))]";

/// Çekirdeğin tanındığı parçalar: biri bile değişmişse hesap aynı olmayabilir, dokunulmaz.
const MARKS: [&str; 9] = [
    "pub struct ChaCha {\n    pub(crate) b: vec128_storage,\n    pub(crate) c: vec128_storage,\n    pub(crate) d: vec128_storage,\n}",
    "x.d = (x.d ^ x.a).rotate_each_word_right16();",
    "x.b = (x.b ^ x.c).rotate_each_word_right20();",
    "x.d = (x.d ^ x.a).rotate_each_word_right24();",
    "x.b = (x.b ^ x.c).rotate_each_word_right25();",
    "x = undiagonalize(round(diagonalize(x)));",
    "let k = m.vec([0x6170_7865, 0x3320_646e, 0x7962_2d32, 0x6b20_6574]);",
    "state.d = add_pos(m, sd.to_lanes()[0], 4).into();",
    "fn init_chacha(key: &[u8; 32], nonce: &[u8]) -> ChaCha {",
];

pub(crate) fn run(root: &Path) -> Vec<String> {
    each_crate(root, |before: &Texts, li, attempt| {
        before.iter().find(|(f, t)| f.ends_with("src/guts.rs") && MARKS.iter().all(|m| t.contains(m)))?;
        let text = &before[li].1;
        let ast = syn::parse_file(text).ok()?;
        let m = ast.items.iter().find_map(|i| match i {
            syn::Item::Mod(m) if m.ident == "guts" && m.content.is_none() && matches!(m.vis, syn::Visibility::Inherited) && !toks(m).contains("rattle") => Some(m),
            _ => None,
        })?;
        let (at, end) = (start_of(&m.attrs, m.span()), m.span().byte_range().end);
        let mut texts = before.clone();
        texts[li].1 = apply(text, vec![(at..at, format!("{OFF}\n")), (end..end, format!("\n{SCALAR}"))]);
        for (_, t) in &mut texts {
            let edits = unused_counters(t);
            *t = apply(t, edits);
        }
        Some(if attempt(&texts) {
            Ok("ChaCha çekirdeği Rattle'da vektör türleri yerine düz `u32`'lerle (üretilen sayılar aynı)".into())
        } else {
            Err("ChaCha çekirdeği düz `u32`'lerle yazılamadı")
        })
    })
}

/// `for _ in 0..16` → `0..16u32`: sayacın değeri hiç kullanılmaz, tur sayısı aynıdır. İşaretli aralıkta dönen `for`,
/// başka crate'in yıkımlı genel türü (rand_core'un `BlockRng`'si) canlıyken Rattle'da denetimden geçmeyen bir kanıt üretiyor.
fn unused_counters(text: &str) -> Vec<Edit> {
    struct V(Vec<Edit>);
    impl<'a> syn::visit::Visit<'a> for V {
        fn visit_expr_for_loop(&mut self, f: &'a syn::ExprForLoop) {
            let plain = |e: &Option<Box<syn::Expr>>| match e.as_deref() {
                Some(syn::Expr::Lit(syn::ExprLit { lit: syn::Lit::Int(n), .. })) if n.suffix().is_empty() && n.base10_parse::<u32>().is_ok_and(|n| n < u32::MAX) => {
                    Some(n.span().byte_range().end)
                }
                _ => None,
            };
            if let (syn::Pat::Wild(_), syn::Expr::Range(r)) = (&*f.pat, &*f.expr)
                && let (Some(_), Some(end)) = (plain(&r.start), plain(&r.end))
            {
                self.0.push((end..end, "u32".into()));
            }
            syn::visit::visit_expr_for_loop(self, f);
        }
    }
    let mut v = V(vec![]);
    if let Ok(ast) = syn::parse_file(text) {
        syn::visit::Visit::visit_file(&mut v, &ast);
    }
    v.0
}

/// Kütüphane yalnız Rattle'da kapalı modül dosyalarında mı anılıyor? Öyleyse Rattle derlemesi ona bağlanmaz.
pub(crate) fn only_in_closed_modules(dir: &Path, key: &str) -> bool {
    let src = dir.join("src");
    let (mut open, mut all) = (vec![], vec![]);
    crate::rust_files(&src, &HashSet::new(), &mut open);
    crate::rust_files_all(&src, &HashSet::new(), &mut all);
    let named = |fs_: &[std::path::PathBuf]| fs_.iter().any(|f| fs::read_to_string(f).is_ok_and(|t| words(&t).any(|w| w == key)));
    named(&all) && !named(&open)
}

const SCALAR: &str = r#"/// rust2rattle: ChaCha çekirdeği düz `u32`'lerle; dört blok sırayla üretilir, sonuç vektörlü sürümle aynıdır.
#[cfg(feature = "rattle")]
mod guts {
    #[derive(Clone, PartialEq, Eq)]
    pub struct ChaCha {
        b: [u32; 4],
        c: [u32; 4],
        d: [u32; 4],
    }

    fn quarter(x: &mut [u32; 16], a: usize, b: usize, c: usize, d: usize) {
        x[a] = x[a].wrapping_add(x[b]);
        x[d] = (x[d] ^ x[a]).rotate_left(16);
        x[c] = x[c].wrapping_add(x[d]);
        x[b] = (x[b] ^ x[c]).rotate_left(12);
        x[a] = x[a].wrapping_add(x[b]);
        x[d] = (x[d] ^ x[a]).rotate_left(8);
        x[c] = x[c].wrapping_add(x[d]);
        x[b] = (x[b] ^ x[c]).rotate_left(7);
    }

    fn read_u32le(xs: &[u8]) -> u32 {
        assert_eq!(xs.len(), 4);
        u32::from(xs[0]) | (u32::from(xs[1]) << 8) | (u32::from(xs[2]) << 16) | (u32::from(xs[3]) << 24)
    }

    impl ChaCha {
        pub fn new(key: &[u8; 32], nonce: &[u8]) -> Self {
            let first = if nonce.len() == 12 { read_u32le(&nonce[0..4]) } else { 0 };
            let d = [0, first, read_u32le(&nonce[nonce.len() - 8..nonce.len() - 4]), read_u32le(&nonce[nonce.len() - 4..])];
            let word = |i: usize| read_u32le(&key[i * 4..i * 4 + 4]);
            ChaCha { b: [word(0), word(1), word(2), word(3)], c: [word(4), word(5), word(6), word(7)], d }
        }

        /// Produce 4 blocks of output, advancing the state
        pub fn refill4(&mut self, drounds: u32, out: &mut [u32; 64]) {
            let (b, c) = (self.b, self.c);
            for block in 0..4usize {
                let d = self.d;
                let start = [
                    0x6170_7865, 0x3320_646e, 0x7962_2d32, 0x6b20_6574, b[0], b[1], b[2], b[3], c[0], c[1], c[2], c[3], d[0], d[1], d[2], d[3],
                ];
                let mut x: [u32; 16] = start;
                for _ in 0..drounds {
                    quarter(&mut x, 0, 4, 8, 12);
                    quarter(&mut x, 1, 5, 9, 13);
                    quarter(&mut x, 2, 6, 10, 14);
                    quarter(&mut x, 3, 7, 11, 15);
                    quarter(&mut x, 0, 5, 10, 15);
                    quarter(&mut x, 1, 6, 11, 12);
                    quarter(&mut x, 2, 7, 8, 13);
                    quarter(&mut x, 3, 4, 9, 14);
                }
                for i in 0..16usize {
                    out[block * 16 + i] = x[i].wrapping_add(start[i]);
                }
                let next = self.get_block_pos().wrapping_add(1);
                self.set_block_pos(next);
            }
        }

        pub fn set_block_pos(&mut self, value: u64) {
            self.d[1] = (value >> 32) as u32;
            self.d[0] = value as u32;
        }

        pub fn get_block_pos(&self) -> u64 {
            (u64::from(self.d[1]) << 32) | u64::from(self.d[0])
        }

        pub fn set_nonce(&mut self, value: u64) {
            self.d[3] = (value >> 32) as u32;
            self.d[2] = value as u32;
        }

        pub fn get_nonce(&self) -> u64 {
            (u64::from(self.d[3]) << 32) | u64::from(self.d[2])
        }

        pub fn get_seed(&self) -> [u8; 32] {
            let mut key = [0u8; 32];
            for i in 0..4usize {
                key[i * 4..i * 4 + 4].copy_from_slice(&self.b[i].to_le_bytes());
                key[16 + i * 4..16 + i * 4 + 4].copy_from_slice(&self.c[i].to_le_bytes());
            }
            key
        }
    }
}"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counters_nobody_reads_become_unsigned() {
        let t = "fn f() { for _ in 0..16 { for _ in 7..=9 {} } for i in 0..4 { g(i) } for _ in 0..n {} for _ in 0..3u8 {} for _ in -1..2 {} }";
        assert_eq!(apply(t, unused_counters(t)), t.replace("0..16", "0..16u32").replace("7..=9", "7..=9u32"));
    }

    #[test]
    fn a_library_named_only_in_a_closed_module_is_not_linked() {
        let dir = std::env::temp_dir().join(format!("r2r_vektorsuz_{}", std::process::id()));
        fs::create_dir_all(dir.join("src")).unwrap();
        fs::write(dir.join("src/guts.rs"), "use ppv_lite86::Machine;").unwrap();
        fs::write(dir.join("src/lib.rs"), format!("{OFF}\nmod guts;\n")).unwrap();
        assert!(only_in_closed_modules(&dir, "ppv_lite86"));
        assert!(!only_in_closed_modules(&dir, "rand_core"));
        fs::write(dir.join("src/lib.rs"), "mod guts;\n").unwrap();
        assert!(!only_in_closed_modules(&dir, "ppv_lite86"));
        fs::remove_dir_all(&dir).unwrap();
    }
}
