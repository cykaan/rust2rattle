//! Elle açılmış sabitleme izdüşümü (http-body-util'in `Either`'ı; pin-project'in makrosuz çıktısı):
//! `unsafe { match self.get_unchecked_mut() { Self::Left(x) => Proj::Left(Pin::new_unchecked(x)), .. } }`. Rattle'da
//! sabitleme dilin parçasıdır: `Pin::new_unchecked`'e giren alanlar `pin` olur, gövde aynı kalıbın güvenli hâlidir, `Unpin`
//! koşulu o alanların tiplerine yazılır. Rust'taki kod olduğu gibi kalır. `pin` sözdizimi Rust'ta ayrışmadığından tipin ikizi bir
//! makro çağrısının içindedir.

use crate::dilim::{Texts, items_deep};
use crate::sargi::start_of;
use crate::soyut::{Edit, apply, each_crate, toks};
use std::collections::HashMap;
use syn::spanned::Spanned;
use syn::visit::{self, Visit};

const ON: &str = "#[cfg(all(feature = \"rattle\", not(r2r_rustc)))]";
const OFF: &str = "#[cfg(any(not(feature = \"rattle\"), r2r_rustc))]";
const WRAP: &str = "macro_rules! __r2r_pinned {\n    ($($t:tt)*) => { $($t)* };\n}";

pub(crate) fn run(root: &std::path::Path) -> Vec<String> {
    each_crate(root, |before: &Texts, _, attempt| {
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
        Some(if attempt(&texts) {
            Ok(format!("elle açılmış {n} sabitleme izdüşümü Rattle'da dilin `pin` alanlarıyla"))
        } else {
            Err("sabitleme izdüşümü çevrilemedi")
        })
    })
}

/// Kalıptaki adlar → (varyant, alan). Yapıda varyant boştur.
#[derive(Default)]
struct Body<'t> {
    fields: HashMap<String, (String, String)>,
    pinned: Vec<(String, String)>,
    edits: Vec<Edit>,
    text: &'t str,
    /// Tanınmayan bir ham işlem.
    odd: bool,
}

impl<'v> Visit<'v> for Body<'_> {
    fn visit_pat(&mut self, p: &'v syn::Pat) {
        let variant = |p: &syn::Path| match p.segments.len() {
            1 if p.segments[0].ident == "Self" => Some(String::new()),
            2 if p.segments[0].ident == "Self" => Some(p.segments[1].ident.to_string()),
            _ => None,
        };
        match p {
            syn::Pat::TupleStruct(s) => {
                if let Some(v) = variant(&s.path) {
                    for (i, e) in s.elems.iter().enumerate() {
                        if let syn::Pat::Ident(x) = e {
                            self.fields.insert(x.ident.to_string(), (v.clone(), i.to_string()));
                        }
                    }
                }
            }
            syn::Pat::Struct(s) => {
                if let Some(v) = variant(&s.path) {
                    for f in &s.fields {
                        if let syn::Pat::Ident(x) = &*f.pat {
                            self.fields.insert(x.ident.to_string(), (v.clone(), toks(&f.member)));
                        }
                    }
                }
            }
            _ => {}
        }
        visit::visit_pat(self, p);
    }
    fn visit_expr_call(&mut self, c: &'v syn::ExprCall) {
        if toks(&c.func).ends_with("Pin :: new_unchecked") {
            let arg = c.args.first().map(toks).unwrap_or_default();
            match self.fields.get(&arg) {
                Some(f) => {
                    self.pinned.push(f.clone());
                    self.edits.push((c.span().byte_range(), arg));
                }
                None => self.odd = true,
            }
            return;
        }
        visit::visit_expr_call(self, c);
    }
    fn visit_expr_method_call(&mut self, c: &'v syn::ExprMethodCall) {
        if toks(&c.receiver) == "self" && c.args.is_empty() && (c.method == "get_unchecked_mut" || c.method == "get_ref") {
            self.edits.push((c.span().byte_range(), "self".into()));
            return;
        }
        self.odd |= c.method.to_string().contains("unchecked");
        visit::visit_expr_method_call(self, c);
    }
    fn visit_expr_unsafe(&mut self, u: &'v syn::ExprUnsafe) {
        self.edits.push((u.unsafe_token.span.byte_range(), String::new()));
        visit::visit_expr_unsafe(self, u);
    }
    fn visit_expr_unary(&mut self, u: &'v syn::ExprUnary) {
        self.odd |= matches!(u.op, syn::UnOp::Deref(_)) && self.text[u.span().byte_range()].contains("ptr");
        visit::visit_expr_unary(self, u);
    }
}

