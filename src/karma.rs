//! hashbrown'ın ham bellek tablosu: Rattle'da güvenli bir tablo (`sablon/karma_tablo.rs`). Üst katmanlar (`map`, `set`,
//! `table`, `raw_entry`) tabloya dar bir kapıdan dokunur; o noktalar burada sayılıdır ve kural her birini içeren en küçük
//! öğenin Rattle ikizini yazar. Rust'taki kod olduğu gibi kalır. İkizler düz Rust'ta da derlenir, böylece crate'in kendi
//! testleri `--features rattle` ile güvenli tablonun üstünde koşar.

use crate::aile::{OFF, twin, within};
use crate::dilim::Texts;
use crate::sargi::start_of;
use crate::soyut::{Edit, apply, each_crate};
use std::ops::Range;
use syn::spanned::Spanned;

const TABLE: &str = include_str!("sablon/karma_tablo.rs");

/// Rattle'da yerini `TABLE`'a bırakan modüller.
const GONE: [&str; 4] = ["control", "raw", "scopeguard", "util"];

/// (dosya, özgün metin, Rattle'daki metin, kaç yerde).
const SWAPS: &[(&str, &str, &str, usize)] = &[
    // ---- table.rs
    ("table.rs", "inner: RawIter<T>,\n    marker: PhantomData<&'a T>", "inner: RawIter<'a, T>,\n    marker: PhantomData<&'a T>", 1),
    ("table.rs", "inner: RawIter<T>,\n    marker: PhantomData<&'a mut T>", "inner: crate::raw::RawIterMut<'a, T>,\n    marker: PhantomData<&'a mut T>", 1),
    ("table.rs", "inner: RawIter<T>,\n    marker: PhantomData<&'a ()>", "inner: crate::raw::RawIterMut<'a, T>,\n    marker: PhantomData<&'a ()>", 1),
    ("table.rs", "inner: RawIterHash<T>,\n    marker: PhantomData<&'a T>", "inner: RawIterHash<'a, T>,\n    marker: PhantomData<&'a T>", 1),
    ("table.rs", "inner: RawIterHash<T>,\n    marker: PhantomData<&'a mut T>", "inner: crate::raw::RawIterHashMut<'a, T>,\n    marker: PhantomData<&'a mut T>", 1),
    ("table.rs", "inner: FullBucketsIndices,", "inner: FullBucketsIndices<'a>,", 1),
    ("table.rs", "inner: RawIterHashIndices,", "inner: RawIterHashIndices<'a>,", 1),
    ("table.rs", "NonNull::new_unchecked(bucket.as_ptr())", "NonNull::from(bucket.as_mut())", 2),
    (
        "table.rs",
        "for item in self.raw.iter() {\n                if !f(item.as_mut()) {\n                    self.raw.erase(item);\n                }\n            }",
        "self.raw.retain(|item| f(item));",
        1,
    ),
    ("table.rs", "iter: unsafe { self.raw.iter() }", "iter: self.raw.start()", 1),
    ("table.rs", "unsafe { self.raw.bucket(index).as_ref() }", "self.raw.at(&self.raw.bucket(index))", 1),
    ("table.rs", "unsafe { self.raw.bucket(index).as_mut() }", "let bucket = self.raw.bucket(index);\n        self.raw.at_mut(&bucket)", 1),
    ("table.rs", "unsafe { self.bucket.as_ref() }", "self.table.raw.at(&self.bucket)", 1),
    ("table.rs", "unsafe { self.bucket.as_mut() }", "self.table.raw.at_mut(&self.bucket)", 2),
    ("table.rs", " IterMut {\n            inner: unsafe { self.raw.iter() }", " IterMut {\n            inner: self.raw.iter_mut()", 1),
    ("table.rs", "UnsafeIter {\n            inner: unsafe { self.raw.iter() }", "UnsafeIter {\n            inner: self.raw.iter_mut()", 1),
    ("table.rs", "IterHashMut {\n            inner: unsafe { self.raw.iter_hash(hash) }", "IterHashMut {\n            inner: self.raw.iter_hash_mut(hash)", 1),
    (
        "table.rs",
        "pub fn iter(&self) -> Iter<'_, T> {\n        Iter {\n            inner: self.inner.clone(),",
        "pub fn iter(&self) -> Iter<'_, T> {\n        Iter {\n            inner: self.inner.iter(),",
        2,
    ),
    ("table.rs", ".entries(IterHash {\n                inner: self.inner.clone(),\n                marker: PhantomData,\n            })", ".entries(self.inner.iter())", 1),
    // ---- map.rs
    ("map.rs", "inner: RawIter<(K, V)>,\n    marker: PhantomData<(&'a K, &'a V)>", "inner: RawIter<'a, (K, V)>,\n    marker: PhantomData<(&'a K, &'a V)>", 1),
    (
        "map.rs",
        "inner: RawIter<(K, V)>,\n    // To ensure invariance with respect to V\n    marker: PhantomData<(&'a K, &'a mut V)>",
        "inner: crate::raw::RawIterMut<'a, (K, V)>,\n    marker: PhantomData<(&'a K, &'a mut V)>",
        1,
    ),
    ("map.rs", " IterMut {\n                inner: self.table.iter()", " IterMut {\n                inner: self.table.iter_mut()", 1),
    (
        "map.rs",
        "pub(super) fn iter(&self) -> Iter<'_, K, V> {\n        Iter {\n            inner: self.inner.clone(),",
        "pub(super) fn iter(&self) -> Iter<'_, K, V> {\n        Iter {\n            inner: self.inner.iter(),",
        1,
    ),
    (
        "map.rs",
        "for item in self.table.iter() {\n                let &mut (ref key, ref mut value) = item.as_mut();\n                if !f(key, value) {\n                    self.table.erase(item);\n                }\n            }",
        "self.table.retain(|&mut (ref key, ref mut value)| f(key, value));",
        1,
    ),
    ("map.rs", "iter: unsafe { self.table.iter() }", "iter: self.table.start()", 1),
    ("map.rs", "unsafe { &mut bucket.as_mut().1 }", "&mut self.table.at_mut(&bucket).1", 1),
    ("map.rs", "unsafe { bucket.as_mut() }", "self.table.at_mut(&bucket)", 1),
    ("map.rs", "self.elem.as_ref()", "self.table.table.at(&self.elem)", 2),
    ("map.rs", "self.elem.as_mut()", "self.table.table.at_mut(&self.elem)", 4),
    // ---- raw_entry.rs
    ("raw_entry.rs", "self.elem.as_ref()", "self.table.at(&self.elem)", 3),
    ("raw_entry.rs", "self.elem.as_mut()", "self.table.at_mut(&self.elem)", 6),
    // ---- set.rs
    ("set.rs", "iter: unsafe { self.map.table.iter() }", "iter: self.map.table.start()", 1),
];

