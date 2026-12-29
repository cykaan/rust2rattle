//! Kendine dönen sınır (ppv-lite86: `trait u32x4x2<M: Machine>: Vec2<M::u32x4>`, `trait Machine { type u32x4x2: u32x4x2<Self>; }`).
//! Rattle'ın kanıtı, parametresinin sınırı kendisine geri dönen trait'i kullanamıyor. Rattle ikizinde parametre `Machine`'in
//! kendisi değil, ondan alınan tek tiptir: `trait u32x4x2<M>: Vec2<M>`, `type u32x4x2: u32x4x2<Self::u32x4>`. Aynı uygulamalar
//! aynı tiplere verilir. `Machine`'in kendi tiplerini anmayan hazır genel yöntemleri de herkese verilen bir üst trait'e geçer:
//! her birinin açıklaması bütün `Machine`'i taşıyınca antt'in adım sınırını aşıyordu. Rust'ta hiçbir şey değişmez.

use crate::aile::{twin, within};
use crate::dilim::{Texts, items_deep};
use crate::sargi::start_of;
use crate::soyut::{Edit, apply, each_crate, toks};
use crate::uyum::off_in_rattle;
use std::collections::HashMap;
use syn::spanned::Spanned;
use syn::visit::Visit;

pub(crate) fn run(root: &std::path::Path) -> Vec<String> {
    each_crate(root, |before: &Texts, _, attempt| {
        let (texts, n) = port(before)?;
        Some(if attempt(&texts) {
            Ok(format!("sınırı kendine dönen {n} trait Rattle'da yalnız kullandığı tipi alıyor"))
        } else {
            Err("kendine dönen sınır çözülemedi")
        })
    })
}

fn last(p: &syn::Path) -> String {
    p.segments.last().map_or_else(String::new, |s| s.ident.to_string())
}

fn trait_of(b: &syn::TypeParamBound) -> Option<&syn::Path> {
    if let syn::TypeParamBound::Trait(t) = b { Some(&t.path) } else { None }
}

/// `Tr<X>`'in tek argümanı.
fn argument(p: &syn::Path) -> Option<&syn::Type> {
    let syn::PathArguments::AngleBracketed(a) = &p.segments.last()?.arguments else { return None };
    match (a.args.len(), a.args.first()) {
        (1, Some(syn::GenericArgument::Type(t))) => Some(t),
        _ => None,
    }
}

/// Trait olarak anılan adlar: sınırlar, `dyn Tr<..>`, `<X as Tr<..>>::f`. (`<X as Machine>::u32x4` aynı adlı trait değildir.)
struct Named(Vec<String>);
impl<'ast> Visit<'ast> for Named {
    fn visit_trait_bound(&mut self, b: &'ast syn::TraitBound) {
        self.0.push(last(&b.path));
        syn::visit::visit_trait_bound(self, b);
    }
    fn visit_type_path(&mut self, p: &'ast syn::TypePath) {
        self.held(p.qself.as_ref(), &p.path);
        syn::visit::visit_type_path(self, p);
    }
    fn visit_expr_path(&mut self, p: &'ast syn::ExprPath) {
        self.held(p.qself.as_ref(), &p.path);
        syn::visit::visit_expr_path(self, p);
    }
    fn visit_item_impl(&mut self, i: &'ast syn::ItemImpl) {
        self.0.extend(i.trait_.as_ref().map(|(_, p, _)| last(p)));
        syn::visit::visit_item_impl(self, i);
    }
}
impl Named {
    fn held(&mut self, q: Option<&syn::QSelf>, p: &syn::Path) {
        let at = q.map_or(0, |q| q.position);
        if at > 0 {
            self.0.extend(p.segments.get(at - 1).map(|s| s.ident.to_string()));
        }
    }
}

