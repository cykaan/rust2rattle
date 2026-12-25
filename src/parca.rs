//! Ortak bellek parçaları (bytes): `Bytes` işlev tablolu ham göstericidir, `BytesMut` elle sayılan ortak bir `Vec`'e bakar,
//! `BufMut` ise yazılmamış belleği dışarı verip `advance_mut` ile onu saydırır. Kanıtlı hedefte `Bytes` ortak sahip + aralık,
//! `BytesMut` `Vec` + başlangıç olur; `BufMut` da belleği vermek yerine sığdığı kadarını kendisi yazar. Öbür hedeflerde kod değişmez.

use crate::dilim::Texts;
use crate::sargi::start_of;
use crate::soyut::{Edit, PROOF_FEATURE, apply, each_crate, proof_feature, toks};
use std::path::Path;
use syn::spanned::Spanned;

pub(crate) fn run(root: &Path) -> Vec<String> {
    let mut out = each_crate(root, shared_parts);
    out.extend(each_crate(root, unbounded_loops));
    out.extend(each_crate(root, short_text));
    out.extend(each_crate(root, backward_fill));
    out
}

/// Kısa metni göstericinin baytlarına sıkıştıran tür (semver'in `Identifier`'ı): kanıtlı hedefte bir `String`.
fn short_text(before: &Texts, li: usize, attempt: &dyn Fn(&Texts) -> bool) -> Option<Result<String, &'static str>> {
    let mut texts = before.clone();
    let name = texts.iter_mut().find_map(|(_, t)| {
        let (name, new) = short_text_twin(t)?;
        *t = new;
        Some(name)
    })?;
    proof_feature(before, li)?;
    if !attempt(&texts) {
        return Some(Err("metni göstericiye sıkıştıran tür kanıtlı hedef için `String` ile kurulamadı"));
    }
    Some(Ok(format!("metni göstericinin baytlarına sıkıştıran `{name}` kanıtlı hedefte `String`")))
}

fn short_text_twin(text: &str) -> Option<(String, String)> {
    if text.contains(PROOF_FEATURE)
        || !["NonNull<u8>", "unsafe fn new_unchecked(string: &str) -> Self", "fn as_str(&self) -> &str", "const fn empty() -> Self"].iter().all(|w| text.contains(w))
    {
        return None;
    }
    let ast = syn::parse_file(text).ok()?;
    let structs: Vec<_> = ast.items.iter().filter_map(|i| if let syn::Item::Struct(s) = i { Some(s) } else { None }).collect();
    let [s] = structs[..] else { return None };
    let fields: Vec<String> = s.fields.iter().map(|f| squeeze(&f.ty)).collect();
    if fields.len() != 2 || fields[0] != "NonNull<u8>" || !fields[1].starts_with("[u8;") {
        return None;
    }
    // Yalnız bilinen yöntemler dışarıdan çağrılıyorsa.
    let known = ["empty", "new_unchecked", "is_empty", "as_str", "ptr_eq"];
    let mut out = vec![];
    for i in &ast.items {
        let attrs = match i {
            syn::Item::Struct(x) => &x.attrs,
            syn::Item::Const(x) => &x.attrs,
            syn::Item::Fn(x) => &x.attrs,
            syn::Item::Impl(im) => {
                if im.trait_.is_none() && fns(im).any(|f| !matches!(f.vis, syn::Visibility::Inherited) && !known.contains(&f.sig.ident.to_string().as_str())) {
                    return None;
                }
                &im.attrs
            }
            _ => continue,
        };
        gate(&mut out, attrs, i.span());
    }
    let (name, vis) = (s.ident.to_string(), toks(&s.vis));
    Some((name.clone(), apply(text, out) + &SHORT_TEXT.replace("NAME", &name).replace("VIS", &vis)))
}

const SHORT_TEXT: &str = r#"

// rust2rattle: kanıtlı hedefte metin göstericinin içinde değil, bir `String`'de.
#[cfg(feature = "r2r_kanit")]
#[derive(Clone, PartialEq)]
VIS struct NAME {
    text: ::std::string::String,
}

#[cfg(feature = "r2r_kanit")]
impl NAME {
    pub(crate) const fn empty() -> Self {
        NAME { text: ::std::string::String::new() }
    }

