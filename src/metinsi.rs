//! Metni ya da yolu saran kendi tipleri olan crate'ler (ölçüm 11: clap_builder'ın `Str`, `OsStr`, `Id`'si).
//! Rattle'da `str`, `OsStr`, `Path` tek başına tip değildir; onlara dönen `Deref`, onlarla `==`, onlarla arama ayrı yazılır.

use crate::dilim::{Texts, items_deep, write_all};
use crate::esit::each_edit;
use crate::kalici::{RATTLE, RUST};
use crate::sargi::start_of;
use crate::soyut::{Edit, each_crate, toks};
use crate::uyum::off_in_rattle;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use syn::spanned::Spanned;
use syn::visit::{self, Visit};

pub(crate) type Attempt<'a> = &'a dyn Fn(&Texts) -> bool;
pub(crate) type Outcome = Option<Result<String, &'static str>>;

pub(crate) fn run(root: &Path) -> Vec<String> {
    let mut out = vec![];
    let mut rule = |find: fn(&str) -> Vec<Edit>, what: &'static str| out.extend(each_crate(root, |b, _, a| each_edit(b, a, find, what)));
    rule(derefs_to_paths, "hedefi `OsStr`/`Path`/`CStr` olan `Deref` Rattle'da `DerefUnsized`");
    rule(option_derefs, "metin saran tipe `Option::as_deref` için Rattle'da `ToTarget` yazıldı");
    rule(path_args, "`Borrow<OsStr>`/`PartialEq<OsStr>` türü impl Rattle'da kapalı (`&OsStr` biçimi kullanılır)");
    rule(text_equality, "`&Tip == &str` için Rattle'da ayrı `PartialEq` yazıldı");
    rule(spelled_eq, "`PartialEq::eq(a, b)` metinlerde `a == b` ile");
    rule(ambiguous_methods, "iki trait'te aynı adlı yöntem hangi trait'ten olduğu açık yazılarak çağrıldı");
    rule(type_names, "`type_name` isteyen genel öğe Rattle'da boyutlu parametreyle");
    rule(whole_vec, "`&Vec<T>` veren `alan.as_ref()` yerine `&alan`");
    rule(open_floats, "`T::from(0.5)`'teki sayının tipi (`f64`) yazıldı");
    rule(owned_is_self, "`T: ToOwned<Owned = T>` yerine Rattle'da `T: Clone`");
    rule(static_asserts, "`static_assertions` denetimi Rattle'da kapalı");
    out.extend(each_crate(root, |b, li, a| with_helper(b, li, a, flattened, FLATTEN, "`Flatten<I>` tipi Rattle'da iki parametreli hâliyle")));
    out.extend(each_crate(root, |b, li, a| with_helper(b, li, a, texts_as_paths, AS_PATH, "metinden `&OsStr` ömrünü koruyan dönüşümle")));
    let r = root.to_path_buf();
    out.extend(each_crate(root, move |b, _, a| keys_by_reference(&r, b, a)));
    out
}

fn parse(text: &str) -> Option<syn::File> {
    syn::parse_file(text).ok()
}

fn impls(ast: &syn::File) -> Vec<&syn::ItemImpl> {
    let mut items = vec![];
    items_deep(&ast.items, &mut items);
    items.into_iter().filter_map(|i| if let syn::Item::Impl(i) = i { Some(i) } else { None }).collect()
}

fn squeeze(t: &impl quote::ToTokens) -> String {
    toks(t).replace(' ', "")
}

/// Trait'in adı ve ilk tip argümanı.
fn trait_and_arg(i: &syn::ItemImpl) -> Option<(String, Option<&syn::Type>)> {
    let s = i.trait_.as_ref()?.1.segments.last()?;
    let arg = match &s.arguments {
        syn::PathArguments::AngleBracketed(a) => a.args.iter().find_map(|x| if let syn::GenericArgument::Type(t) = x { Some(t) } else { None }),
        _ => None,
    };
    Some((s.ident.to_string(), arg))
}

/// std'nin `OsStr`, `Path`, `CStr`'ı mı (crate'in aynı adlı kendi tipi değil).
fn is_path_like(ty: &syn::Type, text: &str) -> bool {
    let syn::Type::Path(p) = ty else { return false };
    let Some(last) = p.path.segments.last().map(|s| s.ident.to_string()) else { return false };
    if p.qself.is_some() || !["OsStr", "Path", "CStr"].contains(&last.as_str()) {
        return false;
    }
    if p.path.segments.len() > 1 {
        let s = squeeze(&p.path);
        return ["std::", "::std::", "core::", "::core::", "ffi::", "path::"].iter().any(|h| s.starts_with(h));
    }
    let own = [" ", "<", "(", ";", "{"].iter().any(|e| text.contains(&format!("struct {last}{e}")));
    !own && text.lines().any(|l| l.trim_start().starts_with("use ") && l.contains("::") && l.contains(&last))
}

