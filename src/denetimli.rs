//! Elle kanıt isteyen iki küçük kalıbın Rattle'daki denetimli yazımı (Rust'ta aynen kalır).

use crate::dilim::items_deep;
use crate::esit::each_edit;
use crate::kalici::{RATTLE, RUST};
use crate::sargi::start_of;
use crate::soyut::{Edit, apply, each_crate, toks};
use std::path::Path;
use syn::spanned::Spanned;
use syn::visit::{self, Visit};

pub(crate) fn run(root: &Path) -> Vec<String> {
    let mut out = vec![];
    let mut rule = |find: fn(&str) -> Vec<Edit>, what: &'static str| out.extend(each_crate(root, |b, _, a| each_edit(b, a, find, what)));
    rule(moved_out_of_drop, "`Drop`'lu türden `ptr::read` ile alınan alan Rattle'da `mem::replace` ile");
    rule(uninit_slices, "ilk değersiz `[&[T]; N]` dizisi Rattle'da boş dilimlerle başlıyor");
    out
}

fn squeeze(t: &impl quote::ToTokens) -> String {
    toks(t).replace(' ', "")
}

fn methods(ast: &syn::File) -> Vec<(&syn::ItemImpl, &syn::ImplItemFn)> {
    let mut items = vec![];
    items_deep(&ast.items, &mut items);
    items
        .into_iter()
        .filter_map(|i| if let syn::Item::Impl(i) = i { Some(i) } else { None })
        .filter(|i| !crate::uyum::off_in_rattle(&i.attrs))
        .flat_map(|i| i.items.iter().filter_map(move |x| if let syn::ImplItem::Fn(f) = x { Some((i, f)) } else { None }))
        .filter(|(_, f)| !crate::uyum::off_in_rattle(&f.attrs))
        .collect()
}

/// İşlevin Rattle ikizi: düzeltmeler dosya konumuyla verilir.
fn twin(text: &str, f: &syn::ImplItemFn, edits: Vec<Edit>) -> Vec<Edit> {
    let (from, to) = (start_of(&f.attrs, f.span()), f.span().byte_range().end);
    let local = edits.into_iter().map(|(r, s)| (r.start - from..r.end - from, s)).collect();
    vec![(from..from, format!("{RUST}\n    ")), (to..to, format!("\n\n    {RATTLE}\n    {}", apply(&text[from..to], local)))]
}

/// `fn new() -> Self { T { alan: E } }`: tek alanlı türün boş değeri.
fn empty_field(all: &[(&syn::ItemImpl, &syn::ImplItemFn)], ty: &str) -> Option<(String, String)> {
    all.iter().find_map(|(i, f)| {
        if i.trait_.is_some() || squeeze(&i.self_ty) != ty || f.sig.ident != "new" || !f.sig.inputs.is_empty() {
            return None;
        }
        let [syn::Stmt::Expr(syn::Expr::Struct(s), None)] = &f.block.stmts[..] else { return None };
        let one = (s.fields.len() == 1 && s.rest.is_none()).then(|| &s.fields[0])?;
        (s.path.is_ident("Self") || squeeze(&s.path) == ty).then(|| (squeeze(&one.member), toks(&one.expr)))
    })
}

/// `let nodrop = ManuallyDrop::new(self); unsafe { ptr::read(&nodrop.inner) }` (proc-macro2): alan boş değerle değişir;
/// geride kalan, `new()`'un verdiği değerin aynısı olarak düşer.
fn moved_out_of_drop(text: &str) -> Vec<Edit> {
    struct Reads {
        name: String,
        found: Vec<(std::ops::Range<usize>, String)>,
        uses: usize,
    }
    impl<'ast> Visit<'ast> for Reads {
        fn visit_expr(&mut self, e: &'ast syn::Expr) {
            if let syn::Expr::Unsafe(u) = e
                && let [syn::Stmt::Expr(syn::Expr::Call(c), None)] = &u.block.stmts[..]
                && matches!(squeeze(&c.func).as_str(), "ptr::read" | "core::ptr::read" | "std::ptr::read")
                && let Some(field) = c.args.first().and_then(|a| squeeze(a).strip_prefix(&format!("&{}.", self.name)).map(str::to_string))
            {
                self.found.push((e.span().byte_range(), field));
            }
            visit::visit_expr(self, e);
        }
        fn visit_ident(&mut self, i: &'ast syn::Ident) {
            self.uses += usize::from(*i == self.name);
        }
    }
    if !text.contains("ManuallyDrop::new(self)") {
        return vec![];
    }
    let Ok(ast) = syn::parse_file(text) else { return vec![] };
    let all = methods(&ast);
    let mut out = vec![];
    for (i, f) in &all {
        let Some(syn::Stmt::Local(l)) = f.block.stmts.first() else { continue };
        let (syn::Pat::Ident(p), Some(init)) = (&l.pat, &l.init) else { continue };
        if !squeeze(&init.expr).ends_with("ManuallyDrop::new(self)") || p.mutability.is_some() {
            continue;
        }
        let Some((field, empty)) = empty_field(&all, &squeeze(&i.self_ty)) else { continue };
        let mut r = Reads { name: p.ident.to_string(), found: vec![], uses: 0 };
        r.visit_block(&f.block);
        let [(at, read)] = &r.found[..] else { continue };
        // Bildirim ve tek okuma dışında kullanım yok.
        if *read != field || r.uses != 2 {
            continue;
        }
        let edits = vec![(l.span().byte_range(), format!("let mut {} = self;", p.ident)), (at.clone(), format!("::core::mem::replace(&mut {}.{field}, {empty})", p.ident))];
        out.extend(twin(text, f, edits));
    }
    out
}

