//! Gövde denetiminde çıkan kalıplar (ölçüm 9: smallvec, itertools, regex-automata, regex, url).
//! Rattle'da tip parametresi ve ilişkili tip `str`/`[T]` olamaz, `*mut [T]` yoktur; buradaki kuralların çoğu bundan.

use crate::dilim::{Texts, items_deep};
use crate::esit::each_edit;
use crate::sargi::start_of;
use crate::soyut::{Edit, apply, each_crate, toks};
use crate::uyum::off_in_rattle;
use std::path::PathBuf;
use syn::spanned::Spanned;
use syn::visit::{self, Visit};

type Attempt<'a> = &'a dyn Fn(&Texts) -> bool;
type Outcome = Option<Result<String, &'static str>>;

pub(crate) fn run(root: &std::path::Path) -> Vec<String> {
    let mut out = vec![];
    let mut rule = |find: fn(&str) -> Vec<Edit>, what: &'static str| {
        out.extend(each_crate(root, |b, _, a| each_edit(b, a, find, what)));
    };
    rule(default_hashers, "sözlüğün karma kurucusu dönüş tipinden (`Default::default()`)");
    rule(empty_mut_slices, "boş değişir dilim `Default::default()` ile");
    rule(routed_items, "`Self: Iterator<Item = ..>` isteyen yöntemde alıcı `map`'ten geçirildi (öğe tipi tek yoldan bulunur)");
    rule(chosen_by_target, "dilimin hedef tipe genel impl'i Rattle'da `&[T]` için");
    rule(same_aliases, "Rattle'da aynı tipe iki kez düşen impl orada kapalı");
    rule(named_borrows, "testte hangi `Borrow` olduğu açık yazıldı");
    rule(shared_text_args, "`Arc<str>` başvurusu `AsRef` ile açık verildi");
    rule(shared_slice_args, "`Arc<[T]>` başvurusu `AsRef` ile açık verildi");
    rule(simd_probes, "testteki işlemci sorusu Rattle'da `false` (vektörlü yol orada kapalı)");
    rule(promoted_consts, "adlı sabitlerden kurulan kalıcı dizi `const { .. }` ile");
    // Kimlik tiplerini tanımlayan crate'in kendisini `gercek::indexed_by_ids` çevirdi.
    let foreign = |b: &Texts| !b.iter().any(|(_, t)| t.contains("fn as_usize("));
    out.extend(each_crate(root, |b, _, a| foreign(b).then(|| each_edit(b, a, foreign_ids, "`PatternID` türü kimlikle dizinleme `as_usize()` ile")).flatten()));
    out.extend(each_crate(root, |b, _, a| foreign(b).then(|| each_edit(b, a, foreign_spans, "`Span` ile dizinleme `range()` ile")).flatten()));
    out.extend(each_crate(root, slices_dropped));
    out.extend(each_crate(root, borrowed_params));
    out.extend(each_crate(root, unsized_outputs));
    out.extend(each_crate(root, forwarded_ranges));
    out
}

fn parse(text: &str) -> Option<syn::File> {
    syn::parse_file(text).ok()
}

/// Boşluklu sözcük metninde bir adı değiştirir.
fn swap_word(s: &str, name: &str, new: &str) -> String {
    let word = |c: char| c.is_alphanumeric() || c == '_' || c == '\'';
    s.match_indices(name)
        .filter(|(i, _)| !s[..*i].ends_with(word) && !s[i + name.len()..].starts_with(word))
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .fold(s.to_string(), |mut t, (i, _)| {
            t.replace_range(i..i + name.len(), new);
            t
        })
}

fn dir_of(before: &Texts) -> Option<PathBuf> {
    before[0].0.ancestors().find(|p| p.join("Cargo.toml").exists()).map(PathBuf::from)
}

fn need_feature(before: &Texts) {
    if let Some(d) = dir_of(before) {
        crate::kapat::ensure_rattle_feature(&d.join("Cargo.toml"));
    }
}

/// Kapalı öğelere girmeyen, çağrıları gösteren gezgin.
struct Calls<'a, F>(&'a str, F, Vec<Edit>);
impl<'ast, F: FnMut(&'ast syn::ExprCall, &str) -> Option<Edit>> Visit<'ast> for Calls<'_, F> {
    fn visit_expr_call(&mut self, c: &'ast syn::ExprCall) {
        match (self.1)(c, self.0) {
            Some(e) => self.2.push(e),
            None => visit::visit_expr_call(self, c),
        }
    }
    fn visit_item_fn(&mut self, f: &'ast syn::ItemFn) {
        if !off_in_rattle(&f.attrs) {
            visit::visit_item_fn(self, f);
        }
    }
    fn visit_impl_item_fn(&mut self, f: &'ast syn::ImplItemFn) {
        if !off_in_rattle(&f.attrs) {
            visit::visit_impl_item_fn(self, f);
        }
    }
}