/// `set.rs`: aynı değer hem aranıp hem konduğu için `UnsafeCell`'le yazılmış gövde.
const REPLACE: &str = "{\n        let old = self.map.remove_entry(&value).map(|(old, ())| old);\n        self.map.insert(value, ());\n        old\n    }";

/// Rattle'da bellek hep `Vec`'ten gelir; `Allocator` (dışarıdan adı yazılamayan) yalnız bir işarettir.
const ALLOC: &str = "mod inner {
    #[expect(clippy::missing_safety_doc)] // not exposed outside of this crate
    pub unsafe trait Allocator {}

    #[derive(Copy, Clone)]
    pub struct Global;

    unsafe impl Allocator for Global {}

    impl Default for Global {
        #[inline]
        fn default() -> Self {
            Global
        }
    }
}";

/// Rattle'da karşılığı olmayanı sınayan testler: panikten geri dönme (Rattle'da süreç biter) ve özel ayırıcı.
const TESTS: [&str; 3] = ["test_catch_panic_clone_from_when_len_is_equal", "test_catch_panic_clone_from_when_len_is_not_equal", "test_tiny_allocation_gets_rounded_to_page_size"];

pub(crate) fn run(root: &std::path::Path) -> Vec<String> {
    each_crate(root, |before: &Texts, lib, attempt| {
        if !before.iter().any(|(f, t)| f.ends_with("raw.rs") && t.contains("struct RawTableInner")) || done(&before[lib].1) {
            return None;
        }
        let Some(texts) = port(before, lib) else {
            return Some(Err("hashbrown'ın bu sürümü tanınmıyor: tabloya dokunan yerler beklenenden farklı"));
        };
        Some(if attempt(&texts) { Ok("ham bellek tablosu Rattle'da güvenli tabloyla değişti".into()) } else { Err("güvenli tabloya geçilemedi") })
    })
}

