//! serde uygulamalarının imzası trait'inkiyle bire bir olsun. Rust daha genel yazılmışını da kabul eder, Rattle'ın kanıtı
//! etmez:
//! - `fn deserialize_enum(self, _name: &str, ..)` → `&'static str` ("a method whose lifetimes differ from its trait's");
//! - `impl<'de, 'a, R: Read<'de> + 'a> SeqAccess<'de> for Seq<'a, R>`, `struct Seq<'a, R: 'a>` iken → `+ 'a` düşer: tipin
//!   kendisi bunu zaten söyler ("needs a bound between lifetimes").

use crate::dilim::{Texts, items_deep};
use crate::soyut::{Edit, apply, each_crate, toks};
use std::collections::BTreeMap;
use std::ops::Range;
use std::path::Path;
use syn::spanned::Spanned;

const READERS: [&str; 5] = ["Deserializer", "SeqAccess", "MapAccess", "EnumAccess", "VariantAccess"];
const STATIC: [&str; 6] = ["deserialize_unit_struct", "deserialize_newtype_struct", "deserialize_tuple_struct", "deserialize_struct", "deserialize_enum", "struct_variant"];

pub(crate) fn run(root: &Path) -> Vec<String> {
    let mut out = each_crate(root, |before, li, attempt| change(before, li, attempt, "serde metodunun adları trait'teki gibi `&'static`", |t, _| static_names(t)));
    out.extend(each_crate(root, |before, li, attempt| change(before, li, attempt, "serde uygulamasında tipin zaten söylediği `R: 'a` kaldırıldı", known_bounds)));
    out
}

/// Tipin adı → ömür ve tür parametreleri, ve `R: 'a` diyenlerin yeri (tür sırası, ömür sırası).
type Known = BTreeMap<String, Vec<(usize, usize)>>;

fn change(before: &Texts, li: usize, attempt: &dyn Fn(&Texts) -> bool, what: &str, edits: impl Fn(&str, &Known) -> Vec<Edit>) -> Option<Result<String, &'static str>> {
    if crate::bicim::serde_name(&before[li].0.parent()?.parent()?.join("Cargo.toml")).is_empty() {
        return None;
    }
    let known: Known = before.iter().flat_map(|(_, t)| declared(t)).collect();
    let (mut texts, mut n) = (before.clone(), 0);
    for (_, t) in &mut texts {
        let e = edits(t, &known);
        if !e.is_empty() {
            n += e.len();
            *t = apply(t, e);
        }
    }
    if n == 0 {
        return None;
    }
    if !attempt(&texts) {
        return Some(Err("serde uygulamasının imzası trait'inkine getirilemedi"));
    }
    Some(Ok(format!("{n} yerde {what}")))
}

fn impls(text: &str, each: &mut dyn FnMut(&syn::ItemImpl)) {
    let Ok(ast) = syn::parse_file(text) else { return };
    let mut items = vec![];
    items_deep(&ast.items, &mut items);
    for it in items {
        if let syn::Item::Impl(i) = it
            && i.trait_.as_ref().and_then(|t| t.1.segments.last()).is_some_and(|s| READERS.contains(&s.ident.to_string().as_str()))
        {
            each(i);
        }
    }
}

fn static_names(text: &str) -> Vec<Edit> {
    let mut edits = vec![];
    impls(text, &mut |i| {
        for f in &i.items {
            let syn::ImplItem::Fn(f) = f else { continue };
            if !STATIC.contains(&f.sig.ident.to_string().as_str()) {
                continue;
            }
            for a in &f.sig.inputs {
                if let syn::FnArg::Typed(a) = a {
                    names(&a.ty, &mut edits);
                }
            }
        }
    });
    edits
}

/// `&str`, `&[&str]`: adsız her ömür `'static` olur.
fn names(ty: &syn::Type, edits: &mut Vec<Edit>) {
    match ty {
        syn::Type::Reference(r) if r.mutability.is_none() && (toks(&r.elem) == "str" || matches!(*r.elem, syn::Type::Slice(_))) => {
            if r.lifetime.is_none() {
                let at = r.and_token.span().byte_range().end;
                edits.push((at..at, "'static ".into()));
            }
            names(&r.elem, edits);
        }
        syn::Type::Slice(s) => names(&s.elem, edits),
        _ => {}
    }
}

