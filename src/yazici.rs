//! `value.serialize(&mut ser)`, `ser: Serializer<W, CompactFormatter>` iken: kanıt, yazıcının bütün metotlarını o somut
//! tipte tek işlevde kurar ve antt'nin adım sınırını aşar (serde_json'ın `to_writer`'ı). Çağrı, yazıcının impl'iyle aynı
//! genel parametreleri alan küçük bir yardımcıdan geçer: metotlar bir kez, genel hâliyle kurulur.

use crate::dilim::items_deep;
use crate::soyut::{Edit, apply, each_crate, toks};
use std::path::Path;
use syn::spanned::Spanned;

pub(crate) fn run(root: &Path) -> Vec<String> {
    each_crate(root, |before, li, attempt| {
        let names = crate::bicim::serde_name(&before[li].0.parent()?.parent()?.join("Cargo.toml"));
        if names.is_empty() {
            return None;
        }
        let (mut texts, mut n) = (before.clone(), 0);
        for (_, t) in &mut texts {
            if let Some((new, k)) = convert(t, &crate::bicim::serde_in(&names, t)) {
                *t = new;
                n += k;
            }
        }
        if n == 0 {
            return None;
        }
        if !attempt(&texts) {
            return Some(Err("somut yazıcıya yazma genel yardımcıya taşınamadı"));
        }
        Some(Ok(format!("{n} yerde somut yazıcıya yazma, yazıcının genel yardımcısından")))
    })
}

fn convert(text: &str, serde: &str) -> Option<(String, usize)> {
    let ast = syn::parse_file(text).ok()?;
    let mut items = vec![];
    items_deep(&ast.items, &mut items);
    let (own, helper, at) = items.iter().find_map(|i| if let syn::Item::Impl(i) = i { writer(i, serde) } else { None })?;
    let mut edits: Vec<Edit> = vec![];
    for it in &ast.items {
        let syn::Item::Fn(f) = it else { continue };
        for s in &f.block.stmts {
            let syn::Stmt::Expr(syn::Expr::MethodCall(m), None) = s else { continue };
            let Some(syn::Expr::Reference(r)) = m.args.first() else { continue };
            if m.method != "serialize" || m.args.len() != 1 || r.mutability.is_none() || !made_here(f, &toks(&r.expr), &own) {
                continue;
            }
            let part = |s: proc_macro2::Span| &text[s.byte_range()];
            edits.push((m.span().byte_range(), format!("__r2r_yaz({}, {})", part(m.receiver.span()), part(r.span()))));
        }
    }
    let n = edits.len();
    if n == 0 {
        return None;
    }
    edits.push((at..at, helper));
    Some((apply(text, edits), n))
}

/// `let mut ser = Serializer::new(writer);`
fn made_here(f: &syn::ItemFn, name: &str, own: &str) -> bool {
    f.block.stmts.iter().any(|s| {
        let syn::Stmt::Local(l) = s else { return false };
        let syn::Pat::Ident(p) = &l.pat else { return false };
        let Some(syn::LocalInit { expr, .. }) = &l.init else { return false };
        let syn::Expr::Call(c) = &**expr else { return false };
        let syn::Expr::Path(c) = &*c.func else { return false };
        p.ident == name && c.path.segments.len() == 2 && c.path.segments[0].ident == own
    })
}

/// `impl<'a, W, F> Serializer for &'a mut Serializer<W, F> where ..` → tipin adı, yardımcı ve yeri.
fn writer(i: &syn::ItemImpl, serde: &str) -> Option<(String, String, usize)> {
    if i.trait_.as_ref()?.1.segments.last()?.ident != "Serializer" {
        return None;
    }
    let syn::Type::Reference(r) = &*i.self_ty else { return None };
    let syn::Type::Path(p) = &*r.elem else { return None };
    let own = p.path.segments.last()?.ident.to_string();
    // Yalnız `&mut`'un ömrü varsa ve tür parametresi varsa.
    if r.mutability.is_none() || i.generics.lifetimes().any(|l| Some(&l.lifetime) != r.lifetime.as_ref()) || i.generics.type_params().next().is_none() {
        return None;
    }
    let ty = |name: &str| {
        i.items.iter().find_map(|x| {
            if let syn::ImplItem::Type(t) = x
                && t.ident == name
            {
                Some(toks(&t.ty))
            } else {
                None
            }
        })
    };
    let (ok, err) = (ty("Ok")?, ty("Error")?);
    let params: Vec<String> = i.generics.params.iter().filter(|p| !matches!(p, syn::GenericParam::Lifetime(_))).map(toks).collect();
    let whole: String = i.generics.where_clause.iter().flat_map(|w| &w.predicates).map(|p| format!("{}, ", toks(p))).collect();
    let gate: String = i.attrs.iter().filter(|a| a.path().is_ident("cfg")).map(|a| toks(a) + "\n").collect();
    let helper = format!(
        "/// rattle-tr: somut yazıcıya yazmanın kanıtı yazıcının genel hâlinden gelir.
{gate}#[inline]
fn __r2r_yaz<{}, R2rT: ?Sized + {serde}::Serialize>(value: &R2rT, ser: &mut {}) -> ::core::result::Result<{ok}, {err}> where {whole}{{
    {serde}::Serialize::serialize(value, ser)
}}

",
        params.join(", "),
        toks(&r.elem)
    );
    Some((own, helper, crate::sargi::start_of(&i.attrs, i.span())))
}

#[cfg(test)]
mod tests {
    use super::*;

    const IMPL: &str = "impl<'a, W, F> ser::Serializer for &'a mut Json<W, F> where W: Write, F: Fmt { type Ok = (); type Error = Error; }\n";

    #[test]
    fn through_the_helper() {
        let t = format!("{IMPL}pub fn to<W: Write, T: ?Sized + Serialize>(w: W, value: &T) -> Result<()> {{ let mut ser = Json::new(w); value.serialize(&mut ser) }}");
        let (new, n) = convert(&t, "::serde").unwrap();
        assert_eq!(n, 1);
        assert!(new.contains("{ let mut ser = Json::new(w); __r2r_yaz(value, &mut ser) }"), "{new}");
        assert!(new.starts_with("/// rattle-tr") && syn::parse_file(&new).is_ok(), "{new}");
        assert!(new.contains("fn __r2r_yaz<W, F, R2rT: ?Sized + ::serde::Serialize>"), "{new}");
    }

    #[test]
    fn others_stay() {
        for f in ["fn to<S>(value: &T, mut ser: S) -> R { value.serialize(&mut ser) }", "fn to(w: W) -> R { let mut ser = Other::new(w); value.serialize(&mut ser) }"] {
            assert!(convert(&format!("{IMPL}{f}"), "::serde").is_none());
        }
        assert!(
            convert("impl Serializer for &mut Plain { type Ok = (); type Error = E; } fn to(w: W) -> R { let mut ser = Plain::new(w); value.serialize(&mut ser) }", "::serde")
                .is_none()
        );
    }
}
