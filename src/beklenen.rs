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
    let mut out = each_crate(root, name_lifetimes);
    out.extend(each_crate(root, wanted));
    out
}

/// Kısa döngülü serde'ye bağlanmış biçimde okuyucu `Host(visitor)`'dır, ya da işlevin kendi ömrüyledir
/// (`fn number<'any, V: Visitor<'any>>`): `&dyn Expected` olarak `serde::de::Wanted` ile verilir.
fn wanted(before: &Texts, _: usize, attempt: &dyn Fn(&Texts) -> bool) -> Option<Result<String, &'static str>> {
    let serde = before.iter().find_map(|(_, t)| host_path(t))?;
    let mut texts = before.clone();
    let mut n = 0;
    for (_, t) in &mut texts {
        let edits = wants(t, &serde);
        if !edits.is_empty() {
            n += edits.len();
            *t = apply(t, edits);
        }
    }
    if n == 0 {
        return None;
    }
    if !attempt(&texts) {
        return Some(Err("okuyucu hata metnine `Wanted` ile verilemedi"));
    }
    Some(Ok(format!("{n} yerde hata metnine verilen okuyucu, serde'nin `Wanted`'ıyla")))
}

/// `let visitor = ::serde::de::Host(visitor);` → `::serde`.
fn host_path(text: &str) -> Option<String> {
    let end = text.find("::de::Host(")?;
    let start = text[..end].rfind("= ")? + 2;
    let path = &text[start..end];
    path.chars().all(|c| c.is_alphanumeric() || c == '_' || c == ':').then(|| path.to_string())
}

fn wants(text: &str, serde: &str) -> Vec<Edit> {
    let Ok(all) = text.parse::<TokenStream>() else { return vec![] };
    let mut edits = vec![];
    hosted(all, serde, &mut edits);
    let Ok(ast) = syn::parse_file(text) else { return edits };
    let mut items = vec![];
    items_deep(&ast.items, &mut items);
    for it in items {
        let syn::Item::Impl(i) = it else { continue };
        for f in &i.items {
            if let syn::ImplItem::Fn(f) = f
                && let Some(name) = read_at_own_life(&f.sig)
            {
                lent(f.block.to_token_stream(), &name, &format!("&{serde}::de::Wanted::new(&{name})"), &mut edits);
            }
        }
    }
    edits
}

/// `fn number<'any, V: Visitor<'any>>(&mut self, visitor: V)` → `visitor`.
fn read_at_own_life(sig: &syn::Signature) -> Option<String> {
    let lives: Vec<String> = sig.generics.lifetimes().map(|l| l.lifetime.to_string()).collect();
    let reads = |b: TokenStream| {
        let t = b.to_string();
        t.contains("Visitor") && lives.iter().any(|l| has_life(b.clone(), l))
    };
    let named: Vec<String> = (sig.generics.type_params().filter(|t| reads(t.bounds.to_token_stream())).map(|t| t.ident.to_string()))
        .chain(sig.generics.where_clause.iter().flat_map(|w| &w.predicates).filter_map(|p| match p {
            syn::WherePredicate::Type(t) if reads(t.bounds.to_token_stream()) => Some(toks(&t.bounded_ty)),
            _ => None,
        }))
        .collect();
    sig.inputs.iter().find_map(|a| match a {
        syn::FnArg::Typed(a) if named.contains(&toks(&a.ty)) => Some(toks(&a.pat)),
        _ => None,
    })
}

fn hosted(ts: TokenStream, serde: &str, edits: &mut Vec<Edit>) {
    let t: Vec<TokenTree> = ts.into_iter().collect();
    for (k, x) in t.iter().enumerate() {
        if let TokenTree::Ident(l) = x
            && l == "let"
            && let Some(TokenTree::Ident(name)) = t.get(k + 1)
            && let Some(end) = t[k..].iter().position(|x| matches!(x, TokenTree::Punct(p) if p.as_char() == ';'))
            && let [.., TokenTree::Ident(host), TokenTree::Group(g)] = &t[k..k + end]
            && host == "Host"
            && g.stream().to_string() == name.to_string()
        {
            let rest = t[k + end..].iter().cloned().collect();
            lent(rest, &name.to_string(), &format!("&{serde}::de::Wanted::new(&{name}.0)"), edits);
        } else if let TokenTree::Group(g) = x {
            hosted(g.stream(), serde, edits);
        }
    }
}

/// Bir çağrıya tek başına verilen `&visitor`'lar.
fn lent(ts: TokenStream, name: &str, new: &str, edits: &mut Vec<Edit>) {
    let t: Vec<TokenTree> = ts.into_iter().collect();
    for (k, x) in t.iter().enumerate() {
        match x {
            TokenTree::Group(g) => {
                let done = k > 0 && matches!(&t[k - 1], TokenTree::Ident(i) if i == "new");
                if !done {
                    lent(g.stream(), name, new, edits);
                }
            }
            TokenTree::Ident(i)
                if i == name
                    && k > 0
                    && matches!(&t[k - 1], TokenTree::Punct(p) if p.as_char() == '&')
                    && (k == 1 || matches!(&t[k - 2], TokenTree::Punct(p) if p.as_char() == ','))
                    && t.get(k + 1).is_none_or(|x| matches!(x, TokenTree::Punct(p) if p.as_char() == ',')) =>
            {
                edits.push((t[k - 1].span().byte_range().start..i.span().byte_range().end, new.into()));
            }
            _ => {}
        }
    }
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
    fn wanted_of_the_format() {
        let go = |t: &str| apply(t, wants(t, "::serde"));
        let m = "macro_rules! m { ($x:ident) => { fn $x(self, visitor: V) { let visitor = ::serde::de::Host(visitor); match self { A(n) => n.any(visitor.0), _ => Err(self.bad(&visitor)) } } } }";
        assert_eq!(host_path(m).unwrap(), "::serde");
        assert!(go(m).contains("self.bad(&::serde::de::Wanted::new(&visitor.0))"), "{}", go(m));
        let f = "impl<R> D<R> { fn n<'any, V>(&mut self, visitor: V) -> R where V: de::Visitor<'any> { self.bad(1, &visitor); f(&visitor.x) } }";
        assert!(go(f).contains("self.bad(1, &::serde::de::Wanted::new(&visitor)); f(&visitor.x)"), "{}", go(f));
        for stays in ["impl<'de> D<'de> { fn n<V: Visitor<'de>>(self, visitor: V) { bad(&visitor) } }", "fn n() { let visitor = ::serde::de::Host(visitor); W::new(&visitor) }"] {
            assert_eq!(go(stays), stays);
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
