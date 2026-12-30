//! Gerçek Rattle'ın derlerken bulduğu, rustc'nin göremediği küçük kalıplar (ölçüm 7: bytes, http, quote, futures-core).
//! Çoğu iki dilde de geçerli tek yazıma döner; Rattle'ın std'sinde karşılığı olmayan yalnız Rattle'da ayrılır.

use crate::dilim::{Texts, items_deep};
use crate::kalici::{RATTLE, RUST};
use crate::sargi::start_of;
use crate::soyut::{Edit, apply, each_crate, toks};
use crate::uyum::off_in_rattle;
use quote::ToTokens;
use std::collections::BTreeSet;
use std::path::Path;
use syn::spanned::Spanned;
use syn::visit::{self, Visit};
use syn::visit_mut::{self, VisitMut};

pub(crate) fn run(root: &Path) -> Vec<String> {
    let mut out = vec![];
    let mut rule = |find: fn(&str) -> Vec<Edit>, what: &'static str| {
        out.extend(each_crate(root, |b, _, a| crate::esit::each_edit(b, a, find, what)));
    };
    rule(slice_order, "dilim karşılaştırması dilimin kendi yöntemiyle");
    rule(boxed_slice_pointers, "kutulu dilimin göstericisi `Vec` üzerinden");
    rule(function_pointers, "fonksiyon göstericisi veri göstericisine kopyalanarak");
    rule(named_deref, "`into_inner(..).deref()` yerine `&*`");
    rule(array_pointers, "dilimden dizi göstericisi `as_ptr` ile");
    rule(ordered_through_slices, "sarmalanan değerin sırası dilimi üzerinden");
    rule(futures_of_unwind_safe, "`AssertUnwindSafe` için `Future` isteyen impl Rattle'da kapalı");
    rule(downcast_bounds, "hata tipine geri dönen genel yöntem Rattle'da `NotGeneric` sınırıyla");
    rule(crate_names, "`#![crate_name]` kaldırıldı (Cargo aynı adı zaten veriyor)");
    rule(readme_tests, "belge sınaması makrosu Rattle'da kapalı");
    rule(cow_impls, "genel `Cow<T>` impl'i Rattle'da `Cow<str>` için");
    rule(cow_sources, "genel `Cow<T>`'den dönüşüm Rattle'da `Cow<str>` ve `Cow<[T]>` için");
    rule(param_names, "genel parametrenin `type_name`'i Rattle'da parametrenin kendi adı");
    rule(primitive_str, "`core::primitive::str` takma adı yerine düz `str`");
    rule(deref_through_text_tests, "`String`'in `Deref`'ine sarmalayıcı üzerinden dayanan test Rattle'da kapalı");
    rule(type_name_tests, "tip adının metnini karşılaştıran test Rattle'da kapalı (`type_name`'in biçimi garanti değil)");
    rule(moved_out_of_boxes, "kutudan desenle taşıma `match` ile (öbür dal değeri geri koyar)");
    rule(named_tokens, "adın metinle karşılaştırması başvurusuz");
    rule(supertraits_of_blankets, "genel impl'e üst trait'i sınır olarak yazıldı");
    rule(sized_outputs, "ilişkili tipte gereksiz `Sized` sınırı kaldırıldı");
    rule(unwind_objects, "`dyn Fn` takma adından Rattle'da `UnwindSafe` çıkarıldı (orada her tip öyle)");
    rule(windows_paths, "yalnız Windows yolunu çözen fonksiyon Rattle'da kapalı (`std::path::Prefix` yok)");
    rule(external_test_impls, "test bağımlılığının trait'ini uygulayan test kodu Rattle'da kapalı");
    rule(cpu_checks, "`is_x86_feature_detected!` isteyen dal Rattle'da kapalı");
    rule(old_names, "`LayoutErr` yeni adıyla");
    out.extend(each_crate(root, indexed_by_ids));
    out.extend(each_crate(root, ranged_containers));
    out.extend(each_crate(root, projected_aliases));
    out.extend(each_crate(root, text_tails));
    out.extend(each_crate(root, unreadable_items));
    out.extend(each_crate(root, undropped_objects));
    out.extend(each_crate(root, reflexive_try_from));
    out
}

/// Kabuklamadan önce: Rattle'da olmayan bu std yöntemi fonksiyonu köprüye göndermesin.
pub(crate) fn before_shelling(root: &Path) -> Vec<String> {
    each_crate(root, cells_of_slices)
}

/// `Cell::from_mut(dilim).as_slice_of_cells()` (miniz_oxide): `Cell<[T]>` Rattle'da yok. `Cell<T>` ile `T` aynı
/// baytlardır; Rattle'da gösterici dönüşümü, Rust'ta aynı std yöntemi. `forbid(unsafe_code)` Rust'ta kalır.
fn cells_of_slices(before: &Texts, li: usize, attempt: &dyn Fn(&Texts) -> bool) -> Option<Result<String, &'static str>> {
    const MODULE: &str = r#"
// rust2rattle: `Cell::from_mut(dilim).as_slice_of_cells()`; Rattle'da `Cell<[T]>` yok.
#[doc(hidden)]
#[allow(dead_code)]
pub(crate) mod __r2r_hucre {
    use ::core::cell::Cell;

    #[cfg(not(feature = "rattle"))]
    #[inline(always)]
    pub(crate) fn cells<T>(items: &mut [T]) -> &[Cell<T>] {
        Cell::from_mut(items).as_slice_of_cells()
    }

    #[cfg(feature = "rattle")]
    #[inline(always)]
    pub(crate) fn cells<T>(items: &mut [T]) -> &[Cell<T>] {
        let len = items.len();
        unsafe { ::core::slice::from_raw_parts(items.as_mut_ptr().cast::<Cell<T>>(), len) }
    }
}
"#;
    let mut texts = before.clone();
    let mut n = 0;
    for (_, t) in &mut texts {
        if !t.contains("as_slice_of_cells") {
            continue;
        }
        let edits = exprs(t, |e, t| {
            let syn::Expr::MethodCall(m) = e else { return None };
            let syn::Expr::Call(c) = &*m.receiver else { return None };
            (m.method == "as_slice_of_cells" && toks(&c.func).ends_with("Cell :: from_mut") && c.args.len() == 1)
                .then(|| format!("crate::__r2r_hucre::cells({})", src(t, &c.args[0])))
        });
        n += edits.len();
        *t = apply(t, edits);
    }
    if n == 0 {
        return None;
    }
    let lib = &mut texts[li].1;
    *lib = lib.replace("#![forbid(unsafe_code)]", "#![cfg_attr(not(feature = \"rattle\"), forbid(unsafe_code))]");
    lib.push_str(MODULE);
    if !attempt(&texts) {
        return Some(Err("dilimin hücreleri (`as_slice_of_cells`) ayrılamadı"));
    }
    Some(Ok(format!("{n} `as_slice_of_cells` Rattle'da gösterici dönüşümüyle")))
}

fn parse(text: &str) -> Option<syn::File> {
    syn::parse_file(text).ok()
}

fn src<'a>(text: &'a str, x: &impl Spanned) -> &'a str {
    text.get(x.span().byte_range()).unwrap_or("")
}

