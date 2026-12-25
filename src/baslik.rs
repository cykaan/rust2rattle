//! Bağlı kova listesi (http'nin `HeaderMap`'i): gezginleri kovalara ve ek değerlere aynı anda ham göstericiyle bakar. Kanıtlı hedefte
//! iki dizi ayrı ayrı ödünç alınır, ek değerler `Option` içinde durur ve sırası gelen alınır. Yanında iki genel kalıp:
//! `Option<T>` üzerinden `Any` ile tür seçen makro ve yazılmamış baytlarla başlayan küçük metin tamponu.

use crate::dilim::Texts;
use crate::sargi::start_of;
use crate::soyut::{Edit, PROOF_FEATURE, apply, each_crate, proof_feature, toks};
use std::path::Path;
use syn::spanned::Spanned;

pub(crate) fn run(root: &Path) -> Vec<String> {
    let mut out =
        each_crate(root, |b, li, a| one(b, li, a, &linked_map, "bağlı kovaların gezginleri kanıtlı hedefte ayrı ödünç alınan dizilerle", "bağlı kovaların gezginleri kurulamadı"));
    if out.iter().any(|l| !l.contains("dokunulmadı")) {
        out.extend(each_crate(root, |b, li, a| one(b, li, a, &idle_pointer_step, "kullanılmayan ham gösterici adımı kanıtlı hedefte kapalı", "ham gösterici adımı kapatılamadı")));
    }
    out.extend(each_crate(root, |b, li, a| one(b, li, a, &downcast_macro, "`Any` ile tür seçen makro kanıtlı hedefte `Option` yerine `Box` ile", "`Any` makrosu çevrilemedi")));
    out.extend(each_crate(root, |b, li, a| one(b, li, a, &scratch_bytes, "yazılmamış baytlı küçük tampon kanıtlı hedefte sıfırla başlıyor", "küçük tampon çevrilemedi")));
    out.extend(each_crate(root, |b, li, a| {
        one(b, li, a, &shared_downcasts, "`Arc<dyn Any>`'den sahiplenilen değer kanıtlı hedefte `downcast_ref` ve kopyayla", "`Arc::downcast` çevrilemedi")
    }));
    out
}

fn one(before: &Texts, li: usize, attempt: &dyn Fn(&Texts) -> bool, rule: &dyn Fn(&str) -> Option<String>, what: &str, not: &'static str) -> Option<Result<String, &'static str>> {
    let mut texts = before.clone();
    let mut n = 0;
    for (_, t) in &mut texts {
        if let Some(new) = rule(t) {
            *t = new;
            n += 1;
        }
    }
    if n == 0 {
        return None;
    }
    proof_feature(before, li)?;
    if !attempt(&texts) {
        return Some(Err(not));
    }
    Some(Ok(what.into()))
}

/// Gezginler değişince `__r2r_dilim::at_mut`'ı çağıran kalmaz; ham göstericiyi ilerlettiği için kanıtlı hedefte kapanır.
fn idle_pointer_step(text: &str) -> Option<String> {
    let at = text.find("pub(crate) unsafe fn at_mut<T>(slice: Mut<T>, index: usize)")?;
    let gated = text[..at].trim_end().ends_with(&off());
    (!gated).then(|| apply(text, vec![(at..at, format!("{}\n    ", off()))]))
}

const TWINS: &str = r#"

// rust2rattle: kanıtlı hedefte gezginler iki diziyi ayrı ayrı ödünç alır; ham gösterici yok.
#[cfg(feature = "r2r_kanit")]
fn loose<T>(cold: &mut Option<Box<Cold<T>>>) -> Vec<Option<&mut ExtraValue<T>>> {
    match cold {
        Some(cold) => cold.extra_values.iter_mut().map(|v| Some(v)).collect(),
        None => Vec::new(),
    }
}

#[cfg(feature = "r2r_kanit")]
impl<T> HeaderMap<T> {
    fn r2r_split(&mut self) -> (&mut [Bucket<T>], &mut Vec<ExtraValue<T>>) {
        match &mut self.cold {
            Some(cold) => (&mut self.entries[..], &mut cold.extra_values),
            None => unreachable!(),
        }
    }
}

/// `HeaderMap` entry iterator.
#[cfg(feature = "r2r_kanit")]
#[derive(Debug)]
pub struct IterMut<'a, T> {
    entries: ::std::slice::IterMut<'a, Bucket<T>>,
    current: Option<(&'a HeaderName, usize)>,
    extras: Vec<Option<&'a mut ExtraValue<T>>>,
}

#[cfg(feature = "r2r_kanit")]
impl<'a, T> Iterator for IterMut<'a, T> {
    type Item = (&'a HeaderName, &'a mut T);

    fn next(&mut self) -> Option<Self::Item> {
        if let Some((key, at)) = self.current.take() {
            let extra = match self.extras[at].take() {
                Some(extra) => extra,
                None => unreachable!(),
            };
            if let Link::Extra(next) = extra.next {
                self.current = Some((key, next));
            }
            return Some((key, &mut extra.value));
        }
        let Bucket { key, value, links, .. } = self.entries.next()?;
        let key: &'a HeaderName = key;
        self.current = links.map(|l| (key, l.next));
        Some((key, value))
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.entries.len() + self.current.is_some() as usize, None)
    }
}

