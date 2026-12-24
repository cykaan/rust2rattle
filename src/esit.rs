//! Rust'ta da Rattle'da da aynı anlama gelen yazımlar: ikiz gerekmez, tek biçim iki derleyicide de geçer.
//! - `x as *const _` → `x.cast()`: hedefi sonradan çözülen dönüşümü Rattle reddeder, `cast`'i kabul eder.
//! - `impl Tr for str { fn f(&self) -> Self::Owned }` → `String` (dilimde `Vec<T>`): Rattle dilim impl'inin
//!   imzasında ilişkili tip istemiyor (heck).
//! - iki `ManuallyDrop` alanlı yerel `union` ile dönüştürme → `mem::transmute_copy` (crossbeam-utils, zerocopy).
//! - `drop_in_place(dilim as *mut [A] as *mut [T])` → öğe öğe (Rattle'da boyutsuz işaretçi yok; generic-array).
//! - `Self::Output { .. }` (yapı ilişkili tip adıyla kuruluyor) → impl'de yazılı tipin adıyla (toml_parser).
//! - `map.serialize_entry(ad, ..)` (`ad: &str` ya da sabit metin) → `&ad`: genel `&T`'de `T = str` Rattle'da olmaz.
//!
//! İkizli kurallar:
//! - `fn get<Q: ?Sized + Ord>(&self, key: &Q) where K: Borrow<Q>` → Rattle'da `key: Q`, `Q: LooseComparable<K>` (`Q` orada
//!   `&str` olur; tip parametresi `str` olamaz). `Ord` yoksa `LooseEquivalent` (HashMap). Çağıran kod değişmez.
//! - `impl<I: SliceIndex<[X]>> Index<I> for S` → Rattle'da `Index<usize>` (`Output` boyutlu olmalı; aralıkla
//!   dizinleme orada kapanır; toml'un `DeArray`'i, smallvec).

use crate::dilim::{Texts, items_deep, write_all};
use crate::soyut::{Edit, apply, each_crate, toks};
use std::path::Path;
use syn::spanned::Spanned;
use syn::visit::{self, Visit};

type Outcome = Option<Result<String, &'static str>>;
type Attempt<'a> = &'a dyn Fn(&Texts) -> bool;