    pub(crate) fn new_unchecked(string: &str) -> Self {
        NAME { text: ::std::string::String::from(string) }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    pub(crate) fn as_str(&self) -> &str {
        &self.text
    }

    pub(crate) fn ptr_eq(&self, rhs: &Self) -> bool {
        self.text == rhs.text
    }
}
"#;

/// Kendini çağırıp `Vec`'i sondan başa dolduran işlev (semver'in `version_req`'i): öğe yerine ham göstericiyle yazılır, çağıran
/// `set_len` der. Kanıtlı hedefte öğeler geldikleri sırayla eklenir, çağıran sonunda ters çevirir.
fn backward_fill(before: &Texts, li: usize, attempt: &dyn Fn(&Texts) -> bool) -> Option<Result<String, &'static str>> {
    let mut texts = before.clone();
    let name = texts.iter_mut().find_map(|(_, t)| {
        let (name, new) = backward_fill_twin(t)?;
        *t = new;
        Some(name)
    })?;
    proof_feature(before, li)?;
    if !attempt(&texts) {
        return Some(Err("sondan başa dolan `Vec` kanıtlı hedef için sırayla doldurulamadı"));
    }
    Some(Ok(format!("`{name}` kanıtlı hedefte `Vec`'i sırayla doldurup ters çeviriyor")))
}

fn backward_fill_twin(text: &str) -> Option<(String, String)> {
    let ast = syn::parse_file(text).ok()?;
    let fresh = |a: &[syn::Attribute]| !a.iter().any(|a| toks(a).contains(PROOF_FEATURE));
    let (f, write) = ast.items.iter().find_map(|i| {
        let syn::Item::Fn(f) = i else { return None };
        // `fn f(.., out: &mut Vec<T>, d: usize)`
        let args: Vec<(String, String)> = f.sig.inputs.iter().filter_map(|a| if let syn::FnArg::Typed(t) = a { Some((squeeze(&t.pat), squeeze(&t.ty))) } else { None }).collect();
        let out = &args.iter().find(|(_, t)| t.starts_with("&mutVec<"))?.0;
        let d = &args.last().filter(|(_, t)| t == "usize")?.0;
        let body = squeeze(&f.block);
        let head = format!("unsafe{{{out}.as_mut_ptr().add({d}).write(");
        let item = body.split(&head).nth(1)?.split(')').next()?.to_string();
        let write = format!("{head}{item})}}");
        let last = format!("{out},{d}+1)?;{write}Ok(");
        let base = format!("{out}.reserve_exact({d}+1);{write}returnOk({d}+1);");
        let own = format!("{}(", f.sig.ident);
        (fresh(&f.attrs)
            && body.matches(&write).count() == 2
            && body.contains(&base)
            && body.contains(&last)
            && body.matches(&own).count() == 1
            && body.matches(out.as_str()).count() == 4)
            .then(|| (f, format!("unsafe {{ {out}.as_mut_ptr().add({d}).write({item}) }}|{out}.push({item});")))
    })?;
    let (old, new) = write.split_once('|')?;
    let name = f.sig.ident.to_string();
    let r = f.block.span().byte_range();
    let mut edits = vec![];
    if text[r.clone()].matches(old).count() != 2 {
        return None;
    }
    edits.push((r.clone(), both(&text[r.clone()], &text[r].replace(old, new))));
    // Çağıran: `let len = f(.., &mut v, 0)?; unsafe { v.set_len(len) }`
    let at = text.match_indices(&format!("= {name}(")).map(|(i, _)| i).find(|i| !f.block.span().byte_range().contains(i))?;
    let rest = &text[at..];
    let v = rest.split("&mut ").nth(1)?.split([',', ')']).next()?;
    let len = text[..at].trim_end().rsplit(' ').next()?;
    let set = format!("unsafe {{ {v}.set_len({len}) }}");
    let s = at + rest.find(&set)?;
    if text.matches(&format!("{name}(")).count() != 3 || rest[..s - at].matches(';').count() != 1 {
        return None;
    }
    edits.push((s..s + set.len(), both(&set, &format!("let _ = {len};\n{v}.reverse();"))));
    Some((name, apply(text, edits)))
}

/// `trait Buf { fn chain<U: Buf>(self, next: U) -> Chain<Self, U> }`: sınırı trait'in kendisine döndüğü için kanıtlı hedefte
/// kapanmıştı. Gövde sınırı kullanmıyorsa ikizi sınırsız açılır: her eski çağrı aynen geçer.
fn unbounded_loops(before: &Texts, li: usize, attempt: &dyn Fn(&Texts) -> bool) -> Option<Result<String, &'static str>> {
    let mut texts = before.clone();
    let mut opened = vec![];
    for i in 0..texts.len() {
        let mut done = 0;
        while let Some((name, edit)) = closed_loops(&texts[i].1).into_iter().nth(done) {
            let old = texts[i].1.clone();
            texts[i].1 = apply(&old, vec![edit]);
            proof_feature(before, li)?;
            done += 1;
            if attempt(&texts) {
                opened.push(name);
            } else {
                texts[i].1 = old;
            }
        }
    }
    if opened.is_empty() {
        return None;
    }
    crate::dilim::write_all(&texts);
    Some(Ok(format!("sınırı kendi trait'ine dönen yöntemler kanıtlı hedefte sınırsız ikizle açıldı: {}", opened.join(", "))))
}