/// Bir ifade biçimini bulan küçük gezgin.
struct Exprs<'a, F: FnMut(&syn::Expr, &'a str) -> Option<String>>(&'a str, F, Vec<Edit>);
impl<'ast, 'a, F: FnMut(&syn::Expr, &'a str) -> Option<String>> Visit<'ast> for Exprs<'a, F> {
    fn visit_expr(&mut self, e: &'ast syn::Expr) {
        match (self.1)(e, self.0) {
            Some(new) => self.2.push((e.span().byte_range(), new)),
            None => visit::visit_expr(self, e),
        }
    }
    fn visit_item_impl(&mut self, i: &'ast syn::ItemImpl) {
        if !off_in_rattle(&i.attrs) {
            visit::visit_item_impl(self, i);
        }
    }
}

fn exprs<'a>(text: &'a str, f: impl FnMut(&syn::Expr, &'a str) -> Option<String>) -> Vec<Edit> {
    let Some(ast) = parse(text) else { return vec![] };
    let mut v = Exprs(text, f, vec![]);
    v.visit_file(&ast);
    v.2
}

/// `<[u8] as PartialOrd<[u8]>>::partial_cmp(a, b)` (bytes): Rattle'da `[T]` trait argümanı olamaz.
fn slice_order(text: &str) -> Vec<Edit> {
    exprs(text, |e, t| {
        let syn::Expr::Call(c) = e else { return None };
        let f = toks(&c.func).replace(' ', "");
        let rest = f.strip_prefix("<[")?;
        let (item, rest) = rest.split_once("]asPartialOrd<[")?;
        if rest != format!("{item}]>>::partial_cmp") || c.args.len() != 2 {
            return None;
        }
        let (a, b) = (src(t, &c.args[0]), src(t, &c.args[1]));
        Some(format!("{{ let r2r_a: &[{item}] = {a}; let r2r_b: &[{item}] = {b}; r2r_a.partial_cmp(r2r_b) }}"))
    })
}

/// `Box::into_raw(slice) as *mut u8` (`slice: Box<[u8]>`): Rattle'da kutulu dilim ayrı bir tip, `into_raw`'ı yok.
/// Kutunun bloğu tam dolu bir `Vec`'inkiyle aynıdır.
fn boxed_slice_pointers(text: &str) -> Vec<Edit> {
    exprs(text, |e, t| {
        let syn::Expr::Cast(c) = e else { return None };
        let (syn::Expr::Call(f), syn::Type::Ptr(p)) = (&*c.expr, &*c.ty) else { return None };
        if toks(&f.func) != "Box :: into_raw" || f.args.len() != 1 || p.mutability.is_none() || toks(&p.elem) == "_" {
            return None;
        }
        Some(format!("{}.into_vec().leak().as_mut_ptr()", src(t, &f.args[0])))
    })
}

/// `self.clone as *const ()` (alanı fonksiyon göstericisi olan tablo, bytes'ın `Debug`'ı).
fn function_pointers(text: &str) -> Vec<Edit> {
    struct Fields(BTreeSet<String>);
    impl<'ast> Visit<'ast> for Fields {
        fn visit_field(&mut self, f: &'ast syn::Field) {
            if let (syn::Type::BareFn(_), Some(n)) = (&f.ty, &f.ident) {
                self.0.insert(n.to_string());
            }
        }
    }
    let Some(ast) = parse(text) else { return vec![] };
    let mut fields = Fields(BTreeSet::new());
    fields.visit_file(&ast);
    exprs(text, |e, t| {
        let syn::Expr::Cast(c) = e else { return None };
        let syn::Expr::Field(f) = &*c.expr else { return None };
        let syn::Member::Named(n) = &f.member else { return None };
        if toks(&c.ty) != "* const ()" || !fields.0.contains(&n.to_string()) {
            return None;
        }
        Some(format!("unsafe {{ ::core::mem::transmute_copy::<_, *const ()>(&{}) }}", src(t, &c.expr)))
    })
}

/// `ManuallyDrop::into_inner(bytes).deref().to_vec()`: `Deref::deref`'in adıyla çağrılması Rattle'da yok.
fn named_deref(text: &str) -> Vec<Edit> {
    exprs(text, |e, t| {
        let syn::Expr::MethodCall(m) = e else { return None };
        let syn::Expr::Call(c) = &*m.receiver else { return None };
        (m.method == "deref" && m.args.is_empty() && toks(&c.func).ends_with("into_inner")).then(|| format!("(&*{})", src(t, &m.receiver)))
    })
}

/// `src as *const _ as *const [_; SIZE]` (`src: &[u8]`), çoğu kez bir `macro_rules!` gövdesinde: metin üzerinde.
fn array_pointers(text: &str) -> Vec<Edit> {
    let pat = " as *const _ as *const [";
    text.match_indices(pat)
        .filter_map(|(at, _)| {
            let from = text[..at].rfind(|c: char| !(c.is_alphanumeric() || c == '_')).map_or(0, |i| i + 1);
            let var = &text[from..at];
            let end = at + pat.len();
            let close = end + text[end..].find(']')?;
            (!var.is_empty() && text[end..close].contains(';')).then(|| (from..end - 1, format!("{var}.as_ptr() as *const ")))
        })
        .collect()
}

/// `self.inner.partial_cmp(other.as_bytes())` (`inner: Bytes`, http): `PartialOrd<[u8]>` Rattle'da yok; `inner`'ın dilimi.
fn ordered_through_slices(text: &str) -> Vec<Edit> {
    exprs(text, |e, t| {
        let syn::Expr::MethodCall(m) = e else { return None };
        let [arg] = &m.args.iter().collect::<Vec<_>>()[..] else { return None };
        let to_bytes = matches!(arg, syn::Expr::MethodCall(a) if a.method == "as_bytes");
        (m.method == "partial_cmp" && to_bytes && matches!(&*m.receiver, syn::Expr::Field(_))).then(|| format!("{}[..].partial_cmp({})", src(t, &m.receiver), src(t, arg)))
    })
}

fn all_items(ast: &syn::File) -> Vec<&syn::Item> {
    let mut items = vec![];
    items_deep(&ast.items, &mut items);
    items
}

/// `impl<F: FusedFuture> FusedFuture for AssertUnwindSafe<F>` (futures-core), `FusedFuture: Future`: Rattle'ın
/// std'sinde `AssertUnwindSafe<F>` `Future` değil.
fn futures_of_unwind_safe(text: &str) -> Vec<Edit> {
    let Some(ast) = parse(text) else { return vec![] };
    let items = all_items(&ast);
    let futures: BTreeSet<String> = items
        .iter()
        .filter_map(|i| match i {
            syn::Item::Trait(t) if t.supertraits.iter().any(|b| toks(b).split(' ').next_back() == Some("Future")) => Some(t.ident.to_string()),
            _ => None,
        })
        .collect();
    items
        .iter()
        .filter_map(|i| {
            let syn::Item::Impl(i) = i else { return None };
            let name = i.trait_.as_ref()?.1.segments.last()?.ident.to_string();
            if off_in_rattle(&i.attrs) || !futures.contains(&name) || !toks(&i.self_ty).contains("AssertUnwindSafe <") {
                return None;
            }
            let at = start_of(&i.attrs, i.span());
            Some((at..at, "#[cfg(not(feature = \"rattle\"))] // rattle-tr: Rattle'da `AssertUnwindSafe` `Future` değil\n    ".to_string()))
        })
        .collect()
}

/// `fn is<T: Error + 'static>(&self) -> bool { self.get_ref().is::<T>() }` (http): Rattle, `dyn Error`'dan geri dönülecek
/// tipin ömür taşımadığını `NotGeneric` ile ister.
fn downcast_bounds(text: &str) -> Vec<Edit> {
    struct V<'a>(&'a str, Vec<Edit>);
    impl<'ast> Visit<'ast> for V<'_> {
        fn visit_impl_item_fn(&mut self, f: &'ast syn::ImplItemFn) {
            if off_in_rattle(&f.attrs) {
                return;
            }
            let body = toks(&f.block);
            for p in f.sig.generics.type_params() {
                let error = p.bounds.iter().any(|b| toks(b).split(' ').next_back() == Some("Error"));
                let asks = ["is", "downcast_ref", "downcast_mut", "downcast"].iter().any(|m| body.contains(&format!(". {m} :: < {} >", p.ident)));
                if !error || !asks {
                    continue;
                }
                let last = p.bounds.last().unwrap().span().byte_range().end;
                let at = start_of(&f.attrs, f.span());
                let code = f.span().byte_range();
                let start = f.vis.span().byte_range().start.min(f.sig.span().byte_range().start).max(at);
                let head = &self.0[at..start];
                let twin = format!("{} + ::core::any::NotGeneric{}", &self.0[start..last], &self.0[last..code.end]);
                self.1.push((at..at, format!("{RUST}\n    ")));
                self.1.push((code.end..code.end, format!("\n\n    {RATTLE} // rattle-tr: geri dönülen tip ömür taşımaz\n    {head}{twin}")));
                break;
            }
        }
    }
    let Some(ast) = parse(text) else { return vec![] };
    let mut v = V(text, vec![]);
    v.visit_file(&ast);
    v.1
}

/// `#![crate_name = "itertools"]`: Rattle bilmiyor, `cfg_attr` içinde de yazılamıyor. Adı Cargo da Bazel de verir.
fn crate_names(text: &str) -> Vec<Edit> {
    let Some(ast) = parse(text) else { return vec![] };
    ast.attrs.iter().filter(|a| a.path().is_ident("crate_name")).map(|a| (a.span().byte_range(), String::new())).collect()
}

/// `#[cfg(test)] extern crate doc_comment; #[cfg(test)] doctest!("../README.md");` (http): belgeyi yalnız Cargo sınar.
fn readme_tests(text: &str) -> Vec<Edit> {
    let Some(ast) = parse(text) else { return vec![] };
    let ours = |i: &syn::Item| match i {
        syn::Item::ExternCrate(c) => c.ident == "doc_comment",
        syn::Item::Macro(m) => m.mac.path.segments.last().is_some_and(|s| s.ident == "doctest" || s.ident == "doc_comment"),
        _ => false,
    };
    if !ast.items.iter().any(|i| matches!(i, syn::Item::ExternCrate(c) if c.ident == "doc_comment")) {
        return vec![];
    }
    ast.items
        .iter()
        .filter(|i| ours(i))
        .filter_map(|i| {
            let attrs = match i {
                syn::Item::ExternCrate(c) => &c.attrs,
                syn::Item::Macro(m) => &m.attrs,
                _ => return None,
            };
            let at = start_of(attrs, i.span());
            (!off_in_rattle(attrs)).then(|| (at..at, "#[cfg(not(feature = \"rattle\"))]\n".to_string()))
        })
        .collect()
}

/// Trait'in `method`'u hazır gövdeli ve bu dosyada `str` için (doğrudan ya da makroyla) ayrıca yazılmamış.
fn only_default(ast: &syn::File, tr: &str, method: &str) -> bool {
    let items = all_items(ast);
    let has_default = items
        .iter()
        .any(|i| matches!(i, syn::Item::Trait(t) if t.ident == tr && t.items.iter().any(|x| matches!(x, syn::TraitItem::Fn(f) if f.sig.ident == method && f.default.is_some()))));
    let written = items.iter().any(|i| match i {
        syn::Item::Impl(i) => toks(&i.self_ty) == "str" && i.items.iter().any(|x| matches!(x, syn::ImplItem::Fn(f) if f.sig.ident == method)),
        syn::Item::Macro(m) => m.mac.tokens.to_string().contains(&format!("fn {method}")),
        _ => false,
    });
    has_default && !written
}

