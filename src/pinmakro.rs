//! pin-project-lite'ın makrosu: `Pin<&mut Self>`'ten alanlara `unsafe` ile iner. Rattle'da sabitleme dilin parçasıdır
//! (`pin f: T` alanı, `&pin mut T`), bu yüzden makronun Rattle ikizi aynı şeyi güvenli yazar: `#[pin]` alan `pin` olur,
//! `project` bir kalıpla açılır, `Unpin` ve yıkıcı dilin kendi biçimindedir. İkizler `sablon/pin_ikiz.rs`'te durur; makroyu
//! çağıran kod değişmez. Şablon makronun iç çağrılarına bağlı olduğu için yalnız iç makroları birebir tanıdığı sürüme takılır.

use crate::dilim::Texts;
use crate::sargi::start_of;
use crate::soyut::{Edit, apply, each_crate, toks};
use std::collections::HashMap;
use syn::spanned::Spanned;

const ON: &str = "#[cfg(all(feature = \"rattle\", not(r2r_rustc)))]";
const OFF: &str = "#[cfg(any(not(feature = \"rattle\"), r2r_rustc))]";
const TWINS: &str = include_str!("sablon/pin_ikiz.rs");
const TESTS: &str = include_str!("sablon/pin_sinama.rs");
/// Tanınan iç makroların özeti (0.2.19).
const KNOWN: &[u64] = &[0x5b6c_c8cf_3c3e_95db];

/// Rattle'da makronun açtığı kodun andığı adlar.
const PRIVATE: &str = r#"
#[doc(hidden)]
#[allow(missing_debug_implementations)]
pub mod __private {
    #[doc(hidden)]
    pub use core::{
        marker::{PhantomData, PhantomPinned, Unpin},
        ops::Drop,
        pin::Pin,
        ptr,
    };
}
"#;

pub(crate) fn run(root: &std::path::Path) -> Vec<String> {
    each_crate(root, |before: &Texts, lib, attempt| {
        let t = &before[lib].1;
        let f = syn::parse_file(t).ok()?;
        if done(t) || !macros(&f).contains_key("__pin_project_reconstruct") {
            return None;
        }
        if !KNOWN.contains(&digest(&f)) {
            return Some(Err("pin_project makrosunun bu sürümü tanınmıyor"));
        }
        let mut texts = before.clone();
        crate::soyut::proof_feature(before, lib)?;
        texts[lib].1 = port(t, &f)?;
        Some(if attempt(&texts) {
            Ok("pin_project makrosu Rattle'da dilin kendi `pin` alanlarını kullanıyor, `unsafe`'siz".into())
        } else {
            Err("pin_project makrosu çevrilemedi")
        })
    })
}

/// İkizleri takılmış crate: öbür kurallar özgün makrolara dokunmasın.
pub(crate) fn done(text: &str) -> bool {
    text.contains("macro_rules! __pin_project_set_field")
}

fn macros(f: &syn::File) -> HashMap<String, &syn::ItemMacro> {
    f.items.iter().filter_map(|i| if let syn::Item::Macro(m) = i { Some((m.ident.as_ref()?.to_string(), m)) } else { None }).collect()
}

/// Bütün iç makroların parçalarından FNV-1a özeti (boşluk ve yorum sayılmaz).
fn digest(f: &syn::File) -> u64 {
    let mut all: Vec<String> = macros(f).into_iter().filter(|(n, _)| n.contains("pin_project")).map(|(n, m)| format!("{n} {}", toks(&m.mac.tokens))).collect();
    all.sort();
    all.concat().bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
}

fn port(t: &str, f: &syn::File) -> Option<String> {
    let twins = syn::parse_file(TWINS).ok()?;
    let old = macros(f);
    let mut out: Vec<Edit> = vec![];
    let mut new = String::new();
    for i in &twins.items {
        let syn::Item::Macro(m) = i else { return None };
        if let Some(o) = old.get(&m.ident.as_ref()?.to_string()) {
            let at = start_of(&o.attrs, o.span());
            out.push((at..at, format!("{OFF}\n")));
        }
        new += &format!("\n{ON}\n{}\n", &TWINS[start_of(&m.attrs, m.span())..m.span().byte_range().end]);
    }
    let private = f.items.iter().find_map(|i| if let syn::Item::Mod(m) = i { (m.ident == "__private").then_some(m) } else { None })?;
    let at = start_of(&private.attrs, private.span());
    out.push((at..at, format!("{OFF}\n")));
    let head = "\n// rust2rattle: makronun Rattle ikizleri. Sabitleme orada dilin parçası, `unsafe` gerekmez.\n";
    let tests = format!(
        "\n// rust2rattle: makronun sınamaları (özgün `tests/`'ten). Aynı sınamalar Rust'ta da koşar.\n#[cfg(test)]\n#[allow(dead_code, missing_docs, unreachable_pub, unused_imports, clippy::all)]\nmod __r2r_tests {{\n{TESTS}}}\n"
    );
    let end = t.len();
    out.push((end..end, format!("{head}{new}\n{ON}{PRIVATE}{tests}")));
    Some(apply(t, out))
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: &str = "#[doc(hidden)]
#[macro_export]
macro_rules! __pin_project_reconstruct { () => { asil }; }
/// Benim.
macro_rules! baska { () => {}; }
#[doc(hidden)]
pub mod __private { pub struct Guard; }
";

    #[test]
    fn ikizler_takilir() {
        let f = syn::parse_file(S).unwrap();
        let t = port(S, &f).unwrap();
        syn::parse_file(&t).unwrap_or_else(|e| panic!("{e}\n{t}"));
        assert!(t.starts_with(OFF), "{t}");
        assert_eq!(t.matches("macro_rules! __pin_project_reconstruct").count(), 2);
        assert_eq!(t.matches("pub mod __private {").count(), 2);
        assert!(done(&t) && !done(S));
        // Yalnız varyantı değişen `project_replace` ham kalır.
        assert_eq!(TWINS.matches("unsafe {").count(), 1);
    }

    #[test]
    fn ozet_bosluga_bakmaz() {
        let d = |s: &str| digest(&syn::parse_file(s).unwrap());
        assert_eq!(d(S), d(&S.replace("() => { asil };", "()   =>  {\n asil /* x */ } ;")));
        assert_ne!(d(S), d(&S.replace("asil", "yeni")));
        assert_eq!(d(S), d(&S.replace("baska", "oteki")));
    }
}