fn declared(text: &str) -> Vec<(String, Vec<(usize, usize)>)> {
    let Ok(ast) = syn::parse_file(text) else { return vec![] };
    let mut items = vec![];
    items_deep(&ast.items, &mut items);
    let mut all = vec![];
    for it in items {
        let (name, g) = match it {
            syn::Item::Struct(s) => (&s.ident, &s.generics),
            syn::Item::Enum(e) => (&e.ident, &e.generics),
            _ => continue,
        };
        let lives: Vec<_> = g.lifetimes().map(|l| l.lifetime.clone()).collect();
        let mut pairs = vec![];
        for (k, t) in g.type_params().enumerate() {
            for b in &t.bounds {
                if let syn::TypeParamBound::Lifetime(l) = b
                    && let Some(at) = lives.iter().position(|x| x == l)
                {
                    pairs.push((k, at));
                }
            }
        }
        if !pairs.is_empty() {
            all.push((name.to_string(), pairs));
        }
    }
    all
}

fn known_bounds(text: &str, known: &Known) -> Vec<Edit> {
    let mut edits = vec![];
    impls(text, &mut |i| {
        let syn::Type::Path(p) = &*i.self_ty else { return };
        let Some(last) = p.path.segments.last() else { return };
        let (Some(pairs), syn::PathArguments::AngleBracketed(a)) = (known.get(&last.ident.to_string()), &last.arguments) else { return };
        let (lives, types) = arguments(a);
        let said = |ty: &str, life: &syn::Lifetime| pairs.iter().any(|(t, l)| types.get(*t).is_some_and(|x| x == ty) && lives.get(*l).is_some_and(|x| *x == life.to_string()));
        for t in i.generics.type_params() {
            drop_from(text, &t.bounds, t.colon_token.map(|c| c.span().byte_range()), &|l| said(&t.ident.to_string(), l), &mut edits);
        }
        for w in i.generics.where_clause.iter().flat_map(|w| &w.predicates) {
            if let syn::WherePredicate::Type(t) = w {
                // `where R: 'a` tek başına kalırsa `R:` da geçerlidir.
                drop_from(text, &t.bounds, None, &|l| said(&toks(&t.bounded_ty), l), &mut edits);
            }
        }
        // Metodun içindeki yardımcı: `fn has_next<'de, 'a, R: Read<'de> + 'a>(seq: &mut Seq<'a, R>)`.
        syn::visit::Visit::visit_item_impl(&mut Inner { text, known, edits: &mut edits }, i);
    });
    edits
}

struct Inner<'x> {
    text: &'x str,
    known: &'x Known,
    edits: &'x mut Vec<Edit>,
}

impl<'ast> syn::visit::Visit<'ast> for Inner<'_> {
    fn visit_item_fn(&mut self, f: &'ast syn::ItemFn) {
        let mut said = Said { known: self.known, pairs: vec![] };
        for a in &f.sig.inputs {
            syn::visit::Visit::visit_fn_arg(&mut said, a);
        }
        let is = |ty: &str, l: &syn::Lifetime| said.pairs.iter().any(|(t, x)| t == ty && *x == l.to_string());
        for t in f.sig.generics.type_params() {
            drop_from(self.text, &t.bounds, t.colon_token.map(|c| c.span().byte_range()), &|l| is(&t.ident.to_string(), l), self.edits);
        }
        syn::visit::visit_item_fn(self, f);
    }
}

/// Bir tipin içindeki `Seq<'a, R>`'lerin söylediği `R: 'a`'lar.
struct Said<'x> {
    known: &'x Known,
    pairs: Vec<(String, String)>,
}

