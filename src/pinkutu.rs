//! `inner: Pin<Box<dyn Body + Send + 'static>>` üstünden `&self` alan yöntem (http-body-util'in `BoxBody`'si:
//! `self.inner.size_hint()`): Rattle'da sabitlenmiş `dyn` kutusunun yalnız `as_mut`'ı var. Boyutlu `Pin<Box<B>>`'nin ise her iki
//! yolu da çalışır. İkizde kutunun içine onu tutan küçük bir tip girer ve `dyn`, yöntemleri `&mut self`/`&self` alan bir ara
//! trait'in olur: `Box<dyn R2rPinnedBody>` ← `R2rHeldBody<B>(Pin<Box<B>>)`. Değer yine sabitlidir, `unsafe` yoktur.
//! Bir kutu fazla ayrılır. Rust kodu aynen kalır.

use crate::dilim::{Texts, items_deep};
use crate::sargi::start_of;
use crate::soyut::{Edit, PROOF_FEATURE, apply, each_crate, proof_feature, toks};
use crate::uyum::off_in_rattle;
use quote::ToTokens;
use std::collections::HashMap;
use syn::spanned::Spanned;
use syn::visit_mut::{self, VisitMut};

const OFF: &str = crate::aile::OFF;
const ON: &str = crate::aile::ON;

/// Sabitli `dyn` tutan alan.
struct Holder {
    field: String,
    /// `Body`
    tr: String,
    /// `Pin < Box < B > >`, `B` tutulan tip.
    held: String,
    /// `Box<dyn R2rPinnedBody<..> + ..>`
    ty: syn::Type,
}

pub(crate) fn run(root: &std::path::Path) -> Vec<String> {
    each_crate(root, |before: &Texts, li, attempt| {
        let mut texts = before.clone();
        let mut n = 0;
        for (_, t) in &mut texts {
            if let Some((new, k)) = port(t) {
                *t = new;
                n += k;
            }
        }
        if n == 0 {
            return None;
        }
        proof_feature(before, li)?;
        Some(if attempt(&texts) {
            Ok(format!("sabitlenmiş `dyn` kutusu tutan {n} tip Rattle'da güvenli bir ara trait üstünden"))
        } else {
            Err("sabitlenmiş `dyn` kutusunun ikizi yazılamadı")
        })
    })
}