/// `impl<T: ?Sized + ToOwned + ToTokens> ToTokens for Cow<'_, T>` (quote): Rattle'ın `Cow`'u iki parametreli, genel
/// `T` için yazılamıyor. Rattle'da en çok kullanılan `Cow<'_, str>` için yazılır.
fn cow_impls(text: &str) -> Vec<Edit> {
    struct Put(String);
    impl VisitMut for Put {
        fn visit_type_mut(&mut self, t: &mut syn::Type) {
            if toks(t) == self.0 {
                *t = syn::parse_quote!(str);
                return;
            }
            visit_mut::visit_type_mut(self, t);
        }
        fn visit_expr_path_mut(&mut self, p: &mut syn::ExprPath) {
            let s = &p.path.segments;
            if p.qself.is_none() && s.len() == 2 && s[0].ident == self.0 {
                let m = &s[1];
                *p = syn::parse_quote!(<str>::#m);
                return;
            }
            visit_mut::visit_expr_path_mut(self, p);
        }
    }
    let Some(ast) = parse(text) else { return vec![] };
    let mut out = vec![];
    for i in all_items(&ast) {
        let syn::Item::Impl(i) = i else { continue };
        let syn::Type::Path(p) = &*i.self_ty else { continue };
        let Some(last) = p.path.segments.last() else { continue };
        let syn::PathArguments::AngleBracketed(a) = &last.arguments else { continue };
        let Some(param) = a.args.iter().find_map(|a| if let syn::GenericArgument::Type(t) = a { Some(toks(t)) } else { None }) else { continue };
        let params: Vec<String> = i.generics.type_params().map(|p| p.ident.to_string()).collect();
        if last.ident != "Cow" || i.trait_.is_none() || off_in_rattle(&i.attrs) || params != [param.clone()] {
            continue;
        }
        let mut twin = i.clone();
        twin.attrs.clear();
        twin.generics.params = twin.generics.params.into_iter().filter(|p| !matches!(p, syn::GenericParam::Type(_))).collect();
        twin.generics.where_clause = None;
        // `fn span(&self) { T::span(self) }`, `str`'nin `span`'ı trait'in hazır gövdesiyse: o gövde `Cow` için de aynı;
        // Rattle `str` impl'indeki hazır yönteme çağrıyı desteklemiyor.
        let tr = i.trait_.as_ref().and_then(|t| t.1.segments.last()).map(|s| s.ident.to_string()).unwrap_or_default();
        twin.items.retain(|x| match x {
            syn::ImplItem::Fn(f) => !(toks(&f.block).starts_with(&format!("{{ {param} :: {} (self", f.sig.ident)) && only_default(&ast, &tr, &f.sig.ident.to_string())),
            _ => true,
        });
        Put(param).visit_item_impl_mut(&mut twin);
        let at = start_of(&i.attrs, i.span());
        let end = i.span().byte_range().end;
        out.push((
            at..end,
            format!(
                "#[cfg(not(feature = \"rattle\"))]\n{}\n\n// rattle-tr: Rattle'ın `Cow`'u genel tiple yazılamıyor; `str` için\n#[cfg(feature = \"rattle\")]\n{}",
                &text[at..end],
                twin.to_token_stream()
            ),
        ));
    }
    out
}

/// `impl<D, B: ToOwned + ?Sized> From<Cow<'static, B>> for Full<D> where D: From<&'static B> + From<B::Owned>` (http-body-util):
/// Rattle'da `Cow` tipin biçimine göre ayrıdır. Metin ve dilim için birer ikiz yazılır.
fn cow_sources(text: &str) -> Vec<Edit> {
    struct Put(String, syn::Type, syn::Type);
    impl VisitMut for Put {
        fn visit_type_mut(&mut self, t: &mut syn::Type) {
            let s = toks(t);
            if s == self.0 {
                *t = self.1.clone();
            } else if s == format!("{} :: Owned", self.0) || s == format!("< {} as ToOwned > :: Owned", self.0) {
                *t = self.2.clone();
            } else {
                visit_mut::visit_type_mut(self, t);
            }
        }
    }
    let Some(ast) = parse(text) else { return vec![] };
    let mut out = vec![];
    for i in all_items(&ast) {
        let syn::Item::Impl(i) = i else { continue };
        let Some((_, tr, _)) = &i.trait_ else { continue };
        if off_in_rattle(&i.attrs) || !toks(tr).contains("Cow <") {
            continue;
        }
        let Some(p) = i.generics.type_params().map(|p| p.ident.to_string()).find(|p| {
            let t = toks(tr);
            t.contains(&format!(", {p} >")) && (toks(&i.generics) + &i.generics.where_clause.as_ref().map(toks).unwrap_or_default()).contains("ToOwned")
                || t.contains(&format!("Cow < '_ , {p} >"))
        }) else {
            continue;
        };
        let twin = |to: syn::Type, owned: syn::Type, extra: Option<syn::GenericParam>| {
            let mut twin = i.clone();
            twin.attrs.clear();
            twin.generics.params = twin.generics.params.into_iter().filter(|g| !matches!(g, syn::GenericParam::Type(t) if t.ident == p)).chain(extra).collect();
            if let Some(w) = &mut twin.generics.where_clause {
                w.predicates = std::mem::take(&mut w.predicates).into_iter().filter(|x| !matches!(x, syn::WherePredicate::Type(t) if toks(&t.bounded_ty) == p)).collect();
            }
            Put(p.clone(), to, owned).visit_item_impl_mut(&mut twin);
            twin.to_token_stream()
        };
        let str_ = twin(syn::parse_quote!(str), syn::parse_quote!(::std::string::String), None);
        let slice = twin(syn::parse_quote!([R2rU]), syn::parse_quote!(::std::vec::Vec<R2rU>), Some(syn::parse_quote!(R2rU: Clone + 'static)));
        let at = start_of(&i.attrs, i.span());
        let end = i.span().byte_range().end;
        out.push((
            at..end,
            format!(
                "#[cfg(not(feature = \"rattle\"))]\n{}\n\n// rattle-tr: Rattle'ın `Cow`'u genel tiple yazılamıyor; metin ve dilim için\n#[cfg(feature = \"rattle\")]\n{str_}\n\n#[cfg(feature = \"rattle\")]\n{slice}",
                &text[at..end]
            ),
        ));
    }
    out
}

/// `.field("f", &type_name::<F>())` (http-body-util'in `Debug`'ları), `F`: sınırsız kapanış parametresi. Rattle'da tip adı `Any` ister;
/// parametrenin adı yazılır (`type_name`'in metni zaten garanti değil).
fn param_names(text: &str) -> Vec<Edit> {
    if !text.contains("type_name::<") {
        return vec![];
    }
    let Some(ast) = parse(text) else { return vec![] };
    let mut out = vec![];
    for i in all_items(&ast) {
        let syn::Item::Impl(i) = i else { continue };
        if off_in_rattle(&i.attrs) {
            continue;
        }
        let bounds = toks(&i.generics) + &i.generics.where_clause.as_ref().map(toks).unwrap_or_default();
        if bounds.contains("'static") || bounds.contains("Any") {
            continue;
        }
        for x in &i.items {
            let syn::ImplItem::Fn(f) = x else { continue };
            if off_in_rattle(&f.attrs) {
                continue;
            }
            let (at, end) = (start_of(&f.attrs, f.span()), f.span().byte_range().end);
            let old = &text[at..end];
            let mut new = old.to_string();
            for p in i.generics.type_params() {
                for path in ["::std::any::type_name", "std::any::type_name", "core::any::type_name", "any::type_name", "type_name"] {
                    new = new.replace(&format!("{path}::<{}>()", p.ident), &format!("\"{}\"", p.ident));
                }
            }
            if new != old {
                out.push((at..end, format!("#[cfg(not(feature = \"rattle\"))]\n    {old}\n\n    #[cfg(feature = \"rattle\")]\n    {new}")));
            }
        }
    }
    out
}

/// `let value: Either<String, &str> = ..; is_str(&value);` (either), `impl<L: Deref, R: Deref> Deref for Either<L, R>`:
/// Rattle'da `String` ve `Vec` dilime özel yoldan döner, `Deref` impl'leri yok; onlara dayanan test derlenmez.
fn deref_through_text_tests(text: &str) -> Vec<Edit> {
    let Some(ast) = parse(text) else { return vec![] };
    let items = all_items(&ast);
    let through: BTreeSet<String> = items
        .iter()
        .filter_map(|i| {
            let syn::Item::Impl(i) = i else { return None };
            let is = i.trait_.as_ref()?.1.segments.last()?.ident == "Deref";
            let asks = toks(&i.generics).contains("Deref") || i.generics.where_clause.as_ref().is_some_and(|w| toks(w).contains("Deref"));
            let syn::Type::Path(p) = &*i.self_ty else { return None };
            (is && asks).then(|| p.path.segments.last().map(|s| s.ident.to_string()))?
        })
        .collect();
    struct Lets<'a>(&'a BTreeSet<String>, Vec<String>);
    impl<'ast> Visit<'ast> for Lets<'_> {
        fn visit_local(&mut self, l: &'ast syn::Local) {
            if let syn::Pat::Type(p) = &l.pat
                && let syn::Type::Path(t) = &*p.ty
                && let Some(s) = t.path.segments.last()
                && self.0.contains(&s.ident.to_string())
                && ["String", "Vec"].iter().any(|w| toks(&s.arguments).split(' ').any(|x| x == *w))
                && let syn::Pat::Ident(n) = &*p.pat
            {
                self.1.push(n.ident.to_string());
            }
            visit::visit_local(self, l);
        }
    }
    items
        .iter()
        .filter_map(|i| {
            let syn::Item::Fn(f) = i else { return None };
            if !f.attrs.iter().any(|a| a.path().is_ident("test")) || off_in_rattle(&f.attrs) {
                return None;
            }
            let mut v = Lets(&through, vec![]);
            v.visit_block(&f.block);
            let body = toks(&f.block);
            let used = v.1.iter().any(|n| body.contains(&format!("(& {n})")));
            let at = start_of(&f.attrs, f.span());
            used.then(|| (at..at, "#[cfg(not(feature = \"rattle\"))]\n".to_string()))
        })
        .collect()
}

/// `fn test_extensions() { struct MyType; .. dbg == "{http::extensions::test_extensions::MyType, i32}" }` (http):
/// fonksiyon içindeki tipin adı Rattle'da fonksiyonun adını taşımıyor.
fn type_name_tests(text: &str) -> Vec<Edit> {
    let Some(ast) = parse(text) else { return vec![] };
    all_items(&ast)
        .iter()
        .filter_map(|i| {
            let syn::Item::Fn(f) = i else { return None };
            let test = f.attrs.iter().any(|a| a.path().is_ident("test"));
            let body = src(text, &f.block);
            let named = body.split('"').skip(1).step_by(2).any(|lit| lit.contains(&format!("::{}::", f.sig.ident)));
            let at = start_of(&f.attrs, f.span());
            (test && named && !off_in_rattle(&f.attrs)).then(|| (at..at, "#[cfg(not(feature = \"rattle\"))]\n".to_string()))
        })
        .collect()
}

/// `pub type str = core::primitive::str;` ve makrolarda `&'static $crate::__private::str` (syn): Rattle'da boyutsuz
/// tipe takma ad verilemez. Takma ad orada kapanır, makrolar `str`'yi doğrudan yazar.
fn primitive_str(text: &str) -> Vec<Edit> {
    let alias = "pub type str = core::primitive::str;";
    let mut out: Vec<Edit> = text.match_indices(alias).map(|(at, _)| (at..at, "#[cfg(not(feature = \"rattle\"))]\n".to_string())).collect();
    let used = "$crate::__private::str";
    out.extend(
        text.match_indices(used)
            .filter(|(at, _)| !text[at + used.len()..].starts_with(|c: char| c.is_alphanumeric() || c == '_' || c == ':'))
            .map(|(at, _)| (at..at + used.len(), "str".to_string())),
    );
    out
}

/// `if let Type::Path(mut ty) = *group.elem { .. } else { .. group.elem .. }` (syn): Rust desen tutmazsa kutuyu taşınmamış
/// sayar, Rattle sayamaz. `match` ile öbür dal değeri kutuya geri koyar.
fn moved_out_of_boxes(text: &str) -> Vec<Edit> {
    exprs(text, |e, t| {
        let syn::Expr::If(i) = e else { return None };
        let syn::Expr::Let(l) = &*i.cond else { return None };
        let syn::Expr::Unary(u) = &*l.expr else { return None };
        let moves = matches!(&*l.pat, syn::Pat::TupleStruct(p) if p.elems.iter().any(|x| matches!(x, syn::Pat::Ident(b) if b.by_ref.is_none())));
        if !matches!(u.op, syn::UnOp::Deref(_)) || !matches!(&*u.expr, syn::Expr::Field(_)) || !moves {
            return None;
        }
        let place = src(t, &u.expr);
        // Dalda kutunun içine yeniden yazma: yeni kutu.
        let mut body = src(t, &i.then_branch).to_string();
        struct Sets<'a>(&'a str, &'a str, usize, Vec<Edit>);
        impl<'ast> Visit<'ast> for Sets<'_> {
            fn visit_expr_assign(&mut self, a: &'ast syn::ExprAssign) {
                if let syn::Expr::Unary(l) = &*a.left
                    && src(self.0, &l.expr) == self.1
                {
                    let r = a.span().byte_range();
                    self.3.push((r.start - self.2..r.end - self.2, format!("{} = Box::new({})", self.1, src(self.0, &a.right))));
                }
            }
        }
        let mut sets = Sets(t, place, i.then_branch.span().byte_range().start, vec![]);
        sets.visit_block(&i.then_branch);
        body = apply(&body, sets.3);
        let other = i.else_branch.as_ref().map(|(_, e)| src(t, e)).unwrap_or("");
        Some(format!("match *{place} {{\n{} => {body}\nr2r_other => {{\n{place} = Box::new(r2r_other);\n{other}\n}}\n}}", src(t, &l.pat)))
    })
}

/// `Entry::Ident(ident) => ident == token` (`ident: &Ident`, `token: &str`; syn): Rattle'da `&Ident == &str` `T = str`
/// ister. `*ident == token` Rust'ta aynı karşılaştırmadır (`&str: AsRef<str>`).
fn named_tokens(text: &str) -> Vec<Edit> {
    struct V<'a>(&'a str, Vec<String>, Vec<Edit>);
    impl<'ast> Visit<'ast> for V<'_> {
        fn visit_impl_item_fn(&mut self, f: &'ast syn::ImplItemFn) {
            let names = f
                .sig
                .inputs
                .iter()
                .filter_map(|a| match a {
                    syn::FnArg::Typed(p) if toks(&p.ty) == "& str" => Some(toks(&p.pat)),
                    _ => None,
                })
                .collect();
            let outer = std::mem::replace(&mut self.1, names);
            visit::visit_impl_item_fn(self, f);
            self.1 = outer;
        }
        fn visit_arm(&mut self, a: &'ast syn::Arm) {
            if let syn::Pat::TupleStruct(p) = &a.pat
                && p.path.segments.last().is_some_and(|s| s.ident == "Ident")
                && let [syn::Pat::Ident(b)] = &p.elems.iter().collect::<Vec<_>>()[..]
                && let syn::Expr::Binary(e) = &*a.body
                && matches!(e.op, syn::BinOp::Eq(_))
                && b.ident == toks(&e.left)
                && self.1.contains(&toks(&e.right))
            {
                let at = e.left.span().byte_range().start;
                self.2.push((at..at, "*".into()));
            }
            visit::visit_arm(self, a);
        }
    }
    let Some(ast) = parse(text) else { return vec![] };
    let mut v = V(text, vec![], vec![]);
    v.visit_file(&ast);
    let _ = v.0;
    v.2
}