/// `fn into_group_map(..) -> HashMap<K, V> { f(self, RandomState::new()) }` (itertools): Rattle'ın `HashMap`'inin hazır
/// karma kurucusu başka bir tip. Dönüş tipi üçüncü parametreyi yazmıyorsa değer oradan bulunur; Rust'ta aynı `RandomState`.
fn default_hashers(text: &str) -> Vec<Edit> {
    if !text.contains("RandomState::new()") {
        return vec![];
    }
    fn plain_map(t: &syn::ReturnType) -> bool {
        struct Has(bool);
        impl<'ast> Visit<'ast> for Has {
            fn visit_path_segment(&mut self, s: &'ast syn::PathSegment) {
                if let syn::PathArguments::AngleBracketed(a) = &s.arguments {
                    self.0 |= (s.ident == "HashMap" && a.args.len() == 2) || (s.ident == "HashSet" && a.args.len() == 1);
                }
                visit::visit_path_segment(self, s);
            }
        }
        let mut h = Has(false);
        h.visit_return_type(t);
        h.0
    }
    struct V<'a>(&'a str, Vec<Edit>);
    impl V<'_> {
        fn body(&mut self, sig: &syn::Signature, b: &syn::Block) {
            if plain_map(&sig.output) {
                let mut c = Calls(self.0, |c: &syn::ExprCall, _: &str| toks(c).ends_with("RandomState :: new ()").then(|| (c.span().byte_range(), "Default::default()".into())), vec![]);
                c.visit_block(b);
                self.1.extend(c.2);
            }
        }
    }
    impl<'ast> Visit<'ast> for V<'_> {
        fn visit_item_fn(&mut self, f: &'ast syn::ItemFn) {
            self.body(&f.sig, &f.block);
        }
        fn visit_impl_item_fn(&mut self, f: &'ast syn::ImplItemFn) {
            self.body(&f.sig, &f.block);
        }
        fn visit_trait_item_fn(&mut self, f: &'ast syn::TraitItemFn) {
            if let Some(b) = &f.default {
                self.body(&f.sig, b);
            }
        }
    }
    let Some(ast) = parse(text) else { return vec![] };
    let mut v = V(text, vec![]);
    v.visit_file(&ast);
    v.1
}

/// `(&mut [][..], state)` (regex-automata): rustc boş diziyi sonsuz ömürlü sayar, Rattle saymaz. `Default` ikisinde de boş dilim.
fn empty_mut_slices(text: &str) -> Vec<Edit> {
    text.match_indices("&mut [][..]").map(|(i, m)| (i..i + m.len(), "Default::default()".into())).collect()
}

/// `assert_eq!(a.borrow(), [1, 2])` (smallvec'in testleri): `Borrow<[T]>` ile `Borrow<Self>` arasından Rattle seçemiyor.
fn named_borrows(text: &str) -> Vec<Edit> {
    if !text.contains("borrow::Borrow") {
        return vec![];
    }
    let Some(ast) = parse(text) else { return vec![] };
    let mut items = vec![];
    items_deep(&ast.items, &mut items);
    let mut out = vec![];
    for i in items {
        let syn::Item::Fn(f) = i else { continue };
        if !f.attrs.iter().any(|a| a.path().is_ident("test")) || off_in_rattle(&f.attrs) {
            continue;
        }
        let r = f.block.span().byte_range();
        let body = &text[r.clone()];
        for (tr, name, by) in [("Borrow", "borrow", "&"), ("BorrowMut", "borrow_mut", "&mut ")] {
            if !body.contains(&format!("borrow::{tr};")) {
                continue;
            }
            let call = format!(".{name}()");
            for (at, _) in body.match_indices(&call) {
                let from = body[..at].rfind(|c: char| !(c.is_alphanumeric() || c == '_')).map_or(0, |p| p + 1);
                if from < at && !body[..from].ends_with('.') {
                    out.push((r.start + from..r.start + at + call.len(), format!("{tr}::<[_]>::{name}({by}{})", &body[from..at])));
                }
            }
        }
    }
    out
}

/// `trait Itertools: Iterator { fn partition_result<..>(self) where Self: Iterator<Item = Result<T, E>> { self.partition_map(|r| ..) } }`:
/// Rattle `Self::Item`'ı hem üst trait'ten hem sınırdan bulup ikisini birleştiremiyor. Araya giren `map` tek tip bırakır.
fn routed_items(text: &str) -> Vec<Edit> {
    if !text.contains("Self: Iterator<Item") {
        return vec![];
    }
    let Some(ast) = parse(text) else { return vec![] };
    let mut items = vec![];
    items_deep(&ast.items, &mut items);
    let mut out = vec![];
    for i in items {
        let syn::Item::Trait(t) = i else { continue };
        if !t.supertraits.iter().any(|b| toks(b) == "Iterator") {
            continue;
        }
        let fns: Vec<&syn::TraitItemFn> = t.items.iter().filter_map(|x| if let syn::TraitItem::Fn(f) = x { Some(f) } else { None }).collect();
        let by_item: Vec<String> = fns.iter().filter(|f| toks(&f.sig.generics.where_clause).contains("FnMut (Self :: Item)")).map(|f| f.sig.ident.to_string()).collect();
        for f in &fns {
            let Some(b) = &f.default else { continue };
            if off_in_rattle(&f.attrs) || !toks(&f.sig.generics.where_clause).contains("Self : Iterator < Item =") {
                continue;
            }
            struct V<'a>(&'a [String], Vec<Edit>);
            impl<'ast> Visit<'ast> for V<'_> {
                fn visit_expr_method_call(&mut self, m: &'ast syn::ExprMethodCall) {
                    if toks(&m.receiver) == "self" && self.0.contains(&m.method.to_string()) && m.args.iter().any(|a| matches!(a, syn::Expr::Closure(_))) {
                        self.1.push((m.receiver.span().byte_range(), "Iterator::map(self, |r2r_oge| r2r_oge)".into()));
                    }
                    visit::visit_expr_method_call(self, m);
                }
            }
            let mut v = V(&by_item, vec![]);
            v.visit_block(b);
            out.extend(v.1);
        }
    }
    out
}

