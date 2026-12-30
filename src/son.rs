//! Kanıtın istediği iki küçük ek (http-body-util):
//!
//! `impl<T: ?Sized> BodyExt for T where T: Body {}`: trait'i her tip hazır gövdeleriyle alır, hiçbir impl bir yöntemi
//! değiştiremez. Rattle'da böyle yöntemler `final fn`'dir; yoksa ispatlayıcı `F: Future` gibi sınırları kabul etmez. `final`
//! Rust'ta ayrışmadığından ikiz bir makro çağrısının içindedir, Rust'taki yöntem olduğu gibi kalır.
//!
//! `impl<D: 'static, E> Default for BoxBody<D, E> { .. Empty::new().map_err(|e| match e {}) .. }`: `dyn .. + 'static`'e giren
//! kapanış, impl'in bütün parametrelerini taşır. Kanıtlı hedefte öteki parametreler de `'static` ister.

use crate::dilim::{Texts, items_deep};
use crate::sargi::start_of;
use crate::soyut::{Edit, apply, each_crate, proof_feature, toks};
use crate::uyum::off_in_rattle;
use std::collections::HashSet;
use syn::spanned::Spanned;
use syn::visit::{self, Visit};

const ON: &str = "#[cfg(all(feature = \"rattle\", not(r2r_rustc)))]";
const OFF: &str = "#[cfg(any(not(feature = \"rattle\"), r2r_rustc))]";
const WRAP: &str = "macro_rules! __r2r_final {\n    ($(#[$a:meta])* fn $($t:tt)*) => { $(#[$a])* final fn $($t)* };\n}";

pub(crate) fn run(root: &std::path::Path) -> Vec<String> {
    let mut out = each_crate(root, |before: &Texts, li, attempt| {
        let (mut texts, n) = over(before, |t, items| finals(t, items, &blankets(before)))?;
        // Makro bütün modüllerden görünsün diye kökün başındaki ilk öğeden önce.
        let at = syn::parse_file(&texts[li].1).ok()?.items.first()?.span().byte_range().start;
        texts[li].1.insert_str(at, &format!("// rust2rattle: `final` Rust'ta ayrışmaz; yalnız Rattle'da açılır.\n{ON}\n{WRAP}\n\n"));
        Some(if attempt(&texts) { Ok(format!("hiçbir impl'in değiştiremeyeceği {n} hazır yöntem Rattle'da `final`")) } else { Err("`final` ikizleri yazılamadı") })
    });
    out.extend(each_crate(root, |before: &Texts, li, attempt| {
        let held = holders(before);
        let (texts, n) = over(before, |t, items| lasting(t, items, &held))?;
        proof_feature(before, li)?;
        Some(if attempt(&texts) {
            Ok(format!("`dyn .. + 'static`'e kapanış veren {n} impl kanıtlı hedefte bütün parametrelerine `'static` istiyor"))
        } else {
            Err("`'static` sınırı eklenemedi")
        })
    }));
    out
}

fn over(before: &Texts, rule: impl Fn(&str, &[&syn::Item]) -> Vec<Edit>) -> Option<(Texts, usize)> {
    let mut texts = before.clone();
    let mut n = 0;
    for (_, t) in &mut texts {
        let Ok(file) = syn::parse_file(t) else { continue };
        let mut items = vec![];
        items_deep(&file.items, &mut items);
        let edits = rule(t, &items);
        n += edits.len();
        *t = apply(t, edits);
    }
    (n > 0).then_some((texts, n))
}

fn each_item(texts: &Texts, mut see: impl FnMut(&syn::Item)) {
    for (_, t) in texts {
        let Ok(file) = syn::parse_file(t) else { continue };
        let mut items = vec![];
        items_deep(&file.items, &mut items);
        items.into_iter().for_each(&mut see);
    }
}

/// `impl<T: ..> Trait for T {}`: gövdesiz ve bütün tipler için.
fn blankets(texts: &Texts) -> HashSet<String> {
    let mut out = HashSet::new();
    let mut other = HashSet::new();
    each_item(texts, |i| {
        let syn::Item::Impl(im) = i else { return };
        let Some((None, tr, _)) = &im.trait_ else { return };
        let Some(name) = tr.segments.last().map(|s| s.ident.to_string()) else { return };
        let ty = toks(&im.self_ty);
        if im.items.is_empty() && im.generics.type_params().any(|p| p.ident == ty) {
            out.insert(name);
        } else {
            other.insert(name);
        }
    });
    out.retain(|n| !other.contains(n));
    out
}

fn finals(text: &str, items: &[&syn::Item], blankets: &HashSet<String>) -> Vec<Edit> {
    let mut out = vec![];
    for i in items {
        let syn::Item::Trait(tr) = i else { continue };
        if !blankets.contains(&tr.ident.to_string()) || off_in_rattle(&tr.attrs) {
            continue;
        }
        for x in &tr.items {
            let syn::TraitItem::Fn(f) = x else { continue };
            let plain = f.sig.constness.is_none() && f.sig.asyncness.is_none() && f.sig.unsafety.is_none() && f.sig.abi.is_none();
            if f.default.is_none() || !plain || off_in_rattle(&f.attrs) {
                continue;
            }
            let r = start_of(&f.attrs, f.span())..f.span().byte_range().end;
            let old = &text[r.clone()];
            out.push((r, format!("{OFF}\n    {old}\n\n    {ON}\n    __r2r_final! {{\n    {old}\n    }}")));
        }
    }
    out
}