fn port(text: &str) -> Option<(String, usize)> {
    if !text.contains("dyn ") || !text.contains("Pin<") {
        return None;
    }
    let file = syn::parse_file(text).ok()?;
    let mut items = vec![];
    items_deep(&file.items, &mut items);
    let mut held: HashMap<String, Holder> = items.iter().filter_map(|i| if let syn::Item::Struct(s) = i { holder(s) } else { None }).collect();
    // Yalnız trait'i alana aktararak uygulayan tipler.
    let mut middle: HashMap<String, String> = HashMap::new();
    let mut forwards: HashMap<String, bool> = HashMap::new();
    for i in &items {
        let syn::Item::Impl(im) = i else { continue };
        let Some(h) = named(&im.self_ty).and_then(|n| held.get(&n)) else { continue };
        if im.trait_.as_ref().is_none_or(|(_, t, _)| toks(t) != h.tr) {
            continue;
        }
        if let Some((code, shared)) = middle_trait(im, h) {
            middle.entry(h.tr.clone()).or_insert(code);
            forwards.insert(named(&im.self_ty)?, shared);
        }
    }
    held.retain(|n, _| forwards.get(n) == Some(&true));
    if held.is_empty() {
        return None;
    }

    let mut out: Vec<Edit> = vec![];
    for i in &items {
        match i {
            syn::Item::Struct(s) => {
                let Some(h) = held.get(&s.ident.to_string()) else { continue };
                let mut twin = s.clone();
                for f in &mut twin.fields {
                    if f.ident.as_ref().is_some_and(|x| *x == h.field) {
                        f.ty = h.ty.clone();
                    }
                }
                let r = start_of(&s.attrs, s.span())..s.span().byte_range().end;
                let first = middle.remove(&h.tr).map(|m| format!("\n\n{m}")).unwrap_or_default();
                out.push((r.clone(), format!("{OFF}\n{}\n\n{ON}\n{}{first}", &text[r], twin.to_token_stream())));
            }
            syn::Item::Impl(im) => {
                let Some(h) = named(&im.self_ty).and_then(|n| held.get(&n)) else { continue };
                let mut twin = im.clone();
                let mut v = Uses { h, made: 0, sent: 0, odd: false };
                v.visit_item_impl_mut(&mut twin);
                if v.odd {
                    return None;
                }
                let name = named(&im.self_ty)?;
                // `BoxBody::new(..)` çağıran impl (`Default`) de aynı ömrü ister.
                let calls = toks(im).contains(&format!("{name} :: "));
                if v.made + v.sent == 0 && !calls {
                    continue;
                }
                let mut lasting = twin.clone();
                for p in lasting.generics.type_params_mut() {
                    p.bounds.push(syn::parse_quote!('static));
                }
                let r = start_of(&im.attrs, im.span())..im.span().byte_range().end;
                let old = &text[r.clone()];
                let (twin, lasting) = (twin.to_token_stream(), lasting.to_token_stream());
                // Kutulama kanıtlı hedefte parametrelerin ömrünü de ister.
                let new = if v.made > 0 || calls && v.sent > 0 {
                    format!("{OFF}\n{old}\n\n#[cfg(all(feature = \"rattle\", not(feature = \"{PROOF_FEATURE}\")))]\n{twin}\n\n#[cfg(feature = \"{PROOF_FEATURE}\")]\n{lasting}")
                } else if calls {
                    format!("#[cfg(not(feature = \"{PROOF_FEATURE}\"))]\n{old}\n\n#[cfg(feature = \"{PROOF_FEATURE}\")]\n{lasting}")
                } else {
                    format!("{OFF}\n{old}\n\n{ON}\n{twin}")
                };
                out.push((r, new));
            }
            _ => {}
        }
    }
    let n = held.len();
    Some((apply(text, out), n))
}

fn named(t: &syn::Type) -> Option<String> {
    let syn::Type::Path(p) = t else { return None };
    Some(p.path.segments.last()?.ident.to_string())
}

fn only_arg(t: &syn::Type, name: &str) -> Option<syn::Type> {
    let syn::Type::Path(p) = t else { return None };
    let s = p.path.segments.last()?;
    let syn::PathArguments::AngleBracketed(a) = &s.arguments else { return None };
    match a.args.first()? {
        syn::GenericArgument::Type(t) if s.ident == name && a.args.len() == 1 => Some(t.clone()),
        _ => None,
    }
}

fn holder(s: &syn::ItemStruct) -> Option<(String, Holder)> {
    if off_in_rattle(&s.attrs) {
        return None;
    }
    s.fields.iter().find_map(|f| {
        let boxed = only_arg(&f.ty, "Pin")?;
        let syn::Type::TraitObject(mut object) = only_arg(&boxed, "Box")? else { return None };
        let whole = toks(&object);
        let syn::TypeParamBound::Trait(b) = object.bounds.first_mut()? else { return None };
        let last = b.path.segments.last_mut()?;
        let tr = last.ident.to_string();
        last.ident = quote::format_ident!("R2rPinned{tr}");
        (b.path.segments.len() == 1).then_some(())?;
        let ty = syn::parse_str(&toks(&boxed).replace(&whole, &toks(&object))).ok()?;
        Some((s.ident.to_string(), Holder { field: f.ident.as_ref()?.to_string(), tr, held: toks(&f.ty).replace(&whole, "R2rB"), ty }))
    })
}

/// Ara trait ile onu uygulayan tip; ikinci değer: `&self` alan bir yöntem var mı.
fn middle_trait(im: &syn::ItemImpl, h: &Holder) -> Option<(String, bool)> {
    let (mut decl, mut body) = (String::new(), String::new());
    let mut shared = false;
    for x in &im.items {
        match x {
            syn::ImplItem::Type(t) if t.generics.params.is_empty() => {
                decl += &format!("    type {};\n", t.ident);
                body += &format!("    type {0} = R2rB::{0};\n", t.ident);
            }
            syn::ImplItem::Fn(f) => {
                let mut sig = f.sig.clone();
                let syn::FnArg::Receiver(r) = sig.inputs.first()? else { return None };
                let by_ref = toks(r) == "& self";
                let pinned = toks(&r.ty) == "Pin < & mut Self >";
                if !(by_ref || pinned) {
                    return None;
                }
                shared |= by_ref;
                let args = sig
                    .inputs
                    .iter()
                    .skip(1)
                    .map(|a| match a {
                        syn::FnArg::Typed(t) if matches!(&*t.pat, syn::Pat::Ident(p) if p.mutability.is_none()) => Some(toks(&t.pat)),
                        _ => None,
                    })
                    .collect::<Option<Vec<_>>>()?
                    .join(", ");
                // Gövde yalnız alana aktarmalı.
                let target = if by_ref { format!("self . {}", h.field) } else { format!("self . {} . as_mut ()", h.field) };
                let [syn::Stmt::Expr(e, None)] = f.block.stmts.as_slice() else { return None };
                if toks(e) != format!("{target} . {} ({})", sig.ident, args.replace(", ", " , ")) {
                    return None;
                }
                if pinned {
                    *sig.inputs.first_mut()? = syn::parse_quote!(&mut self);
                }
                let sig_ = toks(&sig);
                decl += &format!("    {sig_};\n");
                let via = if by_ref { "self.0" } else { "self.0.as_mut()" };
                body += &format!("    {sig_} {{\n        {via}.{}({args})\n    }}\n", sig.ident);
            }
            _ => return None,
        }
    }
    let tr = &h.tr;
    Some((
        format!(
            "// rust2rattle: Rattle'da `Pin<Box<dyn {tr}>>`'nin `&self` alan yöntemi yok; değer kendi kutusunda sabitli kalır.\n{ON}\ntrait R2rPinned{tr} {{\n{decl}}}\n\n{ON}\nstruct R2rHeld{tr}<R2rB>({});\n\n{ON}\nimpl<R2rB: {tr}> R2rPinned{tr} for R2rHeld{tr}<R2rB> {{\n{body}}}",
            h.held
        ),
        shared,
    ))
}

/// Alanın kullanıldığı yerler: `T { inner: Box::pin(x) }` ve `self.inner.as_mut().yontem(..)`.
struct Uses<'a> {
    h: &'a Holder,
    made: usize,
    sent: usize,
    odd: bool,
}

impl VisitMut for Uses<'_> {
    fn visit_field_value_mut(&mut self, f: &mut syn::FieldValue) {
        if toks(&f.member) == self.h.field {
            let held = quote::format_ident!("R2rHeld{}", self.h.tr);
            let old = f.expr.clone();
            let made = if let syn::Expr::Call(c) = &old
                && let syn::Expr::Path(p) = &*c.func
                && toks(p).ends_with("Box :: pin")
            {
                let mut new = p.clone();
                new.path.segments.last_mut().unwrap().ident = quote::format_ident!("new");
                f.expr = syn::parse_quote!(#new(#held(#old)));
                true
            } else {
                false
            };
            self.made += usize::from(made);
            self.odd |= !made;
            return;
        }
        visit_mut::visit_field_value_mut(self, f);
    }

    fn visit_expr_method_call_mut(&mut self, m: &mut syn::ExprMethodCall) {
        let own = format!("self . {}", self.h.field);
        if toks(&m.receiver) == format!("{own} . as_mut ()") {
            *m.receiver = syn::parse_str(&own).unwrap();
            self.sent += 1;
        } else if toks(&m.receiver) == own {
            self.sent += 1;
        } else {
            visit_mut::visit_expr_mut(self, &mut m.receiver);
        }
        m.args.iter_mut().for_each(|a| self.visit_expr_mut(a));
    }

    fn visit_expr_field_mut(&mut self, f: &mut syn::ExprField) {
        // Tanınmayan kullanım.
        self.odd |= toks(&f.member) == self.h.field;
        visit_mut::visit_expr_field_mut(self, f);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SRC: &str = "/// a
pub struct P<D, E> { inner: Pin<Box<dyn Body<Data = D, Error = E> + Send + 'static>> }
impl<D, E> P<D, E> { pub fn new<B>(b: B) -> Self where B: Body<Data = D, Error = E> + Send + 'static { Self { inner: Box::pin(b) } } }
impl<D: Buf, E> Body for P<D, E> {
    type Data = D;
    type Error = E;
    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Data> { self.inner.as_mut().poll(cx) }
    fn end(&self) -> bool { self.inner.end() }
}
impl<D, E> Default for P<D, E> { fn default() -> Self { P::new(e()) } }
";

    #[test]
    fn sabitli_dyn_kutusu() {
        let (t, n) = port(SRC).unwrap();
        assert_eq!(n, 1);
        syn::parse_file(&t).unwrap_or_else(|e| panic!("{e}\n{t}"));
        let flat = t.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(flat.contains("inner : Box < dyn R2rPinnedBody < Data = D , Error = E > + Send + 'static >"), "{t}");
        assert!(flat.contains("Box :: new (R2rHeldBody (Box :: pin (b)))"), "{t}");
        assert!(flat.contains("fn poll (& mut self , cx : & mut Context < '_ >) -> Poll < Self :: Data > { self.0.as_mut().poll(cx) }"), "{t}");
        assert!(flat.contains("impl < D : 'static , E : 'static > P < D , E >"), "{t}");
        assert!(flat.contains("impl < D : 'static , E : 'static > Default for P < D , E >"), "{t}");
    }

    #[test]
    fn baska_kullanim_varsa_dokunmaz() {
        assert!(port(&SRC.replace("{ self.inner.end() }", "{ !self.inner.end() }")).is_none());
        assert!(port(&format!("{SRC}impl<D, E> P<D, E> {{ fn x(self) {{ drop(self.inner) }} }}")).is_none());
        // Yalnız `as_mut` kullanan tip zaten derlenir.
        assert!(port(&SRC.replace("    fn end(&self) -> bool { self.inner.end() }\n", "")).is_none());
    }
}
