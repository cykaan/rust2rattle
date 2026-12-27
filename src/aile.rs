//! Tip alan ilişkili tipler (hybrid-array: `type ArrayType<T>: IntoIterator<Item = T> + From<Array<T, Self>> + ..`).
//! Rattle'ın kanıtı böyle bir tipin sınırında açık kalan ilişkili tip, trait'in kendisine dönen tip ya da eşitlik kabul
//! etmez. Bu sınırlar Rattle'da kalkar; yineleme trait'in ayrı bir tipi ve işleviyle yapılır. Sınırı böyle bir trait
//! olan genel yöntem de (`fn as_hybrid_array<U: ArraySize>`) sıradan ilişkili tipli bir ara trait'ten geçer.

use crate::dilim::{Texts, items_deep};
use crate::sargi::start_of;
use crate::soyut::{Edit, apply, each_crate, toks};
use crate::uyum::off_in_rattle;
use syn::spanned::Spanned;

const OFF: &str = "#[cfg(not(feature = \"rattle\"))]";
const ON: &str = "#[cfg(feature = \"rattle\")]";

/// `type ArrayType<T>` ve trait'i.
struct Family {
    of: String,
    ty: String,
    iterates: bool,
}

pub(crate) fn run(root: &std::path::Path) -> Vec<String> {
    each_crate(root, |before: &Texts, _, attempt| {
        let mut families = vec![];
        let mut texts = before.clone();
        for (_, t) in &mut texts {
            let edits = traits(t, &mut families);
            *t = apply(t, edits);
        }
        if families.is_empty() {
            return None;
        }
        for (_, t) in &mut texts {
            let mut edits = vec![];
            if let Ok(tokens) = t.parse() {
                values(t, tokens, &families, &mut edits);
            }
            *t = apply(t, edits);
            let edits = iterators(t, &families);
            *t = apply(t, edits);
        }
        let impls: Vec<String> = texts.iter().map(|(_, t)| t.clone()).collect();
        let mut n = 0;
        for (_, t) in &mut texts {
            let edits = extensions(t, &impls, &families);
            n += edits.len() / 4;
            *t = apply(t, edits);
        }
        let names: Vec<String> = families.iter().map(|f| format!("`{}::{}`", f.of, f.ty)).collect();
        let more = if n == 0 { String::new() } else { format!("; {n} trait'in genel yöntemleri ara trait'ten geçiyor") };
        Some(if attempt(&texts) {
            Ok(format!("{} tipinin kanıtlanamayan sınırları Rattle'da kalktı, yinelemesi trait'in kendi işleviyle{more}", names.join(", ")))
        } else {
            Err("tip alan ilişkili tipin sınırları kaldırılamadı")
        })
    })
}

/// Bir öğenin Rust'ta kalan aslı ve Rattle ikizi. Zaten yalnız Rattle'da olan öğe yerinde değişir.
fn twin(attrs: &[syn::Attribute], span: proc_macro2::Span, new: String, out: &mut Vec<Edit>) {
    let (at, end) = (start_of(attrs, span), span.byte_range().end);
    if attrs.iter().any(|a| toks(a).replace(' ', "") == ON.replace(' ', "")) {
        out.push((at..end, new));
    } else {
        out.push((at..at, format!("{OFF}\n")));
        out.push((end..end, format!("\n\n{ON}\n{new}")));
    }
}

/// `at`'ten başlayan parçada, dosyadaki yerleriyle verilen değişiklikler.
fn within(text: &str, r: std::ops::Range<usize>, edits: Vec<Edit>) -> String {
    apply(&text[r.clone()], edits.into_iter().map(|(x, n)| (x.start - r.start..x.end - r.start, n)).collect())
}

/// Sınır Rattle'ın kanıtında olduğu gibi kalabilir mi.
fn is_plain(b: &syn::TypeParamBound) -> bool {
    let syn::TypeParamBound::Trait(t) = b else { return true };
    let name = t.path.segments.last().map(|s| s.ident.to_string()).unwrap_or_default();
    let s = toks(b);
    !matches!(name.as_str(), "Index" | "IndexMut" | "IntoIterator" | "Deref" | "DerefMut") && !s.contains('=') && !crate::soyut::words(&s).any(|w| w == "Self")
}