fn closed_loops(text: &str) -> Vec<(String, Edit)> {
    let Ok(ast) = syn::parse_file(text) else { return vec![] };
    let mut out = vec![];
    for i in &ast.items {
        let syn::Item::Trait(tr) = i else { continue };
        for x in &tr.items {
            let syn::TraitItem::Fn(f) = x else { continue };
            let Some(gate) = f.attrs.iter().find(|a| toks(a).replace(' ', "").contains(&format!("not(feature=\"{PROOF_FEATURE}\")"))) else { continue };
            if f.default.is_none() || !crate::soyut::loops(tr, f) {
                continue;
            }
            let own = |b: &syn::TypeParamBound| matches!(b, syn::TypeParamBound::Trait(t) if t.path.segments.last().is_some_and(|s| s.ident == tr.ident));
            let mut twin = f.clone();
            twin.attrs.retain(|a| toks(a) != toks(gate));
            for p in twin.sig.generics.type_params_mut() {
                p.bounds = p.bounds.iter().filter(|b| !own(b)).cloned().collect();
            }
            for p in twin.sig.generics.where_clause.iter_mut().flat_map(|w| &mut w.predicates) {
                if let syn::WherePredicate::Type(t) = p
                    && toks(&t.bounded_ty) != "Self"
                {
                    t.bounds = t.bounds.iter().filter(|b| !own(b)).cloned().collect();
                }
            }
            let end = f.span().byte_range().end;
            let sig = twin.sig;
            let body = f.default.as_ref().map(|b| &text[b.span().byte_range()]).unwrap_or_default();
            out.push((f.sig.ident.to_string(), (end..end, format!("\n\n    {}\n    {} {body}", on(), toks(&sig)))));
        }
    }
    out
}

/// `Bytes`: ortak sahip ve onun içindeki aralık.
const SHARED: &str = r#"

// rust2rattle: kanıtlı hedefte işlev tablosunun yerine ortak sahip (`ptr`, sahibin içindeki başlangıç).
#[cfg(feature = "r2r_kanit")]
pub struct Bytes {
    ptr: usize,
    len: usize,
    owner: Owner,
}

#[cfg(feature = "r2r_kanit")]
enum Owner {
    Static(&'static [u8]),
    Shared(std::sync::Arc<Vec<u8>>),
    Lent(std::sync::Arc<Lent>),
}

/// `from_owner`: baytlar kopyalanır, sahip son parça gidene kadar durur.
#[cfg(feature = "r2r_kanit")]
struct Lent {
    bytes: Vec<u8>,
    _owner: std::sync::Mutex<Box<dyn Kept>>,
}

#[cfg(feature = "r2r_kanit")]
trait Kept: Send {}

#[cfg(feature = "r2r_kanit")]
impl<T: Send> Kept for T {}

#[cfg(feature = "r2r_kanit")]
impl Bytes {
    fn new_empty_with_ptr(_ptr: usize) -> Self {
        Bytes::new()
    }

    #[inline]
    fn inc_start(&mut self, by: usize) {
        self.len -= by;
        self.ptr += by;
    }
}
"#;

/// `BytesMut`: `Vec` ve başı; `cap` söz verilen yerdir, `Vec` gerekince büyür.
const UNIQUE: &str = r#"

// rust2rattle: kanıtlı hedefte ortak bellek yerine `Vec` (`ptr`, içindeki başlangıç); ayrılan parça kendi `Vec`'ini taşır.
#[cfg(feature = "r2r_kanit")]
pub struct BytesMut {
    ptr: usize,
    cap: usize,
    data: Vec<u8>,
}

#[cfg(feature = "r2r_kanit")]
impl BytesMut {
    pub(crate) fn r2r_part(mut data: Vec<u8>, ptr: usize, len: usize) -> BytesMut {
        data.truncate(ptr + len);
        let cap = data.capacity() - ptr;
        BytesMut { ptr, cap, data }
    }

    fn r2r_into_vec(self) -> Vec<u8> {
        let BytesMut { ptr, data, .. } = self;
        without_start(data, ptr)
    }