fn port(before: &Texts) -> Option<(Texts, usize)> {
    let files: Vec<Option<syn::File>> = before.iter().map(|(_, t)| syn::parse_file(t).ok()).collect();
    let mut items: Vec<(usize, &syn::Item)> = vec![];
    for (k, f) in files.iter().enumerate() {
        let mut own = vec![];
        if let Some(f) = f {
            items_deep(&f.items, &mut own);
        }
        items.extend(own.into_iter().map(|i| (k, i)));
    }
    let traits: Vec<(usize, &syn::ItemTrait)> =
        items.iter().filter_map(|(k, i)| if let syn::Item::Trait(t) = i { (!off_in_rattle(&t.attrs)).then_some((*k, t)) } else { None }).collect();
    let mut out: Vec<Vec<Edit>> = vec![vec![]; before.len()];
    let mut total = 0;
    for (home, hub) in &traits {
        if !hub.generics.params.is_empty() || hub.attrs.iter().any(|a| toks(a).contains("cfg")) {
            continue;
        }
        // Trait → parametreden aldığı tek tip (hiç almıyorsa boş).
        let mut spokes: HashMap<String, Option<String>> = HashMap::new();
        let mut edits: Vec<(usize, &syn::ItemTrait, Vec<Edit>)> = vec![];
        for (k, t) in &traits {
            let Some(syn::GenericParam::Type(p)) = t.generics.params.first() else { continue };
            let held = p.bounds.len() == 1 && p.bounds.first().and_then(trait_of).is_some_and(|b| hub.ident == last(b));
            if t.generics.params.len() != 1 || t.generics.where_clause.is_some() || !held || !t.items.is_empty() {
                continue;
            }
            let text = &before[*k].1;
            let Some((one, mut e)) = taken(t, &p.ident) else { continue };
            e.push((p.span().byte_range(), text[p.ident.span().byte_range()].to_string()));
            spokes.insert(t.ident.to_string(), one);
            edits.push((*k, t, e));
        }
        let mut inside: Vec<Edit> = vec![];
        let mut back = 0;
        for x in &hub.items {
            let syn::TraitItem::Type(a) = x else { continue };
            for p in a.bounds.iter().filter_map(trait_of) {
                let Some(one) = spokes.get(&last(p)) else { continue };
                let arg = argument(p)?;
                if toks(arg) != "Self" {
                    return None;
                }
                back += 1;
                if let Some(y) = one {
                    inside.push((arg.span().byte_range(), format!("Self::{y}")));
                }
            }
        }
        if back == 0 {
            continue;
        }
        // Bu trait'ler başka bir yerde anılıyorsa anlamı değişebilir: dokunulmaz.
        for (k, i) in &items {
            let mut seen = Named(vec![]);
            match i {
                syn::Item::Impl(im) if im.trait_.as_ref().is_some_and(|(_, p, _)| spokes.contains_key(&last(p))) => {
                    let (_, p, _) = im.trait_.as_ref()?;
                    let arg = argument(p)?;
                    if let Some(y) = &spokes[&last(p)] {
                        let text = &before[*k].1;
                        let new = format!("<{} as {}>::{y}", &text[arg.span().byte_range()], hub.ident);
                        let r = start_of(&im.attrs, im.span())..im.span().byte_range().end;
                        twin(text, &im.attrs, im.span(), within(text, r, vec![(arg.span().byte_range(), new)]), &mut out[*k]);
                    }
                    continue;
                }
                syn::Item::Trait(t) if t.ident == hub.ident || spokes.contains_key(&t.ident.to_string()) => continue,
                syn::Item::Use(_) => continue,
                i => seen.visit_item(i),
            }
            if seen.0.iter().any(|n| spokes.contains_key(n)) && !matches!(i, syn::Item::Mod(_)) {
                return None;
            }
        }
        for (k, t, e) in edits {
            let text = &before[k].1;
            twin(text, &t.attrs, t.span(), within(text, start_of(&t.attrs, t.span())..t.span().byte_range().end, e), &mut out[k]);
            total += 1;
        }
        lighten(&before[*home].1, hub, inside, &mut out[*home]);
    }
    if total == 0 {
        return None;
    }
    let mut texts = before.clone();
    for ((_, t), e) in texts.iter_mut().zip(out) {
        *t = apply(t, e);
    }
    Some((texts, total))
}

/// Üst trait'lerde geçen `M::Y`'ler: hepsi aynıysa `Y` ve `M::Y` → `M`; `M` başka türlü geçiyorsa `None`.
fn taken(t: &syn::ItemTrait, m: &syn::Ident) -> Option<(Option<String>, Vec<Edit>)> {
    struct V<'a>(&'a syn::Ident, Vec<(String, std::ops::Range<usize>)>, bool);
    impl<'ast> Visit<'ast> for V<'_> {
        fn visit_path(&mut self, p: &'ast syn::Path) {
            if p.segments.first().is_some_and(|s| s.ident == *self.0) {
                if p.segments.len() == 2 { self.1.push((last(p), p.span().byte_range())) } else { self.2 = true }
            }
            syn::visit::visit_path(self, p);
        }
    }
    let mut v = V(m, vec![], false);
    for b in &t.supertraits {
        v.visit_type_param_bound(b);
    }
    let one = v.1.first().map(|x| x.0.clone());
    (!v.2 && v.1.iter().all(|x| Some(&x.0) == one.as_ref())).then(|| (one, v.1.iter().map(|x| (x.1.clone(), m.to_string())).collect()))
}

