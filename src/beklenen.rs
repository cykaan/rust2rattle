//! Elle yazılmış serde okuyucusu: `E::invalid_length(n, &self)`, okuyucuyu `&dyn Expected` olarak verir. Okuyucunun
//! hem kendi ömrü (`'a`) hem de `'de`'den okunan bir tür parametresi (`T: Deserialize<'de>`) varsa Rattle'ın kanıtı
//! `'de`'yi bulamaz ("needs a bound between lifetimes"). Okuyucu, `'de`'yi adında taşıyan bir sarmalayıcıyla verilir;
//! hata metni aynıdır. serde'nin kendi okuyucuları bunu `de::Named` ile yapar.

use crate::dilim::{Texts, items_deep};
use crate::sargi::start_of;
use crate::soyut::{Edit, apply, each_crate, toks};
use proc_macro2::{TokenStream, TokenTree};
use quote::ToTokens;
use std::path::Path;
use syn::spanned::Spanned;

pub(crate) fn run(root: &Path) -> Vec<String> {
    each_crate(root, name_lifetimes)
}

fn name_lifetimes(before: &Texts, li: usize, attempt: &dyn Fn(&Texts) -> bool) -> Option<Result<String, &'static str>> {
    let names = crate::bicim::serde_name(&before[li].0.parent()?.parent()?.join("Cargo.toml"));
    if names.is_empty() {
        return None;
    }
    let mut texts = before.clone();
    let mut n = 0;
    for (_, t) in &mut texts {
        if !t.contains("Visitor") || !t.contains("invalid_") {
            continue;
        }
        if let Some((new, k)) = convert(t, &crate::bicim::serde_in(&names, t)) {
            *t = new;
            n += k;
        }
    }
    if n == 0 {
        return None;
    }
    if !attempt(&texts) {
        return Some(Err("okuyucunun ömrü hata metnine taşınamadı"));
    }
    Some(Ok(format!("{n} yerde hata metnine verilen okuyucu, okuma ömrünü taşıyan sarmalayıcıyla")))
}

fn convert(text: &str, serde: &str) -> Option<(String, usize)> {
    let ast = syn::parse_file(text).ok()?;
    let mut items = vec![];
    items_deep(&ast.items, &mut items);
    let mut edits: Vec<Edit> = vec![];
    let mut n = 0;
    for it in items {
        let syn::Item::Impl(i) = it else { continue };
        let Some(de) = needs(i) else { continue };
        let name = format!("__R2rBeklenen{}", i.span().start().line);
        let mut at = vec![];
        for f in &i.items {
            uses(f.to_token_stream(), &mut at);
        }
        if at.is_empty() {
            continue;
        }
        n += at.len();
        edits.extend(at.into_iter().map(|r| (r, format!("&{name}::new(&self)"))));
        let gate: String = i.attrs.iter().filter(|a| a.path().is_ident("cfg")).map(|a| toks(a) + "\n").collect();
        let start = start_of(&i.attrs, i.span());
        edits.push((start..start, helper(&name, &de, serde, &gate)));
    }
    (n > 0).then(|| (apply(text, edits), n))
}

/// `impl<'de, 'a, T: Deserialize<'de>> Visitor<'de> for V<'a, T>` → `'de`.
fn needs(i: &syn::ItemImpl) -> Option<String> {
    let last = i.trait_.as_ref()?.1.segments.last()?;
    let syn::PathArguments::AngleBracketed(a) = &last.arguments else { return None };
    let Some(syn::GenericArgument::Lifetime(de)) = a.args.first() else { return None };
    if last.ident != "Visitor" {
        return None;
    }
    let de = de.to_string();
    let own = i.generics.lifetimes().any(|l| l.lifetime.to_string() != de) || has_life(i.self_ty.to_token_stream(), "'_");
    let read = i.generics.type_params().any(|t| has_life(t.bounds.to_token_stream(), &de))
        || i.generics.where_clause.iter().flat_map(|w| &w.predicates).any(|p| matches!(p, syn::WherePredicate::Type(t) if has_life(t.bounds.to_token_stream(), &de)));
    (own && read).then_some(de)
}