    fn advance_unchecked(&mut self, count: usize) {
        self.ptr += count;
        self.cap -= count;
    }
}

#[cfg(feature = "r2r_kanit")]
pub(crate) fn without_start(mut data: Vec<u8>, ptr: usize) -> Vec<u8> {
    if ptr != 0 {
        data.drain(..ptr);
    }
    data
}
"#;

/// (tür, trait, yöntem, kanıtlı gövde)
type Body = (&'static str, &'static str, &'static str, &'static str);

const SHARED_BODIES: &[Body] = &[
    ("Bytes", "", "from_static", "Bytes { ptr: 0, len: bytes.len(), owner: Owner::Static(bytes) }"),
    (
        "Bytes",
        "",
        "from_owner",
        "let bytes = owner.as_ref().to_vec();
let len = bytes.len();
let owner: Box<dyn Kept> = Box::new(owner);
Bytes { ptr: 0, len, owner: Owner::Lent(std::sync::Arc::new(Lent { bytes, _owner: std::sync::Mutex::new(owner) })) }",
    ),
    (
        "Bytes",
        "",
        "is_unique",
        "match &self.owner {
Owner::Shared(owner) => std::sync::Arc::strong_count(owner) == 1,
_ => false,
}",
    ),
    ("Bytes", "", "truncate", "if len == 0 {\n*self = Bytes::new();\n} else if len < self.len {\nself.len = len;\n}"),
    (
        "Bytes",
        "",
        "as_slice",
        "let all: &[u8] = match &self.owner {
Owner::Static(bytes) => *bytes,
Owner::Shared(owner) => &owner[..],
Owner::Lent(owner) => &owner.bytes[..],
};
&all[self.ptr..self.ptr + self.len]",
    ),
    (
        "Bytes",
        "Clone",
        "clone",
        "let owner = match &self.owner {
Owner::Static(bytes) => Owner::Static(*bytes),
Owner::Shared(owner) => Owner::Shared(owner.clone()),
Owner::Lent(owner) => Owner::Lent(owner.clone()),
};
Bytes { ptr: self.ptr, len: self.len, owner }",
    ),
    ("Bytes", "From<Vec<u8>>", "from", "let len = vec.len();\nBytes { ptr: 0, len, owner: Owner::Shared(std::sync::Arc::new(vec)) }"),
    ("Bytes", "From<Box<[u8]>>", "from", "if slice.is_empty() {\nreturn Bytes::new();\n}\nBytes::from(slice.into_vec())"),
    (
        "BytesMut",
        "From<Bytes>",
        "from",
        "let Bytes { ptr, len, owner } = bytes;
match owner {
Owner::Static(all) => BytesMut::from(&all[ptr..ptr + len]),
Owner::Shared(owner) => match std::sync::Arc::try_unwrap(owner) {
Ok(all) => BytesMut::r2r_part(all, ptr, len),
Err(owner) => BytesMut::from(&owner[ptr..ptr + len]),
},
Owner::Lent(owner) => BytesMut::from(&owner.bytes[ptr..ptr + len]),
}",
    ),
    (
        "Vec<u8>",
        "From<Bytes>",
        "from",
        "let Bytes { ptr, len, owner } = bytes;
match owner {
Owner::Static(all) => all[ptr..ptr + len].to_vec(),
Owner::Shared(owner) => match std::sync::Arc::try_unwrap(owner) {
Ok(mut all) => {
all.truncate(ptr + len);
crate::bytes_mut::without_start(all, ptr)
}
Err(owner) => owner[ptr..ptr + len].to_vec(),
},
Owner::Lent(owner) => owner.bytes[ptr..ptr + len].to_vec(),
}",
    ),
];

