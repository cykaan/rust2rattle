//! Ham adresle yapılan iki iş, Rattle'da güvenli kodla; Rust'ta özgün kod durur.
//!
//! 1. Dilimin birkaç elemanını birden değiştirmeye açmak: `let p = xs.as_mut_ptr(); at.map(|i| unsafe { &mut *p.add(i) })`.
//!    Rattle'da dilim, istenen yerlerden sırayla bölünür (`split_at_mut`). Aynı yer iki kez istenirse panikler.
//! 2. Süzerek çıkarma: `Vec`'in boyunu kısaltıp (`set_len`) kuyruğu ham adresle gezen yapı (indexmap'in `ExtractCore`'u).
//!    Rattle'da kuyruk `split_off` ile ayrılır, kalanlar geri eklenir; sonuç ve sıra aynıdır, yarıda bırakılırsa
//!    kuyruğun sızması da. Yalnız alanları ve adımları birebir bu olan yapı çevrilir.

use crate::aile::{ON, twin};
use crate::dilim::{Texts, items_deep};
use crate::soyut::{Edit, apply, each_crate, toks};
use crate::uyum::off_in_rattle;
use syn::spanned::Spanned;

const PICK: &str = r#"
// rattle-tr: birkaç elemanı birden ödünç verir; ham adres yerine dilim sırayla bölünür (rust2rattle).
#[cfg(feature = "rattle")]
fn r2r_pick<'a, T, const N: usize>(items: &'a mut [T], at: &[Option<usize>; N]) -> [Option<&'a mut T>; N] {
    let mut out: [Option<&'a mut T>; N] = ::core::array::from_fn(|_| None);
    let mut rest = items;
    let mut base = 0;
    loop {
        // Sıradaki en küçük yer.
        let mut next: Option<(usize, usize)> = None;
        for k in 0..N {
            if let Some(i) = at[k] {
                let nearer = match next {
                    None => true,
                    Some((_, n)) => i < n,
                };
                if i >= base && nearer {
                    next = Some((k, i));
                }
            }
        }
        let Some((k, i)) = next else { break };
        let (left, right) = ::core::mem::take(&mut rest).split_at_mut(i - base + 1);
        out[k] = left.last_mut();
        rest = right;
        base = i + 1;
    }
    out
}
"#;

pub(crate) fn run(root: &std::path::Path) -> Vec<String> {
    each_crate(root, |before, _, attempt| {
        let (mut picks, mut drains) = (0, 0);
        let after: Texts = before
            .iter()
            .map(|(p, t)| {
                let (t, n) = picked(t);
                picks += n;
                let (t, m) = drained(&t);
                drains += m;
                (p.clone(), t)
            })
            .collect();
        if picks + drains == 0 {
            return None;
        }
        Some(if attempt(&after) {
            Ok(format!("ham adresle yapılan {picks} çoklu ödünç ve {drains} süzerek çıkarma Rattle'da güvenli kodla"))
        } else {
            Err("çoklu ödünç ve süzerek çıkarma güvenli koda çevrilemedi")
        })
    })
}

/// `let p = xs.as_mut_ptr();` ve sonundaki `at.map(move |i| unsafe { &mut *p.add(i) })` (ya da `Option`'lı biçimi).
fn picked(text: &str) -> (String, usize) {
    let Ok(ast) = syn::parse_file(text) else { return (text.into(), 0) };
    let mut edits: Vec<Edit> = vec![];
    let mut n = 0;
    for i in &ast.items {
        let syn::Item::Fn(f) = i else { continue };
        if off_in_rattle(&f.attrs) {
            continue;
        }
        let Some((cut, new)) = pick_of(f, text) else { continue };
        let r = f.span().byte_range();
        twin(text, &f.attrs, f.span(), crate::aile::within(text, r, vec![(cut, new)]), &mut edits);
        n += 1;
    }
    if n == 0 {
        return (text.into(), 0);
    }
    (apply(text, edits).trim_end().to_string() + "\n" + PICK, n)
}

fn pick_of(f: &syn::ItemFn, text: &str) -> Option<(std::ops::Range<usize>, String)> {
    let [.., syn::Stmt::Local(l), syn::Stmt::Expr(last, None)] = &f.block.stmts[..] else { return None };
    let syn::Pat::Ident(p) = &l.pat else { return None };
    let syn::Expr::MethodCall(ptr) = &*l.init.as_ref()?.expr else { return None };
    let syn::Expr::Path(xs) = &*ptr.receiver else { return None };
    if ptr.method != "as_mut_ptr" {
        return None;
    }
    let (call, ok) = match last {
        syn::Expr::Call(c) if toks(&c.func) == "Ok" && c.args.len() == 1 => (c.args.first()?, true),
        e => (e, false),
    };
    let syn::Expr::MethodCall(m) = call else { return None };
    let syn::Expr::Closure(c) = m.args.first()? else { return None };
    if m.method != "map" || c.inputs.len() != 1 {
        return None;
    }
    let at = &text[m.receiver.span().byte_range()];
    let arg = toks(&c.inputs[0]);
    let body: String = toks(&c.body).chars().filter(|c| !c.is_whitespace()).collect();
    let (p, xs) = (p.ident.to_string(), toks(xs));
    let raw = |i: &str| [format!("unsafe{{&mut*({p}.add({i}))}}"), format!("unsafe{{&mut*{p}.add({i})}}")];
    let plain = raw(&arg).iter().any(|r| body == *r || body == format!("{{{r}}}"));
    let new = if plain {
        format!("r2r_pick({xs}, &{at}.map(Some)).map(|x| x.expect(\"the same index twice\"))")
    } else {
        let i = body.split_once("Some(")?.1.split_once(')')?.0;
        let arms = |r: &String| [format!("match{arg}{{Some({i})=>{{Some({r})}}None=>None,}}"), format!("match{arg}{{Some({i})=>Some({r}),None=>None,}}")];
        if !raw(i).iter().flat_map(arms).any(|a| body == a || body == format!("{{{a}}}")) {
            return None;
        }
        format!("r2r_pick({xs}, &{at})")
    };
    let new = if ok { format!("Ok({new})") } else { new };
    Some((l.span().byte_range().start..last.span().byte_range().end, new))
}

/// Ham adres üreten (`k as *const i32`) testler yalnız kanıtlı hedefte kapanır: Rattle'da ham adresin kuralı yok.
/// Öbür derlemelerde koşarlar.
pub(crate) fn address_tests(root: &std::path::Path) -> Vec<String> {
    each_crate(root, |before, li, attempt| {
        let mut n = 0;
        let after: Texts = before
            .iter()
            .map(|(p, t)| {
                let e = casting_tests(t);
                n += e.len();
                (p.clone(), apply(t, e))
            })
            .collect();
        if n == 0 {
            return None;
        }
        crate::soyut::proof_feature(before, li)?;
        Some(if attempt(&after) { Ok(format!("ham adres üreten {n} test kanıtlı hedefte kapalı")) } else { Err("ham adres üreten testler kapatılamadı") })
    })
}

fn casting_tests(text: &str) -> Vec<Edit> {
    struct Cast(bool);
    impl<'a> syn::visit::Visit<'a> for Cast {
        fn visit_expr_cast(&mut self, c: &'a syn::ExprCast) {
            self.0 |= matches!(&*c.ty, syn::Type::Ptr(_));
            syn::visit::visit_expr_cast(self, c);
        }
    }
    let Ok(ast) = syn::parse_file(text) else { return vec![] };
    let mut items = vec![];
    items_deep(&ast.items, &mut items);
    let mut out = vec![];
    for i in items {
        let syn::Item::Fn(f) = i else { continue };
        let test = f.attrs.iter().any(|a| toks(a).replace(' ', "") == "#[test]");
        if !test || off_in_rattle(&f.attrs) || f.attrs.iter().any(|a| toks(a).contains(crate::soyut::PROOF_FEATURE)) {
            continue;
        }
        let mut c = Cast(false);
        syn::visit::Visit::visit_block(&mut c, &f.block);
        if c.0 {
            let at = crate::sargi::start_of(&f.attrs, f.span());
            out.push((at..at, format!("#[cfg(not(feature = \"{}\"))] // rattle-tr: ham adres üretiyor; kanıtı yok\n", crate::soyut::PROOF_FEATURE)));
        }
    }
    out
}

/// Özgün yapının beklenen parçaları: (Rattle'daki karşılık yazılmadan önce) hepsi aynen olmalı.
const STEPS: [&str; 7] = [
    "map:&'amutCore<K,V>,new_len:usize,current:usize,end:usize",
    "assert_eq!(self.entries.len(),self.indices.len());unsafe{self.entries.set_len(range.start);}",
    "letold_len=self.map.indices.len();letmutnew_len=self.new_len;",
    "src.copy_to(dest,tail_len);new_len+=tail_len;",
    "ifnew_len!=old_len{self.map.rebuild_hash_table();}",
    "ifpred(&mut*item){self.current+=1;returnSome(item.read());}",
    "item.copy_to_nonoverlapping(dest,1);}self.current+=1;self.new_len+=1;",
];

const DRAIN: &str = r#"// rattle-tr: kuyruk ham adresle gezilmez; `split_off` ile ayrılır, kalanlar geri eklenir (rust2rattle).
#[cfg(feature = "rattle")]
mod r2r_extract {
    use super::super::{Bucket, Core};
    use crate::util::simplify_range;
    use core::ops::RangeBounds;

    impl<K, V> Core<K, V> {
        #[track_caller]
        pub(crate) fn extract<R>(&mut self, range: R) -> ExtractCore<'_, K, V>
        where
            R: RangeBounds<usize>,
        {
            let range = simplify_range(range, self.entries.len());
            assert_eq!(self.entries.len(), self.indices.len());
            let tail = self.entries.split_off(range.start).into_iter();
            ExtractCore {
                map: self,
                tail,
                left: range.end - range.start,
            }
        }
    }

    pub(crate) struct ExtractCore<'a, K, V> {
        map: &'a mut Core<K, V>,
        /// Henüz bakılmayanlar; ilk `left` tanesi aralığın içinde.
        tail: ::alloc::vec::IntoIter<Bucket<K, V>>,
        left: usize,
    }

    impl<K, V> Drop for ExtractCore<'_, K, V> {
        fn drop(&mut self) {
            while let Some(kept) = self.tail.next() {
                self.map.entries.push(kept);
            }
            if self.map.entries.len() != self.map.indices.len() {
                // We don't keep track of *which* items were extracted, so reindex everything.
                self.map.rebuild_hash_table();
            }
        }
    }

    impl<K, V> ExtractCore<'_, K, V> {
        pub(crate) fn extract_if<F>(&mut self, mut pred: F) -> Option<Bucket<K, V>>
        where
            F: FnMut(&mut Bucket<K, V>) -> bool,
        {
            while self.left > 0 {
                let Some(mut item) = self.tail.next() else { break };
                self.left -= 1;
                if pred(&mut item) {
                    return Some(item);
                }
                self.map.entries.push(item);
            }
            None
        }

        pub(crate) fn remaining(&self) -> usize {
            self.left
        }
    }
}
#[cfg(feature = "rattle")]
pub(crate) use r2r_extract::ExtractCore;
"#;