fn traits(text: &str, families: &mut Vec<Family>) -> Vec<Edit> {
    let Ok(ast) = syn::parse_file(text) else { return vec![] };
    let mut items = vec![];
    items_deep(&ast.items, &mut items);
    let mut out = vec![];
    for i in items {
        let syn::Item::Trait(tr) = i else { continue };
        let taking: Vec<_> = tr.items.iter().filter_map(|x| if let syn::TraitItem::Type(t) = x { t.generics.type_params().next().map(|p| (t, p)) } else { None }).collect();
        let [(ty, param)] = taking[..] else { continue };
        if off_in_rattle(&tr.attrs) || ty.generics.params.len() != 1 || ty.bounds.iter().all(is_plain) {
            continue;
        }
        let kept: Vec<&str> = ty.bounds.iter().filter(|b| is_plain(b)).map(|b| &text[b.span().byte_range()]).collect();
        // `IntoIterator<Item = X>`'in `X`'i.
        let item = ty.bounds.iter().find_map(|b| {
            let syn::TypeParamBound::Trait(b) = b else { return None };
            let last = b.path.segments.last().filter(|s| s.ident == "IntoIterator")?;
            let syn::PathArguments::AngleBracketed(a) = &last.arguments else { return None };
            a.args.iter().find_map(|a| if let syn::GenericArgument::AssocType(a) = a { Some(&text[a.ty.span().byte_range()]) } else { None })
        });
        let (name, p) = (ty.ident.to_string(), &param.ident);
        let mut new = format!("type {name}<{}>", &text[param.span().byte_range()]);
        if !kept.is_empty() {
            new += &format!(": {}", kept.join(" + "));
        }
        new.push(';');
        if let Some(item) = item {
            new += &format!(
                "\n    #[doc(hidden)]\n    type R2rIter<{p}>: Iterator<Item = {item}>;\n    #[doc(hidden)]\n    fn r2r_into_iter<{p}>(all: Self::{name}<{p}>) -> Self::R2rIter<{p}>;"
            );
        }
        let whole = start_of(&tr.attrs, tr.span())..tr.span().byte_range().end;
        let at = ty.type_token.span().byte_range().start..ty.span().byte_range().end;
        twin(&tr.attrs, tr.span(), within(text, whole, vec![(at, new)]), &mut out);
        families.push(Family { of: tr.ident.to_string(), ty: name, iterates: item.is_some() });
    }
    out
}

/// Her impl'deki `type ArrayType<T> = [T; 4];`'ün ardına yineleyicisi; makroların gövdesinde de.
fn values(text: &str, tokens: proc_macro2::TokenStream, families: &[Family], out: &mut Vec<Edit>) {
    use proc_macro2::TokenTree;
    let t: Vec<TokenTree> = tokens.into_iter().collect();
    let is = |i: usize, s: &str| t.get(i).is_some_and(|x| x.to_string() == s);
    for (i, x) in t.iter().enumerate() {
        if let TokenTree::Group(g) = x {
            values(text, g.stream(), families, out);
        }
        if !(is(i, "type") && families.iter().any(|f| f.iterates && is(i + 1, &f.ty)) && is(i + 2, "<") && is(i + 4, ">") && is(i + 5, "=")) {
            continue;
        }
        let Some(end) = (i + 6..t.len()).find(|j| is(*j, ";")) else { continue };
        let (p, v) = (&t[i + 3], &text[t[i + 6].span().byte_range().start..t[end - 1].span().byte_range().end]);
        let at = t[end].span().byte_range().end;
        out.push((
            at..at,
            format!(
                "\n    {ON}\n    type R2rIter<{p}> = <{v} as IntoIterator>::IntoIter;\n    {ON}\n    fn r2r_into_iter<{p}>(all: {v}) -> <{v} as IntoIterator>::IntoIter {{\n        IntoIterator::into_iter(all)\n    }}"
            ),
        ));
    }
}

