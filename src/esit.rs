//! Rust'ta da Rattle'da da aynı anlama gelen yazımlar: ikiz gerekmez, tek biçim iki derleyicide de geçer.
//! - `x as *const _` → `x.cast()`: hedefi sonradan çözülen dönüşümü Rattle reddeder, `cast`'i kabul eder.
//! - `impl Tr for str { fn f(&self) -> Self::Owned }` → `String` (dilimde `Vec<T>`): Rattle dilim impl'inin
//!   imzasında ilişkili tip istemiyor (heck).
//! - iki `ManuallyDrop` alanlı yerel `union` ile dönüştürme → `mem::transmute_copy` (crossbeam-utils, zerocopy).
//! - `drop_in_place(dilim as *mut [A] as *mut [T])` → öğe öğe (Rattle'da boyutsuz işaretçi yok; generic-array).

use crate::dilim::{Texts, items_deep, write_all};
use crate::soyut::{Edit, apply, each_crate, toks};
use std::path::Path;
use syn::spanned::Spanned;
use syn::visit::{self, Visit};

type Outcome = Option<Result<String, &'static str>>;
type Attempt<'a> = &'a dyn Fn(&Texts) -> bool;

pub(crate) fn run(root: &Path) -> Vec<String> {
    let mut out = each_crate(root, |b, _, a| each_edit(b, a, open_casts, "`as *const _` dönüşümü `.cast()` ile yazıldı"));
    out.extend(each_crate(root, |b, _, a| each_edit(b, a, owned_in_unsized_impls, "`str`/dilim impl'inde `Self::Owned` açık tipiyle yazıldı")));
    out.extend(each_crate(root, |b, _, a| each_edit(b, a, union_transmutes, "`union` ile dönüştürme `mem::transmute_copy` ile yazıldı")));
    out.extend(each_crate(root, |b, _, a| each_edit(b, a, slice_drops, "dilimin yerinde bırakılması öğe öğe yazıldı")));
    out
}

/// `#![deny(warnings)]` (http): Rattle biçiminde kalan zararsız bir uyarı (gereksiz `unsafe`) hataya dönmesin.
/// Rust'taki denetim aynen kalır.
pub(crate) fn deny_only_in_rust(root: &Path) -> Vec<String> {
    each_crate(root, |before, li, attempt| {
        let ast = parse(&before[li].1)?;
        let edits: Vec<Edit> = ast
            .attrs
            .iter()
            .filter(|a| a.path().is_ident("deny") && toks(a).split(|c: char| !c.is_alphanumeric()).any(|w| w == "warnings"))
            .filter_map(|a| {
                let r = a.meta.span().byte_range();
                let meta = before[li].1.get(r.clone())?;
                Some((r, format!("cfg_attr(not(feature = \"rattle\"), {meta})")))
            })
            .collect();
        if edits.is_empty() {
            return None;
        }
        let mut texts = before.clone();
        texts[li].1 = apply(&before[li].1, edits);
        if !attempt(&texts) {
            return Some(Err("`deny(warnings)` Rust'a ayrılamadı"));
        }
        Some(Ok("`deny(warnings)` yalnız Rust derlemesinde (Rattle biçiminde zararsız uyarılar kalabilir)".into()))
    })
}

/// Önce hepsini birden dener; olmazsa tek tek, derlenenler kalır.
fn each_edit(before: &Texts, attempt: Attempt, find: impl Fn(&str) -> Vec<Edit>, what: &str) -> Outcome {
    let found: Vec<Vec<Edit>> = before.iter().map(|(_, t)| find(t)).collect();
    let total: usize = found.iter().map(Vec::len).sum();
    if total == 0 {
        return None;
    }
    let with = |keep: &dyn Fn(usize, usize) -> bool| -> Texts {
        before
            .iter()
            .enumerate()
            .map(|(i, (f, t))| {
                let e = found[i].iter().enumerate().filter(|(j, _)| keep(i, *j)).map(|(_, e)| e.clone()).collect();
                (f.clone(), apply(t, e))
            })
            .collect()
    };
    if attempt(&with(&|_, _| true)) {
        return Some(Ok(format!("{total} {what}")));
    }
    let mut good = std::collections::HashSet::new();
    for (i, f) in found.iter().enumerate() {
        for j in 0..f.len() {
            good.insert((i, j));
            if !attempt(&with(&|a, b| good.contains(&(a, b)))) {
                good.remove(&(i, j));
            }
        }
    }
    write_all(&with(&|a, b| good.contains(&(a, b))));
    if good.is_empty() {
        return Some(Err("iki dilde ortak yazım bulunamadı"));
    }
    Some(Ok(format!("{} {what} ({} tanesi derlenmedi, dokunulmadı)", good.len(), total - good.len())))
}

fn parse(t: &str) -> Option<syn::File> {
    syn::parse_file(t).ok()
}

// ---------------------------------------------------------------- as *const _

