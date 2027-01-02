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
    // Programlarda (büyük, alanın tipi başka dosyada) kabı rustc söyler; kütüphanelerde yazım tek tek denenir.
    let app = |b: &Texts| dir_of(b).is_some_and(|d| crate::program::is_program(&d));
    let mut out = each_crate(root, |b, li, a| if app(b) { ranges_by_type(b, li, a) } else { None });
    for (find, what) in [
        (foreign_ranges_by_ref as fn(&str) -> Vec<Edit>, "başka crate'in kabı (başvuruyla) aralıkla dizinlenirken dilimi üzerinden (`(**v)[..]`)"),
        (foreign_ranges, "başka crate'in kabı aralıkla dizinlenirken dilimi üzerinden (`(*v)[..]`)"),
    ] {
        out.extend(each_crate(root, |b, _, a| if app(b) { None } else { each_edit(b, a, find, what) }));
    }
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
    rule(self_derefs, "`self.deref()` yerine `&**self`");
    rule(field_derefs, "`self.alan.deref()` yerine `&**self.alan`");
    rule(projected_outlives, "ilişkili tipi ödünç tutan yapının parametresine ömür sınırı yazıldı");
    rule(as_ref_paths, "`map(AsRef::as_ref)` Rattle'da hangi tipe çevrildiği bulunan kapanışla");
    rule(values_with_text, "`|t| t == \"x\"` JSON değerinde `*t` ile (`Value == str` Rattle'da yok, `Value == &str` var)");
    rule(same_text, "`ptr::eq` metinlerde adres ve uzunlukla");
    rule(same_slice, "`ptr::eq` dilimlerde adres ve uzunlukla");
    rule(owned_paths, "`map(ToOwned::to_owned)` Rattle'da hangi tipe çevrildiği bulunan kapanışla");
    rule(moved_fields, "`for x in yapı.alan`da alan yerinden alınır (Rattle, gizli alanı olan yabancı yapıyı parçalamaz)");
    rule(unsafe_exports, "C'ye açılan ad `#[unsafe(..)]` ile");
    // Tek yazımla dilim olduğu bilinemez: önce rustc'ye `T = [_]` diye sorulur, derlenen yer `&dilim` alır.
    rule(asked_slices, "serde_json'a doğrudan verilen dilim bulundu");
    rule(slices_as_values, "serde_json'a doğrudan verilen dilim `&` ile (tip parametresi boyutsuz olamaz)");
    rule(foreign_constants, "başka crate'in dizi sabiti kopyası üzerinden (`{ m::SABIT }.iter()`; kanıt oradaki değerin adresini göremez)");
    rule(same_in_closure, "kapanış içindeki `ptr::eq` küçük bir iç işlevle (kanıt, yakalanan başvurunun canlılığını orada görür)");
    rule(resumed_panics, "yakalanan paniğin sürdürülmesi Rattle'da düz panik");
    rule(transmute_asserts, "`transmute` ile derleme anı denetimi `const _: () = assert!(..)` ile");
    rule(crate::olu::closure_defaults, "kapanışa uygulanan trait'in hazır yöntemleri impl'e açık yazıldı (kanıtı otomatik)");
    rule(crate::olu::two_ways, "`Self: Iterator`'a iki yoldan varan sınır açık yazıldı (kanıtı otomatik)");
    rule(enums_from_bits, "bayttan etiketli türe `transmute` Rattle'da `match` ile (kanıtı otomatik)");
    rule(enums_from_bits_in_macros, "makrodaki bayt → etiketli tür `transmute`'u Rattle'da `match` ile (kanıtı otomatik)");
    rule(byte_cows, "bayt metninden `Cow` dilim olarak yazıldı");
    rule(racy_reads, "iyimser (`read_volatile`) okuma yolu Rattle'da kapalı, kilitli yol kullanılır");
    rule(caught_panics, "yakalanan panikleri toplayan dal Rattle'da ulaşılmaz (panik programı durdurur)");
    rule(opaque_debug, "`thread::Builder` taşıyan yapının `Debug`'ı Rattle'da alan adsız");
    // Kimlik tiplerini tanımlayan crate'in kendisini `gercek::indexed_by_ids` çevirdi.
    let foreign = |b: &Texts| !b.iter().any(|(_, t)| t.contains("fn as_usize("));
    out.extend(each_crate(root, |b, _, a| foreign(b).then(|| each_edit(b, a, foreign_ids, "`PatternID` türü kimlikle dizinleme `as_usize()` ile")).flatten()));
    out.extend(each_crate(root, |b, _, a| foreign(b).then(|| each_edit(b, a, foreign_spans, "`Span` ile dizinleme `range()` ile")).flatten()));
    out.extend(each_crate(root, unchecked_calls));
    out.extend(each_crate(root, |b, _, a| {
        if b.iter().all(|(_, t)| quick_overrides(t).is_empty()) {
            return None;
        }
        need_feature(b);
        let toml = dir_of(b)?.join("Cargo.toml");
        let m = std::fs::read_to_string(&toml).ok()?;
        if !m.contains(crate::soyut::PROOF_FEATURE) {
            std::fs::write(&toml, m.replacen("[features]\n", &format!("[features]\n{} = []\n", crate::soyut::PROOF_FEATURE), 1)).ok()?;
        }
        each_edit(b, a, quick_overrides, "hız için yeniden yazılmış yineleyici yöntemi (`count`, `last`, `nth`) yalnız kanıtlı hedefte kapalı")
    }));
    out.extend(each_crate(root, inferred_views));
    out.extend(each_crate(root, slices_dropped));
    out.extend(each_crate(root, borrowed_params));
    out.extend(each_crate(root, unsized_outputs));
    out.extend(each_crate(root, forwarded_ranges));
    out
}

/// `ayikla::rewrite_unsized_impls` ikizleri yazdıktan sonra.
pub(crate) fn after_unsized_impls(root: &std::path::Path) -> Vec<String> {
    let mut out = each_crate(root, borrowed_text_traits);
    out.extend(each_crate(root, |b, _, a| each_edit(b, a, dyn_writers, "`dyn Write` için impl'in Rattle ikizi kaldırıldı (orada `&dyn Write` yazıcı değil)")));
    out
}

/// `trait RawStream: std::io::Write + ..` ve ikiz `impl<'r2r> RawStream for &'r2r (dyn Write)` (anstream): üst trait
/// `&mut self` ister, salt okunur başvuru onu karşılamaz. O biçim Rattle'da kullanılamaz, ikiz yazılmaz.
fn dyn_writers(text: &str) -> Vec<Edit> {
    if !text.contains("impl<'r2r> ") {
        return vec![];
    }
    let Some(ast) = parse(text) else { return vec![] };
    let mut items = vec![];
    items_deep(&ast.items, &mut items);
    let writers: Vec<String> = items
        .iter()
        .filter_map(|i| if let syn::Item::Trait(t) = i { Some(t) } else { None })
        .filter(|t| {
            t.supertraits.iter().any(|b| ["Write", "Read", "Iterator"].iter().any(|n| toks(b).ends_with(n)))
                || t.items
                    .iter()
                    .any(|x| matches!(x, syn::TraitItem::Fn(f) if matches!(f.sig.inputs.first(), Some(syn::FnArg::Receiver(r)) if r.reference.is_some() && r.mutability.is_some())))
        })
        .map(|t| t.ident.to_string())
        .collect();
    items
        .iter()
        .filter_map(|i| if let syn::Item::Impl(im) = i { Some(im) } else { None })
        .filter(|im| toks(&im.self_ty).starts_with("& 'r2r (dyn ") && im.trait_.as_ref().is_some_and(|t| writers.contains(&toks(&t.1))))
        .map(|im| (start_of(&im.attrs, im.span())..im.span().byte_range().end, String::new()))
        .collect()
}

fn parse(text: &str) -> Option<syn::File> {
    syn::parse_file(text).ok()
}