fn has_life(ts: TokenStream, life: &str) -> bool {
    let t: Vec<TokenTree> = ts.into_iter().collect();
    t.windows(2).any(|w| matches!(&w[0], TokenTree::Punct(p) if p.as_char() == '\'') && matches!(&w[1], TokenTree::Ident(i) if life[1..] == i.to_string()))
        || t.into_iter().any(|x| matches!(x, TokenTree::Group(g) if has_life(g.stream(), life)))
}

/// `invalid_length(.., &self)`'teki `&self`'lerin yeri (makro içindekiler dahil).
fn uses(ts: TokenStream, out: &mut Vec<std::ops::Range<usize>>) {
    let t: Vec<TokenTree> = ts.into_iter().collect();
    for (k, x) in t.iter().enumerate() {
        let TokenTree::Group(g) = x else { continue };
        uses(g.stream(), out);
        let called = k > 0 && matches!(&t[k - 1], TokenTree::Ident(i) if ["invalid_type", "invalid_value", "invalid_length"].contains(&i.to_string().as_str()));
        if !called {
            continue;
        }
        let mut a: Vec<TokenTree> = g.stream().into_iter().collect();
        if matches!(a.last(), Some(TokenTree::Punct(p)) if p.as_char() == ',') {
            a.pop();
        }
        if let [.., TokenTree::Punct(c), TokenTree::Punct(r), TokenTree::Ident(s)] = a.as_slice()
            && c.as_char() == ','
            && r.as_char() == '&'
            && s == "self"
        {
            out.push(r.span().byte_range().start..s.span().byte_range().end);
        }
    }
}

fn helper(name: &str, de: &str, serde: &str, gate: &str) -> String {
    format!(
        "/// rattle-tr: hata metnine okuyucuyu, okuma ömrünü adında taşıyarak verir.
{gate}struct {name}<'r2r, {de}, R2rV> {{
    visitor: &'r2r R2rV,
    lifetime: ::core::marker::PhantomData<&{de} ()>,
}}

{gate}impl<'r2r, {de}, R2rV: {serde}::de::Visitor<{de}>> {name}<'r2r, {de}, R2rV> {{
    fn new(visitor: &'r2r R2rV) -> Self {{
        {name} {{ visitor, lifetime: ::core::marker::PhantomData }}
    }}
}}

{gate}impl<'r2r, {de}, R2rV: {serde}::de::Visitor<{de}>> {serde}::de::Expected for {name}<'r2r, {de}, R2rV> {{
    fn fmt(&self, f: &mut ::core::fmt::Formatter) -> ::core::fmt::Result {{
        self.visitor.expecting(f)
    }}
}}

"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn visitor(generics: &str, ty: &str, bound: &str) -> String {
        format!("impl<{generics}> Visitor<'de> for {ty} where {bound} {{ fn visit_seq<A>(self, s: A) -> R {{ tri!(s.go().ok_or(Error::invalid_length(1, &self))); Err(E::invalid_value(x(&self), &self,)) }} }}")
    }

    #[test]
    fn own_lifetime_and_read_type() {
        for (g, ty, b) in [("'de, 'a, T: Deserialize<'de>", "V<'a, T>", ""), ("'de, T", "V<'_, T>", "T: Deserialize<'de>")] {
            let (t, n) = convert(&visitor(g, ty, b), "::serde").unwrap();
            assert_eq!(n, 2, "{t}");
            assert!(syn::parse_file(&t).is_ok(), "{t}");
            assert!(t.contains("invalid_length(1, &__R2rBeklenen1::new(&self))"), "{t}");
            assert!(t.contains("x(&self), &__R2rBeklenen1::new(&self),"), "{t}");
        }
    }

    #[test]
    fn others_stay() {
        assert!(convert(&visitor("'de", "V", ""), "::serde").is_none());
        assert!(convert(&visitor("'de, 'a", "V<'a>", ""), "::serde").is_none());
        assert!(convert(&visitor("'de, T: Deserialize<'de>", "V<T>", ""), "::serde").is_none());
        assert!(convert(&visitor("'de, 'a, T: Deserialize<'de>", "V<'a, T>", "").replace("&self", "&\"x\""), "::serde").is_none());
    }
}