pub(crate) fn run(root: &Path) -> Vec<String> {
    let mut out = each_crate(root, casts);
    out.extend(each_crate(root, |b, _, a| each_edit(b, a, owned_in_unsized_impls, "`str`/dilim impl'inde `Self::Owned` açık tipiyle yazıldı")));
    out.extend(each_crate(root, |b, _, a| each_edit(b, a, union_transmutes, "`union` ile dönüştürme `mem::transmute_copy` ile yazıldı")));
    out.extend(each_crate(root, |b, _, a| each_edit(b, a, slice_drops, "dilimin yerinde bırakılması öğe öğe yazıldı")));
    out.extend(each_crate(root, |b, _, a| each_edit(b, a, named_by_associated_type, "ilişkili tip adıyla kurulan yapı kendi adıyla yazıldı")));
    out.extend(each_crate(root, |b, _, a| each_edit(b, a, text_as_value, "serde'ye doğrudan verilen metin `&` ile")));
    out.extend(each_crate(root, |b, _, a| each_edit(b, a, looked_up_by_reference, "sözlük araması Rattle'da başvuru tipiyle")));
    out.extend(each_crate(root, |b, _, a| each_edit(b, a, index_by_position, "`SliceIndex` ile genel dizinleme Rattle'da yalnız `usize` ile")));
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
pub(crate) fn each_edit(before: &Texts, attempt: Attempt, find: impl Fn(&str) -> Vec<Edit>, what: &str) -> Outcome {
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
    if let Some(d) = before[0].0.ancestors().find(|p| p.join("Cargo.toml").exists()) {
        crate::sargi::trace("r2r_hepsi", d, &with(&|_, _| true));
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

const TO_MUT: &str = "
// rust2rattle: `x as *mut _`'nin hedefi yazılmamış hâli; tipi çağrıldığı yer belirler.
#[doc(hidden)]
#[allow(dead_code)]
#[inline(always)]
pub(crate) const fn __r2r_to_mut<T, U>(from: *const T) -> *mut U {
    from as *mut U
}
";

/// Önce hepsi `.cast()` ile; olmazsa her yer için kaynağın türüne göre (başvuru, sabit işaretçi) uyan yazım.
fn casts(before: &Texts, li: usize, attempt: Attempt) -> Outcome {
    let found: Vec<Vec<Edit>> = before.iter().map(|(_, t)| open_casts(t)).collect();
    let total: usize = found.iter().map(Vec::len).sum();
    if total == 0 {
        return None;
    }
    // Seçilen yazım: (dosya, sıra) → metin
    let with = |pick: &std::collections::BTreeMap<(usize, usize), String>| -> Texts {
        let helper = pick.values().any(|v| v.contains("__r2r_to_mut"));
        before
            .iter()
            .enumerate()
            .map(|(i, (f, t))| {
                let e = found[i].iter().enumerate().filter_map(|(j, (r, _))| pick.get(&(i, j)).map(|n| (r.clone(), n.clone()))).collect();
                let mut t = apply(t, e);
                if helper && i == li {
                    t.push_str(TO_MUT);
                }
                (f.clone(), t)
            })
            .collect()
    };
    let mut pick = std::collections::BTreeMap::new();
    for (i, f) in found.iter().enumerate() {
        for (j, (_, new)) in f.iter().enumerate() {
            pick.insert((i, j), new.clone());
        }
    }
    if attempt(&with(&pick)) {
        return Some(Ok(format!("{total} `as *const _` dönüşümü `.cast()` ile yazıldı")));
    }
    pick.clear();
    for (i, f) in found.iter().enumerate() {
        for (j, (_, new)) in f.iter().enumerate() {
            let src = new.strip_suffix(".cast()").unwrap_or(new);
            for v in [
                new.clone(),
                format!("::core::ptr::from_mut({src})"),
                format!("::core::ptr::from_ref({src})"),
                format!("::core::ptr::from_mut({src}).cast()"),
                format!("::core::ptr::from_ref({src}).cast()"),
                format!("crate::__r2r_to_mut({src})"),
            ] {
                pick.insert((i, j), v);
                if attempt(&with(&pick)) {
                    break;
                }
                pick.remove(&(i, j));
            }
        }
    }
    write_all(&with(&pick));
    if pick.is_empty() {
        return Some(Err("`as *const _` dönüşümlerine ortak yazım bulunamadı"));
    }
    Some(Ok(format!("{} `as *const _` dönüşümü hedefi yazılmadan geçen biçimle yazıldı ({} tanesi derlenmedi, dokunulmadı)", pick.len(), total - pick.len())))
}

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

// ---------------------------------------------------------------- Self::Output { .. }

fn named_by_associated_type(text: &str) -> Vec<Edit> {
    struct V<'a>(Vec<(String, &'a syn::Type)>, Vec<Edit>);
    impl<'ast> Visit<'ast> for V<'_> {
        fn visit_expr_struct(&mut self, e: &'ast syn::ExprStruct) {
            if let Some((_, syn::Type::Path(t))) = self.0.iter().find(|(name, _)| toks(&e.path) == format!("Self :: {name}")) {
                // Tip bağımsız değişkenleri düşer: yapı kurarken çıkarılırlar.
                let mut path = t.path.clone();
                for s in &mut path.segments {
                    s.arguments = syn::PathArguments::None;
                }
                self.1.push((e.path.span().byte_range(), toks(&path).replace(' ', "")));
            }
            visit::visit_expr_struct(self, e);
        }
    }
    let Some(ast) = parse(text) else { return vec![] };
    let mut items = vec![];
    items_deep(&ast.items, &mut items);
    let mut out = vec![];
    for it in items {
        let syn::Item::Impl(i) = it else { continue };
        let named = i.items.iter().filter_map(|x| if let syn::ImplItem::Type(t) = x { Some((t.ident.to_string(), &t.ty)) } else { None });
        let mut v = V(named.collect(), vec![]);
        for x in &i.items {
            v.visit_impl_item(x);
        }
        out.extend(v.1);
    }
    out
}

