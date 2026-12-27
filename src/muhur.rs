//! İçi boş mühür trait'inin çatallanan ispatı (typenum: `trait Sealed {}`, `trait Unsigned: Sealed`,
//! `impl<U: Unsigned, B: Bit> Sealed for UInt<U, B> {}`). `UInt<U, B>`'nin `Unsigned` olması için `U`'nun `Unsigned` olduğu
//! hem doğrudan hem mühür üzerinden gösterilir; iç içe her basamak ispatı ikiye katlar (`U1024` için bin kat). Rattle'da
//! mühür parametrelerden yalnız mührü ister (`U: Sealed, B: Sealed`) ve zincir tek kollu kalır. Trait boş olduğundan onu
//! kimin sağladığı hiçbir davranışı değiştirmez; Rust'taki impl olduğu gibi durur.

use crate::aile::twin;
use crate::dilim::{Texts, items_deep};
use crate::soyut::{Edit, apply, each_crate, toks};
use std::collections::HashSet;
use syn::spanned::Spanned;

pub(crate) fn run(root: &std::path::Path) -> Vec<String> {
    each_crate(root, |before: &Texts, _, attempt| {
        let (texts, n) = port(before);
        if n == 0 {
            return None;
        }
        Some(if attempt(&texts) {
            Ok(format!("iç içe tiplerde ikiye katlanan {n} mühür impl'i Rattle'da yalnız mührü istiyor"))
        } else {
            Err("mühür impl'inin sınırları daraltılamadı")
        })
    })
}

fn last(p: &syn::Path) -> String {
    p.segments.last().map_or_else(String::new, |s| s.ident.to_string())
}

/// Sarılan tipin başı (`UInt<U, B>` → `UInt`).
fn head(t: &syn::Type) -> Option<String> {
    let syn::Type::Path(p) = t else { return None };
    Some(last(&p.path))
}

/// Parametrenin tek sınırı olan trait.
fn only_bound(p: &syn::GenericParam) -> Option<(&syn::TraitBound, String)> {
    let syn::GenericParam::Type(t) = p else { return None };
    let (1, Some(syn::TypeParamBound::Trait(b))) = (t.bounds.len(), t.bounds.first()) else { return None };
    (b.path.segments.iter().all(|s| s.arguments.is_empty()) && b.lifetimes.is_none() && matches!(b.modifier, syn::TraitBoundModifier::None)).then(|| (b, last(&b.path)))
}

fn port(before: &Texts) -> (Texts, usize) {
    let files: Vec<Option<syn::File>> = before.iter().map(|(_, t)| syn::parse_file(t).ok()).collect();
    let mut items = vec![];
    for f in files.iter().flatten() {
        items_deep(&f.items, &mut items);
    }
    let (mut seen, mut twice, mut seals, mut below, mut given) = (HashSet::new(), HashSet::new(), HashSet::new(), HashSet::new(), HashSet::new());
    for it in &items {
        match it {
            syn::Item::Trait(t) => {
                let name = t.ident.to_string();
                if !seen.insert(name.clone()) {
                    twice.insert(name.clone());
                }
                if t.items.is_empty() && t.supertraits.is_empty() && t.generics.params.is_empty() {
                    seals.insert(name.clone());
                }
                for b in &t.supertraits {
                    if let syn::TypeParamBound::Trait(b) = b {
                        below.insert((name.clone(), last(&b.path)));
                    }
                }
            }
            syn::Item::Impl(im) => {
                if let (Some((None, p, _)), Some(h)) = (&im.trait_, head(&im.self_ty)) {
                    given.insert((last(p), h));
                }
            }
            _ => {}
        }
    }
    seals.retain(|s| !twice.contains(s));
    let (mut texts, mut n) = (before.clone(), 0);
    for ((_, t), f) in texts.iter_mut().zip(&files) {
        let Some(f) = f else { continue };
        let (mut items, mut edits) = (vec![], Vec::<Edit>::new());
        items_deep(&f.items, &mut items);
        for it in items {
            let syn::Item::Impl(im) = it else { continue };
            let (Some((None, path, _)), Some(h)) = (&im.trait_, head(&im.self_ty)) else { continue };
            let seal = last(path);
            let gated = im.attrs.iter().any(|a| toks(a).contains("cfg"));
            if !seals.contains(&seal) || gated || !im.items.is_empty() || im.generics.where_clause.is_some() || im.generics.params.is_empty() {
                continue;
            }
            let bounds: Option<Vec<_>> = im.generics.params.iter().map(only_bound).collect();
            let Some(bounds) = bounds else { continue };
            // Mühür her sınırdan zaten çıkıyor, biri de aynı tipin kendisinde yine isteniyor: çatallanma budur.
            let known = bounds.iter().all(|(_, b)| !twice.contains(b) && below.contains(&(b.clone(), seal.clone())));
            if !known || !bounds.iter().any(|(_, b)| given.contains(&(b.clone(), h.clone()))) {
                continue;
            }
            let r = im.impl_token.span().byte_range().start..im.span().byte_range().end;
            let seal_path = &t[path.span().byte_range()];
            let inner: Vec<Edit> = bounds.iter().map(|(b, _)| (b.span().byte_range(), seal_path.to_string())).collect();
            twin(t, &im.attrs, im.span(), crate::aile::within(t, r, inner), &mut edits);
            n += 1;
        }
        *t = apply(t, edits);
    }
    (texts, n)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(s: &str) -> (String, usize) {
        let (t, n) = port(&vec![("lib.rs".into(), s.to_string())]);
        (t[0].1.clone(), n)
    }

    #[test]
    fn muhur_catallanmaz() {
        let s = "pub trait Num: Sealed + Copy { fn n() -> usize; }
pub trait Bit: Sealed {}
mod sealed {
    pub trait Sealed {}
    impl Sealed for End {}
    impl<U: Num, B: Bit> Sealed for Pair<U, B> {}
    impl<U: Num> Sealed for Sign<U> {}
}
impl<U: Num, B: Bit> Num for Pair<U, B> { fn n() -> usize { 1 } }
";
        let (t, n) = one(s);
        assert_eq!(n, 1, "{t}");
        assert!(t.contains("    #[cfg(not(feature = \"rattle\"))]\n    impl<U: Num, B: Bit> Sealed for Pair<U, B> {}"), "{t}");
        assert!(t.contains("    #[cfg(feature = \"rattle\")]\n    impl<U: Sealed, B: Sealed> Sealed for Pair<U, B> {}"), "{t}");
        assert!(t.contains("    impl<U: Num> Sealed for Sign<U> {}"), "{t}");
        assert_eq!(one(&t).1, 0);
    }

    #[test]
    fn dolu_trait_ya_da_baska_sinir_kalir() {
        assert_eq!(one("trait S { fn f(); }\ntrait N: S {}\nimpl<U: N> S for P<U> { fn f() {} }\nimpl<U: N> N for P<U> {}").1, 0);
        assert_eq!(one("trait S {}\ntrait N: S {}\nimpl<U: N + Copy> S for P<U> {}\nimpl<U: N> N for P<U> {}").1, 0);
        assert_eq!(one("trait S {}\ntrait N {}\nimpl<U: N> S for P<U> {}\nimpl<U: N> N for P<U> {}").1, 0);
    }
}
