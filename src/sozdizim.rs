//! syn'in ham göstericileri, kanıtlı hedefte güvenli eşleriyle:
//! - `Cursor`, simge dizisinde ham göstericiyle gezer. İkizi aynı kaynaktan üretilir: gösterici yerine "dilim ve sıra";
//! - tek karakterlik simgelerin (`Token![+]`) `spans: [Span; 1]` alanını `span` adıyla gösteren `Deref`'i düzeni
//!   varsayar: orada kapalıdır, crate'in kendi kullanımları `spans[0]` olur.

use crate::dilim::{Texts, write_all};
use crate::sargi::{Fix, follow_with, named, start_of};
use crate::soyut::{Edit, PROOF_FEATURE, apply, each_crate, proof_feature};
use std::path::Path;
use syn::spanned::Spanned;

pub(crate) fn run(root: &Path) -> Vec<String> {
    let mut out = each_crate(root, |before: &Texts, li, attempt| {
        let (_, buffer) = before.iter().find(|(f, _)| f.ends_with("src/buffer.rs"))?;
        let twin = cursor_twin(buffer)?;
        let mut texts = before.clone();
        let edits = module_edits(&texts[li].1, "buffer", &twin);
        if edits.is_empty() {
            return None;
        }
        texts[li].1 = apply(&texts[li].1, edits);
        proof_feature(before, li)?;
        Some(if attempt(&texts) {
            Ok("simge dizisinde gezen `Cursor` kanıtlı hedefte ham gösterici değil, dilim ve sıra".into())
        } else {
            Err("`Cursor`'ın kanıtlı ikizi")
        })
    });
    out.extend(each_crate(root, |before: &Texts, li, attempt| {
        let at = before.iter().position(|(f, t)| f.ends_with("src/token.rs") && DEREFS.iter().all(|d| t.contains(d)) && t.contains("macro_rules! impl_deref_if_len_is_1"))?;
        let mut texts = before.clone();
        for d in DEREFS {
            texts[at].1 = texts[at].1.replacen(d, &format!("#[cfg(not(feature = \"{PROOF_FEATURE}\"))]\n        {d}"), 1);
        }
        if before[at].1.contains(&format!("#[cfg(not(feature = \"{PROOF_FEATURE}\"))]\n        {}", DEREFS[0])) {
            return None;
        }
        proof_feature(before, li)?;
        // Crate'in kendi `x.span`'ları: yerlerini rustc söyler, `x.spans[0]` her derlemede aynı değerdir.
        write_all(&texts);
        let dir = before[li].0.parent()?.parent()?;
        follow_with(dir, &crate::port::proof_args(dir), &|m| first_span(dir, m));
        for (f, t) in &mut texts {
            *t = std::fs::read_to_string(f).ok()?;
        }
        Some(if attempt(&texts) {
            Ok("tek karakterlik simgelerin `span` kısayolu (`Deref`) kanıtlı hedefte kapalı; `spans[0]` duruyor".into())
        } else {
            Err("tek karakterlik simgelerin `Deref`'i kapatılamadı")
        })
    }));
    out
}

fn first_span(dir: &Path, m: &serde_json::Value) -> Option<Fix> {
    if m["code"]["code"] != "E0609" || !m["message"].as_str()?.starts_with("no field `span` on type `") {
        return None;
    }
    let s = m["spans"].as_array()?.iter().find(|s| s["is_primary"] == true)?;
    let file = named(dir, s["file_name"].as_str()?)?;
    let (a, b) = (s["byte_start"].as_u64()? as usize, s["byte_end"].as_u64()? as usize);
    (std::fs::read_to_string(&file).ok()?.get(a..b)? == "span").then(|| (file, (a, b), "spans[0]".into()))
}

const DEREFS: [&str; 2] = [
    "impl Deref for $name {\n            type Target = WithSpan;",
    "impl DerefMut for $name {\n            fn deref_mut(&mut self) -> &mut Self::Target {\n                unsafe { &mut *(self as *mut Self).cast::<WithSpan>() }",
];