/// An drain iterator for `HeaderMap`.
#[cfg(feature = "r2r_kanit")]
pub struct Drain<'a, T> {
    entries: vec::Drain<'a, Bucket<T>>,
    next: Option<usize>,
    extras: Vec<Option<ExtraValue<T>>>,
    left: usize,
}

#[cfg(feature = "r2r_kanit")]
impl<'a, T> fmt::Debug for Drain<'a, T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Drain").field("next", &self.next).field("left", &self.left).finish()
    }
}

#[cfg(feature = "r2r_kanit")]
impl<'a, T> Iterator for Drain<'a, T> {
    type Item = (Option<HeaderName>, T);

    fn next(&mut self) -> Option<Self::Item> {
        if let Some(at) = self.next {
            let extra = match self.extras[at].take() {
                Some(extra) => extra,
                None => unreachable!(),
            };
            self.left -= 1;
            self.next = match extra.next {
                Link::Extra(next) => Some(next),
                Link::Entry(_) => None,
            };
            return Some((None, extra.value));
        }
        let bucket = self.entries.next()?;
        self.next = bucket.links.map(|l| l.next);
        Some((Some(bucket.key), bucket.value))
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let (lower, _) = self.entries.size_hint();
        (lower, Some(lower + self.left))
    }
}

/// A mutable iterator of all values associated with a single header name.
#[cfg(feature = "r2r_kanit")]
#[derive(Debug)]
pub struct ValueIterMut<'a, T> {
    values: vec::IntoIter<&'a mut T>,
}

#[cfg(feature = "r2r_kanit")]
impl<'a, T: 'a> Iterator for ValueIterMut<'a, T> {
    type Item = &'a mut T;

    fn next(&mut self) -> Option<Self::Item> {
        self.values.next()
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.values.size_hint()
    }
}

#[cfg(feature = "r2r_kanit")]
impl<'a, T: 'a> DoubleEndedIterator for ValueIterMut<'a, T> {
    fn next_back(&mut self) -> Option<Self::Item> {
        self.values.next_back()
    }
}

/// An owning iterator over the entries of a `HeaderMap`.
#[cfg(feature = "r2r_kanit")]
#[derive(Debug)]
pub struct IntoIter<T> {
    next: Option<usize>,
    entries: vec::IntoIter<Bucket<T>>,
    extra_values: Vec<Option<ExtraValue<T>>>,
}

#[cfg(feature = "r2r_kanit")]
impl<T> Iterator for IntoIter<T> {
    type Item = (Option<HeaderName>, T);

    fn next(&mut self) -> Option<Self::Item> {
        if let Some(at) = self.next {
            let extra = match self.extra_values[at].take() {
                Some(extra) => extra,
                None => unreachable!(),
            };
            self.next = match extra.next {
                Link::Entry(_) => None,
                Link::Extra(next) => Some(next),
            };
            return Some((None, extra.value));
        }
        let bucket = self.entries.next()?;
        self.next = bucket.links.map(|l| l.next);
        Some((Some(bucket.key), bucket.value))
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let (lower, _) = self.entries.size_hint();
        (lower, None)
    }
}
"#;