/// `impl<Q: Ord, K: Borrow<Q>> Comparable<K> for Q` (equivalent), `trait Comparable<K>: Equivalent<K>` ve `Equivalent`'ın
/// kendi genel impl'i: Rattle üst trait'i öteki genel impl'den bulamıyor, sınır olarak açıkça yazılır (Rust'ta hep doğru).
fn supertraits_of_blankets(text: &str) -> Vec<Edit> {
    let Some(ast) = parse(text) else { return vec![] };
    let items = all_items(&ast);
    // Tip parametresinin kendisine yazılmış genel impl'in trait'i ve parametresi.
    let blanket = |i: &syn::ItemImpl| {
        let me = toks(&i.self_ty);
        let s = i.trait_.as_ref()?.1.segments.last()?.clone();
        i.generics.type_params().any(|p| p.ident == me.as_str()).then_some((s, me))
    };
    let general: BTreeSet<String> = items.iter().filter_map(|i| if let syn::Item::Impl(i) = i { blanket(i).map(|b| b.0.ident.to_string()) } else { None }).collect();
    items
        .iter()
        .filter_map(|i| {
            let syn::Item::Impl(i) = i else { return None };
            let (tr, me) = blanket(i)?;
            let decl = items.iter().find_map(|d| if let syn::Item::Trait(d) = d { (d.ident == tr.ident).then_some(d) } else { None })?;
            let above = decl.supertraits.iter().find_map(|b| {
                let syn::TypeParamBound::Trait(b) = b else { return None };
                let s = b.path.segments.last()?;
                (general.contains(&s.ident.to_string()) && toks(&s.arguments) == toks(&tr.arguments)).then(|| toks(b))
            })?;
            let last = i.generics.where_clause.as_ref()?.predicates.last()?.span().byte_range().end;
            Some((last..last, format!(",\n    {me}: {above}")))
        })
        .collect()
}

/// `where Vec<I::Item>: Index<J>, I::Item: Sized` ya da `Vec<T>: Sized`: Rattle'da her tipin boyu var, `Sized` yalnız düz
/// sınırda yazılabilir. Parametrenin kendisine ait olmayan `Sized` zaten doğrudur; koşuldan çıkar.
fn sized_outputs(text: &str) -> Vec<Edit> {
    struct V(Vec<Edit>);
    impl<'ast> Visit<'ast> for V {
        fn visit_where_clause(&mut self, w: &'ast syn::WhereClause) {
            for pair in w.predicates.pairs() {
                let syn::WherePredicate::Type(t) = pair.value() else { continue };
                let plain = matches!(&t.bounded_ty, syn::Type::Path(p) if p.path.get_ident().is_some());
                if plain || t.lifetimes.is_some() {
                    continue;
                }
                let sized = |b: &syn::TypeParamBound| matches!(b, syn::TypeParamBound::Trait(b) if matches!(b.modifier, syn::TraitBoundModifier::None) && b.path.is_ident("Sized"));
                if !t.bounds.iter().any(sized) {
                    continue;
                }
                let rest: Vec<String> = t.bounds.iter().filter(|b| !sized(b)).map(toks).collect();
                if rest.is_empty() {
                    let r = t.span().byte_range();
                    let end = pair.punct().map_or(r.end, |c| c.span().byte_range().end);
                    self.0.push((r.start..end, String::new()));
                } else {
                    self.0.push((t.bounds.span().byte_range(), rest.join(" + ")));
                }
            }
        }
    }
    let Some(ast) = parse(text) else { return vec![] };
    let mut v = V(vec![]);
    v.visit_file(&ast);
    v.0
}

