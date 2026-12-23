//! Kapalı özelliklerin ve Rattle'ın std'sindeki eksiklerin artığı (quick-xml).
//!
//! - `impl CowRef<'_, '_, str> { #[cfg(feature = "serialize")] fn .. }`: özellik kapalıyken boş kalan blok; Rattle
//!   `str`'ı tip parametresi saymadığından boşken de reddeder. İşe yarar öğesi kalmayan blok Rattle'da kapanır.
//! - `match e.kind() { K => match e.downcast::<T>() .., _ => .. }`: Rattle'ın `io::Error`'ı içindeki hatayı geri vermez.
//!   O kol Rattle'da kapanır, hata `_` koluna düşer: orada hatanın türü daha genel kalır.

use super::*;
use crate::soyut::{Edit, each_crate, toks};
use std::sync::atomic::{AtomicBool, Ordering};
use syn::spanned::Spanned;

/// `--serdesiz`: isteğe bağlı serde kısmına dokunulmaz (özellik Rattle'da kapalı kalır).
pub(crate) static NO_SERDE: AtomicBool = AtomicBool::new(false);

pub(crate) fn without_serde() -> bool {
    NO_SERDE.load(Ordering::Relaxed)
}

const OFF: &str = "#[cfg(not(feature = \"rattle\"))]";

pub(crate) fn run(root: &Path) -> Vec<String> {
    let mut out = each_crate(root, |before, li, attempt| {
        let dir = before[li].0.parent()?.parent()?.to_path_buf();
        let (enabled, _, _) = crate::port::default_features(&dir);
        crate::esit::each_edit(before, attempt, |t| empty_impls(t, &enabled), "kapalı özellikle boş kalan `str`/`[T]` impl'i Rattle'da kapalı")
    });
    out.extend(each_crate(root, |before, _, attempt| {
        crate::esit::each_edit(before, attempt, io_downcasts, "`io::Error` içindeki hatayı arayan kol Rattle'da kapalı (genel kola düşer)")
    }));
    out
}

fn off(attrs: &[syn::Attribute], enabled: &[String]) -> bool {
    attrs.iter().any(|a| a.path().is_ident("cfg") && a.parse_args::<syn::Meta>().ok().and_then(|m| crate::cfg_value(&m, enabled)) == Some(false))
}

fn empty_impls(text: &str, enabled: &[String]) -> Vec<Edit> {
    struct V<'e>(&'e [String], Vec<Edit>);
    impl<'a> Visit<'a> for V<'_> {
        fn visit_item_impl(&mut self, i: &'a syn::ItemImpl) {
            let all_off = !i.items.is_empty()
                && i.items.iter().all(|x| match x {
                    syn::ImplItem::Fn(f) => off(&f.attrs, self.0),
                    syn::ImplItem::Const(c) => off(&c.attrs, self.0),
                    _ => false,
                });
            let unsized_arg = matches!(&*i.self_ty, syn::Type::Path(p) if p.path.segments.last().is_some_and(|s| {
                matches!(&s.arguments, syn::PathArguments::AngleBracketed(a) if a.args.iter().any(|g| {
                    matches!(g, syn::GenericArgument::Type(syn::Type::Slice(_))) || matches!(g, syn::GenericArgument::Type(t) if toks(t) == "str")
                }))
            }));
            if i.trait_.is_none() && all_off && unsized_arg && !i.attrs.iter().any(|a| toks(a).contains("rattle")) {
                let at = i.span().byte_range().start;
                self.1.push((at..at, format!("{OFF}\n")));
            }
        }
    }
    let Ok(ast) = syn::parse_file(text) else { return vec![] };
    let mut v = V(enabled, vec![]);
    v.visit_file(&ast);
    v.1
}

fn io_downcasts(text: &str) -> Vec<Edit> {
    struct V(Vec<Edit>);
    impl<'a> Visit<'a> for V {
        fn visit_expr_match(&mut self, m: &'a syn::ExprMatch) {
            if let syn::Expr::MethodCall(k) = &*m.expr
                && k.method == "kind"
                && m.arms.iter().any(|a| matches!(a.pat, syn::Pat::Wild(_)) && a.guard.is_none())
            {
                let error = toks(&k.receiver);
                for a in &m.arms {
                    let body = toks(&a.body);
                    let taken = body.contains(&format!("{error} . downcast ::"));
                    if taken && !matches!(a.pat, syn::Pat::Wild(_)) && !a.attrs.iter().any(|x| toks(x).contains("rattle")) {
                        let at = a.span().byte_range().start;
                        self.0.push((at..at, format!("{OFF}\n")));
                    }
                }
            }
            visit::visit_expr_match(self, m);
        }
    }
    if !text.contains("downcast") {
        return vec![];
    }
    let Ok(ast) = syn::parse_file(text) else { return vec![] };
    let mut v = V(vec![]);
    v.visit_file(&ast);
    v.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bos_kalan_impl_kapanir() {
        let t = "impl<'a> C<'a, str> {\n    #[cfg(feature = \"s\")]\n    fn f() {}\n}\nimpl<'a> C<'a, str> { fn g() {} }\nimpl C<u8> {\n    #[cfg(feature = \"s\")]\n    fn f() {}\n}\n";
        let e = empty_impls(t, &[]);
        assert_eq!(e.len(), 1);
        assert_eq!(e[0].0.start, 0);
        assert!(empty_impls(t, &["s".to_string()]).is_empty());
    }

    #[test]
    fn io_hatasi_kolu_kapanir() {
        let t = "fn f(e: E) -> R { match e.kind() { K::A => match e.downcast::<X>() { Ok(x) => 1, Err(_) => 2 }, _ => 3 } }\nfn g(e: E) -> R { match e.kind() { K::A => match e.downcast::<X>() { Ok(x) => 1, Err(_) => 2 }, K::B => 3 } }\n";
        let new = crate::soyut::apply(t, io_downcasts(t));
        assert_eq!(new.matches(OFF).count(), 1);
        assert!(new.contains(&format!("{{ {OFF}\nK::A => match e")), "{new}");
    }
}