fn method<'a>(i: &'a syn::ItemImpl, name: &str) -> Option<&'a syn::ImplItemFn> {
    i.items.iter().find_map(|x| if let syn::ImplItem::Fn(f) = x { (f.sig.ident == name).then_some(f) } else { None })
}

fn target_of(i: &syn::ItemImpl) -> Option<&syn::Type> {
    i.items.iter().find_map(|x| if let syn::ImplItem::Type(a) = x { (a.ident == "Target").then_some(&a.ty) } else { None })
}

fn before(i: &syn::ItemImpl) -> std::ops::Range<usize> {
    let at = start_of(&i.attrs, i.span());
    at..at
}

fn after(i: &syn::ItemImpl) -> std::ops::Range<usize> {
    let at = i.span().byte_range().end;
    at..at
}

fn generics(g: &syn::Generics) -> String {
    g.params.iter().map(|p| format!(", {}", toks(p))).collect()
}

/// `impl Deref for OsStr { type Target = std::ffi::OsStr; .. }`: "this has no size, so it has to be behind a reference".
fn derefs_to_paths(text: &str) -> Vec<Edit> {
    if !text.contains("Deref for") {
        return vec![];
    }
    let Some(ast) = parse(text) else { return vec![] };
    let mut out = vec![];
    for i in impls(&ast) {
        if off_in_rattle(&i.attrs) || !trait_and_arg(i).is_some_and(|(n, _)| n == "Deref") {
            continue;
        }
        let (Some(t), Some(f)) = (target_of(i).filter(|t| is_path_like(t, text)), method(i, "deref")) else { continue };
        out.push((before(i), format!("{RUST}\n")));
        out.push((
            after(i),
            format!(
                "\n// rust2rattle: Rattle'da boyutsuz `Target` yok; aynı gövde `DerefUnsized` ile.\n{RATTLE}\nimpl<'r2r{}> ::core::ops::DerefUnsized<'r2r> for {} {} {{\n    type Ref = &'r2r {t};\n\n    fn deref(&'r2r self) -> &'r2r {t} {}\n}}",
                generics(&i.generics),
                toks(&i.self_ty),
                toks(&i.generics.where_clause),
                &text[f.block.span().byte_range()],
                t = squeeze(t),
            ),
        ));
    }
    out
}

/// `self.version.as_deref()` (`Option<Str>`): "`&Str` doesn't implement `ToTarget<Target = &str>`". Rattle std'nin metin
/// tiplerine bunu tek tek yazar.
fn option_derefs(text: &str) -> Vec<Edit> {
    if !text.contains("Deref for") || text.contains("::core::option::ToTarget for") {
        return vec![];
    }
    let Some(ast) = parse(text) else { return vec![] };
    let mut out = vec![];
    for i in impls(&ast) {
        // Yol hedefli olan yukarıda ikizlendi; asıl impl'inden okunur.
        if !trait_and_arg(i).is_some_and(|(n, _)| n == "Deref") || toks(&i.attrs.iter().map(toks).collect::<String>()).contains("any ())") {
            continue;
        }
        let Some(t) = target_of(i).filter(|t| is_path_like(t, text) || squeeze(*t) == "str") else { continue };
        out.push((
            after(i),
            format!(
                "\n{RATTLE}\nimpl<'r2r{}> ::core::option::ToTarget for &'r2r {} {} {{\n    type Target = &'r2r {t};\n\n    fn to_target(it: Self) -> &'r2r {t} {{\n        &**it\n    }}\n}}",
                generics(&i.generics),
                toks(&i.self_ty),
                toks(&i.generics.where_clause),
                t = squeeze(t),
            ),
        ));
    }
    out
}

/// `impl PartialEq<OsStr> for Str`, `impl Borrow<OsStr> for ..`: "`str`, a slice or a `dyn` as an argument of this trait".
fn path_args(text: &str) -> Vec<Edit> {
    let Some(ast) = parse(text) else { return vec![] };
    impls(&ast)
        .into_iter()
        .filter(|i| !off_in_rattle(&i.attrs))
        .filter(|i| matches!(trait_and_arg(i), Some((n, Some(t))) if ["PartialEq", "PartialOrd", "Borrow"].contains(&n.as_str()) && is_path_like(t, text)))
        .map(|i| (before(i), format!("{RUST} // rattle-tr: Rattle boyutsuz tipi bu trait'in argümanı olarak almıyor\n")))
        .collect()
}