/// `let mut slices: [MaybeUninit<&[u8]>; N] = unsafe { MaybeUninit::uninit().assume_init() };` (anstyle-parse, vte):
/// doldurulup baştan bir parçası `&[&[u8]]` diye verilir. Boş dilimle başlayan dizi aynı işi görür.
fn uninit_slices(text: &str) -> Vec<Edit> {
    struct Seen<'a> {
        text: &'a str,
        name: String,
        elem: String,
        edits: Vec<Edit>,
        cast: usize,
        maybe: usize,
    }
    impl<'ast> Visit<'ast> for Seen<'_> {
        fn visit_expr_call(&mut self, c: &'ast syn::ExprCall) {
            let func = squeeze(&c.func);
            if func.ends_with("MaybeUninit::new") && c.args.len() == 1 {
                self.edits.push((c.span().byte_range(), self.text[c.args[0].span().byte_range()].to_string()));
                self.maybe += 1;
                return;
            }
            // `from_raw_parts((P).as_ptr().cast::<&[u8]>(), (P).len())`: aracın dilim kuralının yazdığı biçim.
            if func.ends_with("slice::from_raw_parts") && c.args.len() == 2 {
                let (a, b) = (squeeze(&c.args[0]), squeeze(&c.args[1]));
                if let Some(p) = b.strip_suffix(".len()")
                    && a == format!("{p}.as_ptr().cast::<{}>()", self.elem)
                    && p.starts_with(&format!("(&{}[", self.name))
                {
                    self.edits.push((c.span().byte_range(), p.to_string()));
                    self.cast += 1;
                    return;
                }
            }
            visit::visit_expr_call(self, c);
        }
    }
    if !text.contains("MaybeUninit<&") || !text.contains("from_raw_parts(") {
        return vec![];
    }
    let Ok(ast) = syn::parse_file(text) else { return vec![] };
    let mut out = vec![];
    for (_, f) in methods(&ast) {
        let Some(syn::Stmt::Local(l)) = f.block.stmts.first() else { continue };
        let (syn::Pat::Type(t), Some(init)) = (&l.pat, &l.init) else { continue };
        let (syn::Pat::Ident(p), syn::Type::Array(a)) = (&*t.pat, &*t.ty) else { continue };
        let of = squeeze(&a.elem);
        let Some(elem) = of.split_once("MaybeUninit<").and_then(|(_, e)| e.strip_suffix('>')).filter(|e| e.starts_with("&[") && e.ends_with(']') && !e.contains(';')) else {
            continue;
        };
        if squeeze(&init.expr) != "unsafe{MaybeUninit::uninit().assume_init()}" {
            continue;
        }
        let len = &text[a.len.span().byte_range()];
        let mut s = Seen {
            text,
            name: p.ident.to_string(),
            elem: elem.to_string(),
            edits: vec![(l.span().byte_range(), format!("let mut {}: [{elem}; {len}] = [&[]; {len}];", p.ident))],
            cast: 0,
            maybe: 0,
        };
        for x in &f.block.stmts[1..] {
            s.visit_stmt(x);
        }
        // Okunan her yer tanınmış olmalı.
        let left = toks(&f.block).matches("MaybeUninit").count();
        if s.cast != 1 || s.maybe == 0 || left != s.maybe + 2 {
            continue;
        }
        let edits = s.edits;
        out.extend(twin(text, f, edits));
    }
    out
}

/// `unsafe impl<T: Sync, F> Sync for G<T, F>` (scopeguard): alanlardan `F`'nin `Sync` olması istenmiyor, Rattle bunun kanıtını
/// kurmuyor. Kanıtlı hedefte beyan kapanır, tür `Sync`'i alanlarından alır (yani `F: Sync` de ister).
pub(crate) fn weak_thread_impls(root: &Path) -> Vec<String> {
    crate::soyut::each_crate(root, |before, li, attempt| {
        let mut texts = before.clone();
        let mut n = 0;
        for (_, t) in &mut texts {
            let edits = weak_impls(t);
            n += edits.len();
            *t = apply(t, edits);
        }
        if n == 0 {
            return None;
        }
        crate::soyut::proof_feature(before, li)?;
        if !attempt(&texts) {
            return Some(Err("eksik koşullu `Send`/`Sync` beyanı kanıtlı hedefte kapatılamadı"));
        }
        Some(Ok(format!("{n} eksik koşullu `Send`/`Sync` beyanı kanıtlı hedefte kapalı: tür bunu alanlarından alır")))
    })
}