const UNIQUE_BODIES: &[Body] = &[
    ("BytesMut", "", "len", "self.data.len() - self.ptr"),
    ("BytesMut", "", "is_empty", "self.len() == 0"),
    ("BytesMut", "", "freeze", "let BytesMut { ptr, data, .. } = self;\nlet mut b = Bytes::from(data);\nb.advance(ptr);\nb"),
    (
        "BytesMut",
        "",
        "split_off",
        "assert!(
at <= self.capacity(),
\"split_off out of bounds: {:?} <= {:?}\",
at,
self.capacity(),
);
let cap = self.cap - at;
if at == 0 {
let mut other = BytesMut { ptr: 0, cap: 0, data: Vec::new() };
mem::swap(self, &mut other);
return other;
}
let data = if at < self.len() { self.as_slice()[at..].to_vec() } else { Vec::new() };
self.data.truncate(self.ptr + at);
self.cap = at;
BytesMut { ptr: 0, cap, data }",
    ),
    (
        "BytesMut",
        "",
        "split_to",
        "assert!(
at <= self.len(),
\"split_to out of bounds: {:?} <= {:?}\",
at,
self.len(),
);
if at == self.len() {
let rest = BytesMut { ptr: 0, cap: self.cap - at, data: Vec::new() };
let mut other = mem::replace(self, rest);
other.cap = at;
return other;
}
let data = self.as_slice()[..at].to_vec();
self.advance_unchecked(at);
BytesMut { ptr: 0, cap: at, data }",
    ),
    ("BytesMut", "", "truncate", "self.data.truncate(self.ptr.saturating_add(len));"),
    ("BytesMut", "", "clear", "self.data.truncate(self.ptr);"),
    (
        "BytesMut",
        "",
        "resize",
        "if new_len <= self.len() {
self.truncate(new_len);
return;
}
self.reserve(new_len - self.len());
self.data.resize(self.ptr + new_len, value);",
    ),
    (
        "BytesMut",
        "",
        "reserve",
        "if additional <= self.cap - self.len() {
self.data.reserve(additional);
return;
}
let _ = self.reserve_inner(additional, true);",
    ),
    (
        "BytesMut",
        "",
        "reserve_inner",
        "let len = self.len();
let spare = self.data.capacity() - self.data.len();
if spare < additional {
if spare + self.ptr >= additional && self.ptr >= len {
self.data.drain(..self.ptr);
self.ptr = 0;
} else if allocate {
if self.data.len().checked_add(additional).is_none_or(|n| n > isize::MAX as usize) {
panic!(\"overflow\");
}
self.data.reserve(additional);
} else {
return false;
}
}
self.cap = self.data.capacity() - self.ptr;
true",
    ),
    ("BytesMut", "", "extend_from_slice", "self.reserve(extend.len());\nself.data.extend_from_slice(extend);"),
    (
        "BytesMut",
        "",
        "extend_from_within",
        "let (begin, end) = crate::range(range, self.len());
let part = self.as_slice()[begin..end].to_vec();
self.extend_from_slice(&part);",
    ),
    ("BytesMut", "", "from_vec", "let cap = vec.capacity();\nBytesMut { ptr: 0, cap, data: vec }"),
    ("BytesMut", "", "as_slice", "&self.data[self.ptr..]"),
    ("BytesMut", "", "as_slice_mut", "&mut self.data[self.ptr..]"),
    ("BytesMut", "", "try_unsplit", "if other.capacity() == 0 { Ok(()) } else { Err(other) }"),
    ("BytesMut", "BufMut", "put_u8", "self.reserve(1);\nself.data.push(n);"),
    ("BytesMut", "BufMut", "put_bytes", "self.reserve(cnt);\nlet len = self.data.len() + cnt;\nself.data.resize(len, val);"),
    ("BytesMut", "Extend<u8>", "extend", "let iter = iter.into_iter();\nlet (lower, _) = iter.size_hint();\nself.reserve(lower);\nfor b in iter {\nself.put_u8(b);\n}"),
    ("Vec<u8>", "From<BytesMut>", "from", "bytes.r2r_into_vec()"),
];

/// Kanıtlı hedefte kapanan yöntemler: ham göstericiyle iş görenler ve yazılmamış belleği dışarı verenler.
const CLOSED: &[(&str, &str)] = &[
    ("Bytes", "new_empty_with_ptr"),
    ("Bytes", "with_vtable"),
    ("Bytes", "inc_start"),
    ("Bytes", "data_mut"),
    ("BytesMut", "set_len"),
    ("BytesMut", "advance_unchecked"),
    ("BytesMut", "kind"),
    ("BytesMut", "promote_to_shared"),
    ("BytesMut", "shallow_clone"),
    ("BytesMut", "get_vec_pos"),
    ("BytesMut", "set_vec_pos"),
    ("BytesMut", "spare_capacity_mut"),
    ("BytesMut", "extend_vec"),
];

const PART: &str = "r2r_put_part";

/// `BufMut` uygulayan her türün "sığdığı kadarını yaz" adımı.
const PARTS: &[(&str, &str)] = &[
    ("BytesMut", "self.extend_from_slice(src);\nsrc.len()"),
    ("Vec<u8>", "self.extend_from_slice(src);\nsrc.len()"),
    (
        "&mut[u8]",
        "let cnt = usize::min(self.len(), src.len());
let (a, b) = core::mem::take(self).split_at_mut(cnt);
a.copy_from_slice(&src[..cnt]);
*self = b;
cnt",
    ),
    (
        "&mut[core::mem::MaybeUninit<u8>]",
        "let cnt = usize::min(self.len(), src.len());
let (a, b) = core::mem::take(self).split_at_mut(cnt);
for (to, from) in a.iter_mut().zip(src.iter()) {
*to = core::mem::MaybeUninit::new(*from);
}
*self = b;
cnt",
    ),
    ("Limit<T>", "let end = cmp::min(src.len(), self.limit);\nlet cnt = self.inner.r2r_put_part(&src[..end]);\nself.limit -= cnt;\ncnt"),
    ("Chain<T,U>", "if self.a.has_remaining_mut() {\nself.a.r2r_put_part(src)\n} else {\nself.b.r2r_put_part(src)\n}"),
];