fn open_casts(text: &str) -> Vec<Edit> {
    struct V<'a>(&'a str, Vec<Edit>);
    impl<'ast> Visit<'ast> for V<'_> {
        fn visit_expr_cast(&mut self, c: &'ast syn::ExprCast) {
            let open = matches!(&*c.ty, syn::Type::Ptr(p) if matches!(&*p.elem, syn::Type::Infer(_)));
            // Kaynağı da dönüşüm olan ifadede (`&x as *const _ as *mut _`) yalnız dıştaki: aralıklar iç içe geçmesin.
            if open {
                let e = c.expr.span().byte_range();
                let paren = !matches!(&*c.expr, syn::Expr::Path(_) | syn::Expr::MethodCall(_) | syn::Expr::Call(_) | syn::Expr::Field(_) | syn::Expr::Paren(_));
                let src = &self.0[e.clone()];
                let src = if paren { format!("({src})") } else { src.to_string() };
                self.1.push((c.span().byte_range(), format!("{src}.cast()")));
                return;
            }
            visit::visit_expr_cast(self, c);
        }
    }
    let Some(ast) = parse(text) else { return vec![] };
    let mut v = V(text, vec![]);
    v.visit_file(&ast);
    v.1
}

// ---------------------------------------------------------------- Self::Owned

fn owned_in_unsized_impls(text: &str) -> Vec<Edit> {
    struct V<'a>(&'a str, Vec<Edit>);
    impl<'ast> Visit<'ast> for V<'_> {
        fn visit_type_path(&mut self, t: &'ast syn::TypePath) {
            if toks(t) == "Self :: Owned" {
                self.1.push((t.span().byte_range(), self.0.to_string()));
            }
            visit::visit_type_path(self, t);
        }
    }
    let Some(ast) = parse(text) else { return vec![] };
    let mut items = vec![];
    items_deep(&ast.items, &mut items);
    let mut out = vec![];
    for it in items {
        let syn::Item::Impl(i) = it else { continue };
        if i.trait_.is_none() || i.items.iter().any(|x| matches!(x, syn::ImplItem::Type(_))) {
            continue;
        }
        let root = if text.contains("alloc::") { "alloc" } else { "std" };
        let owned = match &*i.self_ty {
            syn::Type::Path(p) if p.path.is_ident("str") => format!("{root}::string::String"),
            syn::Type::Slice(s) => format!("{root}::vec::Vec<{}>", toks(&s.elem)),
            _ => continue,
        };
        let mut v = V(&owned, vec![]);
        for x in &i.items {
            v.visit_impl_item(x);
        }
        out.extend(v.1);
    }
    out
}

// ---------------------------------------------------------------- union ile dönüştürme

fn union_transmutes(text: &str) -> Vec<Edit> {
    struct V(Vec<Edit>);
    impl V {
        fn body(&mut self, sig: &syn::Signature, b: &syn::Block) -> Option<()> {
            let inner = |t: &syn::Type| -> Option<String> {
                let syn::Type::Path(p) = t else { return None };
                let l = p.path.segments.last()?;
                let syn::PathArguments::AngleBracketed(a) = &l.arguments else { return None };
                (l.ident == "ManuallyDrop" && a.args.len() == 1).then(|| toks(&a.args[0]))
            };
            let (at, u) = b.stmts.iter().enumerate().find_map(|(k, s)| match s {
                syn::Stmt::Item(syn::Item::Union(u)) => Some((k, u)),
                _ => None,
            })?;
            let fields: Vec<_> = u.fields.named.iter().collect();
            let [a, b2] = &fields[..] else { return None };
            let (from, to) = (inner(&a.ty)?, inner(&b2.ty)?);
            // Tek girdi `from` tipinde, çıktı `to` tipinde; kuyruk ifade birliği kurup öteki alanını okur.
            let [syn::FnArg::Typed(p)] = &sig.inputs.iter().collect::<Vec<_>>()[..] else { return None };
            let syn::ReturnType::Type(_, ret) = &sig.output else { return None };
            let syn::Pat::Ident(name) = &*p.pat else { return None };
            if toks(&p.ty) != from || toks(ret) != to {
                return None;
            }
            let (last, tail) = match b.stmts.last()? {
                s @ syn::Stmt::Expr(e, None) => (s, e),
                _ => return None,
            };
            let t = toks(tail).replace(' ', "");
            let (un, fa, fb, n) = (&u.ident, a.ident.as_ref()?, b2.ident.as_ref()?, &name.ident);
            let made = t.contains(&format!("{un}{{{fa}:ManuallyDrop::new({n})")) || t.contains(&format!("{un}::<{from},{to}>{{{fa}:ManuallyDrop::new({n})").replace(' ', ""));
            if !made || !t.contains(&format!("}}.{fb}")) || t.matches(&un.to_string()).count() != 1 {
                return None;
            }
            // Birlik yalnız kuyrukta geçsin.
            if b.stmts.iter().enumerate().any(|(k, s)| k != at && !std::ptr::eq(s, last) && toks(s).contains(&un.to_string())) {
                return None;
            }
            let us = u.span().byte_range();
            let start = u.attrs.iter().map(|x| x.span().byte_range().start).min().unwrap_or(us.start).min(us.start);
            self.0.push((start..us.end, String::new()));
            self.0.push((
                tail.span().byte_range(),
                format!("{{\n        // rattle-tr: `union` yerine aynı baytları okuyan çağrı (rust2rattle)\n        let r2r_yeni = unsafe {{ ::core::mem::transmute_copy::<{from}, {to}>(&{n}) }};\n        ::core::mem::forget({n});\n        r2r_yeni\n    }}"),
            ));
            Some(())
        }
    }
    impl<'ast> Visit<'ast> for V {
        fn visit_item_fn(&mut self, f: &'ast syn::ItemFn) {
            self.body(&f.sig, &f.block);
            visit::visit_item_fn(self, f);
        }
        fn visit_impl_item_fn(&mut self, f: &'ast syn::ImplItemFn) {
            self.body(&f.sig, &f.block);
            visit::visit_impl_item_fn(self, f);
        }
    }
    let Some(ast) = parse(text) else { return vec![] };
    let mut v = V(vec![]);
    v.visit_file(&ast);
    // İki parça tek düzenleme olsun: biri olmadan öteki derlenmez.
    v.0.chunks(2)
        .map(|c| {
            let (a, b) = (&c[0], &c[1]);
            (a.0.start..b.0.end, format!("{}{}", &text[a.0.end..b.0.start], b.1))
        })
        .collect()
}