/// Boşluklu sözcük metninde bir adı değiştirir.
fn swap_word(s: &str, name: &str, new: &str) -> String {
    let word = |c: char| c.is_alphanumeric() || c == '_' || c == '\'';
    s.match_indices(name).filter(|(i, _)| !s[..*i].ends_with(word) && !s[i + name.len()..].starts_with(word)).collect::<Vec<_>>().into_iter().rev().fold(
        s.to_string(),
        |mut t, (i, _)| {
            t.replace_range(i..i + name.len(), new);
            t
        },
    )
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
                let mut c =
                    Calls(self.0, |c: &syn::ExprCall, _: &str| toks(c).ends_with("RandomState :: new ()").then(|| (c.span().byte_range(), "Default::default()".into())), vec![]);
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
        if !free
            || im
                .items
                .iter()
                .any(|x| matches!(x, syn::ImplItem::Fn(f) if !matches!(f.sig.inputs.first(), Some(syn::FnArg::Receiver(r)) if r.reference.is_some() && r.mutability.is_none())))
        {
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
    let from = if text.contains("mod tests {") {
        text.find("mod tests {").unwrap_or(0)
    } else if text.contains("#[test]") {
        0
    } else {
        return vec![];
    };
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
    let constant = |w: &str| {
        w.trim().len() > 1 && w.trim().chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_') && w.trim().starts_with(|c: char| c.is_ascii_uppercase())
    };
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
                    && p.ident == toks(&t.bounded_ty)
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
            if has("AsRef<[u8]>") {
                Some((n, "Bytes", "[u8]"))
            } else if has("AsRef<str>") {
                Some((n, "Text", "str"))
            } else {
                None
            }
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
        Some(format!(
            "#[allow(missing_docs)]\n    {attrs}{vis} {} {{\n        let {arg}: &{} {out} = {arg}.r2r_ref();\n        {stmts}}}",
            toks(&sig),
            if l == "'__r2r" { "" } else { &l }
        ))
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

/// `fn index(&self, i) { &self.deref()[i] }`, `self.deref_mut()` (tinyvec): Rattle adıyla çağrılan `deref`'i başvurunun
/// kendisinde arıyor. `&**self` iki dilde de aynı dilim; `self` başvuru değilse derlenmez, dokunulmaz.
fn self_derefs(text: &str) -> Vec<Edit> {
    named_derefs(text, |r| toks(r) == "self")
}
/// `self.parent.deref_mut()[..]`, `parent: &mut SliceVec` (tinyvec'in `drain`'i).
fn field_derefs(text: &str) -> Vec<Edit> {
    named_derefs(text, |r| matches!(r, syn::Expr::Field(f) if toks(&f.base) == "self"))
}
fn named_derefs(text: &str, on: fn(&syn::Expr) -> bool) -> Vec<Edit> {
    if !text.contains("Deref") {
        return vec![];
    }
    struct V(Vec<Edit>, fn(&syn::Expr) -> bool);
    impl<'ast> Visit<'ast> for V {
        fn visit_expr_method_call(&mut self, m: &'ast syn::ExprMethodCall) {
            if self.1(&m.receiver) && m.args.is_empty() {
                let r = m.span().byte_range();
                let of = toks(&m.receiver).replace(' ', "");
                match m.method.to_string().as_str() {
                    "deref" => self.0.push((r, format!("(&**{of})"))),
                    "deref_mut" => self.0.push((r, format!("(&mut **{of})"))),
                    _ => {}
                }
            }
            visit::visit_expr_method_call(self, m);
        }
    }
    let Some(ast) = parse(text) else { return vec![] };
    let mut v = V(vec![], on);
    v.visit_file(&ast);
    v.0
}

/// `enum TinyVecDrain<'p, A: Array> { Inline(ArrayVecDrain<'p, A::Item>) }` (tinyvec): rustc `A::Item: 'p`'yi alanlardan
/// çıkarır, Rattle `A: 'p` yazılmasını ister.
fn projected_outlives(text: &str) -> Vec<Edit> {
    let Some(ast) = parse(text) else { return vec![] };
    let mut items = vec![];
    items_deep(&ast.items, &mut items);
    let mut out = vec![];
    for i in items {
        let (g, body) = match i {
            syn::Item::Struct(s) => (&s.generics, toks(&s.fields)),
            syn::Item::Enum(e) => (&e.generics, toks(&e.variants)),
            _ => continue,
        };
        for l in g.lifetimes() {
            let l = l.lifetime.to_string();
            for p in g.type_params() {
                let n = p.ident.to_string();
                let bounded = p.bounds.iter().any(|b| matches!(b, syn::TypeParamBound::Lifetime(_)));
                if !bounded && !p.bounds.is_empty() && body.contains(&format!("< {l} , {n} :: ")) {
                    let at = p.bounds.last().unwrap().span().byte_range().end;
                    out.push((at..at, format!(" + {l}")));
                }
            }
        }
    }
    out
}

/// `self.buffer[self.ready.end..]`, `buffer: TinyVec<..>` (unicode-normalization): bağımlılığın kabı Rattle'da yalnız `usize`
/// ile dizinlenir. Dilimin kendisi (`*v`) iki dilde de aralıkla dizinlenir; kap değilse yazım derlenmez, dokunulmaz.
fn foreign_ranges(text: &str) -> Vec<Edit> {
    through_slice(text, "*")
}
/// `domain_buffer: &mut SmallVec<..>` (idna): önce bu denenir, kabın kendisi olan yerlerde derlenmez.
fn foreign_ranges_by_ref(text: &str) -> Vec<Edit> {
    through_slice(text, "**")
}
fn through_slice(text: &str, stars: &'static str) -> Vec<Edit> {
    if !["tinyvec::", "smallvec::", "arrayvec::"].iter().any(|c| text.contains(c)) {
        return vec![];
    }
    struct V<'a>(&'a str, Vec<Edit>, &'static str);
    impl<'ast> Visit<'ast> for V<'_> {
        fn visit_expr_index(&mut self, e: &'ast syn::ExprIndex) {
            if matches!(&*e.index, syn::Expr::Range(_)) && matches!(&*e.expr, syn::Expr::Path(_) | syn::Expr::Field(_)) {
                let r = e.expr.span().byte_range();
                self.1.push((r.clone(), format!("({}{})", self.2, &self.0[r])));
            }
            visit::visit_expr_index(self, e);
        }
    }
    let Some(ast) = parse(text) else { return vec![] };
    let mut v = V(text, vec![], stars);
    v.visit_file(&ast);
    v.1
}

/// `f.verts[1..]`, alanın tipi başka dosyada `SmallVec` (sculta): metinden belli olmaz, rustc'ye sorulur. Aralıkla dizinlenen
/// her yer önce yalnız `SmallVec` alan bir yoklamadan geçirilir; hata veren yer eski hâline döner, kalanlar `as_slice()` ile.
fn ranges_by_type(before: &Texts, li: usize, attempt: Attempt) -> Outcome {
    const CALL: &str = "crate::__r2r_kap(&(";
    const PROBE: &str = "\nfn __r2r_kap<A: ::smallvec::Array>(v: &::smallvec::SmallVec<A>) -> &[A::Item] {\n    v.as_slice()\n}\n";
    let dir = dir_of(before)?;
    let deps: toml::Table = std::fs::read_to_string(dir.join("Cargo.toml")).ok()?.parse().ok()?;
    deps.get("dependencies")?.get("smallvec")?;
    let mut texts = before.clone();
    for (_, t) in &mut texts {
        *t = apply(t, ranges(t, |x| format!("{CALL}{x}))")));
    }
    if texts.iter().zip(before).all(|(a, b)| a.1 == b.1) {
        return None;
    }
    texts[li].1.push_str(PROBE);
    let toml = dir.join("Cargo.toml");
    crate::kapat::ensure_rattle_feature(&toml);
    crate::dilim::write_all(&texts);
    crate::sargi::follow(&dir, &|m| {
        let at = crate::sargi::read_error(&dir, m)?;
        let (a, b) = probe_around(&at.src, CALL, at.range)?;
        Some((at.file, (a, b), at.src[a + CALL.len()..b - 2].to_string()))
    });
    // Rattle'da kapalı satırlar hiç hata vermez, yoklama orada boşuna kalır: adı bozulunca hata veren yer derleniyordur.
    const GONE: &str = "crate::__r2r_yok(&(";
    for (f, t) in &mut texts {
        *t = std::fs::read_to_string(f).unwrap_or_default().replace(CALL, GONE);
    }
    crate::dilim::write_all(&texts);
    let live: Vec<(PathBuf, usize)> = [&["--lib"][..], &["--lib", "--profile", "test"][..]].iter().flat_map(|a| crate::sargi::errors(&dir, a)).collect();
    let mut n = 0;
    for (f, t) in &mut texts {
        while let Some(a) = t.rfind(GONE) {
            let Some((a, b)) = probe_around(t, GONE, (a, a + 1)) else { break };
            let inner = t[a + GONE.len()..b - 2].to_string();
            let is = live.iter().any(|(g, at)| g == f && (a..a + GONE.len()).contains(at));
            n += is as usize;
            t.replace_range(a..b, &if is { format!("{inner}.as_slice()") } else { inner });
        }
    }
    let l = &mut texts[li].1;
    *l = l.replace(PROBE, "");
    if n == 0 {
        crate::dilim::write_all(before);
        return None;
    }
    if !attempt(&texts) {
        return Some(Err("`SmallVec`'in aralıkla dizinlenmesi çevrilemedi"));
    }
    Some(Ok(format!("{n} `SmallVec` aralıkla dizinlenirken `as_slice()` ile")))
}

/// Hatanın yerini içine alan ya da onun dizinlediği yoklama: `crate::__r2r_kap(&(x))` aralığı.
fn probe_around(src: &str, call: &str, at: (usize, usize)) -> Option<(usize, usize)> {
    // Hata bütün ifadeyi (`&yoklama(..)[a..b]`) gösterebilir: önce içindeki ilk yoklama, yoksa çevresindeki.
    let inside = src.get(at.0..at.1).and_then(|s| s.find(call)).map(|i| at.0 + i);
    // Hata yalnız argümanı (`&(x)`) da gösterebilir; o, çağrının baş kısmının içinde başlar.
    let a = inside.or_else(|| src.match_indices(call).map(|(i, _)| i).take_while(|i| *i <= at.0).last())?;
    let mut depth = 0;
    for (i, c) in src[a..].char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    let b = a + i + 1;
                    // Yoklamadan sonraki `[..]` de ona ait.
                    let line = src[b..].find('\n').map_or(src.len(), |n| b + n);
                    return (inside.is_some() || at.0 < line).then_some((a, b));
                }
            }
            _ => {}
        }
    }
    None
}

/// Aralıkla dizinlenen değişken ve alanlar; dizinlenen kısmın yeni yazımı `new`'dan.
fn ranges(text: &str, new: impl Fn(&str) -> String) -> Vec<Edit> {
    struct V(Vec<std::ops::Range<usize>>);
    impl<'ast> Visit<'ast> for V {
        fn visit_expr_index(&mut self, e: &'ast syn::ExprIndex) {
            if matches!(&*e.index, syn::Expr::Range(_)) && matches!(&*e.expr, syn::Expr::Path(_) | syn::Expr::Field(_)) {
                self.0.push(e.expr.span().byte_range());
            }
            visit::visit_expr_index(self, e);
        }
        // `&mut v[..]`: `as_slice` değişmez; yoklama zaten düşer, hiç denenmez.
        fn visit_expr_reference(&mut self, e: &'ast syn::ExprReference) {
            if e.mutability.is_none() {
                visit::visit_expr_reference(self, e);
            }
        }
    }
    let Some(ast) = parse(text) else { return vec![] };
    let mut v = V(vec![]);
    v.visit_file(&ast);
    let mut out: Vec<Edit> = vec![];
    for r in v.0 {
        // İç içe dizinleme (`a[..b[1..][0]]`) sırayla yazılamaz: dıştaki alınır.
        if !out.iter().any(|(o, _)| r.start < o.end && o.start < r.end) {
            let n = new(&text[r.clone()]);
            out.push((r, n));
        }
    }
    out
}

/// `args.iter().map(AsRef::as_ref)`, `S: AsRef<str>` (sculta): trait'in argümanı yolda yazılı değil, Rattle bulamaz.
fn as_ref_paths(text: &str) -> Vec<Edit> {
    call_args(text, |e| toks(e) == "AsRef :: as_ref", |_| "|r2r| r2r.as_ref()".into())
}

/// `.map(ToOwned::to_owned)`, `Option<&str>` (sculta-cad): `as_ref_paths` ile aynı.
fn owned_paths(text: &str) -> Vec<Edit> {
    call_args(text, |e| toks(e) == "ToOwned :: to_owned", |_| "|r2r| r2r.to_owned()".into())
}