/// Alanında `dyn .. + 'static` tutan tipler.
fn holders(texts: &Texts) -> HashSet<String> {
    struct Dyn(bool);
    impl<'v> Visit<'v> for Dyn {
        fn visit_type_trait_object(&mut self, t: &'v syn::TypeTraitObject) {
            self.0 |= t.bounds.iter().any(|b| toks(b) == "'static");
            visit::visit_type_trait_object(self, t);
        }
    }
    let mut out = HashSet::new();
    each_item(texts, |i| {
        let syn::Item::Struct(s) = i else { return };
        let mut v = Dyn(false);
        v.visit_fields(&s.fields);
        if v.0 {
            out.insert(s.ident.to_string());
        }
    });
    out
}

fn lasting(text: &str, items: &[&syn::Item], held: &HashSet<String>) -> Vec<Edit> {
    struct Closure(bool);
    impl<'v> Visit<'v> for Closure {
        fn visit_expr_closure(&mut self, _: &'v syn::ExprClosure) {
            self.0 = true;
        }
    }
    let mut out = vec![];
    for i in items {
        let syn::Item::Impl(im) = i else { continue };
        let syn::Type::Path(ty) = &*im.self_ty else { continue };
        // `pinkutu` ikizi zaten yazmış olabilir.
        let split = im.attrs.iter().any(|a| toks(a).contains("r2r_kanit"));
        if split || off_in_rattle(&im.attrs) || !ty.path.segments.last().is_some_and(|s| held.contains(&s.ident.to_string())) {
            continue;
        }
        let mut v = Closure(false);
        v.visit_item_impl(im);
        let lasts = |p: &syn::TypeParam| {
            let wh = im.generics.where_clause.iter().flat_map(|w| &w.predicates).filter_map(|x| match x {
                syn::WherePredicate::Type(t) if p.ident == toks(&t.bounded_ty) => Some(&t.bounds),
                _ => None,
            });
            p.bounds.iter().chain(wh.flatten()).any(|b| toks(b) == "'static")
        };
        let (long, short): (Vec<_>, Vec<_>) = im.generics.type_params().partition(|p| lasts(p));
        if !v.0 || long.is_empty() || short.is_empty() {
            continue;
        }
        let r = start_of(&im.attrs, im.span())..im.span().byte_range().end;
        let own = short
            .iter()
            .map(|p| {
                let end = p.bounds.last().map_or(p.ident.span().byte_range().end, |b| b.span().byte_range().end) - r.start;
                (end..end, if p.bounds.is_empty() { ": 'static" } else { " + 'static" }.to_string())
            })
            .collect();
        let old = &text[r.clone()];
        out.push((
            r,
            format!(
                "#[cfg(not(feature = \"r2r_kanit\"))]\n{old}\n\n// rust2rattle: kanıtlı hedefte kapanış impl'in bütün parametrelerini taşır.\n#[cfg(feature = \"r2r_kanit\")]\n{}",
                apply(old, own)
            ),
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn done(src: &str, rule: impl Fn(&Texts, &str, &[&syn::Item]) -> Vec<Edit>) -> Option<String> {
        let texts: Texts = vec![("lib.rs".into(), src.to_string())];
        let out = over(&texts, |t, i| rule(&texts, t, i)).map(|(t, _)| t[0].1.clone());
        out.inspect(|t| drop(syn::parse_file(t).unwrap()))
    }

    #[test]
    fn hazir_yontemler_son() {
        let f = |b: &Texts, t: &str, i: &[&syn::Item]| finals(t, i, &blankets(b));
        let t = done("pub trait X: B { /// a\n fn w<F: Future>(self, f: F) -> u8 where Self: Sized { 1 } fn n(&self); }\nimpl<T: ?Sized> X for T where T: B {}", f).unwrap();
        assert_eq!((t.matches("__r2r_final!").count(), t.matches("fn w<F").count()), (1, 2), "{t}");
        // Değiştirilebilen trait.
        assert!(done("trait X { fn w(&self) {} } impl X for u8 {}", f).is_none());
        assert!(done("trait X { fn w(&self) {} } impl<T: Copy> X for T { fn w(&self) {} }", f).is_none());
    }

    #[test]
    fn kapanis_parametreleri_uzun_omurlu() {
        let f = |b: &Texts, t: &str, i: &[&syn::Item]| lasting(t, i, &holders(b));
        let s = "struct P<D, E> { i: Pin<Box<dyn B<D, E> + Send + 'static>> }\n";
        let t = done(&format!("{s}impl<D, E> Default for P<D, E> where D: 'static {{ fn default() -> Self {{ P::new(e().m(|x| x)) }} }}"), f).unwrap();
        assert!(t.contains("impl<D, E: 'static> Default for P<D, E>") && t.contains("impl<D, E> Default"), "{t}");
        assert!(done(&format!("{s}impl<D: 'static, E> P<D, E> {{ fn a() -> u8 {{ 1 }} }}"), f).is_none());
    }
}