/// (tür, yöntem, kanıtlı gövde)
const BODIES: &[(&str, &str, &str)] = &[
    ("HeaderMap<T>", "iter_mut", "let HeaderMap { entries, cold, .. } = self;\nIterMut { entries: entries.iter_mut(), current: None, extras: loose(cold) }"),
    (
        "HeaderMap<T>",
        "drain",
        "for i in self.indices.iter_mut() {
*i = Pos::none();
}
let extras: Vec<Option<ExtraValue<T>>> = match &mut self.cold {
Some(cold) => mem::take(&mut cold.extra_values).into_iter().map(|v| Some(v)).collect(),
None => Vec::new(),
};
let left = extras.len();
Drain { entries: self.entries.drain(..), next: None, extras, left }",
    ),
    (
        "HeaderMap<T>",
        "value_iter_mut",
        "let HeaderMap { entries, cold, .. } = self;
let entry = &mut entries[idx];
let links = entry.links;
let mut values = vec![&mut entry.value];
if let Some(links) = links {
let mut extras = loose(cold);
let mut at = links.next;
loop {
let extra = match extras[at].take() {
Some(extra) => extra,
None => unreachable!(),
};
let next = extra.next;
values.push(&mut extra.value);
match next {
Link::Extra(next) => at = next,
Link::Entry(_) => break,
}
}
}
ValueIterMut { values: values.into_iter() }",
    ),
    ("HeaderMap<T>", "remove_extra_value", "let (raw_links, extra_values) = self.r2r_split();\nremove_extra_value(raw_links, extra_values, idx)"),
    (
        "HeaderMap<T>",
        "into_iter",
        "let extra_values = self.cold.map(|cold| cold.extra_values).unwrap_or_default();
IntoIter { next: None, entries: self.entries.into_iter(), extra_values: extra_values.into_iter().map(|v| Some(v)).collect() }",
    ),
];

/// Ham göstericiyle duran, kanıtlı hedefte ikizi `TWINS`'te olan türler.
const RAW: [&str; 5] = ["IterMut", "Drain", "ValueIterMut", "IntoIter", "RawLinks"];

fn on() -> String {
    format!("#[cfg(feature = \"{PROOF_FEATURE}\")]")
}

fn off() -> String {
    format!("#[cfg(not(feature = \"{PROOF_FEATURE}\"))]")
}

fn squeeze(t: &impl quote::ToTokens) -> String {
    toks(t).replace(' ', "")
}

fn both(old: &str, new: &str) -> String {
    format!("{{\n{}\n{old}\n{}\n{{\n{new}\n}}\n}}", off(), on())
}

fn gate(out: &mut Vec<Edit>, attrs: &[syn::Attribute], span: proc_macro2::Span) {
    let at = start_of(attrs, span);
    out.push((at..at, format!("{}\n", off())));
}

/// Metnin ikizi: aynı öğe, `pairs` uygulanmış hâliyle, kanıtlı hedefte.
fn twin(out: &mut Vec<Edit>, text: &str, attrs: &[syn::Attribute], span: proc_macro2::Span, change: &dyn Fn(&str) -> String) {
    gate(out, attrs, span);
    let r = span.byte_range();
    out.push((r.end..r.end, format!("\n\n{}\n{}", on(), change(&text[start_of(attrs, span)..r.end]))));
}

/// `raw_links[i]` → `raw_links[i].links`
fn through_buckets(t: &str) -> String {
    let mut out = String::new();
    let mut rest = t;
    while let Some(at) = rest.find("raw_links[") {
        let Some(end) = rest[at..].find(']').map(|n| at + n + 1) else { break };
        out.push_str(&rest[..end]);
        out.push_str(".links");
        rest = &rest[end..];
    }
    out + rest
}