/// `type IntoIter = <U::ArrayType<T> as IntoIterator>::IntoIter;` yazan impl'ler.
fn iterators(text: &str, families: &[Family]) -> Vec<Edit> {
    let Ok(ast) = syn::parse_file(text) else { return vec![] };
    let mut items = vec![];
    items_deep(&ast.items, &mut items);
    let mut out = vec![];
    let mut wrapped = false;
    for i in items {
        let syn::Item::Impl(im) = i else { continue };
        if off_in_rattle(&im.attrs) || !im.trait_.as_ref().is_some_and(|(_, p, _)| p.is_ident("IntoIterator")) {
            continue;
        }
        let Some(ty) = im.items.iter().find_map(|x| if let syn::ImplItem::Type(t) = x { (t.ident == "IntoIter").then_some(&t.ty) } else { None }) else { continue };
        let written = toks(ty).replace(' ', "");
        let Some((f, u, t)) = families.iter().filter(|f| f.iterates).find_map(|f| {
            let (u, rest) = written.strip_prefix('<')?.split_once(&format!("::{}<", f.ty))?;
            let t = rest.strip_suffix(">asIntoIterator>::IntoIter")?;
            let ident = |s: &str| syn::parse_str::<syn::Ident>(s).is_ok();
            (ident(u) && ident(t)).then(|| (f, u.to_string(), t.to_string()))
        }) else {
            continue;
        };
        struct V<'a>(&'a str, String, Vec<Edit>);
        impl<'ast> syn::visit::Visit<'ast> for V<'_> {
            fn visit_expr_method_call(&mut self, m: &'ast syn::ExprMethodCall) {
                if m.method == "into_iter" && m.args.is_empty() {
                    self.2.push((m.span().byte_range(), format!("R2rIntoIter({}::r2r_into_iter({}))", self.1, &self.0[m.receiver.span().byte_range()])));
                } else {
                    syn::visit::visit_expr_method_call(self, m);
                }
            }
        }
        let mut v = V(text, u.clone(), vec![(ty.span().byte_range(), format!("R2rIntoIter<{t}, {u}>"))]);
        syn::visit::visit_item_impl(&mut v, im);
        let whole = start_of(&im.attrs, im.span())..im.span().byte_range().end;
        let mut new = within(text, whole, v.2);
        if !wrapped {
            wrapped = true;
            let of = &f.of;
            new += &format!(
                "\n\n/// rust2rattle: yineleyicinin sarmalayıcısı.\n{ON}\npub struct R2rIntoIter<{t}, {u}: {of}>({u}::R2rIter<{t}>);\n\n{ON}\nimpl<{t}, {u}: {of}> Iterator for R2rIntoIter<{t}, {u}> {{\n    type Item = {t};\n\n    #[inline]\n    fn next(&mut self) -> Option<{t}> {{\n        self.0.next()\n    }}\n\n    #[inline]\n    fn size_hint(&self) -> (usize, Option<usize>) {{\n        self.0.size_hint()\n    }}\n}}"
            );
        }
        twin(&im.attrs, im.span(), new, &mut out);
    }
    out
}

/// Adı verilmemiş ömürlere `'r2r` yazar.
fn with_lifetime(text: &str, r: std::ops::Range<usize>) -> Option<String> {
    let s = &text[r];
    (!s.contains('\'')).then(|| s.replace('&', "&'r2r "))
}

/// Gövde `self` yerine `all` ile.
fn without_self(body: &str) -> String {
    fn walk(ts: proc_macro2::TokenStream, out: &mut Vec<Edit>) {
        for x in ts {
            match x {
                proc_macro2::TokenTree::Group(g) => walk(g.stream(), out),
                proc_macro2::TokenTree::Ident(i) if i == "self" => out.push((i.span().byte_range(), "all".into())),
                _ => {}
            }
        }
    }
    let mut edits = vec![];
    if let Ok(t) = body.parse() {
        walk(t, &mut edits);
    }
    apply(body, edits)
}

/// `trait SliceExt<T> { fn as_hybrid_array<U: ArraySize>(&self) -> Option<&Array<T, U>>; .. }` ve tek impl'i, aynı dosyada.
/// Bütün yöntemler böyle değilse trait olduğu gibi kalır.
fn extensions(text: &str, all: &[String], families: &[Family]) -> Vec<Edit> {
    let Ok(ast) = syn::parse_file(text) else { return vec![] };
    let mut items = vec![];
    items_deep(&ast.items, &mut items);
    let mut out = vec![];
    for i in &items {
        let syn::Item::Trait(tr) = i else { continue };
        if off_in_rattle(&tr.attrs) || tr.items.is_empty() {
            continue;
        }
        let ims: Vec<&syn::ItemImpl> = items
            .iter()
            .filter_map(|i| {
                if let syn::Item::Impl(m) = i { m.trait_.as_ref().is_some_and(|(_, p, _)| p.segments.last().is_some_and(|s| s.ident == tr.ident)).then_some(m) } else { None }
            })
            .collect();
        let whole = all.iter().map(|t| t.matches(&format!("{}<", tr.ident)).count()).sum::<usize>();
        let [im] = ims[..] else { continue };
        if whole != 2 || im.attrs.iter().any(|a| toks(a).contains("cfg")) {
            continue;
        }
        if let Some(edits) = extension(text, tr, im, families) {
            out.extend(edits);
        }
    }
    out
}