/// `impl PartialEq<str> for Id` varken `arg.get_id() == Id::HELP` (`&Id == &str`): Rust bunu `&A == &B` impl'inden
/// bulur, Rattle'da `str` tip olmadığından bulunamaz.
fn text_equality(text: &str) -> Vec<Edit> {
    if !text.contains("PartialEq<str>") || text.contains("fn r2r_eq_str") {
        return vec![];
    }
    let Some(ast) = parse(text) else { return vec![] };
    let mut out = vec![];
    for i in impls(&ast) {
        let Some(("PartialEq", Some(arg))) = trait_and_arg(i).as_ref().map(|(n, a)| (n.as_str(), *a)) else { continue };
        if squeeze(arg) != "str" || !i.generics.params.is_empty() || !matches!(*i.self_ty, syn::Type::Path(_)) || squeeze(&i.self_ty) == "str" {
            continue;
        }
        let Some(f) = method(i, "eq") else { continue };
        let Some(syn::FnArg::Typed(o)) = f.sig.inputs.iter().nth(1) else { continue };
        let ty = squeeze(&i.self_ty);
        out.push((
            after(i),
            format!(
                "\n// rust2rattle: `&{ty} == &str` (Rattle'da `str` tip olmadığından genel `&A == &B` impl'i onu kapsamaz).\n{RATTLE}\nimpl<'r2r, 's2s> PartialEq<&'s2s str> for &'r2r {ty} {{\n    fn eq(&self, other: &&'s2s str) -> bool {{\n        {ty}::r2r_eq_str(*self, *other)\n    }}\n}}\n{RATTLE}\nimpl {ty} {{\n    fn r2r_eq_str(&self, {}: &str) -> bool {}\n}}",
                toks(&o.pat),
                &text[f.block.span().byte_range()],
            ),
        ));
    }
    out
}

/// `PartialEq::eq(self.as_str(), *other)`: tip parametresi `str` olur, Rattle almaz.
fn spelled_eq(text: &str) -> Vec<Edit> {
    struct V<'a>(&'a str, Vec<Edit>);
    impl<'ast> Visit<'ast> for V<'_> {
        fn visit_expr_call(&mut self, c: &'ast syn::ExprCall) {
            if squeeze(&c.func) == "PartialEq::eq" && c.args.len() == 2 && c.args.iter().any(|a| squeeze(a).ends_with(".as_str()") || squeeze(a).ends_with(".as_os_str()")) {
                let r = c.span().byte_range();
                let whole = self.0[..r.start].trim_end().ends_with(['{', ';']);
                let new = format!("{} == {}", &self.0[c.args[0].span().byte_range()], &self.0[c.args[1].span().byte_range()]);
                self.1.push((r, if whole { new } else { format!("({new})") }));
            }
            visit::visit_expr_call(self, c);
        }
    }
    if !text.contains("PartialEq::eq(") {
        return vec![];
    }
    let Some(ast) = parse(text) else { return vec![] };
    let mut v = V(text, vec![]);
    v.visit_file(&ast);
    v.1
}

/// `impl<P: TypedValueParser> AnyValueParser for P { fn possible_values(&self) { P::possible_values(self) } }`:
/// "`possible_values` could mean more than one thing". Rust sınırdaki trait'i seçer.
fn ambiguous_methods(text: &str) -> Vec<Edit> {
    let Some(ast) = parse(text) else { return vec![] };
    let mut items = vec![];
    items_deep(&ast.items, &mut items);
    let methods: HashMap<String, HashSet<String>> = items
        .iter()
        .filter_map(|i| if let syn::Item::Trait(t) = i { Some(t) } else { None })
        .map(|t| (t.ident.to_string(), t.items.iter().filter_map(|x| if let syn::TraitItem::Fn(f) = x { Some(f.sig.ident.to_string()) } else { None }).collect()))
        .collect();
    struct V<'a>(&'a str, &'a HashSet<String>, Vec<(&'a str, &'a HashSet<String>)>, Vec<Edit>);
    impl<'ast> Visit<'ast> for V<'_> {
        fn visit_expr_call(&mut self, c: &'ast syn::ExprCall) {
            if let syn::Expr::Path(p) = &*c.func
                && p.path.segments.len() == 2
                && p.path.segments[0].ident == self.0
            {
                let m = p.path.segments[1].ident.to_string();
                if self.1.contains(&m)
                    && let Some((t, _)) = self.2.iter().find(|(_, ms)| ms.contains(&m))
                {
                    self.3.push((p.path.segments[0].span().byte_range(), format!("<{} as {t}>", self.0)));
                }
            }
            visit::visit_expr_call(self, c);
        }
    }
    let mut out = vec![];
    for i in impls(&ast) {
        let Some((tr, _)) = trait_and_arg(i) else { continue };
        let p = squeeze(&i.self_ty);
        let Some(own) = methods.get(&tr).filter(|_| i.generics.type_params().any(|g| g.ident == p)) else { continue };
        let others = bounds_of(&i.generics, &p).into_iter().filter(|b| *b != tr).collect::<Vec<_>>();
        let others: Vec<(&str, &HashSet<String>)> = others.iter().filter_map(|b| methods.get_key_value(b)).map(|(k, v)| (k.as_str(), v)).collect();
        let mut v = V(&p, own, others, vec![]);
        v.visit_item_impl(i);
        out.extend(v.3);
    }
    out
}