/// `impl<A: Array> ToSmallVec<A> for [A::Item]` (smallvec): Rattle'da dilimin impl'i yalnız öğe tipine genel olabilir.
/// Hedef tip yalnız trait'in argümanındaysa impl orada `&[T]` için yazılır; `x.to_smallvec()` çağrıları aynı kalır.
fn chosen_by_target(text: &str) -> Vec<Edit> {
    let Some(ast) = parse(text) else { return vec![] };
    let mut items = vec![];
    items_deep(&ast.items, &mut items);
    let mut out = vec![];
    for i in items {
        let syn::Item::Impl(im) = i else { continue };
        let (Some((None, tr, _)), syn::Type::Slice(s)) = (&im.trait_, &*im.self_ty) else { continue };
        if off_in_rattle(&im.attrs) {
            continue;
        }
        let elem = toks(&s.elem);
        let args = tr.segments.last().map(|s| toks(&s.arguments)).unwrap_or_default();
        // Öğe tipinin doğrudan belirlediği parametre `T`'nin kendisidir; `A::Item` belirlemez.
        let free = im.generics.type_params().any(|p| {
            let n = p.ident.to_string();
            elem != n && swap_word(&args, &n, "") != args
        });
        if !free || im.items.iter().any(|x| matches!(x, syn::ImplItem::Fn(f) if !matches!(f.sig.inputs.first(), Some(syn::FnArg::Receiver(r)) if r.reference.is_some() && r.mutability.is_none()))) {
            continue;
        }
        let mut twin = im.clone();
        twin.attrs.clear();
        twin.generics.params.insert(0, syn::parse_quote!('__r2r));
        let st = &im.self_ty;
        *twin.self_ty = syn::parse_quote!(&'__r2r #st);
        let r = start_of(&im.attrs, im.span())..im.span().byte_range().end;
        out.push((r.clone(), format!("#[cfg(not(feature = \"rattle\"))]\n{}\n\n#[cfg(feature = \"rattle\")]\n{}", &text[r], toks(&twin))));
    }
    out
}

/// `peeking_next_by_clone! { ['a, T] ::std::option::Iter<'a, T> }` ile aynısı `std::result::Iter` için (itertools):
/// Rust'ta ayrı olan bu tipler Rattle'da tek tipin takma adlarıdır; ikinci impl orada kapanır.
fn same_aliases(text: &str) -> Vec<Edit> {
    const SAME: [(&str, &str); 3] = [("option :: Iter <", "result :: Iter <"), ("slice :: Iter <", "binary_heap :: Iter <"), ("hash_map :: Keys <", "hash_set :: Iter <")];
    let Some(ast) = parse(text) else { return vec![] };
    let mut items = vec![];
    items_deep(&ast.items, &mut items);
    // (trait ya da makro, tip, başlangıç)
    let all: Vec<(String, String, usize)> = items
        .iter()
        .filter_map(|i| match i {
            syn::Item::Macro(m) if m.ident.is_none() && !off_in_rattle(&m.attrs) => Some((toks(&m.mac.path), toks(&m.mac.tokens), start_of(&m.attrs, m.span()))),
            syn::Item::Impl(m) if !off_in_rattle(&m.attrs) => Some((toks(&m.trait_.as_ref()?.1), toks(&m.self_ty), start_of(&m.attrs, m.span()))),
            _ => None,
        })
        .collect();
    let mut out = vec![];
    for (tr, ty, at) in &all {
        if SAME.iter().any(|(a, b)| ty.contains(b) && all.iter().any(|(t2, y2, _)| t2 == tr && y2.contains(a))) {
            out.push((*at..*at, "#[cfg(not(feature = \"rattle\"))] // rattle-tr: Rattle'da yukarıdaki tiplerden birinin takma adı\n".into()));
        }
    }
    out
}

/// `let pattern = Arc::from(..); .. .build(&pattern)` (regex): Rattle `&Arc<str>`'yi `&str`'ye kendiliğinden çevirmiyor.
fn shared_args(text: &str, by: &str) -> Vec<Edit> {
    if !text.contains("Arc::from(") && !text.contains("Rc::from(") {
        return vec![];
    }
    struct V<'a>(Vec<String>, &'a str, Vec<Edit>);
    impl<'ast> Visit<'ast> for V<'_> {
        fn visit_block(&mut self, b: &'ast syn::Block) {
            let n = self.0.len();
            for s in &b.stmts {
                if let syn::Stmt::Local(l) = s
                    && let (syn::Pat::Ident(p), Some(i)) = (&l.pat, &l.init)
                    && matches!(&*i.expr, syn::Expr::Call(c) if ["Arc :: from", "Rc :: from"].contains(&toks(&c.func).as_str()))
                {
                    self.0.push(p.ident.to_string());
                }
            }
            visit::visit_block(self, b);
            self.0.truncate(n);
        }
        fn visit_expr_method_call(&mut self, m: &'ast syn::ExprMethodCall) {
            for a in &m.args {
                if let syn::Expr::Reference(r) = a
                    && r.mutability.is_none()
                    && self.0.contains(&toks(&r.expr))
                {
                    self.2.push((a.span().byte_range(), format!("AsRef::<{}>::as_ref(&{})", self.1, toks(&r.expr))));
                }
            }
            visit::visit_expr_method_call(self, m);
        }
    }
    let Some(ast) = parse(text) else { return vec![] };
    let mut v = V(vec![], by, vec![]);
    v.visit_file(&ast);
    v.2
}
fn shared_text_args(text: &str) -> Vec<Edit> {
    shared_args(text, "str")
}
fn shared_slice_args(text: &str) -> Vec<Edit> {
    shared_args(text, "[_]")
}

/// `matches[pid] = true`, `&self.haystack[span]` (regex): `regex-automata`'nın `PatternID` ve `Span` için yazdığı dilim
/// impl'leri Rattle'da yok (dilime yalnız kitaplık impl yazabilir). Yöntemi olmayan dizinde ekleme derlenmez, dokunulmaz.
fn foreign_index(text: &str, call: &str) -> Vec<Edit> {
    if !text.contains("regex_automata::") && !text.contains("aho_corasick::") {
        return vec![];
    }
    struct V<'a>(&'a str, Vec<Edit>);
    impl<'ast> Visit<'ast> for V<'_> {
        fn visit_expr_index(&mut self, e: &'ast syn::ExprIndex) {
            if matches!(&*e.index, syn::Expr::Path(p) if p.path.get_ident().is_some()) {
                let end = e.index.span().byte_range().end;
                self.1.push((end..end, self.0.into()));
            }
            visit::visit_expr_index(self, e);
        }
    }
    let Some(ast) = parse(text) else { return vec![] };
    let mut v = V(call, vec![]);
    v.visit_file(&ast);
    v.1
}
fn foreign_ids(text: &str) -> Vec<Edit> {
    foreign_index(text, ".as_usize()")
}
fn foreign_spans(text: &str) -> Vec<Edit> {
    foreign_index(text, ".range()")
}