fn extension(text: &str, tr: &syn::ItemTrait, im: &syn::ItemImpl, families: &[Family]) -> Option<Vec<Edit>> {
    let (tp, ip) = (tr.generics.params.first()?, im.generics.params.first()?);
    if tr.generics.params.len() != 1 || im.generics.params.len() != 1 || toks(tp) != toks(ip) || syn::parse_str::<syn::Ident>(&toks(tp)).is_err() {
        return None;
    }
    let (t, name, own) = (toks(tp), format!("R2r{}", tr.ident), &text[im.self_ty.span().byte_range()]);
    let (mut wrapper, mut bound) = (None::<String>, None::<String>);
    let (mut declared, mut given, mut in_trait, mut in_impl) = (String::new(), String::new(), String::new(), String::new());
    for x in &tr.items {
        let syn::TraitItem::Fn(f) = x else { return None };
        let [syn::GenericParam::Type(u)] = f.sig.generics.params.iter().collect::<Vec<_>>()[..] else { return None };
        let [b] = u.bounds.iter().collect::<Vec<_>>()[..] else { return None };
        let b = toks(b);
        let syn::ReturnType::Type(_, ret) = &f.sig.output else { return None };
        let [syn::FnArg::Receiver(r)] = f.sig.inputs.iter().collect::<Vec<_>>()[..] else { return None };
        if f.default.is_some() || !families.iter().any(|x| x.of == b) || r.reference.is_none() {
            return None;
        }
        // Dönüş tipinde `U`'yu tutan tek tip (`Array<T, U>`).
        struct Holds<'a>(&'a syn::Ident, Vec<&'a syn::TypePath>);
        impl<'ast: 'a, 'a> syn::visit::Visit<'ast> for Holds<'a> {
            fn visit_type_path(&mut self, p: &'ast syn::TypePath) {
                let direct = p.path.segments.iter().any(|s| {
                    matches!(&s.arguments, syn::PathArguments::AngleBracketed(a) if a.args.iter().any(|a| matches!(a, syn::GenericArgument::Type(syn::Type::Path(x)) if x.path.is_ident(self.0))))
                });
                if direct { self.1.push(p) } else { syn::visit::visit_type_path(self, p) }
            }
        }
        let mut h = Holds(&u.ident, vec![]);
        syn::visit::Visit::visit_type(&mut h, ret);
        let [held] = h.1[..] else { return None };
        let held_text = toks(held).replace(&format!(" {} ", u.ident), " R2rU ");
        if wrapper.get_or_insert_with(|| held_text.clone()) != &held_text || bound.get_or_insert_with(|| b.clone()) != &b {
            return None;
        }
        let r_ret = ret.span().byte_range();
        let with = |new: &str| -> Option<String> {
            let s = within(text, r_ret.clone(), vec![(held.span().byte_range(), "R2rHeld".into())]);
            Some(with_lifetime(&s, 0..s.len())?.replace("R2rHeld", new))
        };
        let (m, u) = (&f.sig.ident, &u.ident);
        let body = im.items.iter().find_map(|x| if let syn::ImplItem::Fn(g) = x { (g.sig.ident == *m).then_some(&g.block) } else { None })?;
        let body = &text[body.span().byte_range()];
        let body = without_self(body);
        let mutable = if r.mutability.is_some() { "mut " } else { "" };
        let docs: String = f.attrs.iter().map(|a| format!("    {}\n", &text[a.span().byte_range()])).collect();
        declared += &format!("    fn {m}(all: &'r2r {mutable}{own}) -> {};\n", with("Self::Out")?);
        given += &format!("    fn {m}(all: &'r2r {mutable}{own}) -> {} {body}\n", with(&toks(held).replace(&format!(" {u} "), " R2rU "))?);
        let head = format!("fn {m}<'r2r, {u}: {name}<'r2r, {t}>>(&'r2r {mutable}self) -> {}\n    where\n        {t}: 'r2r", with(&format!("{u}::Out"))?);
        in_trait += &format!("{docs}    {head};\n");
        in_impl += &format!("    {head}\n    {{\n        {u}::{m}(self)\n    }}\n");
    }
    let (vis, wrapper, bound) = (toks(&tr.vis), wrapper?, bound?);
    let supers = if tr.supertraits.is_empty() { String::new() } else { format!(": {}", &text[tr.supertraits.span().byte_range()]) };
    let docs: String = tr.attrs.iter().filter(|a| a.path().is_ident("doc")).map(|a| format!("{}\n", &text[a.span().byte_range()])).collect();
    let (id, mut out) = (&tr.ident, vec![]);
    twin(
        &tr.attrs,
        tr.span(),
        format!(
            "{docs}{vis} trait {id}<{t}>{supers} {{\n{in_trait}}}\n\n/// rust2rattle: `{id}`'in genel yöntemlerinin gövdeleri.\n{ON}\n#[doc(hidden)]\n{vis} trait {name}<'r2r, {t}: 'r2r> {{\n    type Out: 'r2r;\n{declared}}}\n\n{ON}\nimpl<'r2r, {t}: 'r2r, R2rU: {bound} + 'r2r> {name}<'r2r, {t}> for R2rU {{\n    type Out = {wrapper};\n{given}}}"
        ),
        &mut out,
    );
    twin(&im.attrs, im.span(), format!("impl<{t}> {id}<{t}> for {own} {{\n{in_impl}}}"), &mut out);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZES: &str = "pub unsafe trait Size: Num {
    /// Dizi.
    type Arr<T>: AssocSize<Size = Self> + AsRef<[T]> + From<Array<T, Self>> + Index<usize> + IntoIterator<Item = T>;
}
macro_rules! sizes { ($($n:expr => $t:ident),*) => { $(unsafe impl Size for $t { type Arr<T> = [T; $n]; })* } }
impl<T, U> IntoIterator for Array<T, U> where U: Size {
    type Item = T;
    type IntoIter = <U::Arr<T> as IntoIterator>::IntoIter;
    fn into_iter(self) -> Self::IntoIter { self.0.into_iter() }
}
pub trait SliceExt<T>: Sealed {
    /// Dizi ya da hiç.
    fn as_array<U: Size>(&self) -> Option<&Array<T, U>>;
    fn as_chunks<U: Size>(&mut self) -> (&mut [Array<T, U>], &mut [T]);
}
impl<T> SliceExt<T> for [T] {
    fn as_array<U: Size>(&self) -> Option<&Array<T, U>> { Array::of(self) }
    fn as_chunks<U: Size>(&mut self) -> (&mut [Array<T, U>], &mut [T]) { Array::chunks(self) }
}
";

    fn all(t: &str) -> (String, usize) {
        let mut families = vec![];
        let mut t = apply(t, traits(t, &mut families));
        let mut edits = vec![];
        values(&t, t.parse().unwrap(), &families, &mut edits);
        t = apply(&t, edits);
        t = apply(&t, iterators(&t, &families));
        let e = extensions(&t, &[t.clone()], &families);
        (apply(&t, e), families.len())
    }

    #[test]
    fn a_family_keeps_only_the_bounds_that_a_proof_can_use() {
        let (t, n) = all(SIZES);
        syn::parse_file(&t).unwrap_or_else(|e| panic!("{e}\n{t}"));
        assert_eq!(n, 1);
        assert!(t.contains("    type Arr<T>: AsRef<[T]>;\n"), "{t}");
        assert!(t.contains("fn r2r_into_iter<T>(all: Self::Arr<T>) -> Self::R2rIter<T>;"), "{t}");
        assert!(t.contains("type R2rIter<T> = <[T; $n] as IntoIterator>::IntoIter;"), "{t}");
        assert!(t.contains("fn into_iter(self) -> Self::IntoIter { R2rIntoIter(U::r2r_into_iter(self.0)) }"), "{t}");
        assert!(t.contains("fn as_array<'r2r, U: R2rSliceExt<'r2r, T>>(&'r2r self) -> Option<&'r2r U::Out>"), "{t}");
        assert!(t.contains("fn as_chunks(all: &'r2r mut [T]) -> (&'r2r mut [Self::Out], &'r2r mut [T]);"), "{t}");
        assert!(t.contains("{ Array::chunks(all) }"), "{t}");
        // Rust'ta her şey olduğu gibi durur.
        for part in SIZES.split("\nimpl").skip(1) {
            assert!(t.contains(&format!("{OFF}\nimpl{}", part.split("\npub trait").next().unwrap().trim_end())), "{part}\n{t}");
        }
    }

    #[test]
    fn it_runs_once() {
        let (t, _) = all(SIZES);
        assert_eq!(all(&t), (t, 0));
    }

    #[test]
    fn a_plain_family_stays() {
        let t = "pub trait Size { type Arr<T>: AsRef<[T]>; type Out: IntoIterator<Item = u8>; }";
        assert_eq!(all(t), (t.to_string(), 0));
    }
}