fn linked_map(text: &str) -> Option<String> {
    if !["struct RawLinks<T>(", "struct Bucket<T> {", "struct ExtraValue<T> {", "pub struct HeaderMap<T"].iter().all(|w| text.contains(w)) || text.contains("r2r_split") {
        return None;
    }
    let ast = syn::parse_file(text).ok()?;
    let mut out = vec![];
    let mut found = 0;
    let slices = |t: &str| {
        let t = t.replace("mut raw_links: RawLinks<T>", "raw_links: &mut [Bucket<T>]").replace("raw_links: RawLinks<T>", "raw_links: &mut [Bucket<T>]");
        through_buckets(&t).replace("remove_extra_value(raw_links,", "remove_extra_value(&mut *raw_links,")
    };
    for i in &ast.items {
        match i {
            syn::Item::Struct(s) if RAW.contains(&s.ident.to_string().as_str()) => gate(&mut out, &s.attrs, s.span()),
            syn::Item::Fn(f) if ["remove_extra_value", "drain_all_extra_values"].contains(&f.sig.ident.to_string().as_str()) => {
                twin(&mut out, text, &f.attrs, f.span(), &slices);
                found += 1;
            }
            syn::Item::Impl(im) => {
                let ty = squeeze(&im.self_ty);
                let tr = im.trait_.as_ref().map(|(_, p, _)| squeeze(p)).unwrap_or_default();
                if RAW.contains(&ty.split('<').next().unwrap_or("")) && tr != "FusedIterator" {
                    gate(&mut out, &im.attrs, im.span());
                    continue;
                }
                if im.unsafety.is_some() && ["Send", "Sync"].contains(&tr.as_str()) {
                    gate(&mut out, &im.attrs, im.span());
                    continue;
                }
                for x in &im.items {
                    let syn::ImplItem::Fn(f) = x else { continue };
                    let name = f.sig.ident.to_string();
                    let r = f.block.span().byte_range();
                    if let Some((.., new)) = BODIES.iter().find(|(t, n, _)| *t == ty && *n == name) {
                        out.push((r.clone(), both(&text[r], new)));
                        found += 1;
                    } else if ["raw_links", "extra_values_mut_ptr"].contains(&name.as_str()) {
                        gate(&mut out, &f.attrs, f.span());
                    } else if text[r.clone()].contains(".raw_links();") {
                        out.push((r.clone(), both(&text[r.clone()], &split_calls(&text[r]))));
                        found += 1;
                    }
                }
            }
            _ => {}
        }
    }
    (found == BODIES.len() + 4).then(|| apply(text, out) + TWINS)
}

/// `let raw_links = M.raw_links();` .. `drain_all_extra_values(raw_links, <ek değerler>, l.next)`: iki dizi bir arada alınır.
fn split_calls(body: &str) -> String {
    let owner = if body.contains("self.map.raw_links()") { "self.map" } else { "self" };
    let keep: Vec<&str> = body
        .lines()
        .filter(|l| ![format!("let raw_links = {owner}.raw_links();"), format!("let extra_values = {owner}.extra_values_mut();")].contains(&l.trim().to_string()))
        .collect();
    let t = keep.join("\n").replace(&format!("drain_all_extra_values(raw_links, {owner}.extra_values_mut(),"), "drain_all_extra_values(raw_links, extra_values,");
    t.replace(
        "drain_all_extra_values(raw_links, extra_values, l.next)",
        &format!("{{ let (raw_links, extra_values) = {owner}.r2r_split(); drain_all_extra_values(raw_links, extra_values, l.next) }}"),
    )
}

/// `let mut slot = Some($val); (&mut slot as &mut dyn Any).downcast_mut::<Option<$out>>()`: `Option<T>`'nin `Any`'si kanıtlanamıyor,
/// `T`'ninki kanıtlanıyor. Tür tutuyorsa değer `Box<dyn Any>`'den alınır.
fn downcast_macro(text: &str) -> Option<String> {
    let ast = syn::parse_file(text).ok()?;
    let mut out = vec![];
    for i in &ast.items {
        let syn::Item::Macro(m) = i else { continue };
        let flat = m.mac.tokens.to_string().replace(' ', "");
        let Some(name) = &m.ident else { continue };
        if m.attrs.iter().any(|a| toks(a).contains(PROOF_FEATURE))
            || !flat.starts_with("($in_ty:ty,$out_ty:ty,$val:ident,$body:expr)=>")
            || !["letmutslot=Some($val);", ".downcast_mut::<Option<$out_ty>>()"].iter().all(|w| flat.contains(w))
        {
            continue;
        }
        let new = format!(
            "macro_rules! {name} {{
    ($in_ty:ty, $out_ty:ty, $val:ident, $body:expr) => {{{{
        if (&$val as &dyn std::any::Any).is::<$out_ty>() {{
            let $val: $out_ty = match (Box::new($val) as Box<dyn std::any::Any>).downcast::<$out_ty>() {{
                Ok(val) => *val,
                Err(_) => unreachable!(),
            }};
            $body
        }}
    }}}};
}}"
        );
        twin(&mut out, text, &m.attrs, m.span(), &|_| new.clone());
    }
    (!out.is_empty()).then(|| apply(text, out))
}