/// `macro_rules! .. { impl<T> core::ops::Index<$name> for [T] { .. } }` (aho-corasick, regex-automata: `PatternID` ile
/// dizinleme): Rattle dilime başka crate'in trait'ini uygulatmıyor. Rattle'da kapanır; dilimi bu tiple dizinleyen yerler
/// (rustc'nin gösterdikleri) `x[id.as_usize()]` olur, ki impl'in kendisi de bunu yapıyor.
fn indexed_by_ids(before: &Texts, _li: usize, attempt: &dyn Fn(&Texts) -> bool) -> Option<Result<String, &'static str>> {
    if !before.iter().any(|(_, t)| t.contains("fn as_usize(")) {
        return None;
    }
    let dir = before[0].0.ancestors().find(|p| p.join("Cargo.toml").exists())?.to_path_buf();
    let mut texts = before.clone();
    let mut n = 0;
    for (_, t) in &mut texts {
        let mut edits: Vec<Edit> = vec![];
        let mut at = 0;
        for line in t.split_inclusive('\n') {
            let bare = line.trim_start();
            if bare.starts_with("impl<T> ")
                && bare.contains("ops::Index")
                && bare.contains("<$")
                && bare.trim_end().ends_with("for [T] {")
                && !t[..at].trim_end().ends_with("\"rattle\"))]")
            {
                let start = at + line.len() - bare.len();
                edits.push((start..start, "#[cfg(not(feature = \"rattle\"))]\n        ".into()));
            }
            at += line.len();
        }
        n += edits.len();
        *t = apply(t, edits);
    }
    if n == 0 {
        return None;
    }
    crate::kapat::ensure_rattle_feature(&dir.join("Cargo.toml"));
    crate::dilim::write_all(&texts);
    let used = crate::sargi::follow(&dir, &|m| {
        let e = crate::sargi::read_error(&dir, m)?;
        let ours = e.code == "E0277" && e.text.starts_with("the type `[") && e.text.contains("cannot be indexed by `");
        let index = e.src.get(e.range.0..e.range.1)?;
        (ours && !index.ends_with(".as_usize()")).then(|| {
            let plain = index.chars().all(|c| c.is_alphanumeric() || "_.()".contains(c));
            (e.file.clone(), e.range, if plain { format!("{index}.as_usize()") } else { format!("({index}).as_usize()") })
        })
    });
    for (f, t) in &mut texts {
        *t = std::fs::read_to_string(f).unwrap_or_default();
    }
    if !attempt(&texts) {
        return Some(Err("dilimi kendi tipiyle dizinleyen yerler çevrilemedi"));
    }
    Some(Ok(format!("dilimi crate'in kendi tipiyle dizinleyen {n} makro impl'i Rattle'da kapalı, {used} yer `as_usize()` ile")))
}

/// `type CachePoolFn = Box<dyn Fn() -> Cache + Send + Sync + UnwindSafe + RefUnwindSafe>;` (regex-automata): Rattle'da
/// `UnwindSafe` her tipte olan sıradan bir trait; onu da taşıyan `Box<dyn Fn>` çağrılabilir sayılmıyor.
fn unwind_objects(text: &str) -> Vec<Edit> {
    let Some(ast) = parse(text) else { return vec![] };
    struct Drops;
    impl VisitMut for Drops {
        fn visit_type_trait_object_mut(&mut self, t: &mut syn::TypeTraitObject) {
            let unwind = |b: &syn::TypeParamBound| matches!(b, syn::TypeParamBound::Trait(b) if b.path.segments.last().is_some_and(|s| s.ident == "UnwindSafe" || s.ident == "RefUnwindSafe"));
            let kept: syn::punctuated::Punctuated<_, _> = t.bounds.iter().filter(|b| !unwind(b)).cloned().collect();
            if !kept.is_empty() {
                t.bounds = kept;
            }
            visit_mut::visit_type_trait_object_mut(self, t);
        }
    }
    all_items(&ast)
        .iter()
        .filter_map(|i| {
            let syn::Item::Type(a) = i else { return None };
            if off_in_rattle(&a.attrs) || !toks(&a.ty).contains("UnwindSafe") {
                return None;
            }
            let mut twin = a.clone();
            twin.attrs.clear();
            Drops.visit_item_type_mut(&mut twin);
            if toks(&twin.ty) == toks(&a.ty) {
                return None;
            }
            let at = start_of(&a.attrs, a.span());
            let end = a.span().byte_range().end;
            Some((at..end, format!("#[cfg(not(feature = \"rattle\"))]\n{}\n#[cfg(feature = \"rattle\")]\n{}", &text[at..end], twin.to_token_stream())))
        })
        .collect()
}

/// `type MergeJoinBy<I, J, F> = MergeBy<I, J, MergeFuncLR<F, <F as FuncLR<..>>::T>>`, `impl<L, R, T, F: FnMut(&L, &R) -> T>
/// FuncLR<L, R> for F { type T = T; }` (itertools) ve `fn f<.., F: FnMut(..) -> T>(..) -> MergeJoinBy<..>`: Rattle
/// `F: FuncLR`'yi imzada bulamıyor. Takma ad açılır, `<F as FuncLR<..>>::T` yerine kapanışın dönüş tipi yazılır (aynı tip).
fn projected_aliases(before: &Texts, li: usize, attempt: &dyn Fn(&Texts) -> bool) -> Option<Result<String, &'static str>> {
    let asts: Vec<Option<syn::File>> = before.iter().map(|(_, t)| parse(t)).collect();
    let src_dir = before[li].0.parent()?.to_path_buf();
    // (dosya, öğe); takma adın dosyasındaki tipler başka dosyada `crate::modül::` ile anılır.
    let placed: Vec<(usize, &syn::Item)> = asts.iter().enumerate().flat_map(|(k, a)| a.iter().flat_map(all_items).map(move |i| (k, i))).collect();
    let items: Vec<&syn::Item> = placed.iter().map(|p| p.1).collect();
    // Kapanışın dönüş tipini veren genel impl'li trait'ler.
    let returns: BTreeSet<String> = items
        .iter()
        .filter_map(|i| {
            let syn::Item::Impl(i) = i else { return None };
            let me = toks(&i.self_ty);
            let p = i.generics.type_params().find(|p| p.ident == me.as_str())?;
            let bound = p.bounds.iter().map(toks).find(|b| b.starts_with("FnMut (") || b.starts_with("Fn (") || b.starts_with("FnOnce ("))?;
            let out = bound.rsplit_once("-> ")?.1.to_string();
            let same = i.items.iter().any(|x| matches!(x, syn::ImplItem::Type(t) if toks(&t.ty) == out));
            same.then(|| i.trait_.as_ref()?.1.segments.last().map(|s| s.ident.to_string()))?
        })
        .collect();
    let aliases: Vec<(usize, &syn::ItemType)> = placed
        .iter()
        .filter_map(|(k, i)| if let syn::Item::Type(t) = i { returns.iter().any(|r| toks(&t.ty).contains(&format!(" as {r} <"))).then_some((*k, t)) } else { None })
        .collect();
    if aliases.is_empty() {
        return None;
    }
    let module = |k: usize| -> Option<String> {
        let p = before[k].0.strip_prefix(&src_dir).ok()?.with_extension("");
        let parts: Vec<String> = p.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).filter(|c| c != "mod" && c != "lib").collect();
        Some(format!("crate::{}", parts.iter().map(|p| format!("{p}::")).collect::<String>()))
    };
    struct Put<'a>(Vec<(String, syn::Type)>, &'a BTreeSet<String>, syn::Type);
    impl VisitMut for Put<'_> {
        fn visit_type_mut(&mut self, t: &mut syn::Type) {
            if let syn::Type::Path(p) = t {
                let projected = p.qself.as_ref().is_some_and(|q| q.position > 0 && self.1.contains(&p.path.segments[q.position - 1].ident.to_string()));
                if projected {
                    *t = self.2.clone();
                    return;
                }
                if let Some((_, new)) = p.path.get_ident().and_then(|i| self.0.iter().find(|(n, _)| i == n)) {
                    *t = new.clone();
                    return;
                }
            }
            visit_mut::visit_type_mut(self, t);
        }
    }
    let mut sigs: Vec<(usize, &syn::Signature)> = vec![];
    for (k, i) in &placed {
        match i {
            syn::Item::Fn(f) => sigs.push((*k, &f.sig)),
            syn::Item::Trait(t) => sigs.extend(t.items.iter().filter_map(|x| if let syn::TraitItem::Fn(f) = x { Some((*k, &f.sig)) } else { None })),
            syn::Item::Impl(t) => sigs.extend(t.items.iter().filter_map(|x| if let syn::ImplItem::Fn(f) = x { Some((*k, &f.sig)) } else { None })),
            _ => {}
        }
    }
    let mut texts = before.clone();
    let mut edits: Vec<Vec<Edit>> = vec![vec![]; texts.len()];
    for (k, sig) in sigs {
        let syn::ReturnType::Type(_, ret) = &sig.output else { continue };
        let syn::Type::Path(p) = &**ret else { continue };
        let Some(last) = p.path.segments.last() else { continue };
        let Some((home, alias)) = aliases.iter().find(|a| last.ident == a.1.ident) else { continue };
        let syn::PathArguments::AngleBracketed(a) = &last.arguments else { continue };
        let given: Vec<syn::Type> = a.args.iter().filter_map(|x| if let syn::GenericArgument::Type(t) = x { Some(t.clone()) } else { None }).collect();
        // `F: FnMut(..) -> T`: kapanışın dönüş tipi.
        let closure = sig.generics.where_clause.iter().flat_map(|w| &w.predicates).find_map(|p| {
            let syn::WherePredicate::Type(t) = p else { return None };
            t.bounds.iter().find_map(|b| {
                let syn::TypeParamBound::Trait(b) = b else { return None };
                let syn::PathArguments::Parenthesized(a) = &b.path.segments.last()?.arguments else { return None };
                let syn::ReturnType::Type(_, t) = &a.output else { return None };
                Some((**t).clone())
            })
        });
        let Some(closure) = closure else { continue };
        let names: Vec<String> = alias.generics.type_params().map(|p| p.ident.to_string()).collect();
        if names.len() != given.len() {
            continue;
        }
        let mut full = (*alias.ty).clone();
        if *home != k {
            let local: BTreeSet<String> =
                placed.iter().filter(|p| p.0 == *home).filter_map(|p| if let syn::Item::Struct(s) = p.1 { Some(s.ident.to_string()) } else { None }).collect();
            struct Far(BTreeSet<String>, String);
            impl VisitMut for Far {
                fn visit_type_path_mut(&mut self, p: &mut syn::TypePath) {
                    visit_mut::visit_type_path_mut(self, p);
                    if p.qself.is_none() && p.path.segments.len() == 1 && self.0.contains(&p.path.segments[0].ident.to_string()) {
                        let tail = toks(&p.path);
                        if let Ok(new) = syn::parse_str(&format!("{}{tail}", self.1)) {
                            *p = new;
                        }
                    }
                }
            }
            Far(local, module(*home)?).visit_type_mut(&mut full);
        }
        Put(names.into_iter().zip(given).collect(), &returns, closure).visit_type_mut(&mut full);
        edits[k].push((ret.span().byte_range(), toks(&full)));
    }
    let n: usize = edits.iter().map(Vec::len).sum();
    if n == 0 {
        return None;
    }
    for ((_, t), e) in texts.iter_mut().zip(edits) {
        *t = apply(t, e);
    }
    if !attempt(&texts) {
        return Some(Err("dönüş tipindeki takma ad açık yazılamadı"));
    }
    Some(Ok(format!("{n} dönüş tipinde takma ad açık yazıldı (Rattle kapanışın dönüş tipini takma addan bulamıyor)")))
}