impl<'ast> syn::visit::Visit<'ast> for Said<'_> {
    fn visit_path_segment(&mut self, s: &'ast syn::PathSegment) {
        if let (Some(pairs), syn::PathArguments::AngleBracketed(a)) = (self.known.get(&s.ident.to_string()), &s.arguments) {
            let (lives, types) = arguments(a);
            self.pairs.extend(pairs.iter().filter_map(|(t, l)| Some((types.get(*t)?.clone(), lives.get(*l)?.clone()))));
        }
        syn::visit::visit_path_segment(self, s);
    }
}

fn arguments(a: &syn::AngleBracketedGenericArguments) -> (Vec<String>, Vec<String>) {
    let lives = a.args.iter().filter_map(|x| if let syn::GenericArgument::Lifetime(l) = x { Some(l.to_string()) } else { None }).collect();
    let types = a.args.iter().filter_map(|x| if let syn::GenericArgument::Type(t) = x { Some(toks(t)) } else { None }).collect();
    (lives, types)
}

fn drop_from(
    text: &str,
    bounds: &syn::punctuated::Punctuated<syn::TypeParamBound, syn::Token![+]>,
    colon: Option<Range<usize>>,
    said: &dyn Fn(&syn::Lifetime) -> bool,
    edits: &mut Vec<Edit>,
) {
    let is = |b: &syn::TypeParamBound| matches!(b, syn::TypeParamBound::Lifetime(l) if said(l));
    if !bounds.iter().any(is) {
        return;
    }
    let kept: Vec<String> = bounds.iter().filter(|b| !is(b)).map(|b| text[b.span().byte_range()].to_string()).collect();
    let whole = bounds.span().byte_range();
    let start = if kept.is_empty() { colon.map_or(whole.start, |c| c.start) } else { whole.start };
    edits.push((start..whole.end, kept.join(" + ")));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_static() {
        let t = "impl<'de> de::Deserializer<'de> for X { fn deserialize_enum<V>(self, _name: &str, v: &'static [&str], x: V) {} fn deserialize_str(self, s: &str) {} }";
        let new = apply(t, static_names(t));
        assert!(new.contains("_name: &'static str, v: &'static [&'static str], x: V"), "{new}");
        assert!(new.contains("s: &str"), "{new}");
        assert!(static_names("impl X { fn deserialize_enum(self, n: &str) {} }").is_empty());
    }

    #[test]
    fn bound_of_the_type() {
        let known: Known = declared("struct Seq<'a, R: 'a> { d: &'a mut R } struct Own<'a, R> { d: &'a u8, r: R }").into_iter().collect();
        let go = |t: &str| apply(t, known_bounds(t, &known));
        assert!(go("impl<'de, 'a, R: Read<'de> + 'a> de::SeqAccess<'de> for Seq<'a, R> {}").starts_with("impl<'de, 'a, R: Read<'de>>"));
        assert!(go("impl<'de, 'a, R: 'a> SeqAccess<'de> for Seq<'a, R> {}").starts_with("impl<'de, 'a, R>"));
        assert!(go("impl<'de, 'a, R> SeqAccess<'de> for Seq<'a, R> where R: Read<'de> + 'a, {}").contains("where R: Read<'de>,"));
        let inner = go(
            "impl<'de, 'a, R: Read<'de>> SeqAccess<'de> for Seq<'a, R> { fn n(&mut self) { fn h<'de, 'a, R: Read<'de> + 'a>(s: &mut Seq<'a, R>) {} fn k<'a, R: 'a>(s: &'a R) {} } }",
        );
        assert!(inner.contains("fn h<'de, 'a, R: Read<'de>>(") && inner.contains("fn k<'a, R: 'a>("), "{inner}");
        for stays in [
            "impl<'de, 'a, R: Read<'de> + 'a> SeqAccess<'de> for Own<'a, R> {}",
            "impl<'de: 'a, 'a, R: Read<'de> + 'de> SeqAccess<'de> for Seq<'a, R> {}",
            "impl<'a, R: Read + 'a> Other for Seq<'a, R> {}",
        ] {
            assert_eq!(go(stays), stays);
        }
    }
}