/// `Arc::downcast::<T>(x)` (`Rc` de): std bunu kanıtsız bırakır, ona ulaşan program karar alamaz. Değer aynı işlevde sahipleniliyorsa
/// (`try_unwrap`, `unwrap_or_clone`) hangi `Arc`'ta durduğu görünmez; `downcast_ref`'in kopyası aynı sonucu verir. `T` kopyalanamıyorsa
/// deneme derlenmez, kod olduğu gibi kalır.
fn shared_downcasts(text: &str) -> Option<String> {
    if !text.contains("::downcast::<") {
        return None;
    }
    struct Calls<'t> {
        text: &'t str,
        owned: bool,
        out: Vec<Edit>,
    }
    impl Calls<'_> {
        fn body(&mut self, b: &syn::Block) {
            let flat = toks(b);
            let was = std::mem::replace(&mut self.owned, (flat.contains(":: try_unwrap (") || flat.contains(":: unwrap_or_clone (")) && !flat.contains(PROOF_FEATURE));
            syn::visit::visit_block(self, b);
            self.owned = was;
        }
    }
    impl<'a> syn::visit::Visit<'a> for Calls<'_> {
        fn visit_item_fn(&mut self, f: &'a syn::ItemFn) {
            self.body(&f.block);
        }
        fn visit_impl_item_fn(&mut self, f: &'a syn::ImplItemFn) {
            self.body(&f.block);
        }
        fn visit_macro(&mut self, m: &'a syn::Macro) {
            if let Ok(args) = m.parse_body_with(syn::punctuated::Punctuated::<syn::Expr, syn::Token![,]>::parse_terminated) {
                args.iter().for_each(|e| self.visit_expr(e));
            }
        }
        fn visit_expr_call(&mut self, c: &'a syn::ExprCall) {
            syn::visit::visit_expr_call(self, c);
            let (true, syn::Expr::Path(p), 1) = (self.owned, &*c.func, c.args.len()) else { return };
            let segs: Vec<_> = p.path.segments.iter().collect();
            let [.., owner, last] = segs[..] else { return };
            let syn::PathArguments::AngleBracketed(g) = &last.arguments else { return };
            if last.ident != "downcast" || !(owner.ident == "Arc" || owner.ident == "Rc") || !owner.arguments.is_none() || g.args.len() != 1 || p.qself.is_some() {
                return;
            }
            let (call, arg, ty) = (&self.text[c.span().byte_range()], &self.text[c.args[0].span().byte_range()], &self.text[g.args[0].span().byte_range()]);
            let head = &self.text[p.span().byte_range().start..last.span().byte_range().start];
            let on = format!("#[cfg(feature = \"{PROOF_FEATURE}\")]");
            self.out.push((
                c.span().byte_range(),
                format!(
                    "{{ {} {{ {call} }} {on} {{ let shared = {arg}; match (*shared).downcast_ref::<{ty}>() {{ Some(value) => Ok({head}new(<{ty} as Clone>::clone(value))), None => Err(shared) }} }} }}",
                    off()
                ),
            ));
        }
    }
    let ast = syn::parse_file(text).ok()?;
    let mut v = Calls { text, owned: false, out: vec![] };
    syn::visit::Visit::visit_file(&mut v, &ast);
    (!v.out.is_empty()).then(|| apply(text, v.out))
}