/// Tablosu değişmiş crate.
pub(crate) fn done(text: &str) -> bool {
    text.contains("ham bellek tablosunun güvenli karşılığı")
}

/// Dosyadaki, içinde değişiklik yapılabilecek öğeler: (nitelikler, span).
fn holders<'a>(items: &'a [syn::Item], out: &mut Vec<(&'a [syn::Attribute], proc_macro2::Span)>) {
    for i in items {
        match i {
            syn::Item::Impl(m) => {
                out.push((&m.attrs, m.span()));
                for x in &m.items {
                    if let syn::ImplItem::Fn(f) = x {
                        out.push((&f.attrs, f.span()));
                    }
                }
            }
            syn::Item::Struct(s) => out.push((&s.attrs, s.span())),
            syn::Item::Fn(f) => out.push((&f.attrs, f.span())),
            _ => {}
        }
    }
}

/// Testler dışında kalan metnin sonu.
fn code_end(f: &syn::File, text: &str) -> usize {
    f.items
        .iter()
        .find_map(|i| if let syn::Item::Mod(m) = i { m.attrs.iter().any(|a| crate::soyut::toks(a).contains("test")).then(|| start_of(&m.attrs, m.span())) } else { None })
        .unwrap_or(text.len())
}

fn port(before: &Texts, lib: usize) -> Option<Texts> {
    let mut texts = before.clone();
    for (k, (path, text)) in before.iter().enumerate() {
        let name = path.file_name()?.to_str()?;
        let top = path.parent() == before[lib].0.parent();
        if !top || (k != lib && name != "alloc.rs" && !SWAPS.iter().any(|s| s.0 == name)) {
            continue;
        }
        let f = syn::parse_file(text).ok()?;
        let mut out: Vec<Edit> = vec![];
        if k == lib {
            let mut gone = 0;
            for i in &f.items {
                if let syn::Item::Mod(m) = i
                    && m.content.is_none()
                    && GONE.iter().any(|g| m.ident == g)
                {
                    let at = start_of(&m.attrs, m.span());
                    out.push((at..at, format!("{OFF}\n")));
                    gone += 1;
                }
            }
            if gone != GONE.len() {
                return None;
            }
            out.push((text.len()..text.len(), format!("\n{TABLE}")));
        } else if name == "alloc.rs" {
            allocator(&f, text, &mut out)?;
        } else {
            swaps(name, &f, text, &mut out)?;
        }
        texts[k].1 = apply(text, out);
    }
    Some(texts)
}

/// Kararlı Rust'ın, dışarıdan ayırıcı istemeyen `inner` modülü.
fn allocator(f: &syn::File, text: &str, out: &mut Vec<Edit>) -> Option<()> {
    let m = f.items.iter().find_map(|i| if let syn::Item::Mod(m) = i { m.attrs.iter().any(|a| crate::soyut::toks(a).contains("not (any (")).then_some(m) } else { None })?;
    let at = start_of(&m.attrs, m.span());
    let attrs = &text[at..m.span().byte_range().start + text[m.span().byte_range()].find("mod ")?];
    out.push((at..at, format!("{OFF}\n")));
    let end = m.span().byte_range().end;
    out.push((end..end, format!("\n\n{}\n{attrs}{ALLOC}", crate::aile::ON)));
    // `do_alloc` yalnız ham tabloda kullanılır.
    for i in &f.items {
        let syn::Item::Use(u) = i else { continue };
        if crate::soyut::toks(u).contains("AllocError") {
            // Yalnız özgün tablonun testleri kullanır.
            let at = start_of(&u.attrs, u.span());
            out.push((at..at, format!("{OFF}\n")));
        }
        if crate::soyut::toks(u).contains("do_alloc") {
            let r = start_of(&u.attrs, u.span())..u.span().byte_range().end;
            twin(text, &u.attrs, u.span(), text[r].replace(", do_alloc", ""), out);
        }
    }
    Some(())
}