/// `for f in patch.faces`, `patch: sculta_core::Mesh` (sculta-cad): Rust kalan alanları tek tek bırakır, Rattle başka crate'in
/// gizli alanlarını bırakamaz. Yapı bütünüyle alınır, alanın yerinde boşu kalır. Yapı sonra kullanılıyorsa derlenmez, dokunulmaz.
fn moved_fields(text: &str) -> Vec<Edit> {
    struct V(Vec<Edit>);
    impl<'ast> Visit<'ast> for V {
        fn visit_expr_for_loop(&mut self, l: &'ast syn::ExprForLoop) {
            if let syn::Expr::Field(f) = &*l.expr
                && let syn::Expr::Path(p) = &*f.base
                && let Some(n) = p.path.get_ident().filter(|n| *n != "self")
            {
                let new = format!("{{ let mut r2r = {n}; ::core::mem::take(&mut r2r.{}) }}", toks(&f.member));
                self.0.push((l.expr.span().byte_range(), new));
            }
            visit::visit_expr_for_loop(self, l);
        }
    }
    let Some(ast) = parse(text) else { return vec![] };
    let mut v = V(vec![]);
    v.visit_file(&ast);
    v.0
}

/// `#[no_mangle]` → `#[unsafe(no_mangle)]` (sculta-wasm): 2024 yazımı, Rattle yalnız onu tanır; Rust 1.82'den beri ikisi aynı.
fn unsafe_exports(text: &str) -> Vec<Edit> {
    struct V(Vec<Edit>);
    impl<'ast> Visit<'ast> for V {
        fn visit_attribute(&mut self, a: &'ast syn::Attribute) {
            if ["no_mangle", "export_name", "link_section"].iter().any(|n| a.path().is_ident(n)) {
                self.0.push((a.meta.span().byte_range(), format!("unsafe({})", toks(&a.meta))));
            }
        }
    }
    let Some(ast) = parse(text) else { return vec![] };
    let mut v = V(vec![]);
    v.visit_file(&ast);
    v.0
}

/// `serde_json::to_string_pretty(all)`, `all: &[T]` (sculta-cad). `slice`: `::<[_]>` yazılmış yerler mi aranıyor.
fn json_calls(text: &str, slice: bool, new: impl Fn(&str, &str) -> String) -> Vec<Edit> {
    struct V(bool, Vec<(std::ops::Range<usize>, String, std::ops::Range<usize>)>);
    impl<'ast> Visit<'ast> for V {
        fn visit_expr_call(&mut self, c: &'ast syn::ExprCall) {
            if let syn::Expr::Path(p) = &*c.func
                && p.path.segments.len() == 2
                && p.path.segments[0].ident == "serde_json"
                && ["to_string", "to_string_pretty", "to_vec", "to_vec_pretty"].iter().any(|n| p.path.segments[1].ident == n)
                && let Some(syn::Expr::Path(a)) = c.args.first()
                && if self.0 { toks(&p.path.segments[1].arguments) == ":: < [_] >" } else { p.path.segments[1].arguments.is_none() }
            {
                self.1.push((c.span().byte_range(), p.path.segments[1].ident.to_string(), a.span().byte_range()));
            }
            visit::visit_expr_call(self, c);
        }
        // `println!("{}", serde_json::to_string(x))`: değerleri virgülle ayrılan makro.
        fn visit_macro(&mut self, m: &'ast syn::Macro) {
            if let Ok(args) = m.parse_body_with(syn::punctuated::Punctuated::<syn::Expr, syn::Token![,]>::parse_terminated) {
                let mut inner = V(self.0, vec![]);
                args.iter().for_each(|e| inner.visit_expr(e));
                self.1.append(&mut inner.1);
            }
        }
    }
    let Some(ast) = parse(text) else { return vec![] };
    let mut v = V(slice, vec![]);
    v.visit_file(&ast);
    v.1.into_iter().map(|(r, f, a)| (r, new(&f, &text[a]))).collect()
}

fn asked_slices(text: &str) -> Vec<Edit> {
    json_calls(text, false, |f, a| format!("serde_json::{f}::<[_]>({a})"))
}

fn slices_as_values(text: &str) -> Vec<Edit> {
    json_calls(text, true, |f, a| format!("serde_json::{f}(&{a})"))
}

fn call_args(text: &str, is: impl Fn(&syn::Expr) -> bool, new: impl Fn(&str) -> String) -> Vec<Edit> {
    struct V<F>(F, Vec<std::ops::Range<usize>>);
    impl<'ast, F: Fn(&syn::Expr) -> bool> Visit<'ast> for V<F> {
        fn visit_expr(&mut self, e: &'ast syn::Expr) {
            if (self.0)(e) {
                self.1.push(e.span().byte_range());
            }
            visit::visit_expr(self, e);
        }
    }
    let Some(ast) = parse(text) else { return vec![] };
    let mut v = V(is, vec![]);
    v.visit_file(&ast);
    v.1.into_iter().map(|r| (r.clone(), new(&text[r]))).collect()
}

/// `topics.iter().any(|t| t == "normals")`, `t: &Value` (sculta-mcp). Başka tipte ya derlenmez ya da anlamı aynıdır.
fn values_with_text(text: &str) -> Vec<Edit> {
    if !text.contains("serde_json") && !text.contains("Value") {
        return vec![];
    }
    struct V(Vec<Edit>);
    impl<'ast> Visit<'ast> for V {
        fn visit_expr_closure(&mut self, c: &'ast syn::ExprClosure) {
            if let ([syn::Pat::Ident(p)], syn::Expr::Binary(b)) = (&c.inputs.iter().cloned().collect::<Vec<_>>()[..], &*c.body)
                && matches!(b.op, syn::BinOp::Eq(_) | syn::BinOp::Ne(_))
                && matches!(&*b.left, syn::Expr::Path(l) if l.path.is_ident(&p.ident))
                && matches!(&*b.right, syn::Expr::Lit(syn::ExprLit { lit: syn::Lit::Str(_), .. }))
            {
                let r = b.left.span().byte_range();
                self.0.push((r, format!("*{}", p.ident)));
            }
            visit::visit_expr_closure(self, c);
        }
        // `assert!(v.iter().any(|t| t == "x"), ..)`
        fn visit_macro(&mut self, m: &'ast syn::Macro) {
            if m.path.is_ident("assert")
                && let Ok(args) = m.parse_body_with(syn::punctuated::Punctuated::<syn::Expr, syn::Token![,]>::parse_terminated)
            {
                let mut inner = V(vec![]);
                args.iter().for_each(|a| inner.visit_expr(a));
                self.0.extend(inner.0);
            }
        }
    }
    let Some(ast) = parse(text) else { return vec![] };
    let mut v = V(vec![]);
    v.visit_file(&ast);
    v.0
}

/// `ptr::eq(a, b)`, ikisi de `&str`: Rattle'da işaretçi yalnız boyutlu tipe. Ara bağ, tipin tam `&str` olmasını ister
/// (`&String` metne çevrilirse başka adres karşılaştırılırdı).
fn same_text(text: &str) -> Vec<Edit> {
    same_unsized(text, "&str")
}
fn same_slice(text: &str) -> Vec<Edit> {
    same_unsized(text, "&[_]")
}
fn same_unsized(text: &str, ty: &str) -> Vec<Edit> {
    struct V<'a>(&'a str, Vec<Edit>, &'a str);
    impl<'ast> Visit<'ast> for V<'_> {
        fn visit_expr_call(&mut self, c: &'ast syn::ExprCall) {
            if toks(&c.func).ends_with("ptr :: eq") && c.args.len() == 2 {
                let of = |k: usize| &self.0[c.args[k].span().byte_range()];
                let new = format!("{{ let r2r = ({}, {}); let (a, b): ({}, {}) = r2r; a.as_ptr() == b.as_ptr() && a.len() == b.len() }}", of(0), of(1), self.2, self.2);
                self.1.push((c.span().byte_range(), new));
            }
            visit::visit_expr_call(self, c);
        }
    }
    let Some(ast) = parse(text) else { return vec![] };
    let mut v = V(text, vec![], ty);
    v.visit_file(&ast);
    v.1
}

/// `style::BUILTIN.iter()`, `pub const BUILTIN: [&str; 30]` başka crate'te (fl0wers-mcp): başvurusu gizli bir statiğe gider,
/// kanıt onun değerini görmez. `{ .. }` sabitin kopyasını verir. Kopyalanamayan ya da deyimden uzun yaşaması gereken yer
/// derlenmez, orada dokunulmaz.
fn foreign_constants(text: &str) -> Vec<Edit> {
    struct V<'a>(&'a str, Vec<String>, Vec<Edit>);
    impl<'ast> Visit<'ast> for V<'_> {
        fn visit_expr_method_call(&mut self, m: &'ast syn::ExprMethodCall) {
            if let syn::Expr::Path(p) = &*m.receiver
                && p.path.segments.len() > 1
                && self.1.iter().any(|n| p.path.segments[0].ident == n.as_str())
                && p.path.segments.last().is_some_and(|s| {
                    let s = s.ident.to_string();
                    s.len() > 1 && !s.chars().any(|c| c.is_lowercase())
                })
            {
                let r = p.span().byte_range();
                self.2.push((r.clone(), format!("{{ {} }}", &self.0[r])));
            }
            visit::visit_expr_method_call(self, m);
        }
    }
    let Some(ast) = parse(text) else { return vec![] };
    let mut names = vec![];
    for i in &ast.items {
        if let syn::Item::Use(u) = i
            && let syn::UseTree::Path(p) = &u.tree
            && !["crate", "self", "super", "std", "core", "alloc"].contains(&p.ident.to_string().as_str())
        {
            imported(&p.tree, &p.ident.to_string(), &mut names);
        }
    }
    let mut v = V(text, names, vec![]);
    v.visit_file(&ast);
    v.2
}

/// `use a::{b, c as d, e::{self}}`'nin getirdiği adlar; `last`, `self`'in adı.
fn imported(t: &syn::UseTree, last: &str, out: &mut Vec<String>) {
    match t {
        syn::UseTree::Path(p) => imported(&p.tree, &p.ident.to_string(), out),
        syn::UseTree::Name(n) if n.ident == "self" => out.push(last.to_string()),
        syn::UseTree::Name(n) => out.push(n.ident.to_string()),
        syn::UseTree::Rename(r) => out.push(r.rename.to_string()),
        syn::UseTree::Group(g) => g.items.iter().for_each(|t| imported(t, last, out)),
        syn::UseTree::Glob(_) => {}
    }
}