fn name_of(t: &syn::Type) -> Option<String> {
    if let syn::Type::Path(p) = t { p.path.segments.last().map(|s| s.ident.to_string()) } else { None }
}

fn port(text: &str) -> Option<(String, usize)> {
    if !text.contains("new_unchecked") || !text.contains("get_unchecked_mut") {
        return None;
    }
    let file = syn::parse_file(text).ok()?;
    let mut items = vec![];
    items_deep(&file.items, &mut items);
    let mut out: Vec<Edit> = vec![];
    let mut pins: HashMap<String, Vec<(String, String)>> = HashMap::new();
    let mut n = 0;
    for i in &items {
        let syn::Item::Impl(im) = i else { continue };
        let (None, Some(ty)) = (&im.trait_, name_of(&im.self_ty)) else { continue };
        for x in &im.items {
            let syn::ImplItem::Fn(f) = x else { continue };
            // `self: Pin<&mut Self>`
            let pinned_self = matches!(f.sig.inputs.first(), Some(syn::FnArg::Receiver(r)) if toks(&r.ty).replace(' ', "").contains("Pin<&") && r.colon_token.is_some());
            if !pinned_self {
                continue;
            }
            let mut b = Body { text, ..Default::default() };
            b.visit_block(&f.block);
            if b.pinned.is_empty() || b.odd {
                continue;
            }
            let at = start_of(&f.attrs, f.span());
            let r = f.span().byte_range();
            let twin = crate::aile::within(text, at..r.end, b.edits);
            out.push((at..at, format!("{OFF}\n    ")));
            out.push((r.end..r.end, format!("\n\n    {ON}\n    {twin}")));
            pins.entry(ty.clone()).or_default().extend(b.pinned);
            n += 1;
        }
    }
    if n == 0 {
        return None;
    }
    let mut wrap = true;
    for (ty, fields) in &pins {
        // Yıkıcısı olan tipte `drop` da `&pin mut self` isterdi.
        if items.iter().any(|i| matches!(i, syn::Item::Impl(m) if m.trait_.as_ref().is_some_and(|(_, p, _)| toks(p).ends_with("Drop")) && name_of(&m.self_ty).as_ref() == Some(ty)))
        {
            return None;
        }
        let def = items.iter().find(|i| matches!(i, syn::Item::Enum(e) if e.ident == ty) || matches!(i, syn::Item::Struct(s) if s.ident == ty))?;
        let (attrs, generics, parts): (_, _, Vec<(String, &syn::Fields)>) = match def {
            syn::Item::Enum(e) => (&e.attrs, &e.generics, e.variants.iter().map(|v| (v.ident.to_string(), &v.fields)).collect()),
            syn::Item::Struct(s) => (&s.attrs, &s.generics, vec![(String::new(), &s.fields)]),
            _ => return None,
        };
        let (mut edits, mut types): (Vec<Edit>, Vec<String>) = (vec![], vec![]);
        for (v, fs) in parts {
            for (i, f) in fs.iter().enumerate() {
                let own = f.ident.as_ref().map_or_else(|| i.to_string(), ToString::to_string);
                if fields.contains(&(v.clone(), own)) {
                    let at = f.ident.as_ref().map_or_else(|| f.ty.span().byte_range().start, |x| x.span().byte_range().start);
                    edits.push((at..at, "pin ".into()));
                    types.push(toks(&f.ty));
                }
            }
        }
        let (at, r) = (start_of(attrs, def.span()), def.span().byte_range());
        let twin = crate::aile::within(text, at..r.end, edits);
        out.push((at..at, format!("{OFF}\n")));
        let macro_ = if std::mem::take(&mut wrap) {
            format!("\n\n// rust2rattle: `pin` Rust'ta ayrışmaz; tip makronun içinde yalnız Rattle'da açılır.\n{ON}\n{WRAP}")
        } else {
            String::new()
        };
        types.dedup();
        let (g, a, w) = generics.split_for_impl();
        let mut preds: Vec<String> = w.iter().flat_map(|w| &w.predicates).map(toks).collect();
        preds.extend(types.iter().map(|t| format!("{t}: ::core::marker::Unpin")));
        // Tipin kendi `Unpin`'i pin-project'in yardımcı yapısıyla yazılmışsa yerine alanların koşulu geçer.
        let mut unpin = String::new();
        for i in &file.items {
            close_unpin(i, ty, &mut out, &mut unpin);
        }
        if !unpin.is_empty() {
            unpin = format!("\n\n{ON}\nimpl{} ::core::marker::Unpin for {ty}{} where {} {{}}", toks(&g), toks(&a), preds.join(", "));
        }
        out.push((r.end..r.end, format!("{macro_}\n{ON}\n__r2r_pinned! {{\n{twin}\n}}{unpin}")));
    }
    Some((apply(text, out), n))
}