/// `(aranan, yerine)`; hepsi bulunmalı, sonunda ham gösterici kalmamalı.
const SWAPS: [(&str, &str); 14] = [
    ("let ptr = self.entries.as_ptr();", "let ptr = Yer { all: &self.entries, at: 0 };"),
    ("fn start_of_buffer(cursor: Cursor) -> *const Entry", "fn start_of_buffer<'a>(cursor: Cursor<'a>) -> Yer<'a>"),
    ("ptr: *const Entry,\n    scope: *const Entry,\n    marker", "ptr: Yer<'a>,\n    scope: Yer<'a>,\n    marker"),
    ("unsafe fn create(mut ptr: *const Entry, scope: *const Entry)", "fn create(mut ptr: Yer<'a>, scope: Yer<'a>)"),
    ("unsafe fn bump_ignore_group", "fn bump_ignore_group"),
    ("&*self.ptr.add(1)", "self.ptr.add(1).get()"),
    ("&*self.scope.offset(*offset)", "self.scope.offset(*offset).get()"),
    ("&*self.scope }", "self.scope.get() }"),
    ("&*cursor.scope", "cursor.scope.get()"),
    ("&*self.ptr }", "self.ptr.get() }"),
    ("&*ptr }", "ptr.get() }"),
    ("ptr::eq(", "Yer::same("),
    ("start_of_buffer(self) < self.ptr", "start_of_buffer(self).at < self.ptr.at"),
    ("a.ptr.cmp(&b.ptr)", "a.ptr.at.cmp(&b.ptr.at)"),
];

const YER: &str = "/// Dizi ve içindeki sıra. Boş dizi, tek öğesi son işareti olan dizi gibidir.
    #[derive(Clone, Copy)]
    struct Yer<'a> {
        all: &'a [Entry],
        at: usize,
    }

    impl<'a> Yer<'a> {
        fn get(self) -> &'a Entry {
            const END: &Entry = &Entry::End(0, 0);
            if self.all.is_empty() { END } else { &self.all[self.at] }
        }

        fn add(self, n: usize) -> Self {
            Yer { all: self.all, at: self.at + n }
        }

        fn sub(self, n: usize) -> Self {
            Yer { all: self.all, at: self.at - n }
        }

        fn offset(self, n: isize) -> Self {
            Yer { all: self.all, at: self.at.wrapping_add_signed(n) }
        }

        fn same(a: Self, b: Self) -> bool {
            a.at == b.at && (a.all.is_empty() && b.all.is_empty() || a.all.as_ptr() == b.all.as_ptr())
        }
    }
";

fn cursor_twin(buffer: &str) -> Option<String> {
    // Belge satırları ikizde gereksiz; içlerindeki örnekler aranan parçaları da karıştırmasın.
    let mut t: String = buffer.lines().filter(|l| !l.trim_start().starts_with("//")).map(|l| format!("{l}\n")).collect();
    let empty = t.find("struct UnsafeSyncEntry(Entry);")?;
    let end = empty + t[empty..].find("marker: PhantomData,")?;
    if !t[empty..end].contains("Entry::End(0, 0)") {
        return None;
    }
    t.replace_range(empty..end, "let ptr = Yer { all: &[], at: 0 };\n        Cursor {\n            ptr,\n            scope: ptr,\n            ");
    for (from, to) in SWAPS {
        if !t.contains(from) {
            return None;
        }
        t = t.replace(from, to);
    }
    t = t.replace("unsafe {", "{").replace("use core::ptr;\n", "");
    if t.contains("unsafe") || t.contains("*const") || t.contains("&*") {
        return None;
    }
    let at = t.find("pub struct TokenBuffer")?;
    let at = t[..at].rfind("\n\n").map_or(at, |i| i + 2);
    t.insert_str(at, &format!("{YER}\n"));
    syn::parse_file(&t).is_ok().then_some(t)
}