const TRAIT_BODIES: &[(&str, &str)] = &[
    ("put", "while src.has_remaining() {\nlet cnt = self.r2r_put_part(src.chunk());\nsrc.advance(cnt);\n}"),
    ("put_slice", "while !src.is_empty() {\nlet cnt = self.r2r_put_part(src);\nsrc = &src[cnt..];\n}"),
    ("put_bytes", "let fill = [val; 64];\nwhile cnt > 0 {\ncnt -= self.r2r_put_part(&fill[..usize::min(cnt, 64)]);\n}"),
];

/// `Take::chunks_vectored`: kısalan dilimin ömrü ham dönüşümle uzatılıyordu.
const VECTORED: &str = "if self.limit == 0 {
return 0;
}
const LEN: usize = 16;
let mut slices: [IoSlice<'a>; LEN] = [IoSlice::new(&[]); LEN];
let cnt = self.inner.chunks_vectored(&mut slices[..dst.len().min(LEN)]);
let mut limit = self.limit;
for (i, (dst, slice)) in dst[..cnt].iter_mut().zip(slices.iter()).enumerate() {
if slice.len() <= limit {
*dst = *slice;
limit -= slice.len();
if limit == 0 {
return i + 1;
}
} else if i == 0 {
*dst = IoSlice::new(self.chunk());
return 1;
} else {
return i;
}
}
cnt";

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

fn shared_parts(before: &Texts, li: usize, attempt: &dyn Fn(&Texts) -> bool) -> Option<Result<String, &'static str>> {
    let has = |all: &[&str]| before.iter().position(|(_, t)| !t.contains("Owner::Shared") && all.iter().all(|w| t.contains(w)));
    let si = has(&["pub struct Bytes {", "struct Vtable {", "vtable: &'static Vtable"])?;
    let ui = has(&["pub struct BytesMut {", "struct Shared {", "ref_count: AtomicUsize"])?;
    let mut texts = before.clone();
    for (i, (_, t)) in texts.iter_mut().enumerate() {
        let mut edits = match i {
            _ if i == si => type_edits(t, "Bytes", SHARED_BODIES)?,
            _ if i == ui => type_edits(t, "BytesMut", UNIQUE_BODIES)?,
            _ => uninit_doors(t),
        };
        edits.extend(writers(t));
        edits.extend(vectored(t));
        edits.extend(read_arrays(t));
        *t = apply(t, edits);
        t.push_str(match i {
            _ if i == si => SHARED,
            _ if i == ui => UNIQUE,
            _ => "",
        });
    }
    proof_feature(before, li)?;
    if !attempt(&texts) {
        return Some(Err("ortak bellek parçaları kanıtlı hedef için güvenli türlerle kurulamadı"));
    }
    Some(Ok("ortak bellek parçaları kanıtlı hedefte `Arc<Vec<u8>>` + aralık, `BufMut` belleği vermeden yazıyor".into()))
}

fn gate(out: &mut Vec<Edit>, attrs: &[syn::Attribute], span: proc_macro2::Span) {
    let at = start_of(attrs, span);
    out.push((at..at, format!("{}\n", off())));
}

fn fns(i: &syn::ItemImpl) -> impl Iterator<Item = &syn::ImplItemFn> {
    i.items.iter().filter_map(|x| if let syn::ImplItem::Fn(f) = x { Some(f) } else { None })
}

fn trait_name(i: &syn::ItemImpl) -> String {
    i.trait_.as_ref().map(|(_, p, _)| squeeze(p)).unwrap_or_default()
}

fn type_edits(text: &str, main: &str, bodies: &[Body]) -> Option<Vec<Edit>> {
    let ast = syn::parse_file(text).ok()?;
    let mut out = vec![];
    let mut found = 0;
    for i in &ast.items {
        match i {
            syn::Item::Struct(s) => gate(&mut out, &s.attrs, s.span()),
            syn::Item::Use(u) if squeeze(&u.tree).ends_with("::Vtable") => gate(&mut out, &u.attrs, u.span()),
            syn::Item::Static(s) => gate(&mut out, &s.attrs, s.span()),
            syn::Item::Const(c) if ["Vtable", "KIND_", "VEC_POS", "align_of", "ORIGINAL_CAPACITY_MASK", "ORIGINAL_CAPACITY_OFFSET"].iter().any(|w| toks(c).contains(w)) => {
                gate(&mut out, &c.attrs, c.span())
            }
            syn::Item::Fn(f) if f.sig.unsafety.is_some() || ["* mut", "* const", "Atomic", "NonNull"].iter().any(|w| toks(&f.sig).contains(w)) => {
                gate(&mut out, &f.attrs, f.span())
            }
            syn::Item::Impl(im) => {
                let (ty, tr) = (squeeze(&im.self_ty), trait_name(im));
                if tr == "Drop" || ["Send", "Sync"].contains(&tr.as_str()) || ["Shared", "Vtable"].contains(&ty.as_str()) || ty.starts_with("Owned<") {
                    gate(&mut out, &im.attrs, im.span());
                    continue;
                }
                for f in fns(im) {
                    let name = f.sig.ident.to_string();
                    let r = f.block.span().byte_range();
                    if tr.is_empty() && CLOSED.contains(&(ty.as_str(), name.as_str())) {
                        gate(&mut out, &f.attrs, f.span());
                    } else if let Some((.., new)) = bodies.iter().find(|(t, tr2, n, _)| *t == ty && *tr2 == tr && *n == name) {
                        out.push((r.clone(), both(&text[r], new)));
                        found += 1;
                    } else if ty == main && text[r.clone()].contains("unsafe { ret.ptr.add(begin) }") {
                        let new = text[r.clone()].replace("unsafe { ret.ptr.add(begin) }", "ret.ptr + begin");
                        out.push((r.clone(), both(&text[r], &new)));
                    }
                }
            }
            _ => {}
        }
    }
    (found >= bodies.len()).then_some(out)
}