/// `cfg!(any(target_arch = "x86_64", target_arch = "aarch64"))` (aho-corasick ve regex-automata'nın testleri): "burada
/// vektörlü arama olmalı" demek. Rattle biçiminde o arama kapalı; testler vektörsüz makinedeki yolu izler.
fn simd_probes(text: &str) -> Vec<Edit> {
    let from = if text.contains("mod tests {") { text.find("mod tests {").unwrap_or(0) } else if text.contains("#[test]") { 0 } else { return vec![] };
    text.match_indices("cfg!(")
        .filter(|(i, _)| *i >= from)
        .filter_map(|(i, _)| {
            let open = i + 4;
            let mut depth = 0;
            let close = text[open..].char_indices().find_map(|(j, c)| {
                match c {
                    '(' => depth += 1,
                    ')' => depth -= 1,
                    _ => {}
                }
                (depth == 0).then_some(open + j)
            })?;
            let inner = &text[open + 1..close];
            let only = inner.contains("target_arch = \"x86_64\"") && inner.contains("target_arch = \"aarch64\"") && !inner.contains("feature") && !inner.contains("not(");
            only.then(|| (open + 1..close, format!("all(not(feature = \"rattle\"), {inner})")))
        })
        .collect()
}

/// `testconfig!(ad, &[ASCII_CASE_INSENSITIVE], ..)` (aho-corasick'in testleri), beklenen tip `&'static [..]`: rustc adlı
/// sabitlerden kurulan diziyi kendiliğinden kalıcı yapar, Rattle yapmaz. `const { .. }` ikisinde de kalıcıdır (ayraç:
/// 2021 makrolarının `$e:expr`'i `const` ile başlayamaz).
fn promoted_consts(text: &str) -> Vec<Edit> {
    let constant = |w: &str| w.trim().len() > 1 && w.trim().chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_') && w.trim().starts_with(|c: char| c.is_ascii_uppercase());
    text.match_indices("&[")
        .filter_map(|(i, _)| {
            let end = i + text[i..].find(']')? + 1;
            let inner = text[i + 2..end - 1].trim().trim_end_matches(',');
            let alone = text[..i].trim_end().ends_with(',') && text[end..].trim_start().starts_with(',');
            (alone && !inner.is_empty() && inner.split(',').all(constant)).then(|| (i..end, format!("(const {{ {} }})", &text[i..end])))
        })
        .collect()
}

/// `ptr::drop_in_place(slice::from_raw_parts_mut(p, n))`, `ptr::drop_in_place(self.as_mut_slice())` (smallvec, itertools,
/// generic-array): Rattle'da `*mut [T]` yok, öğeler tek tek bırakılır. Rust'ta aynı çağrı kalır; yardımcının parametresi
/// orada `*mut [T]` olduğu için dilim olmayan (`&mut Vec`) hiçbir şey buradan geçmez.
fn slices_dropped(before: &Texts, li: usize, attempt: Attempt) -> Outcome {
    const MODULE: &str = r#"
// rust2rattle: `ptr::drop_in_place(dilim)`; Rattle'da `*mut [T]` yok, öğeler tek tek bırakılır.
#[doc(hidden)]
#[allow(dead_code)]
pub(crate) mod __r2r_birak {
    #[cfg(not(feature = "rattle"))]
    #[inline(always)]
    pub(crate) unsafe fn slice<T>(items: *mut [T]) {
        unsafe { ::core::ptr::drop_in_place(items) }
    }

    #[cfg(feature = "rattle")]
    #[inline(always)]
    pub(crate) unsafe fn slice<T>(items: &mut [T]) {
        let len = items.len();
        let first = items.as_mut_ptr();
        let mut i = 0;
        while i < len {
            unsafe { ::core::ptr::drop_in_place(first.add(i)) };
            i += 1;
        }
    }
}
"#;
    let found = |text: &str| -> Vec<Edit> {
        if !text.contains("drop_in_place(") {
            return vec![];
        }
        let Some(ast) = parse(text) else { return vec![] };
        let mut v = Calls(
            text,
            |c: &syn::ExprCall, _: &str| {
                let syn::Expr::Path(p) = &*c.func else { return None };
                if p.path.segments.last()?.ident != "drop_in_place" || c.args.len() != 1 {
                    return None;
                }
                let slice = match &c.args[0] {
                    syn::Expr::MethodCall(m) => m.method == "as_mut" || m.method == "as_mut_slice" || m.method == "get_unchecked_mut",
                    syn::Expr::Call(f) => toks(&f.func).ends_with("from_raw_parts_mut"),
                    syn::Expr::Reference(r) => r.mutability.is_some() && matches!(&*r.expr, syn::Expr::Index(i) if matches!(&*i.index, syn::Expr::Range(_))),
                    _ => false,
                };
                slice.then(|| (c.func.span().byte_range(), "crate::__r2r_birak::slice".into()))
            },
            vec![],
        );
        v.visit_file(&ast);
        v.2
    };
    let mut withal = before.clone();
    withal[li].1.push_str(MODULE);
    if before.iter().all(|(_, t)| found(t).is_empty()) {
        return None;
    }
    need_feature(before);
    let r = each_edit(&withal, attempt, found, "dilimin yerinde bırakılması yardımcıyla (Rattle'da öğe öğe)");
    if !matches!(r, Some(Ok(_))) {
        crate::dilim::write_all(before);
    }
    r
}