/// `is_some_and(|on| !std::ptr::eq(on, m))` (kımıltı): `m` kapanışa yakalanmış; işaretçiye çevrildiği yerde kanıt "bu yer hâlâ
/// geçerli mi" diye sorar ve kapanışın içinden göremez. İşlevin parametresinde soru kalmaz; `T: Sized` olduğundan metin ve
/// dilimde derlenmez, orada dokunulmaz.
fn same_in_closure(text: &str) -> Vec<Edit> {
    struct V<'a>(&'a str, usize, Vec<Edit>);
    impl<'ast> Visit<'ast> for V<'_> {
        fn visit_expr_closure(&mut self, c: &'ast syn::ExprClosure) {
            self.1 += 1;
            visit::visit_expr_closure(self, c);
            self.1 -= 1;
        }
        // İç işlevin kendi gövdesi (kuralın yazdığı da) kapanış değildir.
        fn visit_item_fn(&mut self, f: &'ast syn::ItemFn) {
            let depth = std::mem::take(&mut self.1);
            visit::visit_item_fn(self, f);
            self.1 = depth;
        }
        fn visit_expr_call(&mut self, c: &'ast syn::ExprCall) {
            if self.1 > 0 && toks(&c.func).ends_with("ptr :: eq") && c.args.len() == 2 {
                let r = c.span().byte_range();
                let args = &self.0[c.args.span().byte_range()];
                let f = &self.0[c.func.span().byte_range()];
                self.2.push((r, format!("{{ fn r2r_ayni<T>(a: &T, b: &T) -> bool {{ {f}(a, b) }} r2r_ayni({args}) }}")));
            }
            visit::visit_expr_call(self, c);
        }
    }
    let Some(ast) = parse(text) else { return vec![] };
    let mut v = V(text, 0, vec![]);
    v.visit_file(&ast);
    v.2
}

/// `h.join().unwrap_or_else(|p| std::panic::resume_unwind(p))`: Rattle'da panik zaten programı durdurur, yük taşınmaz.
fn resumed_panics(text: &str) -> Vec<Edit> {
    struct V<'a>(&'a str, Vec<Edit>);
    impl<'ast> Visit<'ast> for V<'_> {
        fn visit_expr_call(&mut self, c: &'ast syn::ExprCall) {
            let r = c.span().byte_range();
            let done = self.0[..r.start].trim_end().ends_with("#[cfg(not(feature = \"rattle\"))]");
            if !done && toks(&c.func).ends_with("panic :: resume_unwind") && c.args.len() == 1 {
                let new = format!(
                    "{{\n#[cfg(not(feature = \"rattle\"))]\n{};\n#[cfg(feature = \"rattle\")]\n{{\nlet _ = {};\npanic!(\"iş parçacığı panikledi\");\n}}\n}}",
                    &self.0[r.clone()],
                    &self.0[c.args[0].span().byte_range()]
                );
                self.1.push((r, new));
            }
            visit::visit_expr_call(self, c);
        }
    }
    let Some(ast) = parse(text) else { return vec![] };
    let mut v = V(text, vec![]);
    v.visit_file(&ast);
    v.1
}

/// `char::from_u32_unchecked(s)` (unicode-normalization, utf8parse), `table.get_unchecked(i)` (unicode-ident),
/// `unreachable_unchecked()`: Rattle'da elle kanıt ister. UTF-8 dönüşümündeki gibi: Rust'ta aynı denetimsiz çağrı, Rattle'da
/// denetimli karşılığı. Koşul sağlanıyorsa sonuç aynıdır; sağlanmıyorsa Rust'ta tanımsız davranış, Rattle'da panik olur.
fn unchecked_calls(before: &Texts, li: usize, attempt: Attempt) -> Outcome {
    const MODULE: &str = r#"
// rust2rattle: denetimsiz çağrılar. Rust'ta aynısı; Rattle derlemesinde denetimli karşılığı (elle kanıt gerekmez).
#[doc(hidden)]
#[allow(dead_code, unused_unsafe, unsafe_code)]
pub(crate) mod __r2r_denetim {
    #[cfg(not(feature = "rattle"))]
    mod with {
        #[inline(always)]
        pub(crate) const unsafe fn char_of(code: u32) -> char {
            unsafe { ::core::char::from_u32_unchecked(code) }
        }
        #[inline(always)]
        pub(crate) unsafe fn get<T>(items: &[T], at: usize) -> &T {
            unsafe { items.get_unchecked(at) }
        }
        #[inline(always)]
        pub(crate) unsafe fn get_mut<T>(items: &mut [T], at: usize) -> &mut T {
            unsafe { items.get_unchecked_mut(at) }
        }
        #[inline(always)]
        pub(crate) unsafe fn some<T>(it: Option<T>) -> T {
            unsafe { it.unwrap_unchecked() }
        }
@NZ_RUST        #[inline(always)]
        pub(crate) unsafe fn never() -> ! {
            unsafe { ::core::hint::unreachable_unchecked() }
        }
    }
    #[cfg(feature = "rattle")]
    mod with {
        #[inline(always)]
        pub(crate) const fn char_of(code: u32) -> char {
            match char::from_u32(code) {
                Some(it) => it,
                None => unreachable!(),
            }
        }
        #[inline(always)]
        pub(crate) fn get<T>(items: &[T], at: usize) -> &T {
            &items[at]
        }
        #[inline(always)]
        pub(crate) fn get_mut<T>(items: &mut [T], at: usize) -> &mut T {
            &mut items[at]
        }
        #[inline(always)]
        pub(crate) fn some<T>(it: Option<T>) -> T {
            match it {
                Some(it) => it,
                None => unreachable!(),
            }
        }
@NZ_RATTLE        #[inline(always)]
        pub(crate) fn never() -> ! {
            unreachable!()
        }
    }
    #[allow(unused_imports)]
    pub(crate) use with::{char_of, get, get_mut, never, some@NZ_NAMES};
}
"#;
    let found = |text: &str| -> Vec<Edit> {
        if !text.contains("_unchecked") {
            return vec![];
        }
        struct V<'a>(&'a str, Vec<Edit>);
        impl<'ast> Visit<'ast> for V<'_> {
            fn visit_item_mod(&mut self, m: &'ast syn::ItemMod) {
                // Kendi yardımcılarımız zaten iki biçimli.
                if !m.ident.to_string().starts_with("__r2r") && !off_in_rattle(&m.attrs) {
                    visit::visit_item_mod(self, m);
                }
            }
            fn visit_expr_call(&mut self, c: &'ast syn::ExprCall) {
                let f = toks(&c.func).replace(' ', "");
                let to = match f.rsplit("::").next() {
                    Some("from_u32_unchecked") if f.contains("char::") => Some("char_of"),
                    Some("unreachable_unchecked") => Some("never"),
                    _ => None,
                };
                if let Some(to) = to {
                    self.1.push((c.func.span().byte_range(), format!("crate::__r2r_denetim::{to}")));
                }
                visit::visit_expr_call(self, c);
            }
            fn visit_expr_method_call(&mut self, m: &'ast syn::ExprMethodCall) {
                let to = match m.method.to_string().as_str() {
                    "get_unchecked" => Some(("get", "&")),
                    "get_unchecked_mut" => Some(("get_mut", "&mut ")),
                    _ => None,
                };
                if m.method == "unwrap_unchecked" && m.args.is_empty() {
                    self.1.push((m.span().byte_range(), format!("crate::__r2r_denetim::some({})", &self.0[m.receiver.span().byte_range()])));
                    return;
                }
                if let (Some((to, by)), 1) = (to, m.args.len()) {
                    let (r, a) = (m.receiver.span().byte_range(), m.args[0].span().byte_range());
                    self.1.push((m.span().byte_range(), format!("crate::__r2r_denetim::{to}({by}{}, {})", &self.0[r], &self.0[a])));
                    return;
                }
                visit::visit_expr_method_call(self, m);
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
        let Some(ast) = parse(text) else { return vec![] };
        let mut v = V(text, vec![]);
        v.visit_file(&ast);
        v.1.extend(unchecked_paths(text));
        v.1.extend(unchecked_in_macros(text));
        v.1
    };
    if before.iter().all(|(_, t)| found(t).is_empty()) || before.iter().any(|(_, t)| t.contains("mod __r2r_denetim")) {
        return None;
    }
    need_feature(before);
    let mut withal = before.clone();
    withal[li].1.push_str(&with_nonzero(MODULE, before));
    let r = each_edit(&withal, attempt, found, "denetimsiz çağrı Rattle'da denetimli karşılığıyla");
    if !matches!(r, Some(Ok(_))) {
        crate::dilim::write_all(before);
    }
    r
}

/// `macro_rules! next { ($at:expr) => {{ let b = *input.haystack().get_unchecked($at); .. }} }` (regex-automata): makronun
/// gövdesi ifade ağacında görünmez, çağrı metninden bulunur.
fn unchecked_in_macros(text: &str) -> Vec<Edit> {
    text.match_indices(".get_unchecked($")
        .filter_map(|(at, m)| {
            let from = text[..at].rfind(|c: char| !(c.is_alphanumeric() || "_.()".contains(c)))? + 1;
            let arg = at + m.len() - 1;
            let end = arg + text[arg..].find(')')?;
            let name = &text[arg + 1..end];
            let recv = &text[from..at];
            let ok = text[..from].ends_with('*')
                && recv.starts_with(|c: char| c.is_alphabetic())
                && recv.matches('(').count() == recv.matches(')').count()
                && name.chars().all(|c| c.is_alphanumeric() || c == '_');
            ok.then(|| (from..end + 1, format!("crate::__r2r_denetim::get(&{recv}, ${name})")))
        })
        .collect()
}

/// `NonZeroU16::new_unchecked(x)` için yalnız crate'in kullandığı genişlikler.
fn with_nonzero(module: &str, before: &Texts) -> String {
    let (mut rust, mut rattle, mut names) = (String::new(), String::new(), String::new());
    for (ty, int) in NONZERO {
        if !before.iter().any(|(_, t)| unchecked_paths(t).iter().any(|(_, n)| n.ends_with(&format!("nonzero_{int}")))) {
            continue;
        }
        rust.push_str(&format!("        #[inline(always)]\n        pub(crate) const unsafe fn nonzero_{int}(it: {int}) -> ::core::num::{ty} {{\n            unsafe {{ ::core::num::{ty}::new_unchecked(it) }}\n        }}\n"));
        rattle.push_str(&format!("        #[inline(always)]\n        pub(crate) const fn nonzero_{int}(it: {int}) -> ::core::num::{ty} {{\n            match ::core::num::{ty}::new(it) {{\n                Some(it) => it,\n                None => unreachable!(),\n            }}\n        }}\n"));
        names.push_str(&format!(", nonzero_{int}"));
    }
    module.replace("@NZ_RUST", &rust).replace("@NZ_RATTLE", &rattle).replace("@NZ_NAMES", &names)
}