/// Parametrenin sınırlarındaki trait adları.
pub(crate) fn bounds_of(g: &syn::Generics, name: &str) -> Vec<String> {
    let last = |b: &syn::TypeParamBound| if let syn::TypeParamBound::Trait(t) = b { t.path.segments.last().map(|s| s.ident.to_string()) } else { None };
    let own = g.type_params().filter(|p| p.ident == name).flat_map(|p| &p.bounds);
    let wh = g
        .where_clause
        .iter()
        .flat_map(|w| &w.predicates)
        .filter_map(|p| if let syn::WherePredicate::Type(t) = p { Some(t) } else { None })
        .filter(|t| squeeze(&t.bounded_ty) == name)
        .flat_map(|t| &t.bounds);
    own.chain(wh).filter_map(last).collect()
}

/// `fn of<A: ?Sized + 'static>() { .. type_name::<A>() }`: "the type's name of a `?Sized` value isn't supported yet".
/// Rattle'da öğe (ve onu aynı parametreyle çağıran) `A: Sized` ile yazılır; Rust'ta aynen kalır.
fn type_names(text: &str) -> Vec<Edit> {
    if !text.contains("type_name::<") {
        return vec![];
    }
    let Some(ast) = parse(text) else { return vec![] };
    let unsized_param = |g: &syn::Generics, body: &str, calls: &[String]| {
        g.type_params().any(|p| squeeze(&p.bounds).contains("?Sized") && calls.iter().any(|c| body.contains(&format!("{c}::<{}>(", p.ident))))
    };
    let sized = |s: &str| s.replace("?Sized + ", "").replace(" + ?Sized", "").replace(": ?Sized", "");
    let twin = |at: usize, r: std::ops::Range<usize>| vec![(at..at, format!("{RUST}\n")), (r.end..r.end, format!("\n{RATTLE}\n{}", sized(&text[r])))];
    let all = impls(&ast);
    let mut calls = vec!["type_name".to_string()];
    let mut out = vec![];
    let mut done: HashSet<usize> = HashSet::new();
    for _ in 0..2 {
        for i in &all {
            let r = i.span().byte_range();
            if off_in_rattle(&i.attrs) || done.contains(&r.start) {
                continue;
            }
            if unsized_param(&i.generics, &squeeze(i), &calls) {
                done.insert(r.start);
                out.extend(twin(start_of(&i.attrs, i.span()), r));
                continue;
            }
            for x in &i.items {
                let syn::ImplItem::Fn(f) = x else { continue };
                let r = f.span().byte_range();
                if !off_in_rattle(&f.attrs) && !done.contains(&r.start) && unsized_param(&f.sig.generics, &squeeze(f), &calls) {
                    done.insert(r.start);
                    calls.push(f.sig.ident.to_string());
                    out.extend(twin(start_of(&f.attrs, f.span()), r));
                }
            }
        }
    }
    out
}

/// `Self::from(0.5)`: hedef genelse (num-traits'in `NumCast`'i) Rust sayıyı `f64` sayar, Rattle tahmin etmez. Hedef başka
/// bir tip bekliyorsa (`f32`) yazılan ek derlenmez, yer olduğu gibi kalır. Makro gövdelerinde de aranır.
fn open_floats(text: &str) -> Vec<Edit> {
    let mut out = vec![];
    for (at, call) in text.match_indices("::from(") {
        let from = at + call.len();
        let Some(n) = text[from..].find(')') else { continue };
        let number = &text[from..from + n];
        let digits = number.strip_prefix('-').unwrap_or(number);
        if digits.contains('.') && !digits.starts_with('.') && digits.chars().all(|c| c.is_ascii_digit() || c == '.' || c == '_') {
            let end = from + n;
            out.push((end..end, if digits.ends_with('.') { "0f64".into() } else { "f64".into() }));
        }
    }
    out
}