// ---------------------------------------------------------------- serialize_entry(ad, ..)

fn text_as_value(text: &str) -> Vec<Edit> {
    /// Kapsamdaki `&str` parametreler ve bulunan yerler.
    struct V(Vec<String>, Vec<Edit>);
    impl V {
        fn within(&mut self, sig: &syn::Signature, go: impl FnOnce(&mut Self)) {
            let is_text = |t: &syn::Type| matches!(t, syn::Type::Reference(r) if r.mutability.is_none() && matches!(&*r.elem, syn::Type::Path(p) if p.path.is_ident("str")));
            let names = sig.inputs.iter().filter_map(|a| match a {
                syn::FnArg::Typed(a) if is_text(&a.ty) => Some(toks(&a.pat)),
                _ => None,
            });
            let before = std::mem::replace(&mut self.0, names.collect());
            go(self);
            self.0 = before;
        }
        fn call<'a>(&mut self, name: &str, args: impl ExactSizeIterator<Item = &'a syn::Expr>) {
            // Kaçıncı değerden sonrası genel `&T`.
            let from = match (name, args.len()) {
                ("serialize_entry", 2) | ("serialize_key" | "serialize_value" | "serialize_element" | "serialize_some" | "serialize_field", 1) => 0,
                ("serialize_field" | "serialize_newtype_struct", 2) => 1,
                ("serialize_newtype_variant", 4) => 3,
                _ => return,
            };
            for e in args.skip(from) {
                let is_text = match e {
                    syn::Expr::Lit(l) => matches!(l.lit, syn::Lit::Str(_)),
                    syn::Expr::Path(p) => self.0.contains(&toks(p)),
                    _ => false,
                };
                if is_text {
                    let at = e.span().byte_range().start;
                    self.1.push((at..at, "&".into()));
                }
            }
        }
    }
    impl<'ast> Visit<'ast> for V {
        fn visit_item_fn(&mut self, f: &'ast syn::ItemFn) {
            self.within(&f.sig, |v| visit::visit_item_fn(v, f));
        }
        fn visit_impl_item_fn(&mut self, f: &'ast syn::ImplItemFn) {
            self.within(&f.sig, |v| visit::visit_impl_item_fn(v, f));
        }
        fn visit_trait_item_fn(&mut self, f: &'ast syn::TraitItemFn) {
            self.within(&f.sig, |v| visit::visit_trait_item_fn(v, f));
        }
        fn visit_expr_method_call(&mut self, c: &'ast syn::ExprMethodCall) {
            self.call(&c.method.to_string(), c.args.iter());
            visit::visit_expr_method_call(self, c);
        }
        fn visit_expr_call(&mut self, c: &'ast syn::ExprCall) {
            // `SerializeMap::serialize_entry(&mut map, ad, ..)`
            if let syn::Expr::Path(p) = &*c.func
                && p.path.segments.len() > 1
                && let Some(l) = p.path.segments.last()
            {
                self.call(&l.ident.to_string(), c.args.iter().skip(1).collect::<Vec<_>>().into_iter());
            }
            visit::visit_expr_call(self, c);
        }
    }
    let Some(ast) = parse(text) else { return vec![] };
    let mut v = V(vec![], vec![]);
    v.visit_file(&ast);
    v.1
}

// ---------------------------------------------------------------- K: Borrow<Q>, key: &Q