/// `at`'teki dizinin tabanı, metinden: `v[..]`, `x.y(..)[1..]`, `SmallVec::<[u8; 2]>::from(..)[..]`.
pub(crate) fn base_before(text: &str, at: usize) -> Option<std::ops::Range<usize>> {
    let end = text[..at].trim_end().strip_suffix('[')?.len();
    let b = text.as_bytes();
    let mut i = end;
    let mut depth = 0usize;
    while i > 0 {
        let c = b[i - 1];
        match c {
            b')' | b']' | b'>' => depth += 1,
            b'(' | b'[' | b'<' if depth > 0 => depth -= 1,
            _ if depth > 0 || c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.' | b':') => {}
            _ => break,
        }
        i -= 1;
    }
    (i < end && depth == 0).then_some(i..end)
}

/// `impl<A: Array, I: SliceIndex<[A::Item]>> Index<I> for SmallVec<A>` (smallvec): Rattle'da `Index<usize>` olur. Crate'in
/// kendi içinde aralıkla dizinlenen yerler (`v[..]`) rustc'nin gösterdiği yerde dilimi üzerinden yazılır (`(*v)[..]`).
fn ranged_containers(before: &Texts, _li: usize, attempt: &dyn Fn(&Texts) -> bool) -> Option<Result<String, &'static str>> {
    let dir = before[0].0.ancestors().find(|p| p.join("Cargo.toml").exists())?.to_path_buf();
    let mut texts = before.clone();
    let mut n = 0;
    for (_, t) in &mut texts {
        if !t.contains("SliceIndex<[") {
            continue;
        }
        let edits = crate::esit::index_by_position(t);
        n += edits.len();
        *t = apply(t, edits);
    }
    if n == 0 {
        return None;
    }
    crate::kapat::ensure_rattle_feature(&dir.join("Cargo.toml"));
    crate::dilim::write_all(&texts);
    /// Hata yerini içeren en küçük dizinlemenin tabanı.
    struct Base((usize, usize), Option<std::ops::Range<usize>>);
    impl<'ast> Visit<'ast> for Base {
        fn visit_expr_index(&mut self, e: &'ast syn::ExprIndex) {
            let whole = e.span().byte_range();
            if whole.start <= self.0.0 && self.0.1 <= whole.end {
                self.1 = Some(e.expr.span().byte_range());
            }
            visit::visit_expr_index(self, e);
        }
    }
    let used = crate::sargi::follow(&dir, &|m| {
        let e = crate::sargi::read_error(&dir, m)?;
        if !matches!(e.code.as_str(), "E0277" | "E0308") {
            return None;
        }
        let ast = parse(&e.src)?;
        let mut b = Base(e.range, None);
        b.visit_file(&ast);
        // Makronun içinde (`assert_eq!(&v[..], ..)`) ağaç yok: `[`'dan geriye metinden bulunur.
        let r = b.1.or_else(|| base_before(&e.src, e.range.0))?;
        let base = &e.src[r.clone()];
        let new = match base.strip_prefix("(*") {
            Some(_) if base.starts_with("(***") => return None,
            Some(rest) => format!("(**{rest}"),
            None => format!("(*{base})"),
        };
        Some((e.file.clone(), (r.start, r.end), new))
    });
    for (f, t) in &mut texts {
        *t = std::fs::read_to_string(f).unwrap_or_default();
    }
    if !attempt(&texts) {
        return Some(Err("aralıkla dizinlenen kendi kabı çevrilemedi"));
    }
    Some(Ok(format!("`SliceIndex` ile dizinlenen kap Rattle'da `usize` ile, aralıklı {used} yer dilimi üzerinden")))
}

/// `fn path_to_file_url_segments_windows(..) { use std::path::{Component, Prefix}; .. }` (url): Linux'ta da derlensin diye
/// koşulsuz duruyor ama çağrılmıyor. Rattle'ın `std::path`'inde `Prefix` yok.
fn windows_paths(text: &str) -> Vec<Edit> {
    let Some(ast) = parse(text) else { return vec![] };
    all_items(&ast)
        .iter()
        .filter_map(|i| {
            let syn::Item::Fn(f) = i else { return None };
            let spare = f.attrs.iter().any(|a| toks(a).contains("not (windows)") && toks(a).contains("dead_code"));
            let at = start_of(&f.attrs, f.span());
            (spare && !off_in_rattle(&f.attrs) && toks(&f.block).contains("Prefix")).then(|| (at..at, "#[cfg(not(feature = \"rattle\"))]\n".to_string()))
        })
        .collect()
}

/// `#[cfg(test)] impl quickcheck::Arbitrary for SmallIndex` (regex-automata), makro gövdesinde de: metin üzerinde.
fn external_test_impls(text: &str) -> Vec<Edit> {
    let gate = "#[cfg(test)]";
    text.match_indices(gate)
        .filter(|(at, _)| {
            let after = text[at + gate.len()..].trim_start();
            ["impl quickcheck::", "impl proptest::", "impl arbitrary::"].iter().any(|p| after.starts_with(p))
        })
        .map(|(at, _)| (at..at + gate.len(), "#[cfg(all(test, not(feature = \"rattle\")))]".to_string()))
        .collect()
}

/// `#[cfg(target_arch = "x86_64")] if std::is_x86_feature_detected!("ssse3") { .. }` (aho-corasick'in testleri).
fn cpu_checks(text: &str) -> Vec<Edit> {
    let gate = "#[cfg(target_arch = \"x86_64\")]";
    text.match_indices(gate)
        .filter(|(at, _)| {
            let after = text[at + gate.len()..].trim_start();
            after.starts_with("if std::is_x86_feature_detected!") || after.starts_with("if is_x86_feature_detected!")
        })
        .map(|(at, _)| (at..at + gate.len(), "#[cfg(all(target_arch = \"x86_64\", not(feature = \"rattle\")))]".to_string()))
        .collect()
}

/// `alloc::alloc::LayoutErr` (smallvec): `LayoutError`'ın eski adı; Rattle'da yalnız yenisi var.
fn old_names(text: &str) -> Vec<Edit> {
    let old = "LayoutErr";
    let inside = |c: char| c.is_alphanumeric() || c == '_';
    text.match_indices(old)
        .filter(|(at, _)| !text[..*at].ends_with(inside) && !text[at + old.len()..].starts_with(inside))
        .map(|(at, _)| (at..at + old.len(), "LayoutError".to_string()))
        .collect()
}

/// `fn backslash_x<S>(s: &S) -> Option<(u8, &S)> where S: Index<RangeFrom<usize>, Output = S> + AsRef<[u8]> + ?Sized`
/// (syn), `str` ve `[u8]` ile çağrılıyor: Rattle'da tip parametresi bunlar olamaz. Rattle'da `S` göstericinin kendisidir;
/// `&s[2..]` onu kısaltan küçük bir trait'e gider.
fn text_tails(before: &Texts, li: usize, attempt: &dyn Fn(&Texts) -> bool) -> Option<Result<String, &'static str>> {
    const MODULE: &str = r#"