fn drained(text: &str) -> (String, usize) {
    if !text.contains("struct ExtractCore") || text.contains("mod r2r_extract") {
        return (text.into(), 0);
    }
    let Ok(ast) = syn::parse_file(text) else { return (text.into(), 0) };
    let all: String = toks(&ast).chars().filter(|c| !c.is_whitespace()).collect();
    if !STEPS.iter().all(|s| all.contains(s)) {
        return (text.into(), 0);
    }
    let mut items = vec![];
    items_deep(&ast.items, &mut items);
    let edits: Vec<Edit> = items
        .iter()
        .filter_map(|i| match i {
            syn::Item::Use(u) => Some((&u.attrs, u.span())),
            syn::Item::Impl(x) => Some((&x.attrs, x.span())),
            syn::Item::Struct(s) => Some((&s.attrs, s.span())),
            _ => None,
        })
        .filter(|(a, _)| !off_in_rattle(a))
        .map(|(a, s)| {
            let at = crate::sargi::start_of(a, s);
            (at..at, format!("{}\n", crate::aile::OFF))
        })
        .collect();
    (apply(text, edits).trim_end().to_string() + "\n\n" + DRAIN, 1)
}

/// `clone`'u `clone_from` ile yazılmış tip (`let mut new = Self::new(); new.clone_from(self); new`): Rattle'da `clone_from`
/// trait'in varsayılanına döner, o da `clone`'u çağırır ve ikisi sonsuza dek birbirini çağırır (indexmap). Yazılan
/// `clone_from` Rattle'da tipin kendi yöntemi olur, `clone` onu çağırır.
pub(crate) fn clone_by_clone_from(text: &str) -> Option<String> {
    let ast = syn::parse_file(text).ok()?;
    let mut items = vec![];
    items_deep(&ast.items, &mut items);
    let mut edits: Vec<Edit> = vec![];
    for i in items {
        let syn::Item::Impl(x) = i else { continue };
        if off_in_rattle(&x.attrs) || !x.trait_.as_ref().and_then(|(_, p, _)| p.segments.last()).is_some_and(|s| s.ident == "Clone") {
            continue;
        }
        let of = |n: &str| {
            x.items.iter().find_map(|i| match i {
                syn::ImplItem::Fn(f) if f.sig.ident == n && !off_in_rattle(&f.attrs) => Some(f),
                _ => None,
            })
        };
        let (Some(clone), Some(from)) = (of("clone"), of("clone_from")) else { continue };
        struct Calls(Vec<Edit>);
        impl<'a> syn::visit::Visit<'a> for Calls {
            fn visit_expr_method_call(&mut self, m: &'a syn::ExprMethodCall) {
                if m.method == "clone_from" && m.args.len() == 1 && toks(&m.args[0]) == "self" {
                    self.0.push((m.method.span().byte_range(), "r2r_clone_from".into()));
                }
                syn::visit::visit_expr_method_call(self, m);
            }
        }
        let mut c = Calls(vec![]);
        syn::visit::Visit::visit_block(&mut c, &clone.block);
        if c.0.is_empty() {
            continue;
        }
        let r = clone.span().byte_range();
        twin(text, &clone.attrs, clone.span(), crate::aile::within(text, r, c.0), &mut edits);
        let g = &x.generics;
        let params = if g.params.is_empty() { String::new() } else { format!("<{}>", toks(&g.params)) };
        let wh = g.where_clause.as_ref().map(|w| format!("{}\n", toks(w))).unwrap_or_default();
        let body = crate::aile::renamed(&text[from.sig.span().byte_range()], "clone_from", "r2r_clone_from") + " " + &text[from.block.span().byte_range()];
        let end = x.span().byte_range().end;
        edits.push((
            end..end,
            format!("\n\n// rattle-tr: Rattle'da `Clone::clone_from` final; `clone` bunu çağırır (rust2rattle).\n{ON}\nimpl{params} {}\n{wh}{{\n    {body}\n}}", toks(&x.self_ty)),
        ));
    }
    (!edits.is_empty()).then(|| apply(text, edits))
}