/// `const _: () = { .. impl Unpin for Either<L, R> where __Origin<..>: Unpin {} .. }` Rattle'da kapanır.
fn close_unpin(i: &syn::Item, ty: &str, out: &mut Vec<Edit>, found: &mut String) {
    match i {
        syn::Item::Mod(m) => m.content.iter().flat_map(|(_, x)| x).for_each(|x| close_unpin(x, ty, out, found)),
        syn::Item::Const(c) if c.ident == "_" && toks(&c.expr).contains(&format!("Unpin for {ty} <")) => {
            let at = start_of(&c.attrs, c.span());
            out.push((at..at, format!("{OFF}\n")));
            found.push('x');
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: &str = "use std::pin::Pin;
/// Ya o ya bu.
#[derive(Debug)]
pub enum Either<L, R> {
    /// Sol.
    Left(L),
    Right { n: u8, body: R },
}
impl<L, R> Either<L, R> {
    /// İner.
    pub(crate) fn project(self: Pin<&mut Self>) -> proj::EitherProj<'_, L, R> {
        unsafe {
            match self.get_unchecked_mut() {
                Self::Left(left) => EitherProj::Left(Pin::new_unchecked(left)),
                Self::Right { n, body } => EitherProj::Right { n, body: Pin::new_unchecked(body) },
            }
        }
    }
    fn other(&self) {}
}
mod proj {
    const _: () = {
        pub struct __Origin<'__pin, L, R> { a: &'__pin (), l: L, r: R }
        impl<'__pin, L, R> Unpin for Either<L, R> where __Origin<'__pin, L, R>: Unpin {}
    };
}
";

    #[test]
    fn izdusum_guvenli_olur() {
        let (t, n) = port(S).expect("tanınır");
        assert_eq!(n, 1);
        syn::parse_file(&t).unwrap_or_else(|e| panic!("{e}\n{t}"));
        for w in [
            "Left(pin L)",
            "Right { n: u8, pin body: R }",
            "match self {",
            "Self::Left(left) => EitherProj::Left(left)",
            "EitherProj::Right { n, body: body }",
            "Unpin for Either< L , R > where L: ::core::marker::Unpin, R: ::core::marker::Unpin {}",
        ] {
            assert!(t.replace(' ', "").contains(&w.replace(' ', "")), "{w}\n----\n{t}");
        }
        assert_eq!(t.matches("macro_rules! __r2r_pinned").count(), 1);
        assert!(t.contains(&format!("{OFF}\n    const _")) || t.contains(&format!("{OFF}\nconst _")), "{t}");
        assert_eq!(t.matches("fn other").count(), 1);
    }

    #[test]
    fn taninmayan_kalir() {
        // Kalıptan gelmeyen bir yer sabitleniyor.
        assert!(port(&S.replace("Pin::new_unchecked(left)", "Pin::new_unchecked(&mut *x)")).is_none());
        // Yıkıcısı var.
        assert!(port(&format!("{S}impl<L, R> Drop for Either<L, R> {{ fn drop(&mut self) {{}} }}")).is_none());
    }
}