// rust2rattle: hem metin hem bayt dilimiyle çağrılan genel fonksiyonların Rattle biçimi.
#[doc(hidden)]
#[cfg(feature = "rattle")]
#[allow(dead_code)]
pub(crate) mod __r2r_kuyruk {
    pub(crate) trait Tail: Copy {
        fn tail(self, from: usize) -> Self;
        fn bytes(&self) -> &[u8];
    }
    impl<'a> Tail for &'a str {
        fn tail(self, from: usize) -> &'a str {
            &self[from..]
        }
        fn bytes(&self) -> &[u8] {
            self.as_bytes()
        }
    }
    impl<'a> Tail for &'a [u8] {
        fn tail(self, from: usize) -> &'a [u8] {
            &self[from..]
        }
        fn bytes(&self) -> &[u8] {
            self
        }
    }
}
"#;
    fn is_tail(f: &syn::Signature) -> Option<String> {
        let [p] = &f.generics.type_params().collect::<Vec<_>>()[..] else { return None };
        let w = toks(f.generics.where_clause.as_ref()?);
        (w.contains("Index < RangeFrom < usize >") && w.contains("AsRef < [u8] >") && w.contains("? Sized")).then(|| p.ident.to_string())
    }
    let mut texts = before.clone();
    let mut n = 0;
    for (_, t) in &mut texts {
        if !t.contains("RangeFrom<usize>") {
            continue;
        }
        let Some(ast) = parse(t) else { continue };
        let mut edits: Vec<Edit> = vec![];
        for i in all_items(&ast) {
            let syn::Item::Fn(f) = i else { continue };
            let Some(s) = is_tail(&f.sig) else { continue };
            if off_in_rattle(&f.attrs) {
                continue;
            }
            let at = start_of(&f.attrs, f.span());
            let end = f.span().byte_range().end;
            let mut twin = f.clone();
            twin.attrs.clear();
            twin.sig.generics.where_clause = None;
            twin.sig.generics.params = syn::parse_quote!(__R2R: crate::__r2r_kuyruk::Tail);
            struct Put(String);
            impl VisitMut for Put {
                fn visit_type_mut(&mut self, t: &mut syn::Type) {
                    if toks(t) == format!("& {}", self.0) {
                        *t = syn::parse_quote!(__R2R);
                        return;
                    }
                    visit_mut::visit_type_mut(self, t);
                }
                fn visit_expr_mut(&mut self, e: &mut syn::Expr) {
                    // `&s[2..]`
                    if let syn::Expr::Reference(r) = e
                        && let syn::Expr::Index(i) = &*r.expr
                        && let syn::Expr::Range(g) = &*i.index
                        && let (Some(from), None) = (&g.start, &g.end)
                    {
                        let base = &i.expr;
                        *e = syn::parse_quote!(crate::__r2r_kuyruk::Tail::tail(#base, #from));
                        return;
                    }
                    // `byte(s, 0)`: `S: AsRef<[u8]>` isteyen yardımcı.
                    if let syn::Expr::Call(c) = e
                        && c.args.len() == 2
                        && matches!(&c.args[0], syn::Expr::Path(p) if p.path.get_ident().is_some())
                        && toks(&c.func) == "byte"
                    {
                        let a = &c.args[0];
                        c.args[0] = syn::parse_quote!(crate::__r2r_kuyruk::Tail::bytes(&#a));
                        return;
                    }
                    visit_mut::visit_expr_mut(self, e);
                }
            }
            Put(s).visit_item_fn_mut(&mut twin);
            edits.push((at..at, "#[cfg(not(feature = \"rattle\"))]\n    ".into()));
            edits.push((
                end..end,
                format!(
                    "\n\n    // rattle-tr: Rattle'da tip parametresi `str`/`[u8]` olamaz; parametre göstericinin kendisi\n    #[cfg(feature = \"rattle\")]\n    {}",
                    twin.to_token_stream()
                ),
            ));
            n += 1;
        }
        *t = apply(t, edits);
    }
    if n == 0 {
        return None;
    }
    texts[li].1.push_str(MODULE);
    if !attempt(&texts) {
        return Some(Err("metin ve bayt dilimine genel fonksiyon ayrılamadı"));
    }
    Some(Ok(format!("metin ve bayt dilimine genel {n} fonksiyon Rattle'da göstericiye genel")))
}

/// Rattle kapalı öğeleri de okur: `#[cfg(feature = "union")] union ..` (smallvec), içinde `default fn` olan kapalı modül ve
/// testteki `static mut` (once_cell) derlemeyi durdurur. Makro gövdesi yalnız sözcüklere ayrılır; öğe olduğu gibi içine alınır.
fn unreadable_items(before: &Texts, li: usize, attempt: &dyn Fn(&Texts) -> bool) -> Option<Result<String, &'static str>> {
    let dir = before[li].0.parent()?.parent()?.to_path_buf();
    let (on, _, _) = crate::port::default_features(&dir);
    // `#[cfg(feature = "x")]`, `x` varsayılan değil: öğe Rattle'da kapalı.
    let closed = |a: &syn::Attribute| {
        let t = toks(&a.meta);
        t.strip_prefix("cfg (feature = \"").and_then(|r| r.strip_suffix("\")")).is_some_and(|f| !f.contains('"') && f != "rattle" && !on.iter().any(|x| x == f))
    };
    let file_of = |from: &Path, name: &str| {
        let d = from.parent().unwrap_or(from);
        let stem = from.file_stem().and_then(|s| s.to_str()).unwrap_or("");
        let base = if matches!(stem, "lib" | "mod" | "main") { d.to_path_buf() } else { d.join(stem) };
        [base.join(format!("{name}.rs")), base.join(name).join("mod.rs")].into_iter().find_map(|p| std::fs::read_to_string(p).ok())
    };
    let mut texts = before.clone();
    let mut n = 0;
    for (f, t) in &mut texts {
        let Some(ast) = parse(t) else { continue };
        let mut edits: Vec<Edit> = vec![];
        for i in all_items(&ast) {
            let (attrs, gate) = match i {
                syn::Item::Union(u) => (&u.attrs, u.attrs.iter().find(|a| closed(a)).map(|a| src(t, a).to_string())),
                syn::Item::Mod(m) if m.content.is_none() => {
                    let odd = file_of(f, &m.ident.to_string()).is_some_and(|x| x.contains("default fn ") || x.contains("default impl"));
                    (&m.attrs, m.attrs.iter().find(|a| odd && closed(a)).map(|a| src(t, a).to_string()))
                }
                syn::Item::Fn(x) => {
                    let odd = x.attrs.iter().any(|a| a.path().is_ident("test")) && toks(&x.block).contains("static mut ");
                    (&x.attrs, odd.then(|| "#[cfg(not(feature = \"rattle\"))]".to_string()))
                }
                _ => continue,
            };
            let Some(gate) = gate else { continue };
            let at = start_of(attrs, i.span());
            edits.push((at..at, format!("{gate}\n__r2r_oge! {{\n")));
            let end = i.span().byte_range().end;
            edits.push((end..end, "\n}".into()));
            n += 1;
        }
        *t = apply(t, edits);
    }
    if n == 0 {
        return None;
    }
    let h = crate::kuresel::header_end(&texts[li].1);
    texts[li].1.insert_str(h, "// rust2rattle: Rattle kapalı öğeyi de okur; okuyamadığı yazım makronun içinde durur.\n#[allow(unused_macros)]\nmacro_rules! __r2r_oge {\n    ($($oge:tt)*) => { $($oge)* };\n}\n\n");
    if !attempt(&texts) {
        return Some(Err("Rattle'ın okuyamadığı kapalı öğe makroya alınamadı"));
    }
    Some(Ok(format!("Rattle'ın okuyamadığı {n} kapalı öğe (`union`, `static mut` ..) makro içinde")))
}

/// `struct NoDrop<T: ?Sized>(ManuallyDrop<T>)` ve `Box<NoDrop<dyn IterTrait>>` (syn): Rattle'da `dyn` yalnız kitaplığın
/// göstericilerinin içinde olur, kendi sarmalayıcımızın değil. Kurucusu `T: TrivialDrop` (crate'in boş işaret trait'i)
/// istiyorsa sarılan değerin bırakılması zaten boştur: Rattle'da `NoDrop::new` değeri olduğu gibi verir, tip `Box<dyn ..>`.
fn undropped_objects(before: &Texts, _li: usize, attempt: &dyn Fn(&Texts) -> bool) -> Option<Result<String, &'static str>> {
    let asts: Vec<Option<syn::File>> = before.iter().map(|(_, t)| parse(t)).collect();
    let markers: BTreeSet<String> =
        asts.iter().flatten().flat_map(all_items).filter_map(|i| if let syn::Item::Trait(t) = i { t.items.is_empty().then(|| t.ident.to_string()) } else { None }).collect();
    // Sarmalayıcı: dosyası, adı, görünürlüğü ve kurucusunun istediği işaret trait'i.
    let (home, name, vis, marker) = asts.iter().enumerate().find_map(|(k, a)| {
        let items = all_items(a.as_ref()?);
        items.iter().find_map(|i| {
            let syn::Item::Struct(s) = i else { return None };
            let one = matches!(&s.fields, syn::Fields::Unnamed(f) if f.unnamed.len() == 1 && toks(&f.unnamed[0].ty).starts_with("ManuallyDrop < "));
            if !one || off_in_rattle(&s.attrs) || s.generics.params.len() != 1 {
                return None;
            }
            let marker = items.iter().find_map(|i| {
                let syn::Item::Impl(i) = i else { return None };
                let new = i.items.iter().find_map(|x| if let syn::ImplItem::Fn(f) = x { (f.sig.ident == "new").then_some(f) } else { None })?;
                let asked = new.sig.generics.where_clause.as_ref()?.predicates.iter().map(toks).collect::<String>();
                (i.trait_.is_none() && toks(&i.self_ty).starts_with(&format!("{} <", s.ident))).then(|| markers.iter().find(|m| asked.contains(&format!(": {m}"))).cloned())?
            })?;
            Some((k, s.ident.to_string(), toks(&s.vis), marker))
        })
    })?;

    /// Tipteki `Ad<dyn ..>` → `dyn ..`.
    struct Types<'a>(&'a str, &'a str, Vec<Edit>);
    impl<'ast> Visit<'ast> for Types<'_> {
        fn visit_type_path(&mut self, p: &'ast syn::TypePath) {
            if let Some(s) = p.path.segments.last()
                && s.ident == self.1
                && let syn::PathArguments::AngleBracketed(a) = &s.arguments
                && let Some(syn::GenericArgument::Type(t @ syn::Type::TraitObject(_))) = a.args.first()
            {
                self.2.push((p.span().byte_range(), src(self.0, t).to_string()));
                return;
            }
            visit::visit_type_path(self, p);
        }
    }
    /// Alanı ya da yöntemi, tipi değişen bir ikizle.
    struct Twins<'a>(&'a str, &'a str, Vec<Edit>);
    impl Twins<'_> {
        fn twin(&mut self, attrs: &[syn::Attribute], whole: Range, types: Vec<Edit>, tail: &str) {
            if types.is_empty() || off_in_rattle(attrs) {
                return;
            }
            let at = attrs.iter().map(|a| a.span().byte_range().start).min().unwrap_or(whole.start).min(whole.start);
            let moved = types.into_iter().map(|(r, n)| (r.start - at..r.end - at, n)).collect();
            let copy = apply(&self.0[at..whole.end], moved);
            self.2.push((at..at, "#[cfg(not(feature = \"rattle\"))]\n    ".into()));
            self.2.push((whole.end..whole.end, format!("{tail}\n    #[cfg(feature = \"rattle\")]\n    {copy}")));
        }
    }
    type Range = std::ops::Range<usize>;
    impl<'ast> Visit<'ast> for Twins<'_> {
        fn visit_field(&mut self, f: &'ast syn::Field) {
            let mut t = Types(self.0, self.1, vec![]);
            t.visit_type(&f.ty);
            self.twin(&f.attrs, f.span().byte_range(), t.2, ",");
        }
        fn visit_trait_item_fn(&mut self, f: &'ast syn::TraitItemFn) {
            let mut t = Types(self.0, self.1, vec![]);
            t.visit_signature(&f.sig);
            self.twin(&f.attrs, f.span().byte_range(), t.2, "");
        }
        fn visit_impl_item_fn(&mut self, f: &'ast syn::ImplItemFn) {
            let mut t = Types(self.0, self.1, vec![]);
            t.visit_signature(&f.sig);
            self.twin(&f.attrs, f.span().byte_range(), t.2, "");
        }
    }
    let mut texts = before.clone();
    let mut n = 0;
    for (k, (_, t)) in texts.iter_mut().enumerate() {
        let Some(ast) = &asts[k] else { continue };
        let mut v = Twins(t, &name, vec![]);
        v.visit_file(ast);
        n += v.2.len() / 2;
        let mut edits = v.2;
        if k == home {
            for i in all_items(ast) {
                let (attrs, ours) = match i {
                    syn::Item::Struct(s) => (&s.attrs, s.ident == name.as_str()),
                    syn::Item::Impl(i) => (&i.attrs, toks(&i.self_ty).starts_with(&format!("{name} <"))),
                    // "Bu tipin bırakılması gerekmez": Rattle'ın `needs_drop`'u emin olamadığında `true` der; sarmalayıcı da yok.
                    syn::Item::Fn(f) => (&f.attrs, f.attrs.iter().any(|a| a.path().is_ident("test")) && toks(&f.block).contains("needs_drop ::")),
                    _ => continue,
                };
                if ours {
                    let at = start_of(attrs, i.span());
                    edits.push((at..at, "#[cfg(not(feature = \"rattle\"))]\n".into()));
                }
            }
            edits.push((
                t.len()..t.len(),
                format!(
                    "\n// rattle-tr: Rattle'da `dyn` bu sarmalayıcının içinde duramaz; `{marker}` tiplerinin bırakılması boş olduğundan değer çıplak kalır.\n#[cfg(feature = \"rattle\")]\n{vis} struct {name};\n\n#[cfg(feature = \"rattle\")]\nimpl {name} {{\n    {vis} fn new<T: {marker}>(value: T) -> T {{\n        value\n    }}\n}}\n"
                ),
            ));
        }
        *t = apply(t, edits);
    }
    if n == 0 {
        return None;
    }
    if !attempt(&texts) {
        return Some(Err("`ManuallyDrop` sarmalayıcısındaki `dyn` kutudan çıkarılamadı"));
    }
    Some(Ok(format!("`{name}<dyn ..>` {n} yerde Rattle'da çıplak `dyn` (bırakılması boş tipler)")))
}