/// `fn new<H: ?Sized + AsRef<[u8]>>(haystack: &'h H) -> Input<'h>` (regex-automata, aho-corasick), `T: ?Sized + AsRef<str>`
/// (proc-macro2): `H = str` Rattle'da olmaz. Orada parametre başvurunun kendisi; aynı çağrılar geçer.
fn borrowed_params(before: &Texts, li: usize, attempt: Attempt) -> Outcome {
    const MODULE: &str = r#"
// rust2rattle: `&H`, `H: ?Sized + AsRef<..>` alan fonksiyonların Rattle biçimi (orada `H`, `str` ya da dilim olamaz).
#[doc(hidden)]
#[cfg(feature = "rattle")]
#[allow(dead_code)]
pub mod __r2r_basvuru {
    pub trait Bytes<'a> {
        fn r2r_ref(self) -> &'a [u8];
    }
    impl<'a> Bytes<'a> for &'a str {
        #[inline(always)]
        fn r2r_ref(self) -> &'a [u8] {
            self.as_bytes()
        }
    }
    impl<'a> Bytes<'a> for &'a [u8] {
        #[inline(always)]
        fn r2r_ref(self) -> &'a [u8] {
            self
        }
    }
    impl<'a, T: AsRef<[u8]>> Bytes<'a> for &'a T {
        #[inline(always)]
        fn r2r_ref(self) -> &'a [u8] {
            self.as_ref()
        }
    }
    pub trait Text<'a> {
        fn r2r_ref(self) -> &'a str;
    }
    impl<'a> Text<'a> for &'a str {
        #[inline(always)]
        fn r2r_ref(self) -> &'a str {
            self
        }
    }
    impl<'a, T: AsRef<str>> Text<'a> for &'a T {
        #[inline(always)]
        fn r2r_ref(self) -> &'a str {
            self.as_ref()
        }
    }
}
"#;
    /// Sınırları tam `?Sized` ile `AsRef<[u8]>`/`AsRef<str>` olan parametre: adı, hangi trait, dönen dilim.
    fn unsized_param(g: &syn::Generics) -> Option<(String, &'static str, &'static str)> {
        g.type_params().find_map(|p| {
            let mut bounds: Vec<String> = p.bounds.iter().map(toks).collect();
            for w in g.where_clause.iter().flat_map(|w| &w.predicates) {
                if let syn::WherePredicate::Type(t) = w
                    && toks(&t.bounded_ty) == p.ident.to_string()
                {
                    bounds.extend(t.bounds.iter().map(toks));
                }
            }
            let b: Vec<String> = bounds.iter().map(|b| b.replace(' ', "")).collect();
            let has = |s: &str| b.iter().any(|b| b == s);
            if b.len() != 2 || !has("?Sized") {
                return None;
            }
            let n = p.ident.to_string();
            if has("AsRef<[u8]>") { Some((n, "Bytes", "[u8]")) } else if has("AsRef<str>") { Some((n, "Text", "str")) } else { None }
        })
    }
    fn twin(f: &syn::ItemFn, vis: &str) -> Option<String> {
        let (name, tr, out) = unsized_param(&f.sig.generics)?;
        if !crate::ayikla::word_hits(&toks(&f.block), &name).is_empty() || !crate::ayikla::word_hits(&toks(&f.sig.output), &name).is_empty() {
            return None;
        }
        let mut sig = f.sig.clone();
        let mut taken = None;
        for a in &mut sig.inputs {
            let syn::FnArg::Typed(a) = a else { continue };
            if crate::ayikla::word_hits(&toks(&a.ty), &name).is_empty() {
                continue;
            }
            let syn::Type::Reference(r) = &*a.ty else { return None };
            let syn::Pat::Ident(p) = &*a.pat else { return None };
            if taken.is_some() || r.mutability.is_some() || toks(&r.elem) != name {
                return None;
            }
            taken = Some((p.ident.clone(), r.lifetime.clone()));
            *a.ty = syn::parse_str(&name).ok()?;
        }
        let (arg, life) = taken?;
        // Adsız ömür dönüşe bağlı olabilir; o durumda dokunulmaz.
        if life.is_none() && toks(&sig.output).contains('&') {
            return None;
        }
        let l = life.map_or("'__r2r".to_string(), |l| toks(&l));
        for p in sig.generics.type_params_mut().filter(|p| p.ident == name) {
            p.bounds.clear();
            p.bounds.push(syn::parse_str(&format!("crate::__r2r_basvuru::{tr}<{l}>")).ok()?);
        }
        if let Some(w) = &mut sig.generics.where_clause {
            w.predicates = w.predicates.clone().into_iter().filter(|p| !matches!(p, syn::WherePredicate::Type(t) if toks(&t.bounded_ty) == name)).collect();
            if w.predicates.is_empty() {
                sig.generics.where_clause = None;
            }
        }
        if l == "'__r2r" {
            sig.generics.params.insert(0, syn::parse_str("'__r2r").ok()?);
        }
        let attrs: String = f.attrs.iter().filter(|a| !a.path().is_ident("doc")).map(|a| toks(a) + "\n    ").collect();
        let stmts: String = f.block.stmts.iter().map(|s| toks(s) + "\n        ").collect();
        Some(format!("#[allow(missing_docs)]\n    {attrs}{vis} {} {{\n        let {arg}: &{} {out} = {arg}.r2r_ref();\n        {stmts}}}", toks(&sig), if l == "'__r2r" { "" } else { &l }))
    }
    let found = |text: &str| -> Vec<Edit> {
        if !text.contains("AsRef<") {
            return vec![];
        }
        let Some(ast) = parse(text) else { return vec![] };
        let mut items = vec![];
        items_deep(&ast.items, &mut items);
        let mut out = vec![];
        let put = |out: &mut Vec<Edit>, f: &syn::ItemFn, start: usize, end: usize, vis: &str| {
            if let Some(t) = twin(f, vis).filter(|_| !off_in_rattle(&f.attrs)) {
                let old = &text[start..end];
                out.push((start..end, format!("#[cfg(not(feature = \"rattle\"))]\n    {old}\n\n    // rattle-tr: Rattle'da tip parametresi `str`/dilim olamaz; parametre başvurunun kendisi\n    #[cfg(feature = \"rattle\")]\n    {t}")));
            }
        };
        for i in items {
            match i {
                syn::Item::Fn(f) => put(&mut out, f, start_of(&f.attrs, f.span()), f.span().byte_range().end, &toks(&f.vis)),
                syn::Item::Impl(im) if im.trait_.is_none() && !off_in_rattle(&im.attrs) => {
                    for x in &im.items {
                        let syn::ImplItem::Fn(f) = x else { continue };
                        let as_fn = syn::ItemFn { attrs: f.attrs.clone(), vis: f.vis.clone(), sig: f.sig.clone(), block: Box::new(f.block.clone()) };
                        put(&mut out, &as_fn, start_of(&f.attrs, f.span()), f.span().byte_range().end, &toks(&f.vis));
                    }
                }
                // `impl<'h, H: ?Sized + AsRef<[u8]>> From<&'h H> for Input<'h>`: metin, dilim ve boyutlu tipler için ayrı ayrı.
                syn::Item::Impl(im) if !off_in_rattle(&im.attrs) => {
                    let Some((name, _, out_ty)) = unsized_param(&im.generics) else { continue };
                    if !im.trait_.as_ref().is_some_and(|t| toks(&t.1).starts_with("From < &")) {
                        continue;
                    }
                    let r = start_of(&im.attrs, im.span())..im.span().byte_range().end;
                    let mut all = format!("#[cfg(not(feature = \"rattle\"))]\n{}", &text[r.clone()]);
                    let mut sized = im.clone();
                    for p in sized.generics.type_params_mut().filter(|p| p.ident == name) {
                        p.bounds = p.bounds.clone().into_iter().filter(|b| toks(b).replace(' ', "") != "?Sized").collect();
                    }
                    let mut forms = vec![toks(&sized)];
                    for ty in if out_ty == "str" { &["str"][..] } else { &["str", "[u8]"][..] } {
                        let mut one = im.clone();
                        one.generics.params = one.generics.params.into_iter().filter(|p| !matches!(p, syn::GenericParam::Type(t) if t.ident == name)).collect();
                        let t = toks(&one);
                        forms.push(swap_word(&t, &name, ty));
                    }
                    for f in forms {
                        all.push_str(&format!("\n#[cfg(feature = \"rattle\")]\n{f}"));
                    }
                    out.push((r, all));
                }
                _ => {}
            }
        }
        out
    };
    if before.iter().all(|(_, t)| found(t).is_empty()) {
        return None;
    }
    need_feature(before);
    let mut withal = before.clone();
    withal[li].1.push_str(MODULE);
    let r = each_edit(&withal, attempt, found, "`&H` (`H: ?Sized + AsRef<..>`) alan fonksiyon Rattle'da başvurunun kendisine genel");
    if !matches!(r, Some(Ok(_))) {
        crate::dilim::write_all(before);
    }
    r
}