// ---------------------------------------------------------------- dilimi yerinde bırakma

fn slice_drops(text: &str) -> Vec<Edit> {
    struct V<'a>(&'a str, Vec<Edit>);
    /// `*mut [T]` → `T`
    fn slice_ptr(t: &syn::Type) -> Option<String> {
        let syn::Type::Ptr(p) = t else { return None };
        let syn::Type::Slice(s) = &*p.elem else { return None };
        p.mutability.map(|_| toks(&s.elem))
    }
    impl<'ast> Visit<'ast> for V<'_> {
        fn visit_expr_call(&mut self, c: &'ast syn::ExprCall) {
            if let syn::Expr::Path(p) = &*c.func
                && p.path.segments.last().is_some_and(|s| s.ident == "drop_in_place")
                && c.args.len() == 1
                && let syn::Expr::Cast(outer) = &c.args[0]
                && let Some(to) = slice_ptr(&outer.ty)
            {
                let (src, from) = match &*outer.expr {
                    syn::Expr::Cast(i) => (&i.expr, slice_ptr(&i.ty)),
                    _ => (&outer.expr, Some(to.clone())),
                };
                if let Some(from) = from {
                    let s = &self.0[src.span().byte_range()];
                    let f = &self.0[c.func.span().byte_range()];
                    let via = if from == to { String::new() } else { format!(" as *mut {to}") };
                    self.1.push((
                        c.span().byte_range(),
                        format!("for r2r_oge in ({s}).iter_mut() {{\n                {f}(r2r_oge as *mut {from}{via});\n            }}"),
                    ));
                    return;
                }
            }
            visit::visit_expr_call(self, c);
        }
    }
    let Some(ast) = parse(text) else { return vec![] };
    let mut v = V(text, vec![]);
    v.visit_file(&ast);
    v.1
}

#[cfg(test)]
mod tests {
    use super::*;

    fn done(f: fn(&str) -> Vec<Edit>, t: &str) -> String {
        apply(t, f(t))
    }

    #[test]
    fn acik_donusum() {
        let t = done(open_casts, "fn f(p: *const u8) { g(p.add(1) as *const _); h(&x as *mut _); k(p as *const u8); }");
        assert!(t.contains("g(p.add(1).cast())") && t.contains("h((&x).cast())") && t.contains("p as *const u8"), "{t}");
    }

    #[test]
    fn owned_tipi() {
        let t = done(owned_in_unsized_impls, "impl K for str { fn k(&self) -> Self::Owned { x() } }\nimpl K for A { fn k(&self) -> Self::Owned { x() } }");
        assert_eq!(t.matches("std::string::String").count(), 1, "{t}");
        assert_eq!(t.matches("Self::Owned").count(), 1, "{t}");
    }

    #[test]
    fn birlik() {
        let t = done(
            union_transmutes,
            "const unsafe fn t<S, D>(src: S) -> D {\n    #[repr(C)]\n    union U<S, D> { src: ManuallyDrop<S>, dst: ManuallyDrop<D> }\n    assert!(true);\n    unsafe { ManuallyDrop::into_inner(U { src: ManuallyDrop::new(src) }.dst) }\n}",
        );
        assert!(!t.contains("union U") && t.contains("transmute_copy::<S, D>(&src)") && t.contains("assert!(true)"), "{t}");
        assert!(syn::parse_file(&t).is_ok(), "{t}");
    }

    #[test]
    fn dilim_birakma() {
        let t = done(slice_drops, "fn d(s: &mut [M<T>]) { unsafe { ptr::drop_in_place(s.a(..2) as *mut [M<T>] as *mut [T]); } }");
        assert!(t.contains("(s.a(..2)).iter_mut()") && t.contains("as *mut M < T > as *mut T"), "{t}");
        assert!(syn::parse_file(&t).is_ok(), "{t}");
    }
}
