//! Öğeleri ham bellekte tutan `Vec` benzeri tür (smallvec): kanıtlı hedefte öğeler `Vec`'te durur.
//! Rust'ta ve kanıtsız Rattle hedefinde kod aynen kalır.

use crate::dilim::{Texts, items_deep};
use crate::sargi::start_of;
use crate::soyut::{Edit, PROOF_FEATURE, apply, each_crate, proof_feature, toks};
use std::collections::HashSet;
use std::path::Path;
use syn::spanned::Spanned;
use syn::visit::{self, Visit};

pub(crate) fn run(root: &Path) -> Vec<String> {
    each_crate(root, vec_backed)
}

fn vec_backed(before: &Texts, li: usize, attempt: &dyn Fn(&Texts) -> bool) -> Option<Result<String, &'static str>> {
    let mut texts = before.clone();
    let mut names = vec![];
    for (_, t) in &mut texts {
        if let Some((name, edits)) = vec_edits(t) {
            names.push(name);
            *t = apply(t, edits);
        }
    }
    if names.is_empty() {
        return None;
    }
    proof_feature(before, li)?;
    if !attempt(&texts) {
        return Some(Err("öğeler kanıtlı hedef için `Vec`'e taşınamadı"));
    }
    Some(Ok(format!("`{}` öğelerini kanıtlı hedefte `Vec`'te tutuyor (ham bellek yerine)", names.join("`, `"))))
}

fn squeeze(t: &impl quote::ToTokens) -> String {
    toks(t).replace(' ', "")
}

fn on() -> String {
    format!("#[cfg(feature = \"{PROOF_FEATURE}\")]")
}

fn off() -> String {
    format!("#[cfg(not(feature = \"{PROOF_FEATURE}\"))]")
}

fn attrs(i: &syn::Item) -> &[syn::Attribute] {
    match i {
        syn::Item::Fn(x) => &x.attrs,
        syn::Item::Impl(x) => &x.attrs,
        syn::Item::Struct(x) => &x.attrs,
        syn::Item::Enum(x) => &x.attrs,
        syn::Item::Union(x) => &x.attrs,
        syn::Item::Trait(x) => &x.attrs,
        syn::Item::Mod(x) => &x.attrs,
        _ => &[],
    }
}

/// Bir `impl`'in türünün adı (`Drain<'a, T>` → `Drain`).
fn of(i: &syn::ItemImpl) -> String {
    match &*i.self_ty {
        syn::Type::Path(p) => p.path.segments.last().map(|s| s.ident.to_string()).unwrap_or_default(),
        _ => String::new(),
    }
}

fn trait_of(i: &syn::ItemImpl) -> String {
    i.trait_.as_ref().and_then(|(_, p, _)| p.segments.last()).map(|s| s.ident.to_string()).unwrap_or_default()
}

fn fns(i: &syn::ItemImpl) -> impl Iterator<Item = &syn::ImplItemFn> {
    i.items.iter().filter_map(|x| if let syn::ImplItem::Fn(f) = x { Some(f) } else { None })
}