/// Hatanın gösterdiği dizinleme: tabanı ve dizini (ağaçtan, makro içindeyse metinden).
fn index_at(src: &str, range: (usize, usize)) -> Option<(std::ops::Range<usize>, std::ops::Range<usize>, std::ops::Range<usize>)> {
    type Hit = Option<(std::ops::Range<usize>, std::ops::Range<usize>, std::ops::Range<usize>)>;
    struct Find((usize, usize), Hit);
    impl<'ast> Visit<'ast> for Find {
        fn visit_expr_index(&mut self, e: &'ast syn::ExprIndex) {
            let w = e.span().byte_range();
            if w.start <= self.0.0 && self.0.1 <= w.end {
                self.1 = Some((w, e.expr.span().byte_range(), e.index.span().byte_range()));
            }
            visit::visit_expr_index(self, e);
        }
    }
    let mut f = Find(range, None);
    f.visit_file(&parse(src)?);
    if f.1.is_some() {
        return f.1;
    }
    // Makro içinde: hata ya bütün ifadeyi ya yalnız dizini gösterir.
    let open = if src[..range.1].ends_with(']') {
        let mut depth = 0;
        src[..range.1].char_indices().rev().find_map(|(i, c)| {
            match c {
                ']' => depth += 1,
                '[' => depth -= 1,
                _ => {}
            }
            (depth == 0).then_some(i)
        })?
    } else {
        src[..range.0].trim_end().strip_suffix('[')?.len()
    };
    let mut depth = 0;
    let close = src[open..].char_indices().find_map(|(i, c)| {
        match c {
            '[' => depth += 1,
            ']' => depth -= 1,
            _ => {}
        }
        (depth == 0).then_some(open + i)
    })?;
    let base = crate::gercek::base_before(src, open + 1)?;
    Some((base.start..close + 1, base, open + 1..close))
}