const NONZERO: [(&str, &str); 6] = [("NonZeroU8", "u8"), ("NonZeroU16", "u16"), ("NonZeroU32", "u32"), ("NonZeroU64", "u64"), ("NonZeroU128", "u128"), ("NonZeroUsize", "usize")];

/// Makro gövdelerinde de aranan yollar: `NonZeroU16::new_unchecked(` (her yerde), `char::from_u32_unchecked(` (yalnız
/// makroda; dışarıdakini çağrı gezgini bulur).
fn unchecked_paths(text: &str) -> Vec<Edit> {
    use proc_macro2::{TokenStream, TokenTree as T};
    fn walk(ts: TokenStream, in_macro: bool, out: &mut Vec<Edit>) {
        let v: Vec<T> = ts.into_iter().collect();
        let name = |k: usize| if let Some(T::Ident(i)) = v.get(k) { i.to_string() } else { String::new() };
        let colons = |k: usize| matches!((v.get(k), v.get(k + 1)), (Some(T::Punct(a)), Some(T::Punct(b))) if a.as_char() == ':' && b.as_char() == ':');
        let mut k = 0;
        while k < v.len() {
            if name(k) == "mod" && name(k + 1).starts_with("__r2r") {
                k += 3;
                continue;
            }
            if let T::Group(g) = &v[k] {
                let inside = in_macro || k >= 3 && name(k - 3) == "macro_rules";
                walk(g.stream(), inside, out);
            }
            if let T::Ident(_) = &v[k]
                && (k < 2 || !colons(k - 2) || k < 3 || !matches!(v[k - 3], T::Ident(_)))
            {
                // Yolun sonu.
                let mut e = k;
                while colons(e + 1) && matches!(v.get(e + 3), Some(T::Ident(_))) {
                    e += 3;
                }
                if e > k && matches!(v.get(e + 1), Some(T::Group(_))) {
                    let (last, ty) = (name(e), name(e - 3));
                    let to = match last.as_str() {
                        "new_unchecked" => NONZERO.iter().find(|n| n.0 == ty).map(|n| format!("nonzero_{}", n.1)),
                        "from_u32_unchecked" if in_macro && ty == "char" => Some("char_of".into()),
                        _ => None,
                    };
                    if let Some(to) = to {
                        let from = if k >= 2 && colons(k - 2) { k - 2 } else { k };
                        let r = v[from].span().byte_range().start..v[e].span().byte_range().end;
                        out.push((r, format!("{}crate::__r2r_denetim::{to}", if in_macro { "$" } else { "" })));
                    }
                }
                k = e;
            }
            k += 1;
        }
    }
    if !text.contains("_unchecked(") {
        return vec![];
    }
    let mut out = vec![];
    if let Ok(ts) = text.parse::<TokenStream>() {
        walk(ts, false, &mut out);
    }
    out
}

/// `impl Iterator for .. { fn count(self) -> usize { self.size_hint().0 } }` (tinyvec, regex, utf8_iter): trait'in hazır
/// yöntemi aynı sonucu verir, bunlar yalnız hızlıdır. Rattle'ın trait'i sonucun doğru olduğunun da kanıtını ister (o ise
/// `next`'in ne verdiğine dair sözleşme gerektirir). Kanıtlı hedefte hazır yönteme dönülür; öbür derlemelerde aynen kalır.
fn quick_overrides(text: &str) -> Vec<Edit> {
    use proc_macro2::{Delimiter, TokenStream, TokenTree as T};
    fn names(tr: &str) -> Option<&'static [&'static str]> {
        match tr {
            "Iterator" => Some(&["count", "last", "nth"]),
            "DoubleEndedIterator" => Some(&["nth_back"]),
            _ => None,
        }
    }
    /// Impl gövdesi: yöntemler doğrudan ya da bir makro çağrısının (`impl_mirrored! { .. }`) içinde.
    fn body(ts: TokenStream, of: &[&str], out: &mut Vec<Edit>) {
        let v: Vec<T> = ts.into_iter().collect();
        for (k, t) in v.iter().enumerate() {
            match t {
                T::Ident(f) if f == "fn" => {
                    if let Some(T::Ident(m)) = v.get(k + 1)
                        && of.contains(&m.to_string().as_str())
                    {
                        let at = f.span().byte_range().start;
                        out.push((at..at, format!("#[cfg(not(feature = \"{}\"))]\n    ", crate::soyut::PROOF_FEATURE)));
                    }
                }
                T::Group(g) if g.delimiter() == Delimiter::Brace && matches!(k.checked_sub(1).and_then(|k| v.get(k)), Some(T::Punct(p)) if p.as_char() == '!') => {
                    body(g.stream(), of, out)
                }
                _ => {}
            }
        }
    }
    fn walk(ts: TokenStream, out: &mut Vec<Edit>) {
        let mut found: Option<&'static [&'static str]> = None;
        let mut last = String::new();
        let mut inside = false;
        for t in ts {
            match &t {
                T::Ident(i) if i == "impl" => (inside, found) = (true, None),
                T::Ident(i) if i == "for" && inside && found.is_none() => found = names(&last),
                T::Ident(i) => last = i.to_string(),
                T::Group(g) if g.delimiter() == Delimiter::Brace && inside && found.is_some() => {
                    body(g.stream(), found.unwrap(), out);
                    (inside, found) = (false, None);
                }
                T::Group(g) => {
                    if g.delimiter() == Delimiter::Brace {
                        inside = false;
                    }
                    walk(g.stream(), out);
                }
                _ => {}
            }
        }
    }
    /// Gövdesi yalnız trait yöntemleri olan makro (`impl Iterator for X { iterator_methods!(f); }`, indexmap): kolunda
    /// `next` yazan `Iterator`'ın, `next_back` yazan `DoubleEndedIterator`'ın yöntemlerini veriyor.
    fn method_macros(ts: TokenStream, out: &mut Vec<Edit>) {
        let v: Vec<T> = ts.into_iter().collect();
        for w in v.windows(4) {
            let [T::Ident(m), T::Punct(_), T::Ident(_), T::Group(arms)] = w else { continue };
            if m != "macro_rules" {
                continue;
            }
            for arm in arms.stream() {
                let T::Group(g) = arm else { continue };
                let inner: Vec<T> = g.stream().into_iter().collect();
                let has = |n: &str| inner.windows(2).any(|w| matches!(w, [T::Ident(f), T::Ident(m)] if f == "fn" && m == n));
                let whole = g.delimiter() == Delimiter::Brace && !inner.iter().any(|t| matches!(t, T::Ident(i) if i == "impl"));
                let of = [("next", "Iterator"), ("next_back", "DoubleEndedIterator")];
                for (_, tr) in of.iter().filter(|(n, _)| whole && has(n)) {
                    body(g.stream(), names(tr).unwrap(), out);
                }
            }
        }
    }
    if !text.contains("Iterator for") && !text.contains("macro_rules!") {
        return vec![];
    }
    let Ok(ts) = text.parse::<TokenStream>() else { return vec![] };
    let mut out = vec![];
    walk(ts.clone(), &mut out);
    method_macros(ts, &mut out);
    // Yeniden çalıştırmada zaten kapalı olana dokunma.
    out.retain(|(r, new): &Edit| !text[..r.start].trim_end().ends_with(new.trim_end()));
    out
}

/// `fn _static_assert() { $( let _ = mem::transmute::<[u8; $bool as usize], u8>; )+ }` (percent-encoding): eski derleme anı
/// denetimi. Bugünkü karşılığı `assert!`; Rattle'da `transmute`'un göstericisinin kanıtı yok.
fn transmute_asserts(text: &str) -> Vec<Edit> {
    let Some(from) = text.find("fn _static_assert() {") else { return vec![] };
    let Some(end) = text[from..].find(")+\n").and_then(|i| text[from + i..].find('}').map(|j| from + i + j + 1)) else { return vec![] };
    let body: String = text[from..end].split_whitespace().collect::<Vec<_>>().join(" ");
    if body != "fn _static_assert() { $( let _ = mem::transmute::<[u8; $bool as usize], u8>; )+ }" {
        return vec![];
    }
    let mut out = vec![(from..end, "$( const _: () = assert!($bool); )+".to_string())];
    // `mem` artık kullanılmıyorsa içe aktarması uyarı verir.
    let rest = format!("{}{}", &text[..from], &text[end..]);
    if rest.matches("mem::").count() == 0 {
        if let Some(i) = text.find("use core::{mem, ") {
            out.push((i..i + "use core::{mem, ".len(), "use core::{".into()));
        } else if let Some(i) = text.find("use core::mem;\n") {
            out.push((i..i + "use core::mem;\n".len(), String::new()));
        }
    }
    // İkisi tek değişiklik olmalı: ayrı denenirse biri uyarıyla kalır.
    out.sort_by_key(|e| e.0.start);
    match &out[..] {
        [a, b] => vec![(a.0.start..b.0.end, format!("{}{}{}", a.1, &text[a.0.end..b.0.start], b.1))],
        _ => out,
    }
}

/// Alansız enum'ların sayı → ad eşlemesi.
fn unit_enums(items: &[&syn::Item]) -> std::collections::HashMap<String, Vec<(u32, String)>> {
    let mut enums: std::collections::HashMap<String, Vec<(u32, String)>> = Default::default();
    for i in items {
        let syn::Item::Enum(e) = i else { continue };
        let mut next = 0;
        let mut all = vec![];
        for v in &e.variants {
            if let Some((_, syn::Expr::Lit(l))) = &v.discriminant
                && let syn::Lit::Int(n) = &l.lit
            {
                next = n.base10_parse().unwrap_or(u32::MAX);
            } else if v.discriminant.is_some() {
                next = u32::MAX;
            }
            if !matches!(v.fields, syn::Fields::Unit) || next > 255 {
                all.clear();
                break;
            }
            all.push((next, v.ident.to_string()));
            next += 1;
        }
        if !all.is_empty() {
            enums.insert(e.ident.to_string(), all);
        }
    }
    enums
}