/// `mod ad;` kanıtlı hedefte yerini satır içi ikize bırakır.
fn module_edits(text: &str, name: &str, twin: &str) -> Vec<Edit> {
    let Ok(ast) = syn::parse_file(text) else { return vec![] };
    let decls: Vec<_> = ast.items.iter().filter_map(|i| if let syn::Item::Mod(m) = i { Some(m) } else { None }).filter(|m| m.ident == name).collect();
    let [m] = decls[..] else { return vec![] };
    if m.content.is_some() {
        return vec![];
    }
    let (at, end) = (start_of(&m.attrs, m.span()), m.span().byte_range().end);
    let attrs: String = m.attrs.iter().filter(|a| a.path().is_ident("cfg") || a.path().is_ident("cfg_attr")).map(|a| format!("{}\n", &text[a.span().byte_range()])).collect();
    let vis = &text[m.vis.span().byte_range()];
    vec![
        (at..at, format!("#[cfg(not(feature = \"{PROOF_FEATURE}\"))]\n")),
        (end..end, format!("\n{attrs}#[cfg(feature = \"{PROOF_FEATURE}\")]\n#[allow(missing_docs, unused_braces)]\n{vis} mod {name} {{\n{twin}}}")),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    const BUFFER: &str = r#"use core::ptr;
pub struct TokenBuffer { entries: Box<[Entry]> }
impl TokenBuffer {
    pub fn begin(&self) -> Cursor {
        let ptr = self.entries.as_ptr();
        unsafe { Cursor::create(ptr, ptr.add(self.entries.len() - 1)) }
    }
}
pub struct Cursor<'a> {
    ptr: *const Entry,
    scope: *const Entry,
    marker: PhantomData<&'a Entry>,
}
impl<'a> Cursor<'a> {
    pub fn empty() -> Self {
        struct UnsafeSyncEntry(Entry);
        unsafe impl Sync for UnsafeSyncEntry {}
        static EMPTY_ENTRY: UnsafeSyncEntry = UnsafeSyncEntry(Entry::End(0, 0));
        Cursor { ptr: &EMPTY_ENTRY.0, scope: &EMPTY_ENTRY.0, marker: PhantomData, }
    }
    unsafe fn create(mut ptr: *const Entry, scope: *const Entry) -> Self {
        while let Entry::End(..) = unsafe { &*ptr } { if ptr::eq(ptr, scope) { break; } ptr = unsafe { ptr.add(1) }; }
        Cursor { ptr, scope, marker: PhantomData }
    }
    fn entry(self) -> &'a Entry { unsafe { &*self.ptr } }
    unsafe fn bump_ignore_group(self) -> Cursor<'a> { unsafe { Cursor::create(self.ptr.add(1), self.scope) } }
    fn next(self) -> bool { match unsafe { &*self.ptr.add(1) } { Entry::Ident(_) => true, _ => start_of_buffer(self) < self.ptr } }
    fn close(self) -> bool { match unsafe { &*self.scope } { Entry::End(_, offset) => matches!(unsafe { &*self.scope.offset(*offset) }, Entry::Ident(_)), _ => false } }
}
fn start_of_buffer(cursor: Cursor) -> *const Entry {
    unsafe { match &*cursor.scope { Entry::End(offset, _) => cursor.scope.offset(*offset), _ => unreachable!() } }
}
fn cmp(a: Cursor, b: Cursor) -> Ordering { a.ptr.cmp(&b.ptr) }
"#;

    #[test]
    fn the_cursor_twin_has_no_raw_pointers() {
        let t = cursor_twin(BUFFER).unwrap();
        assert!(!t.contains("unsafe") && !t.contains("*const") && t.contains("a.ptr.at.cmp(&b.ptr.at)"), "{t}");
        // Tanınmayan bir gösterici kullanımı varsa ikiz üretilmez.
        assert!(cursor_twin(&BUFFER.replace("fn cmp(", "fn raw(p: *const Entry) -> bool { unsafe { matches!(&*p, Entry::Ident(_)) } }\nfn cmp(")).is_none());
        assert!(cursor_twin(&BUFFER.replace("a.ptr.cmp(&b.ptr)", "x")).is_none());
    }
}