/// `BufMut`: `chunk_mut` ile `advance_mut` kapanır, yerlerine "sığdığı kadarını yaz" gelir.
fn writers(text: &str) -> Vec<Edit> {
    let Ok(ast) = syn::parse_file(text) else { return vec![] };
    let mut out = vec![];
    let doors = ["chunk_mut", "advance_mut"];
    for i in &ast.items {
        match i {
            syn::Item::Trait(t) if t.ident == "BufMut" => {
                for x in &t.items {
                    let syn::TraitItem::Fn(f) = x else { continue };
                    let name = f.sig.ident.to_string();
                    if doors.contains(&name.as_str()) {
                        gate(&mut out, &f.attrs, f.span());
                    } else if let (Some(b), Some((_, new))) = (&f.default, TRAIT_BODIES.iter().find(|(n, _)| *n == name))
                        && let Some(syn::Stmt::Expr(syn::Expr::While(w), _)) = b.stmts.iter().find(|s| matches!(s, syn::Stmt::Expr(syn::Expr::While(_), _)))
                    {
                        let r = w.span().byte_range();
                        out.push((r.clone(), both(&text[r], new)));
                    }
                }
                let at = t.brace_token.span.close().byte_range().start;
                out.push((at..at, format!("\n    /// Kanıtlı hedef: `src`'nin başından sığdığı kadarını yazar, kaç bayt yazdığını döndürür.\n    {}\n    #[doc(hidden)]\n    fn {PART}(&mut self, src: &[u8]) -> usize;\n", on())));
            }
            syn::Item::Impl(im) if trait_name(im) == "BufMut" => {
                let ty = squeeze(&im.self_ty);
                let Some((_, body)) = PARTS.iter().find(|(t, _)| *t == ty) else { continue };
                let slices = ty.starts_with("&mut[");
                for f in fns(im) {
                    let name = f.sig.ident.to_string();
                    if doors.contains(&name.as_str()) || (slices && ["put_slice", "put_bytes"].contains(&name.as_str())) {
                        gate(&mut out, &f.attrs, f.span());
                    }
                }
                let at = im.brace_token.span.close().byte_range().start;
                out.push((at..at, format!("\n    {}\n    #[inline]\n    fn {PART}(&mut self, src: &[u8]) -> usize {{\n{body}\n}}\n", on())));
            }
            syn::Item::Macro(m) if m.ident.as_ref().is_some_and(|n| n == "deref_forward_bufmut") => {
                let r = m.span().byte_range();
                for d in ["fn chunk_mut(", "unsafe fn advance_mut("] {
                    let Some(at) = text[r.clone()].find(d).map(|n| n + r.start) else { continue };
                    out.push((at..at, format!("{} ", off())));
                    if d.starts_with("fn") {
                        out.push((at..at, format!("{} fn {PART}(&mut self, src: &[u8]) -> usize {{ (**self).{PART}(src) }}\n\n        #[inline]\n        ", on())));
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// Yazılmamış belleğin güvenli sarmalayıcısı: ham göstericiyle açılan kapıları kanıtlı hedefte kapanır.
fn uninit_doors(text: &str) -> Vec<Edit> {
    if !text.contains("pub enum UninitSlice {}") {
        return vec![];
    }
    let Ok(ast) = syn::parse_file(text) else { return vec![] };
    let mut out = vec![];
    for i in &ast.items {
        let syn::Item::Impl(im) = i else { continue };
        if trait_name(im).starts_with("From<") {
            gate(&mut out, &im.attrs, im.span());
            continue;
        }
        for f in fns(im) {
            if ["unsafe", "* mut"].iter().any(|w| toks(f).contains(w)) {
                gate(&mut out, &f.attrs, f.span());
            }
        }
    }
    out
}

fn vectored(text: &str) -> Vec<Edit> {
    let Ok(ast) = syn::parse_file(text) else { return vec![] };
    let mut out = vec![];
    for i in &ast.items {
        let syn::Item::Impl(im) = i else { continue };
        for f in fns(im).filter(|f| f.sig.ident == "chunks_vectored" && toks(&f.block).contains("transmute")) {
            let r = f.block.span().byte_range();
            out.push((r.clone(), both(&text[r], VECTORED)));
        }
    }
    out
}

/// `unsafe { T::from_x(*(src.as_ptr() as *const [_; SIZE])) }`, `src` boyu bilinen dilim: diziye kopyalanır.
fn read_arrays(text: &str) -> Vec<Edit> {
    let old = "unsafe { $typ::$conv(*(src.as_ptr() as *const [_; SIZE])) }";
    let new = both(old, "let mut bytes = [0; SIZE];\nbytes.copy_from_slice(src);\n$typ::$conv(bytes)");
    text.match_indices(old).map(|(at, _)| (at..at + old.len(), new.clone())).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_text_is_a_string_when_proved() {
        let src = "use core::ptr::NonNull;
pub(crate) struct Id { head: NonNull<u8>, tail: [u8; 0] }
impl Id { pub(crate) const fn empty() -> Self { a() } pub(crate) unsafe fn new_unchecked(string: &str) -> Self { b() } pub(crate) fn as_str(&self) -> &str { c() } }
impl Drop for Id { fn drop(&mut self) {} }";
        let (name, t) = short_text_twin(src).unwrap();
        syn::parse_file(&t).unwrap();
        assert!(name == "Id" && t.contains("pub (crate) struct Id") && t.matches("#[cfg(not(").count() == 3, "{t}");
        assert!(short_text_twin(&t).is_none());
    }

    #[test]
    fn backward_fill_pushes_when_proved() {
        let src = "fn p(t: &str) -> R { let mut v = Vec::new(); let len = req(t, &mut v, 0)?; unsafe { v.set_len(len) } Ok(v) }
fn req(i: &str, out: &mut Vec<C>, depth: usize) -> Result<usize, E> { let c = one(i); if last { out.reserve_exact(depth + 1); unsafe { out.as_mut_ptr().add(depth).write(c) } return Ok(depth + 1); } let len = req(i, out, depth + 1)?; unsafe { out.as_mut_ptr().add(depth).write(c) } Ok(len) }";
        let (name, t) = backward_fill_twin(src).unwrap();
        syn::parse_file(&t).unwrap();
        assert!(name == "req" && t.matches("out.push(c);").count() == 2 && t.contains("v.reverse();"), "{t}");
        assert!(backward_fill_twin(&t).is_none());
    }

    #[test]
    fn templates_parse() {
        syn::parse_file(SHARED).unwrap();
        syn::parse_file(UNIQUE).unwrap();
        for (.., b) in SHARED_BODIES.iter().chain(UNIQUE_BODIES) {
            syn::parse_str::<syn::Block>(&format!("{{{b}}}")).unwrap();
        }
        for (_, b) in PARTS.iter().chain(TRAIT_BODIES).chain(&[("", VECTORED)]) {
            syn::parse_str::<syn::Block>(&format!("{{{b}}}")).unwrap();
        }
    }

    #[test]
    fn loop_opens_without_its_bound() {
        let src = "trait Buf { #[cfg(not(feature = \"r2r_kanit\"))] fn chain<U: Buf>(self, next: U) -> Chain<Self, U> where Self: Sized { Chain::new(self, next) } }";
        let (name, edit) = closed_loops(src).pop().unwrap();
        let t = apply(src, vec![edit]);
        syn::parse_file(&t).unwrap();
        assert!(name == "chain" && t.contains("fn chain < U >") && t.matches("Chain::new(self, next)").count() == 2, "{t}");
    }

    #[test]
    fn writer_keeps_its_memory() {
        let src = "unsafe trait BufMut {\n    fn chunk_mut(&mut self) -> &mut U;\n    fn put_slice(&mut self, mut src: &[u8]) { while !src.is_empty() { old(); } }\n}\nunsafe impl BufMut for Vec<u8> {\n    unsafe fn advance_mut(&mut self, cnt: usize) { self.set_len(cnt); }\n}\n";
        let t = apply(src, writers(src));
        syn::parse_file(&t).unwrap();
        assert!(t.contains("#[cfg(not(feature = \"r2r_kanit\"))]\nfn chunk_mut") && t.contains("#[cfg(not(feature = \"r2r_kanit\"))]\nunsafe fn advance_mut"), "{t}");
        assert_eq!(t.matches("fn r2r_put_part").count(), 2);
    }
}