/// `Q` bir arama tipi ise (`?Sized`, `X: Borrow<Q>`), sınırları Rattle'ınkiyle değişir.
fn as_query(g: &mut syn::Generics) -> Option<String> {
    let maybe = |b: &syn::TypeParamBound| matches!(b, syn::TypeParamBound::Trait(t) if matches!(t.modifier, syn::TraitBoundModifier::Maybe(_)));
    let last = |b: &syn::TypeParamBound| if let syn::TypeParamBound::Trait(t) = b { t.path.segments.last().map(|s| s.ident.to_string()) } else { None };
    let names: Vec<String> = g.type_params().map(|p| p.ident.to_string()).collect();
    let (name, key) = g.where_clause.iter().flat_map(|w| &w.predicates).find_map(|p| {
        let syn::WherePredicate::Type(t) = p else { return None };
        t.bounds.iter().find_map(|b| {
            let s = toks(b).replace(' ', "");
            let q = s.rsplit("::").next()?.strip_prefix("Borrow<")?.strip_suffix('>')?;
            names.iter().any(|n| n == q).then(|| (q.to_string(), toks(&t.bounded_ty)))
        })
    })?;
    let mut bounds: Vec<syn::TypeParamBound> = vec![];
    for p in g.type_params_mut().filter(|p| p.ident == name) {
        bounds.extend(std::mem::take(&mut p.bounds));
    }
    let w = g.where_clause.as_mut()?;
    let old = std::mem::take(&mut w.predicates);
    for mut p in old {
        if let syn::WherePredicate::Type(t) = &mut p {
            if toks(&t.bounded_ty) == name {
                bounds.extend(t.bounds.iter().cloned());
                continue;
            }
            let kept = t.bounds.iter().filter(|b| !toks(*b).replace(' ', "").ends_with(&format!("Borrow<{name}>"))).cloned().collect();
            t.bounds = kept;
            if t.bounds.is_empty() {
                continue;
            }
        }
        w.predicates.push(p);
    }
    if !bounds.iter().any(maybe) {
        return None;
    }
    let by = match bounds.iter().filter_map(last).collect::<Vec<_>>() {
        l if l.iter().any(|b| b == "Ord") => "LooseComparable",
        l if l.iter().any(|b| b == "Hash") => "LooseEquivalent",
        // Dizide doğrusal arama (clap_builder'ın `FlatMap`'i): yalnız eşitlik.
        l if l.iter().any(|b| b == "Eq") => "LooseEquivalent",
        _ => return None,
    };
    w.predicates.push(syn::parse_str(&format!("{name}: ::std::lang::rust::collections::{by}<{key}>")).ok()?);
    Some(name)
}