/// `macro_rules! byte_methods { ($byte:ident) => { unsafe fn new_unchecked($byte: u8) -> Self { transmute($byte) } } }`
/// ve `impl Ascii { byte_methods!(ascii); }` (utf_types): enum'lar makronun çağrıldığı yerden bilinir.
fn enums_from_bits_in_macros(text: &str) -> Vec<Edit> {
    if !text.contains("transmute($") {
        return vec![];
    }
    let Some(ast) = parse(text) else { return vec![] };
    let mut items = vec![];
    items_deep(&ast.items, &mut items);
    let enums = unit_enums(&items);
    let mut out = vec![];
    let mut given: Vec<String> = vec![];
    for m in &items {
        let syn::Item::Macro(m) = m else { continue };
        let Some(name) = &m.ident else { continue };
        let r = m.span().byte_range();
        let src = &text[r.clone()];
        let mut here = vec![];
        for (at, _) in src.match_indices("transmute($") {
            let Some(end) = src[at..].find(')').map(|e| at + e + 1) else { continue };
            let arg = &src[at + "transmute(".len()..end - 1];
            let Some(f) = src[..at].rfind("fn ") else { continue };
            let head = src[f..].split('{').next().unwrap_or("").replace(' ', "");
            if !head.contains(&format!("({arg}:u8)->Self")) {
                continue;
            }
            let from = src[..at].rfind(|c: char| !c.is_alphanumeric() && c != ':' && c != '_').map_or(0, |i| i + 1);
            here.push((
                r.start + from..r.start + end,
                format!("{{ #[cfg(not(feature = \"rattle\"))] {{ {} }} #[cfg(feature = \"rattle\")] {{ Self::__r2r_from_bits({arg}) }} }}", &src[from..end]),
            ));
        }
        if here.is_empty() {
            continue;
        }
        let users: Vec<&syn::ItemImpl> = items
            .iter()
            .filter_map(|i| if let syn::Item::Impl(i) = i { Some(i) } else { None })
            .filter(|i| i.items.iter().any(|x| matches!(x, syn::ImplItem::Macro(x) if x.mac.path.is_ident(name))))
            .collect();
        // Makro başka makrodan ya da enum olmayan bir tipte de çağrılıyorsa eşleme eksik kalırdı.
        let calls = text.matches(&format!("{name}!")).count();
        if users.is_empty() || calls != users.len() || !users.iter().all(|u| enums.contains_key(&toks(&u.self_ty))) {
            continue;
        }
        out.extend(here);
        for u in users {
            let ty = toks(&u.self_ty);
            if given.contains(&ty) {
                continue;
            }
            let arms: String = enums[&ty].iter().map(|(n, v)| format!("            {n} => Self::{v},\n")).collect();
            let end = u.span().byte_range().end;
            out.push((end..end, format!("\n\n// rust2rattle: Rattle'da `transmute` yerine sayıları tek tek eşleyen `match`.\n#[cfg(feature = \"rattle\")]\nimpl {ty} {{\n    const fn __r2r_from_bits(bits: u8) -> Self {{\n        match bits {{\n{arms}            _ => unreachable!(),\n        }}\n    }}\n}}")));
            given.push(ty);
        }
    }
    // Makro ile eşlemeler tek değişiklik olmalı.
    if out.is_empty() {
        return out;
    }
    vec![(0..text.len(), crate::soyut::apply(text, out))]
}

/// `mem::transmute::<u8, State>(delta & 0x0f)`, `#[repr(u8)] enum State { A = 0, .. }` (anstyle-parse): Rattle'da elle kanıt
/// ister. Orada aynı sayıları tek tek eşleyen `match`; tanımsız sayı Rust'ta tanımsız davranıştır, Rattle'da panik.
fn enums_from_bits(text: &str) -> Vec<Edit> {
    let loaded = text.contains("transmute(") && text.contains(".load(");
    if !loaded && !text.contains("transmute::<u8, ") {
        return vec![];
    }
    let Some(ast) = parse(text) else { return vec![] };
    let mut items = vec![];
    items_deep(&ast.items, &mut items);
    let enums = unit_enums(&items);
    // `fn max_level() -> LevelFilter { unsafe { mem::transmute(MAX.load(Relaxed)) } }` (log): tür dönüş tipinden bellidir.
    let mut tails = std::collections::HashMap::new();
    for i in items.iter().filter(|_| loaded) {
        let syn::Item::Fn(f) = i else { continue };
        if let syn::ReturnType::Type(_, t) = &f.sig.output
            && let [.., syn::Stmt::Expr(syn::Expr::Unsafe(u), None)] = &f.block.stmts[..]
            && let [syn::Stmt::Expr(syn::Expr::Call(c), None)] = &u.block.stmts[..]
            && toks(&c.func).replace(' ', "").rsplit("::").next() == Some("transmute")
            && matches!(c.args.first(), Some(syn::Expr::MethodCall(m)) if m.method == "load")
        {
            tails.insert(c.span().byte_range().start, toks(t));
        }
    }
    let mut v = Calls(
        text,
        |c: &syn::ExprCall, src: &str| {
            let f = toks(&c.func).replace(' ', "");
            let name = match tails.get(&c.span().byte_range().start) {
                Some(t) => t,
                None => f.strip_suffix('>')?.rsplit_once("transmute::<u8,")?.1,
            };
            let arms: String = enums.get(name)?.iter().map(|(n, v)| format!("{n} => {name}::{v}, ")).collect();
            let r = c.span().byte_range();
            Some((
                r.clone(),
                format!("{{ #[cfg(not(feature = \"rattle\"))] {{ {} }} #[cfg(feature = \"rattle\")] {{ match {} {{ {arms}_ => unreachable!() }} }} }}", &src[r], toks(&c.args[0])),
            ))
        },
        vec![],
    );
    v.visit_file(&ast);
    v.2
}

/// `assert_eq!(Cow::from(x), Cow::Borrowed(b"foo"))` (percent-encoding): Rattle'da `Cow<[u8; 3]>` yok, dilim olarak yazılır.
fn byte_cows(text: &str) -> Vec<Edit> {
    text.match_indices("Cow::Borrowed(b\"")
        .filter_map(|(i, m)| {
            let from = i + m.len() - 2;
            let end = from + 2 + text[from + 2..].find('"')? + 1;
            text[end..].starts_with(')').then(|| (from..end, format!("&{}[..]", &text[from..end])))
        })
        .collect()
}

/// `if let Some(stamp) = lock.optimistic_read() { let val = ptr::read_volatile(..); if lock.validate_read(stamp) { return .. } }`
/// (crossbeam-utils'in `AtomicCell`'i): Rattle'da `read_volatile` yok. Dal yalnız hızlandırmadır; arkasından gelen kilitli
/// yol her zaman doğrudur.
fn racy_reads(text: &str) -> Vec<Edit> {
    if !text.contains("read_volatile(") {
        return vec![];
    }
    // Makro gövdesinde de olabilir: metinde `if`'in başı ve ayracının sonu.
    text.match_indices("if let Some(stamp) = ")
        .filter_map(|(i, _)| {
            let open = i + text[i..].find('{')?;
            let mut depth = 0;
            let close = text[open..].char_indices().find_map(|(j, c)| {
                match c {
                    '{' => depth += 1,
                    '}' => depth -= 1,
                    _ => {}
                }
                (depth == 0).then_some(open + j + 1)
            })?;
            let body = &text[open..close];
            let quick = body.contains("read_volatile(") && body.contains("return ") && !text[close..].trim_start().starts_with("else");
            quick.then(|| (i..i, "#[cfg(not(feature = \"rattle\"))] // rattle-tr: Rattle'da `read_volatile` yok\n            ".into()))
        })
        .collect()
}

/// `fn scope(..) -> thread::Result<R> { .. Err(Box::new(panics)) }` (crossbeam-utils): Rattle'da panik programı durdurur,
/// `thread::Result`'ın hatası boş bir tiptir. O dala Rust'ta yalnız yakalanmış panikle gelinir.
fn caught_panics(text: &str) -> Vec<Edit> {
    if !text.contains("thread::Result<") {
        return vec![];
    }
    let Some(ast) = parse(text) else { return vec![] };
    let mut items = vec![];
    items_deep(&ast.items, &mut items);
    let mut out = vec![];
    for i in items {
        let syn::Item::Fn(f) = i else { continue };
        if off_in_rattle(&f.attrs) || !toks(&f.sig.output).contains("thread :: Result <") {
            continue;
        }
        let mut v = Calls(
            text,
            |c: &syn::ExprCall, src: &str| {
                (toks(&c.func) == "Err" && c.args.first().is_some_and(|a| toks(a).starts_with("Box :: new ("))).then(|| {
                    let r = c.span().byte_range();
                    (r.clone(), format!("{{\n                    #[cfg(not(feature = \"rattle\"))]\n                    {{ {} }}\n                    #[cfg(feature = \"rattle\")]\n                    {{ unreachable!() }}\n                }}", &src[r]))
                })
            },
            vec![],
        );
        v.visit_block(&f.block);
        out.extend(v.2);
    }
    out
}

/// `#[derive(Debug)] struct ScopedThreadBuilder { scope: .., builder: thread::Builder }`: Rattle'ın `Builder`'ı `Debug` değil.
fn opaque_debug(text: &str) -> Vec<Edit> {
    if !text.contains("thread::Builder") {
        return vec![];
    }
    let Some(ast) = parse(text) else { return vec![] };
    let mut items = vec![];
    items_deep(&ast.items, &mut items);
    let mut out = vec![];
    for i in items {
        let syn::Item::Struct(s) = i else { continue };
        let Some(d) = s.attrs.iter().find(|a| toks(*a).replace(' ', "") == "#[derive(Debug)]") else { continue };
        if !s.fields.iter().any(|f| toks(&f.ty) == "thread :: Builder") {
            continue;
        }
        let (gi, gt, gw) = s.generics.split_for_impl();
        let (n, end) = (&s.ident, s.span().byte_range().end);
        out.push((d.span().byte_range(), "#[cfg_attr(not(feature = \"rattle\"), derive(Debug))]".into()));
        out.push((end..end, format!("\n\n#[cfg(feature = \"rattle\")]\nimpl{} ::core::fmt::Debug for {n}{} {} {{\n    fn fmt(&self, f: &mut ::core::fmt::Formatter<'_>) -> ::core::fmt::Result {{\n        f.write_str(\"{n} {{ .. }}\")\n    }}\n}}", toks(&gi), toks(&gt), toks(&gw))));
    }
    // Öznitelik ile impl birlikte denenir.
    match (out.first(), out.last()) {
        (Some(a), Some(b)) if out.len() == 2 => {
            let whole = a.0.start..b.0.end;
            let mid = &text[a.0.end..b.0.start];
            vec![(whole, format!("{}{mid}{}", a.1, b.1))]
        }
        _ => vec![],
    }
}