#[cfg(test)]
mod tests {
    #[test]
    fn clone_from_dongusu_kalkar() {
        let t = super::clone_by_clone_from("struct C<K>(Vec<K>);\nimpl<K> Clone for C<K>\nwhere\n    K: Clone,\n{\n    fn clone(&self) -> Self {\n        let mut new = C(vec![]);\n        new.clone_from(self);\n        new\n    }\n    fn clone_from(&mut self, o: &Self) {\n        self.0.clone_from(&o.0);\n    }\n}\n").unwrap();
        assert!(t.contains("new.r2r_clone_from(self);") && t.contains("new.clone_from(self);"), "{t}");
        assert!(t.contains("fn r2r_clone_from(&mut self, o: &Self) {\n        self.0.clone_from(&o.0);"), "{t}");
        assert!(syn::parse_file(&t).is_ok(), "{t}");
        assert!(
            super::clone_by_clone_from("impl Clone for A { fn clone(&self) -> A { A(self.0.clone()) } fn clone_from(&mut self, o: &A) { self.0.clone_from(&o.0) } }").is_none()
        );
    }

    #[test]
    fn ham_adres_testi_kapanir() {
        assert_eq!(super::casting_tests("#[test]\nfn a() { let p = k as *const i32; }\n#[test]\nfn b() { f(1 as u8); }\nfn c() { k as *const i32; }").len(), 1);
    }

    #[test]
    fn coklu_odunc_bolunur() {
        let (t, n) = super::picked(
            "fn f<T, const N: usize>(xs: &mut [T], at: [usize; N]) -> Result<[&mut T; N], E> {\n    check(&at)?;\n    let p = xs.as_mut_ptr();\n    Ok(at.map(move |i| unsafe { &mut *(p.add(i)) }))\n}\nfn g<T, const N: usize>(xs: &mut [T], at: [Option<usize>; N]) -> [Option<&mut T>; N] {\n    let p = xs.as_mut_ptr();\n    at.map(move |o| match o {\n        Some(i) => Some(unsafe { &mut *p.add(i) }),\n        None => None,\n    })\n}\nfn h(xs: &mut [u8], at: [usize; 2]) -> [*mut u8; 2] {\n    let p = xs.as_mut_ptr();\n    at.map(|i| unsafe { p.add(i) })\n}\n",
        );
        assert_eq!(n, 2, "{t}");
        assert!(t.contains("Ok(r2r_pick(xs, &at.map(Some)).map(|x| x.expect(\"the same index twice\")))"), "{t}");
        assert!(t.contains("    r2r_pick(xs, &at)\n"), "{t}");
    }
}