/// Arama anahtarıyla karşılaştırma: anahtar artık `&Q` değil, `LooseEquivalent<K>` olan `Q`.
struct Compared(Vec<String>);
impl syn::visit_mut::VisitMut for Compared {
    fn visit_expr_mut(&mut self, e: &mut syn::Expr) {
        syn::visit_mut::visit_expr_mut(self, e);
        if let syn::Expr::Binary(b) = e
            && matches!(b.op, syn::BinOp::Eq(_))
            && let syn::Expr::MethodCall(m) = &*b.left
            && m.method == "borrow"
            && matches!(*m.receiver, syn::Expr::Path(_))
            && self.0.contains(&toks(&b.right))
        {
            let (key, own) = (&b.right, &m.receiver);
            *e = syn::parse_quote!(#key.equivalent(#own));
        }
    }
    // `some!(.. find_map(|(i, k)| (k.borrow() == key).then_some(i)))`: makronun içi tek ifade ise.
    fn visit_macro_mut(&mut self, m: &mut syn::Macro) {
        if let Ok(mut e) = syn::parse2::<syn::Expr>(m.tokens.clone()) {
            let old = toks(&e);
            self.visit_expr_mut(&mut e);
            if toks(&e) != old {
                m.tokens = quote::ToTokens::to_token_stream(&e);
            }
        }
    }
}

fn looked_up_by_reference(text: &str) -> Vec<Edit> {
    struct Bare(String);
    impl syn::visit_mut::VisitMut for Bare {
        fn visit_type_mut(&mut self, t: &mut syn::Type) {
            if let syn::Type::Reference(r) = t
                && toks(&r.elem) == self.0
            {
                *t = (*r.elem).clone();
            }
            syn::visit_mut::visit_type_mut(self, t);
        }
    }
    let twin = |r: std::ops::Range<usize>, new: String| (r.clone(), format!("{}\n{}\n{}\n{new}", crate::kalici::RUST, &text[r], crate::kalici::RATTLE));
    let Some(ast) = parse(text) else { return vec![] };
    let mut items = vec![];
    items_deep(&ast.items, &mut items);
    let mut out = vec![];
    for it in items {
        let syn::Item::Impl(i) = it else { continue };
        if crate::uyum::off_in_rattle(&i.attrs) {
            continue;
        }
        let mut whole = i.clone();
        // `impl<Q: Ord, K: Borrow<Q>> Comparable<K> for Q` (equivalent) sözlük değil, aramanın trait'inin kendisi.
        if i.generics.type_params().any(|p| p.ident == toks(&i.self_ty)) {
            continue;
        }
        if let Some(q) = as_query(&mut whole.generics) {
            syn::visit_mut::VisitMut::visit_item_impl_mut(&mut Bare(q), &mut whole);
            out.push(twin(i.span().byte_range(), toks(&whole)));
            continue;
        }
        for x in &i.items {
            let syn::ImplItem::Fn(f) = x else { continue };
            let mut new = f.clone();
            if let Some(q) = as_query(&mut new.sig.generics)
                && !crate::uyum::off_in_rattle(&f.attrs)
            {
                syn::visit_mut::VisitMut::visit_signature_mut(&mut Bare(q.clone()), &mut new.sig);
                // `k.borrow() == key` → `key.equivalent(k)`.
                let keys: Vec<String> = new.sig.inputs.iter().filter_map(|a| if let syn::FnArg::Typed(a) = a { (toks(&a.ty) == q).then(|| toks(&a.pat)) } else { None }).collect();
                syn::visit_mut::VisitMut::visit_block_mut(&mut Compared(keys), &mut new.block);
                new.attrs.retain(|a| !a.path().is_ident("doc"));
                out.push(twin(f.span().byte_range(), toks(&new)));
            }
        }
    }
    out
}

// ---------------------------------------------------------------- Index<I: SliceIndex<[X]>>

pub(crate) fn index_by_position(text: &str) -> Vec<Edit> {
    struct At(String, syn::Type);
    impl syn::visit_mut::VisitMut for At {
        fn visit_type_mut(&mut self, t: &mut syn::Type) {
            let now = toks(t);
            if now == self.0 {
                *t = syn::parse_quote!(usize);
            } else if now == format!("{} :: Output", self.0) || (now.starts_with(&format!("< {} as SliceIndex < [", self.0)) && now.ends_with("] > > :: Output")) {
                *t = self.1.clone();
            } else {
                syn::visit_mut::visit_type_mut(self, t);
            }
        }
    }
    let Some(ast) = parse(text) else { return vec![] };
    let mut items = vec![];
    items_deep(&ast.items, &mut items);
    let mut out = vec![];
    for it in items {
        let syn::Item::Impl(i) = it else { continue };
        let Some((_, tr, _)) = &i.trait_ else { continue };
        if !tr.segments.last().is_some_and(|s| s.ident == "Index" || s.ident == "IndexMut") || crate::uyum::off_in_rattle(&i.attrs) {
            continue;
        }
        // Tek sınırı `SliceIndex<[X]>` olan tip parametresi.
        let found = i.generics.type_params().find_map(|p| {
            // Sınır parametrede ya da `where`'de (tinyvec'in `SliceVec`'i).
            let more = i.generics.where_clause.iter().flat_map(|w| &w.predicates).filter_map(|w| match w {
                syn::WherePredicate::Type(t) if p.ident == toks(&t.bounded_ty) => Some(t.bounds.iter()),
                _ => None,
            });
            let [syn::TypeParamBound::Trait(b)] = &p.bounds.iter().chain(more.flatten()).collect::<Vec<_>>()[..] else { return None };
            let last = b.path.segments.last().filter(|s| s.ident == "SliceIndex")?;
            let syn::PathArguments::AngleBracketed(a) = &last.arguments else { return None };
            let Some(syn::GenericArgument::Type(syn::Type::Slice(x))) = a.args.first() else { return None };
            Some((p.ident.to_string(), (*x.elem).clone()))
        });
        let Some((name, elem)) = found else { continue };
        let mut twin = i.clone();
        twin.generics.params = twin.generics.params.into_iter().filter(|p| !matches!(p, syn::GenericParam::Type(t) if t.ident == name)).collect();
        if let Some(w) = &mut twin.generics.where_clause {
            w.predicates = w.predicates.clone().into_iter().filter(|p| !matches!(p, syn::WherePredicate::Type(t) if toks(&t.bounded_ty) == name)).collect();
        }
        let mut at = At(name, elem);
        syn::visit_mut::VisitMut::visit_item_impl_mut(&mut at, &mut twin);
        let r = i.span().byte_range();
        out.push((r.clone(), format!("#[cfg(not(feature = \"rattle\"))]\n{}\n#[cfg(feature = \"rattle\")]\n{}", &text[r], toks(&twin))));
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
                    self.1.push((c.span().byte_range(), format!("for r2r_oge in ({s}).iter_mut() {{\n                {f}(r2r_oge as *mut {from}{via});\n            }}")));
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
    fn text_given_to_serde() {
        let t = done(
            text_as_value,
            "fn f(m: &mut M, k: &'static str, n: u8) { m.serialize_entry(k, n); S::serialize_field(m, k, \"x\"); m.serialize_field(k, &n); m.serialize_key(\"a\") }",
        );
        assert_eq!(t, "fn f(m: &mut M, k: &'static str, n: u8) { m.serialize_entry(&k, n); S::serialize_field(m, k, &\"x\"); m.serialize_field(k, &n); m.serialize_key(&\"a\") }");
    }

    #[test]
    fn lookup_takes_the_reference_itself() {
        let t =
            done(looked_up_by_reference, "impl<K, V> Map<K, V> { pub fn get<Q>(&self, key: &Q) -> Option<&V> where K: Borrow<Q>, Q: ?Sized + Ord + Hash { self.map.get(key) } }");
        assert!(t.contains("pub fn get < Q > (& self , key : Q) -> Option < & V > where Q : :: std :: lang :: rust :: collections :: LooseComparable < K >"), "{t}");
        let t = done(
            looked_up_by_reference,
            "impl<K, V, Q> Index<&Q> for Map<K, V> where K: Borrow<Q> + Ord, Q: ?Sized + Ord { type Output = V; fn index(&self, i: &Q) -> &V { self.map.index(i) } }",
        );
        assert!(t.contains("Index < Q > for Map < K , V > where K : Ord , Q : ") && t.contains("i : Q)"), "{t}");
        assert_eq!(done(looked_up_by_reference, "impl M { fn f<Q>(&self, q: &Q) where K: Borrow<Q>, Q: Ord {} }").matches("fn f").count(), 1);
    }

    #[test]
    fn index_only_by_position() {
        let t =
            done(index_by_position, "impl<'i, I: SliceIndex<[V<'i>]>> Index<I> for A<'i> { type Output = I::Output; fn index(&self, index: I) -> &I::Output { &self.0[index] } }");
        assert!(t.contains("impl < 'i > Index < usize > for A < 'i > { type Output = V < 'i > ; fn index (& self , index : usize) -> & V < 'i > "), "{t}");
        assert!(t.starts_with("#[cfg(not(feature = \"rattle\"))]"), "{t}");
    }

    #[test]
    fn struct_named_by_associated_type() {
        let t = done(named_by_associated_type, "impl Add for S { type Output = a::B<u8>; fn add(self) -> Self::Output { Self::Output { x: 1 } } }");
        assert!(t.contains("-> Self::Output { a::B { x: 1 } }"), "{t}");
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