fn params(f: &syn::ImplItemFn) -> Vec<String> {
    f.sig
        .inputs
        .iter()
        .filter_map(|a| match a {
            syn::FnArg::Typed(t) => match &*t.pat {
                syn::Pat::Ident(p) => Some(p.ident.to_string()),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

/// Rattle'da açık kalan kodda `unsafe` ya da kapanan bir ad var mı?
struct Raw<'a> {
    gone: &'a HashSet<String>,
    hit: bool,
}

impl<'ast> Visit<'ast> for Raw<'_> {
    fn visit_expr_block(&mut self, b: &'ast syn::ExprBlock) {
        if !crate::uyum::off_in_rattle(&b.attrs) {
            visit::visit_expr_block(self, b);
        }
    }
    fn visit_expr_unsafe(&mut self, _: &'ast syn::ExprUnsafe) {
        self.hit = true;
    }
    fn visit_ident(&mut self, i: &'ast syn::Ident) {
        self.hit |= self.gone.contains(&i.to_string());
    }
}

/// Yeni gövde: `v` öğelerin durduğu alan, `S` türün adı, `M` işaret alanları; `$0`, `$1` parametreler.
fn body(owner: &str, tr: &str, name: &str) -> Option<&'static str> {
    Some(match (owner, tr, name) {
        ("S", "", "new") => "S { v: Vec::new(), M }",
        ("S", "", "from_vec") => "S { v: $0, M }",
        ("S", "", "from_buf") => "S { v: $0.__r2r_vec(), M }",
        ("S", "", "from_buf_and_len") => {
            "assert!($1 <= A::size());\n        let mut items = $0.__r2r_vec();\n        while items.len() > $1 {\n            mem::forget(items.pop());\n        }\n        S { v: items, M }"
        }
        ("S", "", "len") => "self.v.len()",
        ("S", "", "capacity") => "if self.spilled() { self.v.capacity() } else { Self::inline_capacity() }",
        ("S", "", "spilled") => "self.v.capacity() > Self::inline_capacity()",
        ("S", "", "drain") => "Drain { v: self.v.drain($0) }",
        ("S", "", "push") => "self.__r2r_room();\n        self.v.push($0);",
        ("S", "", "pop") => "self.v.pop()",
        // Yer, asıldaki adımlarla büyür: `spilled()` ve `capacity()` aynı sonucu verir.
        ("S", "", "try_grow") => {
            "let len = self.v.len();\n        if $0 < len {\n            return Ok(());\n        }\n        if $0 <= Self::inline_capacity() {\n            if self.spilled() {\n                self.v.shrink_to(Self::inline_capacity());\n            }\n            return Ok(());\n        }\n        layout_array::<A::Item>($0)?;\n        if $0 > self.v.capacity() {\n            self.v.reserve_exact($0 - len);\n        } else {\n            self.v.shrink_to($0);\n        }\n        Ok(())"
        }
        ("S", "", "shrink_to_fit") => "if self.spilled() {\n            self.v.shrink_to(Self::inline_capacity());\n        }",
        ("S", "", "truncate") => "self.v.truncate($0);",
        ("S", "", "remove") => "self.v.remove($0)",
        ("S", "", "insert") => "self.__r2r_room();\n        self.v.insert($0, $1);",
        ("S", "", "insert_many") => "let mut tail = self.v.split_off($0);\n        self.extend($1);\n        self.reserve(tail.len());\n        self.v.append(&mut tail);",
        ("S", "", "into_vec") => "self.v",
        ("S", "", "into_inner") => {
            "if self.spilled() || self.len() != A::size() {\n            return Err(self);\n        }\n        match A::__r2r_array(self.v) {\n            Ok(array) => Ok(array),\n            Err(items) => Err(S { v: items, M }),\n        }"
        }
        ("S", "", "retain") => "self.v.retain_mut($0);",
        ("S", "", "dedup_by") => "self.v.dedup_by($0);",
        ("S", "", "as_ptr") => "self.v.as_ptr()",
        ("S", "", "as_mut_ptr") => "self.v.as_mut_ptr()",
        ("S", "", "from_slice") => "let mut all = S::new();\n        all.extend_from_slice($0);\n        all",
        ("S", "", "insert_from_slice") => {
            "assert!($0 <= self.len());\n        self.reserve($1.len());\n        let mut tail = self.v.split_off($0);\n        self.v.extend_from_slice($1);\n        self.v.append(&mut tail);"
        }
        ("S", "", "from_elem") => "let mut all = S::<A>::new();\n        all.reserve($1);\n        all.v.resize($1, $0);\n        all",
        ("S", "Deref", "deref") => "self.v.as_slice()",
        ("S", "DerefMut", "deref_mut") => "self.v.as_mut_slice()",
        ("S", "Extend", "extend") => {
            "let iter = $0.into_iter();\n        let (lower_size_bound, _) = iter.size_hint();\n        self.reserve(lower_size_bound);\n        for item in iter {\n            self.push(item);\n        }"
        }
        ("S", "IntoIterator", "into_iter") => "IntoIter { v: self.v.into_iter() }",
        ("Drain" | "IntoIter", "Iterator", "next") => "self.v.next()",
        ("Drain" | "IntoIter", "Iterator", "size_hint") => "self.v.size_hint()",
        ("Drain" | "IntoIter", "DoubleEndedIterator", "next_back") => "self.v.next_back()",
        ("Drain", "ExactSizeIterator", "len") => "self.v.len()",
        ("Drain", "Debug", "fmt") => "$0.debug_tuple(\"Drain\").field(&self.v.as_slice()).finish()",
        ("IntoIter", "", "as_slice") => "self.v.as_slice()",
        ("IntoIter", "", "as_mut_slice") => "self.v.as_mut_slice()",
        _ => return None,
    })
}

const FIELD: &str = "__r2r_items";

fn fill(template: &str, name: &str, markers: &str, params: &[String]) -> String {
    let mut out = String::new();
    let mut chars = template.char_indices().peekable();
    let word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
    let mut last = None;
    while let Some((at, c)) = chars.next() {
        let next = chars.peek().map(|(_, c)| *c);
        if c == '$' {
            let n = template[at + 1..].chars().next().and_then(|d| d.to_digit(10)).unwrap_or(0) as usize;
            out.push_str(params.get(n).map_or("_", |s| s));
            chars.next();
            last = Some('_');
            continue;
        }
        match c {
            'v' if !word(last) && !word(next) => out.push_str(FIELD),
            'S' if !word(last) && !word(next) => out.push_str(name),
            'M' if !word(last) && !word(next) => out.push_str(markers),
            _ => out.push(c),
        }
        last = Some(c);
    }
    out
}

/// Türün adı ve düzeltmeler. Tür kendini `Vec`'e çevirebilmeli (`from_vec`, `into_vec`) ve yerini `inline_capacity` ile söylemeli.
fn vec_edits(text: &str) -> Option<(String, Vec<Edit>)> {
    if !["fn from_vec(", "fn into_vec(", "fn inline_capacity("].iter().all(|w| text.contains(w)) || text.contains(PROOF_FEATURE) {
        return None;
    }
    let ast = syn::parse_file(text).ok()?;
    let mut items = vec![];
    items_deep(&ast.items, &mut items);
    // Aracın kendi yardımcı kipleri (`__r2r_..`) ayrı bakılır: adları (`slice`, `get`) kodda başka anlamda da geçer.
    let helpers: Vec<&syn::ItemMod> =
        ast.items.iter().filter_map(|i| if let syn::Item::Mod(m) = i { m.ident.to_string().starts_with("__r2r_").then_some(m) } else { None }).collect();
    items.retain(|i| !crate::uyum::off_in_rattle(attrs(i)) && !helpers.iter().any(|m| m.span().byte_range().contains(&i.span().byte_range().start)));
    let impls: Vec<&syn::ItemImpl> = items.iter().filter_map(|i| if let syn::Item::Impl(i) = i { Some(i) } else { None }).collect();
    let structs: Vec<&syn::ItemStruct> = items.iter().filter_map(|i| if let syn::Item::Struct(s) = i { Some(s) } else { None }).collect();

    let main = impls
        .iter()
        .find(|i| i.trait_.is_none() && ["from_vec", "into_vec", "inline_capacity", "try_grow", "reserve_one_unchecked"].iter().all(|n| fns(i).any(|f| f.sig.ident == n)))?;
    let name = of(main);
    let own = structs.iter().find(|s| s.ident == name)?;
    // `S<A: Array>`, `trait Array { type Item; fn size() -> usize; }`.
    let param = own.generics.type_params().next()?;
    if param.ident != "A" || own.generics.params.len() != 1 {
        return None;
    }
    let syn::TypeParamBound::Trait(array) = param.bounds.first()? else { return None };
    let array = array.path.segments.last()?.ident.to_string();
    let array = items.iter().find_map(|i| if let syn::Item::Trait(t) = i { (t.ident == array).then_some(t) } else { None })?;
    let has_len = array.items.iter().any(|i| matches!(i, syn::TraitItem::Fn(f) if f.sig.ident == "size" && f.sig.inputs.is_empty()));
    let of_array = impls.iter().find(|i| array.ident == trait_of(i) && matches!(&*i.self_ty, syn::Type::Array(_)))?;
    if !has_len || !impls.iter().any(|i| of(i) == name && trait_of(i) == "Deref") {
        return None;
    }

    let marker = |f: &&syn::Field| squeeze(&f.ty).starts_with("PhantomData");
    let markers = own.fields.iter().filter(marker).filter_map(|f| f.ident.as_ref()).map(|i| format!("{i}: PhantomData")).collect::<Vec<_>>().join(", ");
    let mut out: Vec<Edit> = vec![];

    // Alanlar.
    let rebuilt: HashSet<String> = [name.as_str(), "Drain", "IntoIter"].map(str::to_string).into();
    let mut gone: HashSet<String> = HashSet::new();
    for s in structs.iter().filter(|s| rebuilt.contains(&s.ident.to_string())) {
        let syn::Fields::Named(fields) = &s.fields else { return None };
        let arg = s.generics.type_params().next()?.ident.to_string();
        let kept = match s.ident.to_string().as_str() {
            "Drain" => format!("::alloc::vec::Drain<{}, {arg}::Item>", s.generics.lifetimes().next()?.lifetime),
            "IntoIter" => format!("::alloc::vec::IntoIter<{arg}::Item>"),
            _ => format!("::alloc::vec::Vec<{arg}::Item>"),
        };
        for f in fields.named.iter().filter(|f| !marker(f)) {
            let at = start_of(&f.attrs, f.span());
            out.push((at..at, format!("{}\n    ", off())));
            // Alanın crate içindeki deposu (`SmallVecData<A>`) da kapanır.
            if let syn::Type::Path(p) = &f.ty
                && let Some(l) = p.path.segments.last()
                && !rebuilt.contains(&l.ident.to_string())
                && items.iter().any(|i| matches!(i, syn::Item::Enum(e) if e.ident == l.ident) || matches!(i, syn::Item::Union(u) if u.ident == l.ident))
            {
                gone.insert(l.ident.to_string());
            }
        }
        let open = fields.brace_token.span.open().byte_range().end;
        out.push((open..open, format!("\n    {}\n    {FIELD}: {kept},", on()).replace("::alloc::", "alloc::")));
    }

    // Dizi ile `Vec` arasında geçiş.
    let end = array.brace_token.span.close().byte_range().start;
    let hidden = format!("\n    {}\n    #[doc(hidden)]\n    ", on());
    out.push((
        end..end,
        format!("{hidden}fn __r2r_vec(self) -> Vec<Self::Item>\n    where\n        Self: Sized;{hidden}fn __r2r_array(items: Vec<Self::Item>) -> Result<Self, Vec<Self::Item>>\n    where\n        Self: Sized;\n"),
    ));
    let both = format!(
        "{hidden}fn __r2r_vec(self) -> Vec<Self::Item> {{\n        Vec::from(self)\n    }}{hidden}fn __r2r_array(items: Vec<Self::Item>) -> Result<Self, Vec<Self::Item>> {{\n        ::core::convert::TryFrom::try_from(items)\n    }}\n"
    );
    let end = of_array.brace_token.span.close().byte_range().start;
    out.push((end..end, both.clone()));
    // Sabit genelleri kapalıyken aynı `impl`'i bir makro yazar: `fn size() -> usize { $size }`.
    for i in &ast.items {
        if let syn::Item::Macro(m) = i {
            let r = m.span().byte_range();
            let t = &text[r.clone()];
            if t.contains(&format!("{} for [", array.ident))
                && let Some(at) = t.find("fn size() -> usize { $")
                && let Some(n) = t[at..].find('}')
            {
                let at = r.start + at + n + 1;
                out.push((at..at, both.clone()));
            }
        }
    }
    let open = main.brace_token.span.open().byte_range().end;
    out.push((
        open..open,
        format!(
            "\n    /// Bir öğelik yer açar; ilk yer, dizinin boyu kadardır.\n    {}\n    fn __r2r_room(&mut self) {{\n        if mem::size_of::<A::Item>() == 0 {{\n            return;\n        }}\n        if self.{FIELD}.capacity() < Self::inline_capacity() {{\n            self.{FIELD}.reserve_exact(Self::inline_capacity() - self.{FIELD}.len());\n        }}\n        if self.{FIELD}.len() == self.{FIELD}.capacity() {{\n            self.reserve_one_unchecked();\n        }}\n    }}\n",
            on()
        ),
    ));

    // Gövdeler: yeni hâli olan ikizlenir; kalanlardan ham olan ya da kapanan bir adı anan kapanır.
    let raw = |gone: &HashSet<String>, f: &syn::ImplItemFn| {
        let mut r = Raw { gone, hit: f.sig.unsafety.is_some() };
        r.visit_signature(&f.sig);
        r.visit_block(&f.block);
        r.hit
    };
    let mut closed: HashSet<usize> = HashSet::new();
    let mut twins: HashSet<usize> = HashSet::new();
    const TRIPLE: &str = "let (_, &mut len, cap) = self.triple_mut();";
    for i in &impls {
        let owner = of(i);
        if !rebuilt.contains(&owner) || matches!(&*i.self_ty, syn::Type::Reference(_)) {
            continue;
        }
        let role = if owner == name { "S" } else { owner.as_str() };
        for f in fns(i).filter(|f| !crate::uyum::off_in_rattle(&f.attrs)) {
            let r = f.block.span().byte_range();
            let new = match body(role, &trait_of(i), &f.sig.ident.to_string()) {
                Some(b) => fill(b, &name, &markers, &params(f)),
                None if text[r.clone()].contains(TRIPLE) => text[r.start + 1..r.end - 1].trim().replace(TRIPLE, "let (len, cap) = (self.len(), self.capacity());"),
                None => continue,
            };
            twins.insert(r.start);
            let old = &text[r.clone()];
            out.push((r, format!("{{\n        {}\n        {old}\n        {}\n        {{\n        {new}\n        }}\n    }}", off(), on())));
        }
    }
    // Ham yardımcı kip kullananlarıyla birlikte kapanır (`__r2r_birak`).
    for m in &helpers {
        let mut inner = vec![];
        items_deep(m.content.as_ref().map_or(&[], |(_, x)| x), &mut inner);
        if inner.iter().any(|x| matches!(x, syn::Item::Fn(f) if f.sig.unsafety.is_some() && !crate::uyum::off_in_rattle(&f.attrs))) {
            gone.insert(m.ident.to_string());
            closed.insert(m.span().byte_range().start);
        }
    }
    loop {
        let n = (closed.len(), gone.len());
        for it in &items {
            let (id, unsafe_fn) = match it {
                syn::Item::Fn(f) => (f.sig.ident.to_string(), f.sig.unsafety.is_some()),
                syn::Item::Struct(s) => (s.ident.to_string(), false),
                syn::Item::Enum(s) => (s.ident.to_string(), false),
                syn::Item::Union(s) => (s.ident.to_string(), false),
                _ => continue,
            };
            let mut r = Raw { gone: &gone, hit: unsafe_fn };
            r.visit_item(it);
            if r.hit && !rebuilt.contains(&id) && closed.insert(it.span().byte_range().start) {
                gone.insert(id);
            }
        }
        for i in &impls {
            let at = i.span().byte_range().start;
            let (owner, tr) = (of(i), trait_of(i));
            let ours = rebuilt.contains(&owner);
            // `Vec` kendi öğelerini bırakır, iş parçacığına geçmeyi de kendisi söyler.
            if gone.contains(&owner) || ours && matches!(tr.as_str(), "Drop" | "Send" | "Sync") {
                closed.insert(at);
            } else if tr.is_empty() {
                for f in fns(i).filter(|f| !twins.contains(&f.block.span().byte_range().start)) {
                    if raw(&gone, f) && closed.insert(f.span().byte_range().start) {
                        gone.insert(f.sig.ident.to_string());
                    }
                }
            } else if fns(i).any(|f| !twins.contains(&f.block.span().byte_range().start) && !crate::uyum::off_in_rattle(&f.attrs) && raw(&gone, f))
                && closed.insert(at)
                && !ours
                && !owner.is_empty()
            {
                gone.insert(owner);
            }
        }
        if n == (closed.len(), gone.len()) {
            break;
        }
    }
    out.extend(closed.into_iter().map(|at| (at..at, format!("{}\n", off()))));
    Some((name, out))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SRC: &str = "enum Data<A: Array> { In(A), Heap(*mut A::Item) }
pub struct S<A: Array> { cap: usize, data: Data<A>, _m: PhantomData<A::Item> }
impl<A: Array> S<A> {
    fn inline_capacity() -> usize { A::size() }
    fn reserve_one_unchecked(&mut self) {}
    pub fn try_grow(&mut self, new_cap: usize) -> R { unsafe { raw() } }
    pub fn from_vec(mut vec: Vec<A::Item>) -> S<A> { unsafe { raw() } }
    pub fn into_vec(mut self) -> Vec<A::Item> { unsafe { raw() } }
    pub unsafe fn set_len(&mut self, n: usize) { self.cap = n; }
    pub fn odd(&mut self) { unsafe { self.set_len(0) } }
    pub fn is_empty(&self) -> bool { self.len() == 0 }
}
impl<A: Array> Deref for S<A> { type Target = [A::Item]; fn deref(&self) -> &[A::Item] { unsafe { raw() } } }
impl<A: Array> Drop for S<A> { fn drop(&mut self) { unsafe { raw() } } }
pub unsafe trait Array { type Item; fn size() -> usize; }
unsafe impl<T, const N: usize> Array for [T; N] { type Item = T; fn size() -> usize { N } }";

    #[test]
    fn items_live_in_a_vec() {
        let (name, edits) = vec_edits(SRC).unwrap();
        let t = apply(SRC, edits);
        syn::parse_file(&t).unwrap();
        assert_eq!(name, "S");
        assert!(t.contains("__r2r_items: alloc::vec::Vec<A::Item>") && t.contains("S { __r2r_items: vec, _m: PhantomData }"), "{t}");
        // Ham kod yalnız kanıtlı hedefte kapanır; ham olmayan yöntem aynen kalır.
        let off = off();
        for raw in ["pub unsafe fn set_len", "pub fn odd", "impl<A: Array> Drop", "enum Data"] {
            assert!(t.contains(&format!("{off}\n{raw}")), "{raw}: {t}");
        }
        assert!(!t.contains(&format!("{off}\npub fn is_empty")));
    }

    #[test]
    fn needs_both_ways_to_vec() {
        assert!(vec_edits(&SRC.replace("fn into_vec", "fn into_other")).is_none());
    }

    #[test]
    fn templates_fill_whole_words() {
        assert_eq!(fill("S { v: $0, M }.v.serve(Vec)", "Small", "_m: P", &["vec".into()]), "Small { __r2r_items: vec, _m: P }.__r2r_items.serve(Vec)");
    }
}