/// `let a: &AtomicU8; .. a = &*(dst as *const _ as *const _);` (crossbeam-utils): tipi yalnız atanan yerden belli olan
/// dönüşümü Rattle bulamıyor; dönüş tipinden bulunan küçük bir fonksiyonla yazılır (iki dilde aynı).
fn inferred_views(before: &Texts, li: usize, attempt: Attempt) -> Outcome {
    const MODULE: &str = r#"
// rust2rattle: `a = &*(p as *const _ as *const _)`; tip dönüşten bulunur.
#[doc(hidden)]
#[allow(dead_code)]
pub(crate) mod __r2r_bakis {
    #[inline(always)]
    pub(crate) unsafe fn view<'a, T>(at: *const u8) -> &'a T {
        unsafe { &*at.cast::<T>() }
    }
}
"#;
    const TAIL: &str = " as *const _ as *const _)";
    let found = |text: &str| -> Vec<Edit> {
        text.match_indices(TAIL)
            .filter_map(|(i, _)| {
                let from = text[..i].rfind("&*(")?;
                let p = &text[from + 3..i];
                let assigned = text[..from].trim_end().ends_with('=') && !text[..from].trim_end().ends_with("==");
                (assigned && p.chars().all(|c| c.is_alphanumeric() || c == '_')).then(|| (from..i + TAIL.len(), format!("crate::__r2r_bakis::view({p}.cast::<u8>())")))
            })
            .collect()
    };
    if before.iter().all(|(_, t)| found(t).is_empty()) {
        return None;
    }
    let mut withal = before.clone();
    withal[li].1.push_str(MODULE);
    let r = each_edit(&withal, attempt, found, "tipi atamadan belli olan gösterici dönüşümü fonksiyonla yazıldı");
    if !matches!(r, Some(Ok(_))) {
        crate::dilim::write_all(before);
    }
    r
}