fn swaps(name: &str, f: &syn::File, text: &str, out: &mut Vec<Edit>) -> Option<()> {
    let end = code_end(f, text);
    let mut all: Vec<(Range<usize>, String)> = vec![];
    for (_, old, new, count) in SWAPS.iter().filter(|s| s.0 == name) {
        let found: Vec<usize> = text[..end].match_indices(old).map(|x| x.0).filter(|i| !text[..*i].rsplit('\n').next().is_some_and(|l| l.trim_start().starts_with("//"))).collect();
        if found.len() != *count {
            crate::sargi::trace(&format!("r2r_karma_{name}_{}_{count}", found.len()), std::path::Path::new(""), &vec![("eski".into(), (*old).to_string())]);
            return None;
        }
        all.extend(found.into_iter().map(|i| (i..i + old.len(), (*new).to_string())));
    }
    let mut own = vec![];
    holders(&f.items, &mut own);
    if name == "set.rs" {
        let body = f.items.iter().find_map(|i| {
            let syn::Item::Impl(m) = i else { return None };
            m.items.iter().find_map(|x| if let syn::ImplItem::Fn(g) = x { (g.sig.ident == "replace").then_some(&g.block) } else { None })
        })?;
        all.push((body.span().byte_range(), REPLACE.into()));
    }
    // Elle verilen `Send`/`Sync`: güvenli tabloda alanlardan kendiliğinden gelir.
    for i in &f.items {
        if let syn::Item::Impl(m) = i
            && m.unsafety.is_some()
            && m.span().byte_range().start < end
        {
            let at = start_of(&m.attrs, m.span());
            out.push((at..at, format!("{OFF}\n")));
        }
    }
    let mut tests = vec![];
    crate::dilim::items_deep(&f.items, &mut tests);
    for t in tests {
        if let syn::Item::Fn(t) = t
            && TESTS.iter().any(|n| t.sig.ident == n)
        {
            let at = start_of(&t.attrs, t.span());
            out.push((at..at, format!("{OFF}\n")));
        }
    }
    own.sort_by_key(|(a, s)| s.byte_range().end - start_of(a, *s));
    let mut by: Vec<Vec<Edit>> = vec![vec![]; own.len()];
    for (r, new) in all {
        let k = own.iter().position(|(a, s)| start_of(a, *s) <= r.start && r.end <= s.byte_range().end)?;
        by[k].push((r, new));
    }
    for ((attrs, span), e) in own.iter().zip(by) {
        if !e.is_empty() {
            let whole = start_of(attrs, *span)..span.byte_range().end;
            twin(text, attrs, *span, within(text, whole, e), out);
        }
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sablon_unsafe_siz() {
        syn::parse_file(TABLE).expect("ayrışır");
        assert!(!TABLE.contains("unsafe") && !TABLE.contains("*mut") && !TABLE.contains("*const"));
        assert!(done(TABLE));
    }

    #[test]
    fn dokunma_noktalari() {
        let set = "pub struct Set;
unsafe impl Send for Set {}
impl Set {
    /// Değiştirir.
    pub fn replace(&mut self, value: T) -> Option<T> {
        eski(value)
    }
    pub fn cek(&mut self) -> X {
        X { iter: unsafe { self.map.table.iter() }, n: 1 }
    }
    fn kalan(&self) {}
}
#[cfg(test)]
mod t {
    // iter: unsafe { self.map.table.iter() }
}
";
        let f = syn::parse_file(set).unwrap();
        let mut out = vec![];
        swaps("set.rs", &f, set, &mut out).expect("tanınır");
        let t = apply(set, out);
        syn::parse_file(&t).unwrap_or_else(|e| panic!("{e}\n{t}"));
        assert!(t.contains("#[cfg(not(feature = \"rattle\"))]\nunsafe impl Send"), "{t}");
        assert!(t.contains("X { iter: self.map.table.start(), n: 1 }") && t.contains("eski(value)") && t.contains("self.map.remove_entry(&value)"), "{t}");
        assert_eq!(t.matches("fn kalan").count(), 1);
        // Beklenen sayıda değilse sürüm başkadır: dokunulmaz.
        let iki = set.replace("n: 1", "n: Y { iter: unsafe { self.map.table.iter() } }");
        assert!(swaps("set.rs", &syn::parse_file(&iki).unwrap(), &iki, &mut vec![]).is_none());
    }
}