/// `[MaybeUninit<u8>; N]` tamponu: `uninit_u8_array()` ile başlar, `slice_assume_init` ile okunur.
fn scratch_bytes(text: &str) -> Option<String> {
    if !text.contains("fn uninit_u8_array() -> [MaybeUninit<u8>;") || !text.contains("unsafe fn slice_assume_init<T>(") {
        return None;
    }
    let ast = syn::parse_file(text).ok()?;
    let mut out = vec![];
    for i in &ast.items {
        let syn::Item::Fn(f) = i else { continue };
        if f.attrs.iter().any(|a| toks(a).contains(PROOF_FEATURE)) {
            return None;
        }
        let name = f.sig.ident.to_string();
        if name == "slice_assume_init" {
            gate(&mut out, &f.attrs, f.span());
        } else if name == "uninit_u8_array" {
            let syn::ReturnType::Type(_, ty) = &f.sig.output else { return None };
            let syn::Type::Array(a) = &**ty else { return None };
            let new = format!("fn {name}() -> [u8; {len}] {{\n    [0; {len}]\n}}", len = toks(&a.len));
            twin(&mut out, text, &f.attrs, f.span(), &|_| new.clone());
        } else if toks(f).contains("MaybeUninit <") {
            twin(&mut out, text, &f.attrs, f.span(), &|t| {
                let mut t = t.replace("MaybeUninit<u8>", "u8").replace("MaybeUninit::new(", "(");
                while let Some(at) = t.find("unsafe { slice_assume_init(") {
                    let Some(end) = t[at..].find(") }").map(|n| at + n) else { break };
                    let inner = t[at + "unsafe { slice_assume_init(".len()..end].to_string();
                    t.replace_range(at..end + 3, &inner);
                }
                t
            });
        }
    }
    (out.len() > 2).then(|| apply(text, out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn twins_parse() {
        syn::parse_file(TWINS).unwrap();
        for (.., b) in BODIES {
            syn::parse_str::<syn::Block>(&format!("{{{b}}}")).unwrap();
        }
        assert_eq!(through_buckets("raw_links[prev] = None; raw_links[i].as_mut()"), "raw_links[prev].links = None; raw_links[i].links.as_mut()");
    }

    #[test]
    fn owned_shared_downcast() {
        let clap = "fn into<T: Any + Clone + Send + Sync>(self) -> Result<T, Self> { let v = ok!(std::sync::Arc::downcast::<T>(self.inner).map_err(|inner| Self { inner })); Ok(std::sync::Arc::try_unwrap(v).unwrap_or_else(|a| (*a).clone())) }";
        let src = format!("impl V {{ {clap} }}");
        let new = shared_downcasts(&src).unwrap();
        assert!(
            new.contains("ok!({ #[cfg(not(feature = \"r2r_kanit\"))] { std::sync::Arc::downcast::<T>(self.inner) } #[cfg(feature = \"r2r_kanit\")] { let shared = self.inner;")
        );
        assert!(new.contains("Some(value) => Ok(std::sync::Arc::new(<T as Clone>::clone(value))), None => Err(shared) } } }.map_err(|inner| Self { inner })"));
        syn::parse_file(&new).unwrap();
        assert_eq!(shared_downcasts(&new), None);
        // `Arc` olarak saklanan değerde kopya, paylaşımı bozar.
        assert_eq!(shared_downcasts("fn f(x: Arc<dyn Any + Send + Sync>) -> Option<Arc<u8>> { Arc::downcast::<u8>(x).ok() }"), None);
    }

    #[test]
    fn scratch_starts_with_zeros() {
        let src = "fn p<'a>(b: &'a mut [MaybeUninit<u8>; 4]) -> &'a [u8] { b[0] = MaybeUninit::new(1); unsafe { slice_assume_init(&b[0..1]) } }
fn uninit_u8_array() -> [MaybeUninit<u8>; 4] { x() }
unsafe fn slice_assume_init<T>(slice: &[MaybeUninit<T>]) -> &[T] { y() }";
        let t = scratch_bytes(src).unwrap();
        syn::parse_file(&t).unwrap();
        assert!(t.contains("fn p<'a>(b: &'a mut [u8; 4]) -> &'a [u8] { b[0] = (1); &b[0..1] }") && t.contains("[0; 4]"), "{t}");
        assert!(scratch_bytes(&t).is_none());
    }
}