/// `impl<'a, T: ToOwned<Owned = T>> From<Cow<'a, T>> for ..` (maybe-owned): Rattle'ın `Cow`'u `T: Clone` ister, bu sınırdan
/// onu çıkaramaz. Boyutlu bir tipin `ToOwned`'u std'de yalnız `Clone`'dan gelir; `Clone` olmadan kendi `ToOwned`'unu yazan
/// bir tip bu impl'i Rattle'da bulamaz. Rust'ta impl aynen kalır.
fn owned_is_self(text: &str) -> Vec<Edit> {
    if !text.contains("ToOwned<Owned") {
        return vec![];
    }
    let Some(ast) = parse(text) else { return vec![] };
    let mut out = vec![];
    for item in &ast.items {
        let syn::Item::Impl(i) = item else { continue };
        let whole = i.span().byte_range();
        if off_in_rattle(&i.attrs) {
            continue;
        }
        let mut bounds: Vec<Edit> = vec![];
        for p in i.generics.type_params() {
            let own = format!("ToOwned<Owned={}>", p.ident);
            for b in p.bounds.iter().filter(|b| squeeze(b).ends_with(&own)) {
                let at = b.span().byte_range();
                bounds.push((at.start - whole.start..at.end - whole.start, "::core::clone::Clone".into()));
            }
        }
        if !bounds.is_empty() {
            let old = &text[whole.clone()];
            let twin = crate::soyut::apply(old, bounds);
            out.push((whole, format!("#[cfg(not(feature = \"rattle\"))]\n{old}\n#[cfg(feature = \"rattle\")]\n{twin}")));
        }
    }
    out
}

/// `fn columns(&self) -> &Vec<Column> { self.columns.as_ref() }` (sea-query): Rattle `as_ref`'in dilim veren hâlini seçer.
/// Rust denetler: alan `Vec` değilse derlenmez, yer olduğu gibi kalır.
fn whole_vec(text: &str) -> Vec<Edit> {
    struct V<'t>(&'t str, Vec<Edit>);
    impl<'ast> Visit<'ast> for V<'_> {
        fn visit_impl_item_fn(&mut self, f: &'ast syn::ImplItemFn) {
            if let syn::ReturnType::Type(_, t) = &f.sig.output
                && let syn::Type::Reference(r) = &**t
                && r.mutability.is_none()
                && squeeze(&r.elem).starts_with("Vec<")
                && let Some(syn::Stmt::Expr(syn::Expr::MethodCall(m), None)) = f.block.stmts.last()
                && m.method == "as_ref"
                && matches!(&*m.receiver, syn::Expr::Field(_))
                && !off_in_rattle(&f.attrs)
            {
                self.1.push((m.span().byte_range(), format!("&{}", &self.0[m.receiver.span().byte_range()])));
            }
        }
    }
    if !text.contains(".as_ref()") {
        return vec![];
    }
    let Some(ast) = parse(text) else { return vec![] };
    let mut v = V(text, vec![]);
    v.visit_file(&ast);
    v.1
}

/// `static_assertions::assert_impl_all!(Error: Send, Sync);` testte: makro başka crate'in, denetimi rustc zaten yapar.
fn static_asserts(text: &str) -> Vec<Edit> {
    let mut at = 0;
    let mut closed = false;
    let mut out = vec![];
    for l in text.split_inclusive('\n') {
        let t = l.trim_start();
        if t.starts_with("static_assertions::") && t.contains("!") && !closed {
            let p = at + l.len() - t.len();
            out.push((p..p, "#[cfg(not(feature = \"rattle\"))]\n    ".into()));
        }
        closed = t.starts_with("#[cfg(") && t.contains("rattle");
        at += l.len();
    }
    out
}

/// Kökte yardımcı modül isteyen kural; hiçbir yer değişmezse modül de yazılmaz.
pub(crate) fn with_helper(before: &Texts, li: usize, attempt: Attempt, find: fn(&str) -> Vec<Edit>, helper: &str, what: &str) -> Outcome {
    let name = helper.split("mod ").nth(1)?.split(' ').next()?;
    if before[li].1.contains(&format!("mod {name}")) || before.iter().all(|(_, t)| find(t).is_empty()) {
        return None;
    }
    let mut texts = before.clone();
    texts[li].1.push_str(&helper.replace("@RUST", RUST).replace("@RATTLE", RATTLE));
    let r = each_edit(&texts, attempt, |t| if t.contains(&format!("mod {name}")) && !t.contains("Flatten<") { vec![] } else { find(t) }, what);
    if !matches!(r, Some(Ok(_))) {
        write_all(before);
    }
    r
}