/// `impl Index<&str> for Captures { type Output = str; .. }` (regex), `impl Index<RangeTo<Position>> for Url` (url):
/// Rattle'da `Output` boyutlu olmalı, dizinleme metin veremez. Orada impl kapanır; crate'in kendi kullanımları aynı gövdeli
/// bir trait'ten geçer. Dışarıdan `caps["ad"]` yazan kod Rattle'da `name("ad")` gibi yöntemleri kullanır.
fn unsized_outputs(before: &Texts, li: usize, attempt: Attempt) -> Outcome {
    const MODULE: &str = r#"
// rust2rattle: metin ya da dilim veren `Index` impl'leri; Rattle'da `Output` boyutlu olmak zorunda.
#[doc(hidden)]
#[allow(dead_code)]
pub mod __r2r_dizin {
    pub trait At<'a, I> {
        type Out;
        fn r2r_at(&'a self, index: I) -> Self::Out;
    }
}
"#;
    let dir = dir_of(before)?;
    let mut texts = before.clone();
    let mut n = 0;
    for (_, t) in &mut texts {
        if !t.contains("type Output = ") {
            continue;
        }
        let Some(ast) = parse(t) else { continue };
        let mut items = vec![];
        items_deep(&ast.items, &mut items);
        let mut edits: Vec<Edit> = vec![];
        for i in items {
            let syn::Item::Impl(im) = i else { continue };
            let Some(last) = im.trait_.as_ref().and_then(|t| t.1.segments.last()) else { continue };
            if off_in_rattle(&im.attrs) || !(last.ident == "Index" || last.ident == "IndexMut") {
                continue;
            }
            let start = start_of(&im.attrs, im.span());
            if last.ident == "IndexMut" {
                continue;
            }
            let Some(out) = im.items.iter().find_map(|x| if let syn::ImplItem::Type(t) = x { Some(&t.ty) } else { None }) else { continue };
            if !matches!(out, syn::Type::Slice(_)) && toks(out) != "str" {
                continue;
            }
            let (syn::PathArguments::AngleBracketed(a), Some(f)) = (&last.arguments, im.items.iter().find_map(|x| if let syn::ImplItem::Fn(f) = x { Some(f) } else { None })) else { continue };
            let (Some(by), Some(syn::FnArg::Typed(arg))) = (a.args.first(), f.sig.inputs.iter().nth(1)) else { continue };
            let mut g = im.generics.clone();
            g.params.insert(0, syn::parse_quote!('__r2r));
            let (gi, _, gw) = g.split_for_impl();
            let of = toks(&im.self_ty);
            let (gi, gw) = (toks(&gi), toks(&gw));
            let body = toks(&f.block).replace("Self :: Output", &toks(out));
            let twin = format!(
                "\n\nimpl{gi} crate::__r2r_dizin::At<'__r2r, {}> for {of} {gw} {{\n    type Out = &'__r2r {};\n    #[inline]\n    fn r2r_at(&'__r2r self, {}: {}) -> &'__r2r {} {body}\n}}",
                toks(by), toks(out), toks(&arg.pat), toks(by), toks(out)
            );
            edits.push((start..start, "#[cfg(not(feature = \"rattle\"))] // rattle-tr: Rattle'da `Output` boyutlu olmalı\n".into()));
            edits.push((im.span().byte_range().end..im.span().byte_range().end, twin));
            n += 1;
        }
        *t = apply(t, edits);
    }
    if n == 0 {
        return None;
    }
    need_feature(before);
    texts[li].1.push_str(MODULE);
    crate::dilim::write_all(&texts);
    let used = crate::sargi::follow(&dir, &|m| {
        let e = crate::sargi::read_error(&dir, m)?;
        if !matches!(e.code.as_str(), "E0608" | "E0277" | "E0308") {
            return None;
        }
        let (whole, base, index) = index_at(&e.src, e.range)?;
        let new = format!("(*{{ use crate::__r2r_dizin::At as _; {}.r2r_at({}) }})", &e.src[base], &e.src[index]);
        Some((e.file.clone(), (whole.start, whole.end), new))
    });
    for (f, t) in &mut texts {
        *t = std::fs::read_to_string(f).unwrap_or_default();
    }
    if !attempt(&texts) {
        return Some(Err("metin veren dizinleme kapatılamadı"));
    }
    Some(Ok(format!("metin/dilim veren {n} `Index` impl'i Rattle'da kapalı, crate içindeki {used} kullanım yöntemle")))
}

/// `impl<I, J> Index<J> for LazyBuffer<I> where Vec<I::Item>: Index<J> { .. self.buffer.index(index) }` ve `vals[0..k]`
/// (itertools): Rattle'da `Vec`'in `Index<Range>`'i yok (aralık dilime özel yoldan gider). Aralık alanın kendisinden alınır.
fn forwarded_ranges(before: &Texts, _li: usize, attempt: Attempt) -> Outcome {
    let dir = dir_of(before)?;
    let mut probe = before.clone();
    let mut fields = vec![];
    let mut impls: Vec<(String, String)> = vec![];
    for (_, t) in &mut probe {
        if !t.contains(": Index<") {
            continue;
        }
        let Some(ast) = parse(t) else { continue };
        let mut items = vec![];
        items_deep(&ast.items, &mut items);
        let mut edits: Vec<Edit> = vec![];
        for i in items {
            let syn::Item::Impl(im) = i else { continue };
            let Some(last) = im.trait_.as_ref().and_then(|t| t.1.segments.last()).filter(|s| s.ident == "Index") else { continue };
            let by = toks(&last.arguments).replace(' ', "");
            let by = by.trim_start_matches("::").trim_matches(['<', '>']).to_string();
            let vec_index = im.generics.where_clause.as_ref().is_some_and(|w| w.predicates.iter().any(|p| { let p = toks(p).replace(' ', ""); p.starts_with("Vec<") && p.ends_with(&format!(":Index<{by}>")) }));
            if !vec_index || off_in_rattle(&im.attrs) {
                continue;
            }
            // `{ self.buffer.index(index) }`
            let Some(field) = im.items.iter().find_map(|x| {
                let syn::ImplItem::Fn(f) = x else { return None };
                let b = toks(&f.block).replace(' ', "");
                b.strip_prefix("{self.")?.split_once(".index(").map(|(f, _)| f.to_string())
            }) else { continue };
            let mut one = im.clone();
            one.generics.params = one.generics.params.into_iter().filter(|p| !matches!(p, syn::GenericParam::Type(t) if t.ident == by)).collect();
            let narrow = swap_word(&toks(&one), &by, "usize");
            impls.push((narrow.clone(), t[im.span().byte_range()].to_string()));
            edits.push((im.span().byte_range(), narrow));
            // Alan başka modülden okunacak.
            for j in &ast.items {
                if let syn::Item::Struct(st) = j
                    && let Some(fd) = st.fields.iter().find(|f| f.ident.as_ref().is_some_and(|i| *i == field) && matches!(f.vis, syn::Visibility::Inherited))
                {
                    let at = fd.ident.span().byte_range().start;
                    edits.push((at..at, "pub(crate) ".into()));
                }
            }
            fields.push(field);
        }
        *t = apply(t, edits);
    }
    let [field] = &fields[..] else { return None };
    // Geçici olarak yalnız `usize`: rustc aralıklı yerleri gösterir. Dosyalar sonra asıl impl'e döner.
    crate::dilim::write_all(&probe);
    let spots = std::cell::RefCell::new(std::collections::BTreeSet::new());
    crate::sargi::follow(&dir, &|m| {
        let e = crate::sargi::read_error(&dir, m)?;
        if e.code != "E0277" && e.code != "E0308" {
            return None;
        }
        let (_, base, _) = index_at(&e.src, e.range)?;
        spots.borrow_mut().insert((e.file.clone(), e.src[base.clone()].to_string()));
        Some((e.file.clone(), (base.end, base.end), format!(".{field}")))
    });
    let n = spots.borrow().len();
    let after: Texts = before.iter().map(|(f, _)| {
        let mut now = std::fs::read_to_string(f).unwrap_or_default();
        for (narrow, orig) in &impls {
            now = now.replace(narrow, orig);
        }
        (f.clone(), now)
    }).collect();
    crate::dilim::write_all(before);
    if n == 0 {
        return None;
    }
    if !attempt(&after) {
        crate::dilim::write_all(before);
        return Some(Err("aralıkla dizinlenen sarmalayıcı alanına indirilemedi"));
    }
    Some(Ok(format!("{n} yerde aralık sarmalayıcının `{field}` alanından alındı")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_ones() {
        let done = |f: fn(&str) -> Vec<Edit>, t: &str| apply(t, f(t));
        let t = done(default_hashers, "fn f() -> HashMap<K, V> { g(1, RandomState::new()) } fn h() -> HashMap<K, V, S> { g(1, RandomState::new()) }");
        assert_eq!(t, "fn f() -> HashMap<K, V> { g(1, Default::default()) } fn h() -> HashMap<K, V, S> { g(1, RandomState::new()) }");
        assert_eq!(done(empty_mut_slices, "(&mut [][..], s)"), "(Default::default(), s)");
        let t = done(named_borrows, "#[test] fn t() { use std::borrow::BorrowMut; assert_eq!(a.borrow_mut(), [1]); }");
        assert!(t.contains("assert_eq!(BorrowMut::<[_]>::borrow_mut(&mut a), [1])"), "{t}");
    }

    #[test]
    fn tails_and_probes() {
        let t = "m!(\n a,\n &[ASCII_X, B2],\n |b| 1); f(&[a, B], 1); g(1, &[x], 2);";
        assert_eq!(apply(t, promoted_consts(t)), "m!(\n a,\n (const { &[ASCII_X, B2] }),\n |b| 1); f(&[a, B], 1); g(1, &[x], 2);");
        assert_eq!(simd_probes("mod tests { fn x() -> bool { cfg!(any(target_arch = \"x86_64\", target_arch = \"aarch64\")) } }").len(), 1);
        assert_eq!(shared_text_args("fn f() { let p = Arc::from(s); b.build(&p); b.build(&q); }").len(), 1);
    }

    #[test]
    fn index_in_macro() {
        let s = "fn f() { assert_eq!(\"a\", &caps[\"x\"]); g(&url[a..b]); }";
        let at = s.find("caps[").unwrap();
        let (w, b, i) = index_at(s, (at, at + 9)).unwrap();
        assert_eq!((&s[w], &s[b], &s[i]), ("caps[\"x\"]", "caps", "\"x\""));
    }
}