/// `T: TryInto<Method>` isteyen yönteme `Method`'un kendisi verilir (http): Rust'ta `TryFrom<T> for T` hazırdır, Rattle'da
/// yok; crate'in kendi tipleri için yazılır.
fn reflexive_try_from(before: &Texts, _li: usize, attempt: &dyn Fn(&Texts) -> bool) -> Option<Result<String, &'static str>> {
    struct Asked(BTreeSet<String>);
    impl<'ast> Visit<'ast> for Asked {
        fn visit_trait_bound(&mut self, b: &'ast syn::TraitBound) {
            if let Some(s) = b.path.segments.last()
                && s.ident == "TryInto"
                && let syn::PathArguments::AngleBracketed(a) = &s.arguments
                && let Some(syn::GenericArgument::Type(syn::Type::Path(p))) = a.args.first()
                && let Some(n) = p.path.get_ident()
            {
                self.0.insert(n.to_string());
            }
        }
    }
    let mut asked = Asked(BTreeSet::new());
    for (_, t) in before {
        if let Some(ast) = parse(t) {
            asked.visit_file(&ast);
        }
    }
    let mut texts = before.clone();
    let mut n = 0;
    for (_, t) in &mut texts {
        let Some(ast) = parse(t) else { continue };
        let mut edits: Vec<Edit> = vec![];
        // `impl From<HeaderName> for HeaderValue` → `HeaderValue::try_from(name)`: o da Rust'ta hazır gelir.
        for i in &ast.items {
            let syn::Item::Impl(i) = i else { continue };
            let to = toks(&i.self_ty);
            if !i.generics.params.is_empty() || !asked.0.contains(&to) || off_in_rattle(&i.attrs) {
                continue;
            }
            let Some(s) = i.trait_.as_ref().and_then(|t| t.1.segments.last()) else { continue };
            let syn::PathArguments::AngleBracketed(a) = &s.arguments else { continue };
            if s.ident != "From" {
                continue;
            }
            let from = src(t, a.args.first().unwrap_or_else(|| unreachable!()));
            let end = i.span().byte_range().end;
            edits.push((
                end..end,
                format!(
                    "\n\n{RATTLE} // rattle-tr: `From`'dan gelen `TryFrom` Rattle'ın std'sinde yok\nimpl ::core::convert::TryFrom<{from}> for {to} {{\n    type Error = ::core::convert::Infallible;\n    fn try_from(value: {from}) -> ::core::result::Result<{to}, ::core::convert::Infallible> {{\n        Ok(<{to} as ::core::convert::From<{from}>>::from(value))\n    }}\n}}"
                ),
            ));
            n += 1;
        }
        for i in &ast.items {
            let (id, g) = match i {
                syn::Item::Struct(s) => (&s.ident, &s.generics),
                syn::Item::Enum(e) => (&e.ident, &e.generics),
                _ => continue,
            };
            if !g.params.is_empty() || !asked.0.contains(&id.to_string()) {
                continue;
            }
            let end = i.span().byte_range().end;
            edits.push((
                end..end,
                format!(
                    "\n\n{RATTLE} // rattle-tr: Rust'ta hazır gelen dönüşüm Rattle'ın std'sinde yok\nimpl ::core::convert::TryFrom<{id}> for {id} {{\n    type Error = ::core::convert::Infallible;\n    fn try_from(value: {id}) -> ::core::result::Result<{id}, ::core::convert::Infallible> {{\n        Ok(value)\n    }}\n}}"
                ),
            ));
            n += 1;
        }
        *t = apply(t, edits);
    }
    if n == 0 {
        return None;
    }
    if !attempt(&texts) {
        return Some(Err("tipin kendisinden `TryFrom`'u yazılamadı"));
    }
    Some(Ok(format!("{n} hazır `TryFrom` (tipin kendisinden ya da `From`'dan) Rattle için yazıldı")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn done(f: fn(&str) -> Vec<Edit>, t: &str) -> String {
        apply(t, f(t))
    }

    #[test]
    fn gosterici_ve_dilim() {
        assert_eq!(done(array_pointers, "*(src as *const _ as *const [_; SIZE])"), "*(src.as_ptr() as *const [_; SIZE])");
        assert!(done(slice_order, "fn f() { <[u8] as PartialOrd<[u8]>>::partial_cmp(self, other) }").contains("r2r_a.partial_cmp(r2r_b)"));
        assert!(
            done(boxed_slice_pointers, "fn f() { let p = Box::into_raw(s) as *mut u8; let q = Box::into_raw(b).cast::<X>(); }")
                .contains("s.into_vec().leak().as_mut_ptr(); let q = Box::into_raw(b)")
        );
        let t = done(function_pointers, "struct V { clone: unsafe fn(u8), n: *mut u8 } fn f(s: V) { g(s.clone as *const (), s.n as *const ()) }");
        assert!(t.contains("transmute_copy::<_, *const ()>(&s.clone)") && t.contains("s.n as *const ()"), "{t}");
    }

    #[test]
    fn taban_metinden() {
        let t = "assert_eq!(&SmallVec::<[u32; 2]>::from(&[1][..])[..], [1]); eq(&v[..])";
        let at = t.find(")[..").unwrap() + 2;
        assert_eq!(&t[base_before(t, at).unwrap()], "SmallVec::<[u32; 2]>::from(&[1][..])");
        assert_eq!(&t[base_before(t, t.rfind("..").unwrap()).unwrap()], "v");
    }

    #[test]
    fn cow_str_ikizi() {
        let t = done(
            cow_sources,
            "impl<D, B> From<Cow<'static, B>> for Full<D> where D: Buf + From<&'static B> + From<B::Owned>, B: ToOwned + ?Sized { fn from(c: Cow<'static, B>) -> Self { x(c) } }",
        );
        assert!(t.contains("From < Cow < 'static , str > > for Full < D > where D : Buf + From < & 'static str > + From < :: std :: string :: String >"), "{t}");
        assert!(t.contains("R2rU : Clone + 'static > From < Cow < 'static , [R2rU] > >") && t.contains("From < :: std :: vec :: Vec < R2rU > >"), "{t}");
        let t = done(param_names, "impl<B: Debug, F> Debug for M<B, F> { fn fmt(&self) { a(&type_name::<F>()) } }");
        assert!(t.contains("a(&\"F\")") && t.contains("a(&type_name::<F>())"), "{t}");
        let t = done(cow_impls, "impl<T> I for Cow<'_, T> where T: I + ToOwned + ?Sized { fn s(&self) -> u8 { T::s(self) } }");
        assert!(t.contains("impl I for Cow < '_ , str >") && t.contains("< str > :: s (self)"), "{t}");
    }

    #[test]
    fn cow_hazir_yontem() {
        let t = done(
            cow_impls,
            "trait I { fn s(&self) -> u8 { 0 } fn f(&self); } impl I for str { fn f(&self) {} } impl<T: I + ToOwned + ?Sized> I for Cow<'_, T> { fn s(&self) -> u8 { T::s(self) } fn f(&self) { T::f(self) } }",
        );
        assert!(!t.contains("< str > :: s (self)") && t.contains("< str > :: f (self)"), "{t}");
    }

    #[test]
    fn hata_tipine_donus() {
        let t = done(downcast_bounds, "impl E { /// x\n pub fn is<T: error::Error + 'static>(&self) -> bool { self.r().is::<T>() } }");
        assert!(t.contains("'static + ::core::any::NotGeneric>(&self)"), "{t}");
        syn::parse_file(&t).unwrap();
    }
}