fn weak_impls(text: &str) -> Vec<Edit> {
    if !text.contains("unsafe impl") || text.contains(crate::soyut::PROOF_FEATURE) {
        return vec![];
    }
    let Ok(ast) = syn::parse_file(text) else { return vec![] };
    let mut items = vec![];
    crate::dilim::items_deep(&ast.items, &mut items);
    let mut out = vec![];
    for i in &items {
        let syn::Item::Impl(im) = i else { continue };
        let Some(tr) = im.trait_.as_ref().and_then(|(_, p, _)| p.segments.last()).map(|s| s.ident.to_string()) else { continue };
        if im.unsafety.is_none() || !matches!(tr.as_str(), "Send" | "Sync") {
            continue;
        }
        let syn::Type::Path(ty) = &*im.self_ty else { continue };
        let Some(ty) = ty.path.segments.last() else { continue };
        let Some(s) = items.iter().find_map(|x| if let syn::Item::Struct(s) = x { (s.ident == ty.ident).then_some(s) } else { None }) else { continue };
        let tys: Vec<String> = s.fields.iter().map(|f| squeeze(&f.ty)).filter(|t| !t.starts_with("PhantomData<")).collect();
        // Ham gösterici ya da hücre taşıyan tür beyanı olmadan hiç paylaşılamaz: ona dokunulmaz.
        if tys.iter().any(|t| ["*const", "*mut", "Cell<", "NonNull", "dyn"].iter().any(|w| t.contains(w))) {
            continue;
        }
        let bounded = |p: &str| {
            let has = |b: &syn::TypeParamBound| matches!(b, syn::TypeParamBound::Trait(t) if t.path.segments.last().is_some_and(|x| x.ident == tr));
            im.generics.type_params().any(|x| x.ident == p && x.bounds.iter().any(has))
                || im
                    .generics
                    .where_clause
                    .iter()
                    .flat_map(|w| &w.predicates)
                    .any(|w| matches!(w, syn::WherePredicate::Type(w) if squeeze(&w.bounded_ty) == p && w.bounds.iter().any(has)))
        };
        let word = |t: &str, p: &str| t.split(|c: char| !c.is_alphanumeric() && c != '_').any(|w| w == p);
        if s.generics.type_params().map(|p| p.ident.to_string()).any(|p| tys.iter().any(|t| word(t, &p)) && !bounded(&p)) {
            let at = im.span().byte_range().start;
            out.push((at..at, format!("#[cfg(not(feature = \"{}\"))]\n", crate::soyut::PROOF_FEATURE)));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn field_out_of_drop() {
        let src = "impl S { fn new() -> Self { S { inner: V::new().build() } } fn take(self) -> O { let n = ManuallyDrop::new(self); unsafe { ptr::read(&n.inner) }.own() } }";
        let t = apply(src, moved_out_of_drop(src));
        assert!(t.contains("let mut n = self; ::core::mem::replace(&mut n.inner, V :: new () . build ()).own()"), "{t}");
        assert!(t.contains("ManuallyDrop::new(self)"));
        // Alan yeniden kullanılıyorsa ya da boş değer bilinmiyorsa dokunulmaz.
        assert!(moved_out_of_drop(&src.replace(".own()", ".own(n.b)")).is_empty());
        assert!(moved_out_of_drop(&src.replace("fn new()", "fn new(x: u8)")).is_empty());
    }

    #[test]
    fn slices_start_empty() {
        let src = "impl P { fn d(&self, p: &mut Q) { let mut s: [MaybeUninit<&[u8]>; M] = unsafe { MaybeUninit::uninit().assume_init() }; for (i, x) in s.iter_mut().enumerate() { *x = MaybeUninit::new(&self.r[i..]); } unsafe { p.d(core::slice::from_raw_parts((& s [.. n]).as_ptr().cast::<& [u8]>(), (& s [.. n]).len())); } } }";
        let t = apply(src, uninit_slices(src));
        assert!(t.contains("let mut s: [&[u8]; M] = [&[]; M];") && t.contains("*x = &self.r[i..];") && t.contains("p.d((&s[..n]))"), "{t}");
        assert!(uninit_slices(&src.replace("p.d(", "s[0].assume_init(); p.d(").replace("*x = MaybeUninit::new(&self.r[i..]);", "")).is_empty());
    }

    #[test]
    fn weak_sync_is_closed() {
        let src = "struct G<T, F> { v: ManuallyDrop<T>, f: ManuallyDrop<F>, s: PhantomData<fn(S)> } unsafe impl<T, F> Sync for G<T, F> where T: Sync, F: FnOnce(T) {}";
        assert_eq!(weak_impls(src).len(), 1);
        assert!(weak_impls(&src.replace("F: FnOnce(T)", "F: Sync")).is_empty());
        assert!(weak_impls(&src.replace("ManuallyDrop<F>", "*mut F")).is_empty());
    }
}