const FLATTEN: &str = r#"
// rust2rattle: Rattle'ın `Flatten`'ı iç yineleyicinin tipini de parametre alır.
#[doc(hidden)]
#[allow(dead_code)]
pub(crate) mod __r2r_yassi {
    @RUST
    pub(crate) type Flatten<I> = ::core::iter::Flatten<I>;
    @RATTLE
    pub(crate) type Flatten<I> = ::core::iter::Flatten<I, <<I as ::core::iter::Iterator>::Item as ::core::iter::IntoIterator>::IntoIter>;
}
"#;

/// Tip olarak yazılmış `Flatten<X>` (std'ninki).
fn flattened(text: &str) -> Vec<Edit> {
    struct V(bool, Vec<Edit>);
    impl<'ast> Visit<'ast> for V {
        fn visit_item_mod(&mut self, m: &'ast syn::ItemMod) {
            if !m.ident.to_string().starts_with("__r2r") {
                visit::visit_item_mod(self, m);
            }
        }
        fn visit_type_path(&mut self, t: &'ast syn::TypePath) {
            if let Some(s) = t.path.segments.last()
                && s.ident == "Flatten"
                && matches!(&s.arguments, syn::PathArguments::AngleBracketed(a) if a.args.len() == 1)
                && (t.path.segments.len() > 1 && squeeze(&t.path).contains("iter::Flatten") || t.path.segments.len() == 1 && self.0)
            {
                let from = t.path.span().byte_range().start;
                self.1.push((from..s.ident.span().byte_range().end, "crate::__r2r_yassi::Flatten".into()));
            }
            visit::visit_type_path(self, t);
        }
    }
    if !text.contains("Flatten<") {
        return vec![];
    }
    let Some(ast) = parse(text) else { return vec![] };
    let imported = ast
        .items
        .iter()
        .any(|i| matches!(i, syn::Item::Use(u) if { let s = squeeze(u); (s.contains("std::") || s.contains("core::")) && s.contains("iter::") && s.contains("Flatten") }));
    let mut v = V(imported, vec![]);
    v.visit_file(&ast);
    v.1
}

const AS_PATH: &str = r#"
// rust2rattle: Rattle'da `AsRef` sonucu alıcının kendisinden ödünç alır; bu, metnin ömrünü korur.
#[doc(hidden)]
#[allow(dead_code)]
pub(crate) mod __r2r_yol {
    use ::std::ffi::OsStr;
    @RUST
    #[inline(always)]
    pub(crate) fn os(text: &str) -> &OsStr {
        text.as_ref()
    }
    @RATTLE
    #[inline(always)]
    pub(crate) fn os<'a>(text: &'a str) -> &'a OsStr {
        ::core::convert::From::from(text)
    }
}
"#;

/// `fn from(name: &'static str) { Self::new(name.as_ref()) }` ve `impl AsRef<OsStr> for Str { (**self).as_ref() }`:
/// "a borrowed value doesn't live long enough". Hedefi `OsStr` olmayanı rustc geri çevirir.
fn texts_as_paths(text: &str) -> Vec<Edit> {
    struct V(HashSet<String>, Vec<Edit>);
    impl<'ast> Visit<'ast> for V {
        fn visit_expr_method_call(&mut self, c: &'ast syn::ExprMethodCall) {
            if c.method == "as_ref" && c.args.is_empty() {
                let r = squeeze(&c.receiver);
                let r = r.strip_prefix('(').and_then(|r| r.strip_suffix(')')).unwrap_or(&r);
                if self.0.contains(r) {
                    self.1.push((c.span().byte_range(), format!("crate::__r2r_yol::os({}{r})", if r == "**self" { "&" } else { "" })));
                }
            }
            visit::visit_expr_method_call(self, c);
        }
    }
    if !text.contains(".as_ref()") || !text.contains("OsStr") {
        return vec![];
    }
    let Some(ast) = parse(text) else { return vec![] };
    let mut out = vec![];
    for i in impls(&ast) {
        if off_in_rattle(&i.attrs) {
            continue;
        }
        for x in &i.items {
            let syn::ImplItem::Fn(f) = x else { continue };
            let mut names: HashSet<String> = HashSet::new();
            for a in &f.sig.inputs {
                let syn::FnArg::Typed(a) = a else { continue };
                match squeeze(&a.ty).as_str() {
                    "&'staticstr" => names.insert(squeeze(&a.pat)),
                    t if t.starts_with('&') && t.ends_with("&'staticstr") => names.insert(format!("*{}", squeeze(&a.pat))),
                    _ => false,
                };
            }
            if matches!(trait_and_arg(i), Some((n, Some(t))) if n == "AsRef" && is_path_like(t, text)) {
                names.insert("**self".into());
            }
            if !names.is_empty() {
                let mut v = V(names, vec![]);
                v.visit_block(&f.block);
                out.extend(v.1);
            }
        }
    }
    out
}