/// `trait OsStrExt { fn strip_prefix(&self, ..) -> Option<&OsStr>; }` ve Rattle ikizi `impl<'r2r> OsStrExt for &'r2r OsStr`
/// (clap_lex): orada `&self` başvurunun başvurusu olur, sonuç yerel değişkenin ömrüne bağlanır. Trait'in ikizi ömrü taşır,
/// yöntemler `self` alır (`Copy` başvuru); çağrılar aynı kalır.
fn borrowed_text_traits(before: &Texts, _li: usize, attempt: Attempt) -> Outcome {
    let rattle_only = |attrs: &[syn::Attribute]| attrs.iter().any(|a| toks(a).replace(' ', "") == crate::kalici::RATTLE.replace(' ', ""));
    let mut names: Vec<String> = vec![];
    let mut asts = vec![];
    for (_, t) in before {
        if !t.contains("impl<'r2r> ") {
            continue;
        }
        let Some(ast) = parse(t) else { continue };
        let mut items = vec![];
        items_deep(&ast.items, &mut items);
        for i in items {
            if let syn::Item::Impl(im) = i
                && let Some((None, p, _)) = &im.trait_
                && let Some(n) = p.get_ident()
                && rattle_only(&im.attrs)
                && toks(&im.self_ty).starts_with("& 'r2r ")
            {
                names.push(n.to_string());
            }
        }
        asts.push(ast);
    }
    /// Yazılmamış ömürler ve `'s` (kendi `&'s self`'inin ömrü) → `'r2r`.
    struct Life(Option<String>);
    impl syn::visit_mut::VisitMut for Life {
        fn visit_type_reference_mut(&mut self, r: &mut syn::TypeReference) {
            if r.lifetime.is_none() {
                r.lifetime = Some(syn::parse_quote!('r2r));
            }
            syn::visit_mut::visit_type_reference_mut(self, r);
        }
        fn visit_lifetime_mut(&mut self, l: &mut syn::Lifetime) {
            if self.0.as_deref() == Some(&l.to_string()) || l.ident == "_" {
                *l = syn::parse_quote!('r2r);
            }
        }
    }
    fn owned_self(sig: &mut syn::Signature) -> bool {
        let Some(syn::FnArg::Receiver(r)) = sig.inputs.first() else { return false };
        let Some((_, life)) = &r.reference else { return false };
        if r.mutability.is_some() {
            return false;
        }
        let life = life.as_ref().map(|l| l.to_string());
        sig.inputs[0] = syn::parse_quote!(self);
        syn::visit_mut::VisitMut::visit_return_type_mut(&mut Life(life.clone()), &mut sig.output);
        if let Some(l) = life {
            sig.generics.params = sig.generics.params.clone().into_iter().filter(|p| !matches!(p, syn::GenericParam::Lifetime(x) if x.lifetime.to_string() == l)).collect();
        }
        true
    }
    let mut texts = before.clone();
    let mut done = 0;
    for name in &names {
        // Sınır olarak kullanılıyorsa (`T: OsStrExt`) ömür parametresi eksik kalırdı.
        let mut edits: Vec<(usize, Edit)> = vec![];
        let (mut traits, mut twins, mut returns) = (0, 0, false);
        for (k, (_, t)) in before.iter().enumerate() {
            let Some(ast) = parse(t) else { continue };
            let mut items = vec![];
            items_deep(&ast.items, &mut items);
            for i in items {
                match i {
                    syn::Item::Trait(tr) if tr.ident == *name && !off_in_rattle(&tr.attrs) && tr.generics.params.is_empty() => {
                        let mut twin = tr.clone();
                        twin.attrs.retain(|a| !a.path().is_ident("doc"));
                        twin.generics.params.push(syn::parse_quote!('r2r));
                        let mut ok = true;
                        for x in &mut twin.items {
                            let syn::TraitItem::Fn(f) = x else {
                                ok = false;
                                continue;
                            };
                            f.attrs.retain(|a| !a.path().is_ident("doc"));
                            returns |= toks(&f.sig.output).contains('&') || toks(&f.sig.output).contains('\'');
                            ok &= f.default.is_none() && owned_self(&mut f.sig);
                        }
                        if ok {
                            traits += 1;
                            let r = start_of(&tr.attrs, tr.span())..tr.span().byte_range().end;
                            edits.push((
                                k,
                                (
                                    r.clone(),
                                    format!(
                                        "{}\n{}\n\n// rattle-tr: Rattle'da yalnız başvurusu olan tipin trait'i; sonuçlar o başvurunun ömrünü taşır\n{}\n#[allow(missing_docs)]\n{}",
                                        crate::kalici::RUST,
                                        &t[r],
                                        crate::kalici::RATTLE,
                                        toks(&twin)
                                    ),
                                ),
                            ));
                        }
                    }
                    syn::Item::Impl(im) if rattle_only(&im.attrs) && im.trait_.as_ref().is_some_and(|x| x.1.is_ident(name.as_str())) => {
                        let mut twin = im.clone();
                        twin.trait_.as_mut().unwrap().1 = syn::parse_str(&format!("{name}<'r2r>")).unwrap();
                        for x in &mut twin.items {
                            if let syn::ImplItem::Fn(f) = x {
                                owned_self(&mut f.sig);
                            }
                        }
                        twins += 1;
                        edits.push((k, (start_of(&im.attrs, im.span())..im.span().byte_range().end, toks(&twin))));
                    }
                    _ => {}
                }
            }
        }
        let bound = before
            .iter()
            .any(|(_, t)| t.contains(&format!(": {name}")) || t.contains(&format!("+ {name}")) || t.contains(&format!("impl {name} ")) && !t.contains(&format!("impl {name} for")));
        if traits != 1 || twins != 1 || !returns || bound {
            continue;
        }
        for (k, t) in texts.iter_mut().enumerate() {
            let e: Vec<Edit> = edits.iter().filter(|(j, _)| *j == k).map(|(_, e)| e.clone()).collect();
            if !e.is_empty() {
                t.1 = apply(&t.1, e);
            }
        }
        done += 1;
        break;
    }
    if done == 0 {
        return None;
    }
    need_feature(before);
    if !attempt(&texts) {
        return Some(Err("başvuru tipinin trait'i ömürlü yazılamadı"));
    }
    Some(Ok("yalnız başvurusu olan tipin (`OsStr`) trait'i Rattle'da ömrü taşıyor".into()))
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
            let (syn::PathArguments::AngleBracketed(a), Some(f)) = (&last.arguments, im.items.iter().find_map(|x| if let syn::ImplItem::Fn(f) = x { Some(f) } else { None }))
            else {
                continue;
            };
            let (Some(by), Some(syn::FnArg::Typed(arg))) = (a.args.first(), f.sig.inputs.iter().nth(1)) else { continue };
            let mut g = im.generics.clone();
            g.params.insert(0, syn::parse_quote!('__r2r));
            let (gi, _, gw) = g.split_for_impl();
            let of = toks(&im.self_ty);
            let (gi, gw) = (toks(&gi), toks(&gw));
            let body = toks(&f.block).replace("Self :: Output", &toks(out));
            let twin = format!(
                "\n\nimpl{gi} crate::__r2r_dizin::At<'__r2r, {}> for {of} {gw} {{\n    type Out = &'__r2r {};\n    #[inline]\n    fn r2r_at(&'__r2r self, {}: {}) -> &'__r2r {} {body}\n}}",
                toks(by),
                toks(out),
                toks(&arg.pat),
                toks(by),
                toks(out)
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
            let vec_index = im.generics.where_clause.as_ref().is_some_and(|w| {
                w.predicates.iter().any(|p| {
                    let p = toks(p).replace(' ', "");
                    p.starts_with("Vec<") && p.ends_with(&format!(":Index<{by}>"))
                })
            });
            if !vec_index || off_in_rattle(&im.attrs) {
                continue;
            }
            // `{ self.buffer.index(index) }`
            let Some(field) = im.items.iter().find_map(|x| {
                let syn::ImplItem::Fn(f) = x else { return None };
                let b = toks(&f.block).replace(' ', "");
                b.strip_prefix("{self.")?.split_once(".index(").map(|(f, _)| f.to_string())
            }) else {
                continue;
            };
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
    let after: Texts = before
        .iter()
        .map(|(f, _)| {
            let mut now = std::fs::read_to_string(f).unwrap_or_default();
            for (narrow, orig) in &impls {
                now = now.replace(narrow, orig);
            }
            (f.clone(), now)
        })
        .collect();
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
    fn unchecked_get_inside_a_macro() {
        let src = "fn f() { macro_rules! n { ($s:expr, $at:expr) => {{ let b = *input.haystack().get_unchecked($at); g($s, b) }}; } }";
        let t = crate::soyut::apply(src, unchecked_in_macros(src));
        assert!(t.contains("let b = *crate::__r2r_denetim::get(&input.haystack(), $at); g("), "{t}");
    }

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
    fn ninth_round() {
        let done = |f: fn(&str) -> Vec<Edit>, t: &str| apply(t, f(t));
        assert_eq!(done(byte_cows, "g(Cow::Borrowed(b\"a b\"), Cow::Borrowed(b));"), "g(Cow::Borrowed(&b\"a b\"[..]), Cow::Borrowed(b));");
        let t = done(
            racy_reads,
            "fn f() { if let Some(stamp) = l.o() { let v = ptr::read_volatile(p); if l.v(stamp) { return v; } } l.w(); if let Some(stamp) = l.o() { return 1; } }",
        );
        assert_eq!(t.matches("not(feature = \"rattle\")").count(), 1, "{t}");
        let t = done(projected_outlives, "enum D<'p, A: Array> { I(V<'p, A::Item>) } enum E<'p, A: Array + 'p> { I(V<'p, A::Item>) }");
        assert!(t.contains("D<'p, A: Array + 'p>") && !t.contains("'p + 'p"), "{t}");
        let t = done(
            quick_overrides,
            "impl<T> Iterator for A<T> { type Item = u8; fn next(&mut self) {} #[inline] fn count(self) -> usize { fn nth() {} 1 } } impl Iterator for B { m! { fn last(self: Self); fn next(self); } } impl X { fn count() {} } macro_rules! k { () => { impl DoubleEndedIterator for C { fn nth_back() {} } } }",
        );
        assert_eq!(t.matches("r2r_kanit").count(), 3, "{t}");
        let t = done(
            quick_overrides,
            "macro_rules! m { ($f:expr) => { fn next(&mut self) {} fn count(self) {} fn nth(&mut self) {} }; } macro_rules! d { () => { fn next_back() {} fn nth_back() {} fn nth() {} }; }",
        );
        assert_eq!(t.matches("r2r_kanit").count(), 3, "{t}");
        let t = done(
            enums_from_bits_in_macros,
            "enum A { X = 0, Y = 9 } macro_rules! m { ($b:ident) => { const unsafe fn n($b: u8) -> Self { unsafe { core::mem::transmute($b) } } }; } impl A { m!(b); }",
        );
        assert!(t.contains("{ Self::__r2r_from_bits($b) }") && t.contains("9 => Self::Y"), "{t}");
        assert_eq!(
            done(enums_from_bits_in_macros, "struct A; macro_rules! m { ($b:ident) => { fn n($b: u8) -> Self { transmute($b) } }; } impl A { m!(b); }").matches("cfg").count(),
            0
        );
        let t = done(
            unchecked_paths,
            "macro_rules! m { () => { char::from_u32_unchecked(1); NonZeroU16::new_unchecked(x) }; } fn f() { ::core::num::NonZeroU8::new_unchecked(2); char::from_u32_unchecked(1); Own::new_unchecked(3); }",
        );
        assert_eq!(
            t,
            "macro_rules! m { () => { $crate::__r2r_denetim::char_of(1); $crate::__r2r_denetim::nonzero_u16(x) }; } fn f() { crate::__r2r_denetim::nonzero_u8(2); char::from_u32_unchecked(1); Own::new_unchecked(3); }"
        );
        let t = done(
            enums_from_bits,
            "#[repr(usize)] enum L { Off, On } fn f() -> L { unsafe { mem::transmute(X.load(Relaxed)) } } fn g() -> u8 { unsafe { mem::transmute(X.load(Relaxed)) } }",
        );
        assert!(t.contains("match X . load (Relaxed) { 0 => L::Off, 1 => L::On, _ => unreachable!() }") && t.matches("cfg").count() == 2, "{t}");
        let t = done(enums_from_bits, "enum S { A = 0, B = 1 } const fn f(d: u8) -> S { unsafe { mem::transmute::<u8, S>(d & 1) } }");
        assert!(t.contains("match d & 1 { 0 => S::A, 1 => S::B, _ => unreachable!() }"), "{t}");
        let t = done(
            transmute_asserts,
            "use core::{mem, fmt};\nmacro_rules! s { ($( $bool: expr, )+) => { fn _static_assert() { $( let _ = mem::transmute::<[u8; $bool as usize], u8>; )+\n } } }",
        );
        assert!(t.contains("use core::{fmt}") && t.contains("const _: () = assert!($bool);") && !t.contains("transmute"), "{t}");
        let t = done(self_derefs, "impl Deref for X { fn f(&self) { self.deref()[1]; self.a.deref(); } }");
        assert!(t.contains("(&**self)[1]") && t.contains("self.a.deref()"), "{t}");
        let t = done(foreign_ranges, "use tinyvec::TinyVec; fn f() { self.b[a..]; x[1]; }");
        assert!(t.contains("(*self.b)[a..]") && t.contains("x[1]"), "{t}");
        let t = done(dyn_writers, "trait R: std::io::Write {} trait N {} impl<'r2r> R for &'r2r (dyn std::io::Write) {} impl<'r2r> N for &'r2r (dyn std::io::Write) {}");
        assert!(!t.contains("R for &") && t.contains("N for &"), "{t}");
    }

    #[test]
    fn index_in_macro() {
        let s = "fn f() { assert_eq!(\"a\", &caps[\"x\"]); g(&url[a..b]); }";
        let at = s.find("caps[").unwrap();
        let (w, b, i) = index_at(s, (at, at + 9)).unwrap();
        assert_eq!((&s[w], &s[b], &s[i]), ("caps[\"x\"]", "caps", "\"x\""));
    }

    #[test]
    fn uygulama_kaliplari() {
        let done = |t: &str, f: fn(&str) -> Vec<Edit>| apply(t, f(t));
        assert_eq!(done("fn f() { a.map(AsRef::as_ref); }", as_ref_paths), "fn f() { a.map(|r2r| r2r.as_ref()); }");
        let t = "fn f(v: &serde_json::Value) { a.iter().any(|t| t == \"x\"); b.any(|t| u == \"x\"); }";
        assert_eq!(done(t, values_with_text), t.replacen("t == ", "*t == ", 1));
        let t = "fn f(v: &serde_json::Value) { assert!(a.iter().any(|t| t == \"x\"), \"y\"); }";
        assert_eq!(done(t, values_with_text), t.replacen("t == ", "*t == ", 1));
        assert!(done("fn f() { std::ptr::eq(*k, s) }", same_text).contains("let r2r = (*k, s); let (a, b): (&str, &str) = r2r;"));
        assert_eq!(done("fn f() { a.map(ToOwned::to_owned); }", owned_paths), "fn f() { a.map(|r2r| r2r.to_owned()); }");
        assert_eq!(
            done("fn f() { for x in p.faces { g(x) } for x in self.a {} for x in &p.b {} }", moved_fields),
            "fn f() { for x in { let mut r2r = p; ::core::mem::take(&mut r2r.faces) } { g(x) } for x in self.a {} for x in &p.b {} }"
        );
        assert_eq!(done("#[no_mangle]\npub extern \"C\" fn f() {}", unsafe_exports), "#[unsafe(no_mangle)]\npub extern \"C\" fn f() {}");
        let asked = done("fn f() { println!(\"{} {}\", 1, serde_json::to_vec(all)); }", asked_slices);
        assert_eq!(asked, "fn f() { println!(\"{} {}\", 1, serde_json::to_vec::<[_]>(all)); }");
        let asked = done("fn f() { serde_json::to_string(all); serde_json::to_string(&all); }", asked_slices);
        assert_eq!(asked, "fn f() { serde_json::to_string::<[_]>(all); serde_json::to_string(&all); }");
        assert_eq!(done(&asked, slices_as_values), "fn f() { serde_json::to_string(&all); serde_json::to_string(&all); }");
        let t = "use fl::{style, build::{self}}; use crate::own; fn f() { style::B1.iter(); build::X_Y.len(); own::ZZ.len(); style::B1[0]; }";
        assert_eq!(done(t, foreign_constants), t.replace("style::B1.iter", "{ style::B1 }.iter").replace("build::X_Y.len", "{ build::X_Y }.len"));
        let one = done("fn f() { a.any(|on| !std::ptr::eq(on, m)); std::ptr::eq(p, q); }", same_in_closure);
        assert_eq!(one, "fn f() { a.any(|on| !{ fn r2r_ayni<T>(a: &T, b: &T) -> bool { std::ptr::eq(a, b) } r2r_ayni(on, m) }); std::ptr::eq(p, q); }");
        assert_eq!(done(&one, same_in_closure), one);
        assert!(done("fn f() { x.unwrap_or_else(|p| std::panic::resume_unwind(p)) }", resumed_panics).contains("panic!("));
        let t = "fn f() { g(&f.verts[1..], &mut v[2..], x[3]); }";
        let p = apply(t, ranges(t, |x| format!("crate::__r2r_kap(&({x}))")));
        assert_eq!(p, "fn f() { g(&crate::__r2r_kap(&(f.verts))[1..], &mut v[2..], x[3]); }");
        let at = p.find("f.verts").unwrap();
        let (a, b) = probe_around(&p, "crate::__r2r_kap(&(", (at, at + 7)).unwrap();
        assert_eq!(&p[a..b], "crate::__r2r_kap(&(f.verts))");
        let two = "crate::__r2r_kap(&(a))[1..]; crate::__r2r_kap(&(b))[1..]";
        let arg = two.rfind("&(b").unwrap();
        assert_eq!(probe_around(two, "crate::__r2r_kap(&(", (arg, arg + 4)).map(|r| r.0), two.rfind("crate"));
    }
}