/// `Machine`'in ikizi; `Self`'i anmayan hazır genel yöntemleri `R2rMachine`'e geçer.
fn lighten(text: &str, hub: &syn::ItemTrait, mut edits: Vec<Edit>, out: &mut Vec<Edit>) {
    let mut moved = String::new();
    for x in &hub.items {
        let syn::TraitItem::Fn(f) = x else { continue };
        if f.default.is_none() || f.sig.generics.type_params().next().is_none() || toks(f).split(|c: char| !c.is_alphanumeric() && c != '_').any(|w| w == "Self") {
            continue;
        }
        let r = start_of(&f.attrs, f.span())..f.span().byte_range().end;
        moved += &format!("    {}\n", &text[r.clone()]);
        edits.push((r, String::new()));
    }
    let mut above = String::new();
    if !moved.is_empty() {
        let name = format!("R2r{}", hub.ident);
        let at = hub.supertraits.last().map_or_else(|| hub.ident.span().byte_range().end, |s| s.span().byte_range().end);
        edits.push((at..at, format!("{} {name}", if hub.supertraits.is_empty() { ":" } else { " +" })));
        let on = crate::aile::ON;
        let vis = if matches!(hub.vis, syn::Visibility::Inherited) { String::new() } else { format!("{} ", toks(&hub.vis)) };
        above = format!(
            "\n\n/// rust2rattle: `{}`'in kendi tiplerini anmayan hazır yöntemleri.\n{on}\n{vis}trait {name}: Sized {{\n{moved}}}\n{on}\nimpl<R2rT: Sized> {name} for R2rT {{}}",
            hub.ident
        );
    }
    let new = within(text, start_of(&hub.attrs, hub.span())..hub.span().byte_range().end, edits);
    twin(text, &hub.attrs, hub.span(), new + &above, out);
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: &str = "pub trait Pair<W> { fn a(self) -> W; }
pub trait One<M: Mach>: Copy {}
/// İkili.
pub trait Two<M: Mach>: Copy + Pair<M::One> + Into<[M::One; 2]> {}
pub trait Mach: Sized + Copy {
    type One: One<Self>;
    type Two: Two<Self>;
    /// Aç.
    fn open<V: From<u8>>(self, x: u8) -> V { V::from(x) }
    fn mine<V: From<u8>>(self) -> (V, Self) { (V::from(1), self) }
    unsafe fn new() -> Self;
}
pub struct G;
impl One<G> for u8 {}
impl Two<G> for u16 {}
impl Mach for G { type One = u8; type Two = u16; unsafe fn new() -> Self { G } }
";

    fn one(s: &str) -> Option<String> {
        port(&vec![("lib.rs".into(), s.to_string())]).map(|(t, _)| t[0].1.clone())
    }

    #[test]
    fn dongu_kirilir() {
        let t = one(S).expect("tanınır");
        assert!(syn::parse_file(&t).is_ok(), "{t}");
        for w in [
            "pub trait One<M>: Copy {}",
            "pub trait Two<M>: Copy + Pair<M> + Into<[M; 2]> {}",
            "pub trait Mach: Sized + Copy + R2rMach {",
            "type One: One<Self>;",
            "type Two: Two<Self::One>;",
            "pub trait R2rMach: Sized {\n    /// Aç.\n    fn open<V: From<u8>>",
            "impl<R2rT: Sized> R2rMach for R2rT {}",
            "impl Two<<G as Mach>::One> for u16 {}",
        ] {
            assert!(t.contains(w), "{w}\n----\n{t}");
        }
        assert_eq!(t.matches("fn mine<").count(), 2);
        assert_eq!(t.matches("impl One<G> for u8 {}").count(), 1);
        assert!(one(&t).is_none(), "ikinci kez dokunmaz");
    }

    #[test]
    fn baska_yerde_anilan_kalir() {
        assert!(one(&format!("{S}pub fn f<M: Mach, T: Two<M>>(t: T) -> T {{ t }}\n")).is_none());
        assert!(one(&format!("{S}pub fn g(x: <G as Mach>::Two) -> <G as Mach>::Two {{ x }}\n")).is_some(), "tip adı trait değildir");
        assert!(one("pub trait A<T: Clone> {}\npub trait B { type X: A<u8>; }").is_none());
    }
}