/// `fn get<K: ?Sized>(&self, key: &K) where KeyType: PartialEq<K>` ve `map.get(long)` (`long: &str`): `K = str` olur,
/// Rattle'da tip parametresi boyutsuz olamaz. `map.get(&long)` aynı aramadır (`KeyType: PartialEq<&str>` de varsa).
/// Yerleri rustc söyler: `?Sized` geçici kaldırılınca hata verdiği argümanlar.
fn keys_by_reference(root: &Path, before: &Texts, attempt: Attempt) -> Outcome {
    let compared = |g: &syn::Generics| -> Option<std::ops::Range<usize>> {
        g.type_params().find_map(|p| {
            let maybe = p.bounds.iter().find(|b| squeeze(*b) == "?Sized")?;
            let used = g.where_clause.iter().flat_map(|w| &w.predicates).any(|w| squeeze(w).contains(&format!(":PartialEq<{}>", p.ident)));
            (p.bounds.len() == 1 && used).then(|| maybe.span().byte_range())
        })
    };
    let mut trial = before.clone();
    let mut found = false;
    for (_, t) in &mut trial {
        if !t.contains("?Sized") || !t.contains("PartialEq<") {
            continue;
        }
        let Some(ast) = parse(t) else { continue };
        let edits: Vec<Edit> = impls(&ast)
            .iter()
            .filter(|i| i.trait_.is_none() && !off_in_rattle(&i.attrs))
            .flat_map(|i| &i.items)
            .filter_map(|x| if let syn::ImplItem::Fn(f) = x { Some(f) } else { None })
            .filter(|f| !off_in_rattle(&f.attrs))
            .filter_map(|f| compared(&f.sig.generics))
            // Uzunluk aynı kalır, başka yerlerin konumu kaymaz.
            .map(|r| (r, "Sized ".to_string()))
            .collect();
        found |= !edits.is_empty();
        *t = crate::soyut::apply(t, edits);
    }
    if !found {
        return None;
    }
    write_all(&trial);
    let dir = before[0].0.ancestors().find(|p| p.join("Cargo.toml").exists())?;
    let o = std::process::Command::new(std::env::var("RUST2RATTLE_CARGO").unwrap_or_else(|_| "cargo".into()))
        .args(["check", "-q", "--lib", "--message-format=json", "--manifest-path"])
        .arg(dir.join("Cargo.toml"))
        .current_dir(root)
        .stderr(std::process::Stdio::null())
        .output();
    write_all(before);
    let mut at: HashSet<(usize, usize)> = HashSet::new();
    for line in String::from_utf8_lossy(&o.ok()?.stdout).lines() {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else { continue };
        if v["message"]["code"]["code"] != "E0277" {
            continue;
        }
        for s in v["message"]["spans"].as_array().into_iter().flatten().filter(|s| s["is_primary"] == true) {
            let Some(file) = s["file_name"].as_str() else { continue };
            if let Some(i) = before.iter().position(|(f, _)| f.ends_with(file) || root.join(file) == *f)
                && let Some(b) = s["byte_start"].as_u64()
            {
                at.insert((i, b as usize));
            }
        }
    }
    let of: HashMap<&str, Vec<usize>> = before.iter().enumerate().map(|(i, (_, t))| (t.as_str(), at.iter().filter(|(k, _)| *k == i).map(|(_, b)| *b).collect())).collect();
    each_edit(before, attempt, |t| of.get(t).into_iter().flatten().map(|b| (*b..*b, "&".to_string())).collect(), "arama anahtarı başvuruyla verildi (`K = &str`)")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::soyut::apply;

    fn done(f: fn(&str) -> Vec<Edit>, t: &str) -> String {
        apply(t, f(t))
    }

    #[test]
    fn sahibi_kendisi() {
        let e = super::owned_is_self("impl<'a, T: ToOwned<Owned = T>> From<Cow<'a, T>> for M<'a, T> {}\nimpl<T: ToOwned<Owned = String>> X for T {}\n");
        assert_eq!(e.len(), 1);
        assert!(e[0].1.ends_with("impl<'a, T: ::core::clone::Clone> From<Cow<'a, T>> for M<'a, T> {}"), "{}", e[0].1);
    }

    #[test]
    fn acik_sayi() {
        let e = super::open_floats("Self::from(0.5) + f(1.0) + T::from(-2.) + T::from(x) + T::from(1)");
        assert_eq!(e.iter().map(|x| x.1.as_str()).collect::<Vec<_>>(), ["f64", "0f64"]);
    }

    #[test]
    fn butun_vec() {
        let e = super::whole_vec("impl A { fn a(&self) -> &Vec<u8> { self.v.as_ref() } fn b(&self) -> Option<&u8> { self.o.as_ref() } }");
        assert_eq!((e.len(), e[0].1.as_str()), (1, "&self.v"));
    }

    #[test]
    fn text_like_types() {
        let t = done(
            derefs_to_paths,
            "struct OsStr(u8); impl std::ops::Deref for OsStr { type Target = std::ffi::OsStr; fn deref(&self) -> &std::ffi::OsStr { self.o() } } impl Deref for B { type Target = OsStr; fn deref(&self) -> &OsStr { self.o() } }",
        );
        assert_eq!(t.matches("DerefUnsized<'r2r>").count(), 1, "{t}");
        let t = done(option_derefs, "impl Deref for Str { type Target = str; fn deref(&self) -> &str { x } } impl Deref for V { type Target = [u8]; }");
        assert_eq!(t.matches("ToTarget for &'r2r Str").count(), 1, "{t}");
        assert!(done(path_args, "impl PartialEq<std::ffi::OsStr> for S {} impl PartialEq<&std::ffi::OsStr> for S {}").matches("cfg(").count() == 1);
        let t = done(text_equality, "impl PartialEq<str> for Id { fn eq(&self, o: &str) -> bool { self.0 == *o } } impl PartialEq<str> for &Id {}");
        assert!(t.contains("fn r2r_eq_str(&self, o: &str) -> bool { self.0 == *o }") && t.matches("r2r_eq_str").count() == 2, "{t}");
        assert_eq!(
            done(spelled_eq, "fn f() { PartialEq::eq(*self, other.as_str()) } fn g() { !PartialEq::eq(a.as_str(), b) } fn h() { PartialEq::eq(a, b) }"),
            "fn f() { *self == other.as_str() } fn g() { !(a.as_str() == b) } fn h() { PartialEq::eq(a, b) }"
        );
    }

    #[test]
    fn traits_and_helpers() {
        let t = done(ambiguous_methods, "trait T { fn v(&self); fn w(&self); } trait A { fn v(&self); } impl<P> A for P where P: T { fn v(&self) { P::v(self); P::w(self) } }");
        assert!(t.contains("<P as T>::v(self); P::w(self)"), "{t}");
        let t = done(
            type_names,
            "impl I { fn of<A: ?Sized + 'static>() -> Self { type_name::<A>() } } impl<'a, A: ?Sized + 'static> From<&'a A> for I { fn from(_: &'a A) -> Self { Self::of::<A>() } } impl X { fn g<B: ?Sized>() {} }",
        );
        assert_eq!(t.matches("?Sized").count(), 3, "{t}");
        assert_eq!(t.matches("r2r_rustc))").count(), 4, "{t}");
        let t = done(flattened, "use std::iter::{Flatten, Map}; struct V { i: Map<Flatten<I<A>>, F> } fn f() -> std::iter::Flatten<X> {}");
        assert_eq!(t.matches("crate::__r2r_yassi::Flatten<").count(), 2, "{t}");
        let t = done(
            texts_as_paths,
            "impl From<&'static str> for OsStr { fn f(n: &'static str) { g(n.as_ref()) } fn h(n: &'_ &'static str, m: &str) { g((*n).as_ref()); m.as_ref() } } impl AsRef<std::ffi::OsStr> for S { fn as_ref(&self) -> &std::ffi::OsStr { (**self).as_ref() } }",
        );
        assert!(t.contains("os(n)") && t.contains("os(*n)") && t.contains("os(&**self)") && t.contains("m.as_ref()"), "{t}");
        assert_eq!(done(static_asserts, "  static_assertions::assert_impl_all!(E: Send);\n").matches("cfg").count(), 1);
    }
}
