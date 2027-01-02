//! `map.get("anahtar")`, `map["anahtar"]` (indexmap'in testleri): genel `Q: ?Sized` parametresi `str` olur, Rattle'da
//! olamaz. Testlerde, `&Q` alan işlevlere verilen metin `&"anahtar"` diye yazılır; `Q` o zaman `&str`'dir. Anahtarları
//! `&str` olan haritada anlamı aynıdır. Anahtarı `String` olan haritanın testi derlenmez, Rattle'da kapanır.

use crate::dilim::{Texts, items_deep};
use crate::sargi::start_of;
use crate::soyut::{Edit, apply, each_crate, toks};
use crate::uyum::off_in_rattle;
use std::collections::HashSet;
use std::path::Path;
use syn::spanned::Spanned;
use syn::visit::{self, Visit};

pub(crate) fn run(root: &Path) -> Vec<String> {
    each_crate(root, |before: &Texts, _, attempt| {
        let names = takers(before);
        if names.is_empty() {
            return None;
        }
        // (dosya, testin başı, metinlerin yerleri)
        let tests: Vec<(usize, usize, Vec<Edit>)> = before.iter().enumerate().flat_map(|(k, (_, t))| borrowed(t, &names).into_iter().map(move |(at, e)| (k, at, e))).collect();
        if tests.is_empty() {
            return None;
        }
        // Yazılamayan testin aranan anahtarı `String`'dir: `str` ile aranmadan olmaz, Rattle'da kapanır.
        let with = |good: &[bool]| -> Texts {
            let mut all: Vec<Vec<Edit>> = before.iter().map(|_| vec![]).collect();
            for ((k, at, e), good) in tests.iter().zip(good) {
                if *good { all[*k].extend(e.iter().cloned()) } else { all[*k].push((*at..*at, format!("{}\n    ", crate::aile::OFF))) }
            }
            before.iter().zip(all).map(|((p, t), e)| (p.clone(), apply(t, e))).collect()
        };
        let mut good = vec![true; tests.len()];
        if !attempt(&with(&good)) {
            good = vec![false; tests.len()];
            for k in 0..tests.len() {
                good[k] = true;
                good[k] = attempt(&with(&good));
            }
            if !attempt(&with(&good)) {
                return Some(Err("testlerde aranan metinler `&\"..\"` diye yazılamadı"));
            }
        }
        let (n, shut) = (good.iter().filter(|g| **g).count(), good.iter().filter(|g| !**g).count());
        let more = if shut == 0 { String::new() } else { format!("; `String` anahtarı metinle arayan {shut} test Rattle'da kapalı") };
        Some(Ok(format!("genel aramaya metin veren {n} test onu `&\"..\"` diye yazıyor{more}")))
    })
}

/// `fn get<Q: ?Sized>(&self, key: &Q)` ve `fn get_many<Q: ?Sized>(.., keys: [&Q; N])` biçimindeki yöntemlerin adları.
fn takers(texts: &Texts) -> HashSet<String> {
    let mut out = HashSet::new();
    for (_, t) in texts {
        let Ok(ast) = syn::parse_file(t) else { continue };
        let mut items = vec![];
        items_deep(&ast.items, &mut items);
        for i in items {
            let syn::Item::Impl(im) = i else { continue };
            for x in &im.items {
                let syn::ImplItem::Fn(f) = x else { continue };
                let bounds = toks(&f.sig.generics) + &f.sig.generics.where_clause.as_ref().map(toks).unwrap_or_default();
                let of = |q: &syn::Ident| {
                    bounds.contains("? Sized")
                        && f.sig.inputs.iter().any(|a| matches!(a, syn::FnArg::Typed(a) if toks(&a.ty) == format!("& {q}") || toks(&a.ty).starts_with(&format!("[& {q} ;"))))
                };
                if f.sig.generics.type_params().any(|p| of(&p.ident)) {
                    out.insert(f.sig.ident.to_string());
                }
            }
        }
    }
    out
}

/// Her test işlevi için: başı ve içindeki metinlerin önüne gelecek `&`'ler.
fn borrowed(text: &str, names: &HashSet<String>) -> Vec<(usize, Vec<Edit>)> {
    struct V<'a>(&'a HashSet<String>, Vec<Edit>);
    impl V<'_> {
        fn text(&mut self, e: &syn::Expr) {
            match e {
                syn::Expr::Lit(l) if matches!(l.lit, syn::Lit::Str(_)) => {
                    let at = l.span().byte_range().start;
                    self.1.push((at..at, "&".into()));
                }
                syn::Expr::Array(a) => a.elems.iter().for_each(|e| self.text(e)),
                _ => {}
            }
        }
    }
    impl<'v> Visit<'v> for V<'_> {
        fn visit_expr_method_call(&mut self, e: &'v syn::ExprMethodCall) {
            if self.0.contains(&e.method.to_string()) {
                e.args.iter().for_each(|a| self.text(a));
            }
            visit::visit_expr_method_call(self, e);
        }
        fn visit_expr_index(&mut self, e: &'v syn::ExprIndex) {
            self.text(&e.index);
            visit::visit_expr_index(self, e);
        }
        fn visit_macro(&mut self, m: &'v syn::Macro) {
            if let Ok(args) = m.parse_body_with(syn::punctuated::Punctuated::<syn::Expr, syn::Token![,]>::parse_terminated) {
                let mut inner = V(self.0, vec![]);
                args.iter().for_each(|e| inner.visit_expr(e));
                self.1.extend(inner.1);
            }
        }
    }
    let Ok(ast) = syn::parse_file(text) else { return vec![] };
    let mut items = vec![];
    items_deep(&ast.items, &mut items);
    let mut out = vec![];
    for i in items {
        let syn::Item::Fn(f) = i else { continue };
        if off_in_rattle(&f.attrs) || !f.attrs.iter().any(|a| toks(a).replace(' ', "") == "#[test]") {
            continue;
        }
        let mut v = V(names, vec![]);
        v.visit_block(&f.block);
        if !v.1.is_empty() {
            out.push((start_of(&f.attrs, f.span()), v.1));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aranan_metin_odunc_verilir() {
        let src = "impl<K> M<K> { fn get<Q>(&self, k: &Q) where Q: ?Sized + Hash {} fn many<Q: ?Sized, const N: usize>(&self, k: [&Q; N]) {} fn put(&self, k: &str) {} }
#[test]
fn t() { m.put(\"a\"); m.get(\"a\"); assert_eq!(m.many([\"a\", \"b\"]), m[\"c\"]); }
fn g() { m.get(\"a\"); }";
        let names = takers(&vec![("src/lib.rs".into(), src.into())]);
        let t = apply(src, borrowed(src, &names).remove(0).1);
        assert!(t.contains("{ m.put(\"a\"); m.get(&\"a\"); assert_eq!(m.many([&\"a\", &\"b\"]), m[&\"c\"]); }\nfn g() { m.get(\"a\"); }"), "{t}");
    }
}
