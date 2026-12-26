//! Boyutsuz dilim sarmalayan yapı: `struct X([T])` (bytes `UninitSlice`, winnow `Bytes`/`BStr`). Rattle'da `[T]`
//! tip değil, onu taşıyan yapı da olamaz; Rattle kendi `Path`'ini de böyle yazar: `&Path` ayrı bir yapıdır.
//!
//! Kaynakta `&X` → `XRef<'_>`, `&mut X` → `XMut<'_>` yazılır. Rust'ta ikisi takma addır (`type XRef<'a> = &'a X`):
//! hiçbir şey değişmez. Rattle'da dilimi taşıyan yapılardır; `X` yalnız kurucuların adı olarak kalır. `X`'in
//! impl'leri Rattle için iki yapıya bölünür. Rattle biçimi düz Rust'tır: `--features rattle` ile derlenir, sınanır.

use crate::dilim::{Texts, items_deep, write_all};
use crate::soyut::{Edit, apply, each_crate, toks};
use proc_macro2::{TokenStream, TokenTree};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use syn::spanned::Spanned;
use syn::visit::{self, Visit};

type Outcome = Option<Result<String, &'static str>>;

const ON: &str = "#[cfg(feature = \"rattle\")]";
const OFF: &str = "#[cfg(not(feature = \"rattle\"))]";
const FAILED: Outcome = Some(Err("boyutsuz dilim sarmalayan yapı referans yapılarına çevrilemedi"));

pub(crate) fn run(root: &Path) -> Vec<String> {
    each_crate(root, wrapped_slices)
}

/// `struct X([T])`.
#[derive(Clone)]
struct Wrap {
    file: usize,
    name: String,
    vis: String,
    /// Alanın adı (`0` ya da `entries`) ve öğe tipi.
    field: String,
    elem: String,
    /// `Clone`/`Copy` dışındaki türetmeler.
    derives: Vec<String>,
    /// Alıcısı olan yöntemler ve alıcısız fonksiyonlar.
    methods: HashSet<String>,
    statics: HashSet<String>,
    /// `Deref<Target = [T]>` var mı: dilimin yöntemleri doğrudan çağrılıyor.
    derefs: bool,
}

impl Wrap {
    fn shared(&self) -> String {
        format!("{}Ref", self.name)
    }
    fn unique(&self) -> String {
        format!("{}Mut", self.name)
    }
    fn tuple(&self) -> bool {
        self.field == "0"
    }
    /// `XRef { alan: e }` ya da `XRef(e)`.
    fn make(&self, ty: &str, e: &str) -> String {
        if self.tuple() { format!("{ty}({e})") } else { format!("{ty} {{ {}: {e} }}", self.field) }
    }
}

/// `R2R_IZ` ile: geri alınan denemenin metinleri `/tmp/<ad>/` altında kalır (geliştirirken).
pub(crate) fn trace(name: &str, dir: &Path, texts: &Texts) {
    if std::env::var("R2R_IZ").is_err() {
        return;
    }
    let to = PathBuf::from("/tmp").join(name);
    std::fs::remove_dir_all(&to).ok();
    std::fs::create_dir_all(&to).ok();
    for (f, t) in texts {
        std::fs::write(to.join(f.strip_prefix(dir).unwrap_or(f).display().to_string().replace('/', "_")), t).ok();
    }
}

fn find(texts: &Texts) -> Vec<Wrap> {
    let mut out: Vec<Wrap> = vec![];
    let mut seen: HashMap<String, usize> = HashMap::new();
    for (k, (_, t)) in texts.iter().enumerate() {
        let Ok(ast) = syn::parse_file(t) else { continue };
        let mut items = vec![];
        items_deep(&ast.items, &mut items);
        for it in items {
            let syn::Item::Struct(s) = it else { continue };
            *seen.entry(s.ident.to_string()).or_default() += 1;
            if crate::uyum::off_in_rattle(&s.attrs) || !s.generics.params.is_empty() || s.fields.len() != 1 {
                continue;
            }
            let f = s.fields.iter().next().unwrap();
            let syn::Type::Slice(sl) = &f.ty else { continue };
            let derives = s
                .attrs
                .iter()
                .filter(|a| a.path().is_ident("derive"))
                .flat_map(|a| match &a.meta {
                    syn::Meta::List(l) => l.tokens.to_string().split(',').map(|x| x.trim().to_string()).collect(),
                    _ => vec![],
                })
                .filter(|d| !d.is_empty() && d != "Clone" && d != "Copy")
                .collect();
            out.push(Wrap {
                file: k,
                name: s.ident.to_string(),
                vis: toks(&s.vis),
                field: f.ident.as_ref().map_or("0".into(), |i| i.to_string()),
                elem: toks(&sl.elem),
                derives,
                methods: HashSet::new(),
                statics: HashSet::new(),
                derefs: false,
            });
        }
    }
    // Aynı ad iki yerde tanımlıysa (indexmap'in iki `Slice`'ı) hangisi olduğu addan anlaşılmaz.
    out.retain(|w| seen[&w.name] == 1);
    for w in &mut out {
        for (_, t) in texts {
            let Ok(ast) = syn::parse_file(t) else { continue };
            let mut items = vec![];
            items_deep(&ast.items, &mut items);
            for it in items {
                let syn::Item::Impl(i) = it else { continue };
                if toks(&i.self_ty) != w.name {
                    continue;
                }
                if let Some((_, p, _)) = &i.trait_ {
                    w.derefs |= p.segments.last().is_some_and(|s| s.ident == "Deref");
                    continue;
                }
                for x in &i.items {
                    if let syn::ImplItem::Fn(f) = x {
                        let set = if f.sig.receiver().is_some() { &mut w.methods } else { &mut w.statics };
                        set.insert(f.sig.ident.to_string());
                    }
                }
            }
        }
    }
    out
}

fn wrapped_slices(before: &Texts, li: usize, attempt: &dyn Fn(&Texts) -> bool) -> Outcome {
    let wraps = find(before);
    if wraps.is_empty() {
        return None;
    }
    let dir = before[li].0.parent()?.parent()?.to_path_buf();
    let mut texts = before.clone();
    let macros = crate::acici::crate_macros(&before.iter().map(|(f, _)| f.clone()).collect::<Vec<_>>());
    for w in &wraps {
        // `impl_partial_eq!(X, [u8])`: ürettiği impl'ler de bölünür.
        let t = &mut texts[w.file].1;
        *t = crate::acici::open_calls(t, &macros, "boyutsuz sarmalayıcı", &|tokens, _| mentions(tokens, &w.name)).0;
        for (k, (_, t)) in texts.iter_mut().enumerate() {
            *t = alias_refs(t, w, k == w.file)?;
            *t = calls_by_path(t, w);
            if k == w.file {
                *t = split_impls(t, w)?;
            }
        }
    }
    let toml = dir.join("Cargo.toml");
    crate::kapat::ensure_rattle_feature(&toml);
    crate::sistem::ensure_check_cfg(&toml);
    write_all(&texts);
    let fixed = follow_errors(&dir, &wraps);
    let closed = close_tests(&dir);
    let done: Texts = texts.iter().map(|(f, _)| (f.clone(), std::fs::read_to_string(f).unwrap_or_default())).collect();
    if !attempt(&done) {
        trace("r2r_sargi", &dir, &done);
        return FAILED;
    }
    let names: Vec<&str> = wraps.iter().map(|w| w.name.as_str()).collect();
    Some(Ok(format!(
        "boyutsuz dilim sarmalayan {} Rattle'da referans yapılarıyla yazıldı ({fixed} kullanım yeri uyarlandı{})",
        names.join(", "),
        if closed > 0 { format!(", {closed} test Rattle'da kapalı: boyutsuz tiple çağırıyor") } else { String::new() }
    )))
}

// ---------------------------------------------------------------- &X → XRef<'_>

fn alias_refs(text: &str, w: &Wrap, home: bool) -> Option<String> {
    let mut edits: Vec<Edit> = vec![];
    let ts: TokenStream = text.parse().ok()?;
    refs_in(ts, w, "'_", &mut edits);
    let used: BTreeSet<String> = [w.shared(), w.unique()].into_iter().filter(|n| edits.iter().any(|(_, e)| e.contains(n.as_str()))).collect();
    if !home {
        imports(text, w, &used, &mut edits)?;
    }
    Some(apply(text, edits))
}

/// `&'a mut yol::X` → `yol::XMut<'a>`; makro gövdelerinde de. `&X::new(..)` ifadedir, dokunulmaz.
fn refs_in(ts: TokenStream, w: &Wrap, elided: &str, out: &mut Vec<Edit>) {
    let v: Vec<TokenTree> = ts.into_iter().collect();
    let punct = |i: usize, c: char| matches!(v.get(i), Some(TokenTree::Punct(p)) if p.as_char() == c);
    let ident = |i: usize| match v.get(i) {
        Some(TokenTree::Ident(x)) => Some(x.to_string()),
        _ => None,
    };
    let mut i = 0;
    while i < v.len() {
        if let TokenTree::Group(g) = &v[i] {
            refs_in(g.stream(), w, elided, out);
        }
        if punct(i, '&') {
            let start = v[i].span().byte_range().start;
            let mut j = i + 1;
            let mut lt = elided.to_string();
            if punct(j, '\'') {
                lt = format!("'{}", ident(j + 1).unwrap_or_default());
                j += 2;
            }
            let unique = ident(j).as_deref() == Some("mut");
            if unique {
                j += 1;
            }
            let mut path = String::new();
            while ident(j).is_some() && punct(j + 1, ':') && punct(j + 2, ':') && ident(j + 3).is_some() && ident(j).as_deref() != Some(&w.name) {
                path.push_str(&format!("{}::", ident(j).unwrap()));
                j += 3;
            }
            if ident(j).as_deref() == Some(&w.name) && !punct(j + 1, ':') {
                let name = if unique { w.unique() } else { w.shared() };
                out.push((start..v[j].span().byte_range().end, format!("{path}{name}<{lt}>")));
                i = j + 1;
                continue;
            }
        }
        i += 1;
    }
}

/// `use a::X;` → `use a::{X, XMut, XRef};`. Yeniden ihraçta iki ad da, içe almada yalnız kullanılanlar.
fn imports(text: &str, w: &Wrap, used: &BTreeSet<String>, edits: &mut Vec<Edit>) -> Option<()> {
    fn leaves(t: &syn::UseTree, name: &str, grouped: bool, out: &mut Vec<(proc_macro2::Span, bool)>) -> bool {
        match t {
            syn::UseTree::Path(p) => leaves(&p.tree, name, false, out),
            syn::UseTree::Group(g) => g.items.iter().all(|x| leaves(x, name, true, out)),
            syn::UseTree::Name(n) => {
                if n.ident == name {
                    out.push((n.ident.span(), grouped));
                }
                true
            }
            syn::UseTree::Rename(r) => r.ident != name,
            syn::UseTree::Glob(_) => true,
        }
    }
    struct V<'a>(&'a str, Vec<(proc_macro2::Span, bool, bool)>, bool);
    impl<'ast> Visit<'ast> for V<'_> {
        fn visit_item_use(&mut self, u: &'ast syn::ItemUse) {
            let mut l = vec![];
            self.2 &= leaves(&u.tree, self.0, false, &mut l);
            let public = !matches!(u.vis, syn::Visibility::Inherited);
            self.1.extend(l.into_iter().map(|(s, g)| (s, g, public)));
        }
    }
    let Ok(ast) = syn::parse_file(text) else { return Some(()) };
    let mut v = V(&w.name, vec![], true);
    v.visit_file(&ast);
    if !v.2 {
        return None;
    }
    for (s, grouped, public) in v.1 {
        let names: Vec<String> = if public { vec![w.unique(), w.shared()] } else { used.iter().cloned().collect() };
        if names.is_empty() {
            continue;
        }
        let r = s.byte_range();
        let list = format!("{}, {}", w.name, names.join(", "));
        edits.push((r, if grouped { list } else { format!("{{{list}}}") }));
    }
    Some(())
}

/// `X::yöntem(s, ..)` → `(s).yöntem(..)`: Rattle'da yöntemler `X`'in değil, referans yapısının.
fn calls_by_path(text: &str, w: &Wrap) -> String {
    struct V<'a>(&'a str, &'a Wrap, Vec<Edit>);
    impl<'ast> Visit<'ast> for V<'_> {
        fn visit_expr_call(&mut self, c: &'ast syn::ExprCall) {
            if let syn::Expr::Path(p) = &*c.func
                && let [.., ty, f] = &p.path.segments.iter().collect::<Vec<_>>()[..]
                && ty.ident == self.1.name
                && self.1.methods.contains(&f.ident.to_string())
                && let Some(first) = c.args.first()
            {
                let rest: Vec<&str> = c.args.iter().skip(1).map(|a| &self.0[a.span().byte_range()]).collect();
                let new = format!("({}).{}({})", &self.0[first.span().byte_range()], f.ident, rest.join(", "));
                self.2.push((c.span().byte_range(), new));
                return;
            }
            visit::visit_expr_call(self, c);
        }
    }
    let Ok(ast) = syn::parse_file(text) else { return text.to_string() };
    let mut v = V(text, w, vec![]);
    v.visit_file(&ast);
    apply(text, v.2)
}

// ---------------------------------------------------------------- X'in tanımı ve impl'leri

const RANGE: &str = "let from = match ::core::ops::RangeBounds::start_bound(&range) {
            ::core::ops::Bound::Included(at) => *at,
            ::core::ops::Bound::Excluded(at) => *at + 1,
            ::core::ops::Bound::Unbounded => 0,
        };
        let to = match ::core::ops::RangeBounds::end_bound(&range) {
            ::core::ops::Bound::Included(at) => *at + 1,
            ::core::ops::Bound::Excluded(at) => *at,
            ::core::ops::Bound::Unbounded => self.FIELD.len(),
        };";

fn definition(w: &Wrap, unique_index: bool) -> String {
    let (x, r, m, f, e, vis) = (&w.name, w.shared(), w.unique(), &w.field, &w.elem, &w.vis);
    let allow = "#[allow(dead_code)]";
    let range = RANGE.replace("FIELD", f);
    let derive = |extra: &[&str]| {
        let all: Vec<&str> = extra.iter().copied().chain(w.derives.iter().map(String::as_str)).collect();
        if all.is_empty() { String::new() } else { format!("#[derive({})]\n", all.join(", ")) }
    };
    let body = |ty: String| if w.tuple() { format!("(pub(crate) {ty});") } else { format!(" {{ pub(crate) {f}: {ty} }}") };
    let rust_mut = if unique_index {
        "\n    #[inline]\n    pub(crate) fn r2r_index_mut<I>(&mut self, range: I) -> &mut Self\n    where\n        Self: ::core::ops::IndexMut<I, Output = Self>,\n    {\n        &mut self[range]\n    }\n\n    #[inline]\n    pub(crate) fn r2r_into_index_mut<I>(&mut self, range: I) -> &mut Self\n    where\n        Self: ::core::ops::IndexMut<I, Output = Self>,\n    {\n        &mut self[range]\n    }\n".to_string()
    } else {
        String::new()
    };
    let self_index = "Self: ::core::ops::Index<I, Output = Self>,";
    format!(
        "\n// rattle-tr: Rattle'da `[T]` taşıyan yapı yok; `&{x}` ve `&mut {x}` orada ayrı yapılar (rust2rattle).\n\
{OFF}\n#[doc(hidden)]\n{allow}\n{vis} type {r}<'r2r> = &'r2r {x};\n\
{OFF}\n#[doc(hidden)]\n{allow}\n{vis} type {m}<'r2r> = &'r2r mut {x};\n\n\
{OFF}\n{allow}\nimpl {x} {{\n    #[inline]\n    pub(crate) fn r2r_slice(&self) -> &[{e}] {{\n        &self.{f}\n    }}\n\n    #[inline]\n    pub(crate) fn r2r_index<I>(&self, range: I) -> &Self\n    where\n        {self_index}\n    {{\n        &self[range]\n    }}\n{rust_mut}}}\n\n\
/// `{r}` ve `{m}` kuran fonksiyonların adı.\n{ON}\n{vis} enum {x} {{}}\n\n\
/// `&{x}`.\n{ON}\n{allow}\n{}{vis} struct {r}<'r2r>{}\n\n\
/// `&mut {x}`.\n{ON}\n{allow}\n{}{vis} struct {m}<'r2r>{}\n\n\
{ON}\n{allow}\nimpl<'r2r> {r}<'r2r> {{\n    #[inline]\n    pub(crate) fn r2r_of(slice: &'r2r [{e}]) -> Self {{\n        {}\n    }}\n\n    #[inline]\n    pub(crate) fn r2r_slice(self) -> &'r2r [{e}] {{\n        self.{f}\n    }}\n\n    #[inline]\n    pub fn r2r_index<R: ::core::ops::RangeBounds<usize>>(self, range: R) -> Self {{\n        {range}\n        {}\n    }}\n}}\n\n\
{ON}\n{allow}\nimpl<'r2r> {m}<'r2r> {{\n    #[inline]\n    pub(crate) fn r2r_of(slice: &'r2r mut [{e}]) -> Self {{\n        {}\n    }}\n\n    #[inline]\n    pub(crate) fn r2r_slice(&self) -> &[{e}] {{\n        &*self.{f}\n    }}\n\n    #[inline]\n    pub(crate) fn r2r_slice_mut(&mut self) -> &mut [{e}] {{\n        &mut *self.{f}\n    }}\n\n    #[inline]\n    pub fn r2r_index<R: ::core::ops::RangeBounds<usize>>(&self, range: R) -> {r}<'_> {{\n        {range}\n        {}\n    }}\n\n    #[inline]\n    pub fn r2r_index_mut<R: ::core::ops::RangeBounds<usize>>(&mut self, range: R) -> {m}<'_> {{\n        {range}\n        {}\n    }}\n\n    #[inline]\n    pub fn r2r_into_index_mut<R: ::core::ops::RangeBounds<usize>>(self, range: R) -> Self {{\n        {range}\n        {}\n    }}\n}}\n",
        derive(&["Clone", "Copy"]),
        body(format!("&'r2r [{e}]")),
        derive(&[]),
        body(format!("&'r2r mut [{e}]")),
        w.make(&r, "slice"),
        w.make(&r, &format!("&self.{f}[from..to]")),
        w.make(&m, "slice"),
        w.make(&r, &format!("&self.{f}[from..to]")),
        w.make(&m, &format!("&mut self.{f}[from..to]")),
        w.make(&m, &format!("&mut self.{f}[from..to]")),
    )
}

/// Öznitelikleriyle birlikte öğenin başladığı bayt.
pub(crate) fn start_of(attrs: &[syn::Attribute], span: proc_macro2::Span) -> usize {
    let s = span.byte_range().start;
    attrs.iter().map(|a| a.span().byte_range().start).min().unwrap_or(s).min(s)
}

fn mentions(s: &str, name: &str) -> bool {
    !crate::ayikla::word_hits(s, name).is_empty()
}

fn split_impls(text: &str, w: &Wrap) -> Option<String> {
    let ast = syn::parse_file(text).ok()?;
    let mut items = vec![];
    items_deep(&ast.items, &mut items);
    let unique_index = items.iter().any(|i| toks(i).contains("IndexMut <"));
    let mut edits: Vec<Edit> = vec![];
    let mut converts = false;
    // `X`'ten söz eden yerel makrolar ve çağrıları (`impl_index!`): gövdesi parça parça, Rattle'da kapanır.
    let mut macros: HashSet<String> = HashSet::new();
    for it in &items {
        if let syn::Item::Macro(m) = it
            && let Some(n) = &m.ident
            && mentions(&m.mac.tokens.to_string(), &w.name)
        {
            macros.insert(n.to_string());
        }
    }
    for it in &items {
        match it {
            syn::Item::Macro(m) => {
                let called = m.ident.is_none() && (m.mac.path.get_ident().is_some_and(|i| macros.contains(&i.to_string())) || mentions(&m.mac.tokens.to_string(), &w.name));
                if called || m.ident.as_ref().is_some_and(|n| macros.contains(&n.to_string())) {
                    let s = start_of(&m.attrs, m.span());
                    edits.push((s..s, format!("{OFF}\n")));
                }
            }
            syn::Item::Struct(s) if s.ident == w.name => {
                let at = start_of(&s.attrs, s.span());
                let end = s.span().byte_range().end;
                edits.push((at..at, format!("{OFF}\n")));
                edits.push((end..end, format!("\n{}", definition(w, unique_index))));
            }
            // `impl .. for &X`: metin ortak; dilimin `Deref`'le bulunan yöntemi ömrü kısaltmasın diye açık yazılır.
            syn::Item::Impl(i) if w.derefs && toks(&i.self_ty).starts_with(&format!("{} <", w.shared())) => {
                let mut b = Body { text, w, by_slice: true, out: vec![], value: true };
                i.items.iter().for_each(|x| b.visit_impl_item(x));
                edits.extend(b.out);
            }
            syn::Item::Impl(i) if !crate::uyum::off_in_rattle(&i.attrs) || toks(&i.self_ty) != w.name => {
                let own = toks(&i.self_ty) == w.name;
                let args = i.trait_.as_ref().map(|(_, p, _)| p.segments.last().map(|s| toks(&s.arguments)).unwrap_or_default()).unwrap_or_default();
                // `AsRef<X>`, `Borrow<X>`: referans döndürür, `X` tip parametresi olamaz.
                let bare = mentions(&args, &w.name);
                if !own && !bare {
                    continue;
                }
                let s = start_of(&i.attrs, i.span());
                if !crate::uyum::off_in_rattle(&i.attrs) {
                    edits.push((s..s, format!("{OFF}\n")));
                }
                let name = i.trait_.as_ref().and_then(|(_, p, _)| p.segments.last()).map(|s| s.ident.to_string()).unwrap_or_default();
                let end = i.span().byte_range().end;
                if !own && name == "AsRef" {
                    edits.push((end..end, as_wrapped(text, i, w)));
                    converts = true;
                } else if !own && matches!(name.as_str(), "PartialEq" | "PartialOrd") && matches!(&*i.self_ty, syn::Type::Reference(_)) {
                    edits.push((end..end, trait_twins(text, i, w, true)));
                }
                if own {
                    let end = i.span().byte_range().end;
                    let twin = if i.trait_.is_some() { trait_twins(text, i, w, bare) } else { inherent_twins(text, i, w) };
                    edits.push((end..end, twin));
                }
            }
            _ => {}
        }
    }
    let mut out = apply(text, edits);
    if converts {
        out.push_str(&format!(
            "\n/// `AsRef<{x}>`: Rattle'da `{x}` tip değil, dönüşüm crate'in kendi trait'iyle (rust2rattle).\n{ON}\n#[allow(dead_code)]\npub(crate) trait R2rAs{x} {{\n    fn r2r_as_{y}(&self) -> {r}<'_>;\n}}\n",
            x = w.name,
            y = w.name.to_lowercase(),
            r = w.shared()
        ));
    }
    Some(out)
}

/// `impl AsRef<X> for [u8]` → `impl R2rAsX for [u8]`.
fn as_wrapped(text: &str, i: &syn::ItemImpl, w: &Wrap) -> String {
    let body: Option<&syn::Block> = i.items.iter().find_map(|x| match x {
        syn::ImplItem::Fn(f) => Some(&f.block),
        _ => None,
    });
    let Some(b) = body else { return String::new() };
    let (x, y) = (&w.name, w.name.to_lowercase());
    format!("\n\n{ON}\nimpl R2rAs{x} for {} {{\n    #[inline]\n    fn r2r_as_{y}(&self) -> {}<'_> {}\n}}", toks(&i.self_ty), w.shared(), &text[b.span().byte_range()])
}

const SLICE: [&str; 14] = ["iter", "len", "is_empty", "first", "last", "split_at", "get", "get_unchecked", "chunks", "windows", "contains", "starts_with", "ends_with", "to_vec"];

/// Gövdenin Rattle biçimi.
struct Body<'a> {
    text: &'a str,
    w: &'a Wrap,
    /// `self.iter()` → `self.r2r_slice().iter()`.
    by_slice: bool,
    /// Yalnız `by_slice` (ortak metin); değilse alan ve kurucu da çevrilir.
    value: bool,
    out: Vec<Edit>,
}

impl Body<'_> {
    fn is_field(&self, e: &syn::Expr) -> bool {
        matches!(e, syn::Expr::Field(f) if toks(&f.base) == "self" && toks(&f.member) == self.w.field)
    }

    /// `slice as *const [A] as *const X` → (kaynak, `A`)
    fn cast_source<'e>(&self, e: &'e syn::Expr) -> Option<(&'e syn::Expr, String)> {
        let syn::Expr::Cast(outer) = e else { return None };
        let syn::Type::Ptr(p) = &*outer.ty else { return None };
        let to = toks(&p.elem);
        if to != self.w.name && to != "Self" {
            return None;
        }
        let (mut at, mut from) = (&*outer.expr, self.w.elem.clone());
        while let syn::Expr::Cast(c) = at {
            if let syn::Type::Ptr(p) = &*c.ty
                && let syn::Type::Slice(s) = &*p.elem
            {
                from = toks(&s.elem);
            }
            at = &c.expr;
        }
        Some((at, from))
    }
}

impl<'ast> Visit<'ast> for Body<'_> {
    fn visit_expr(&mut self, e: &'ast syn::Expr) {
        if !self.value {
            match e {
                syn::Expr::Reference(r) => {
                    if self.is_field(&r.expr) {
                        let m = if r.mutability.is_some() { "self.r2r_slice_mut()" } else { "self.r2r_slice()" };
                        self.out.push((e.span().byte_range(), m.into()));
                        return;
                    }
                    let mut inner = &*r.expr;
                    if let syn::Expr::Unary(u) = inner
                        && matches!(u.op, syn::UnOp::Deref(_))
                    {
                        inner = &u.expr;
                        while let syn::Expr::Paren(p) = inner {
                            inner = &p.expr;
                        }
                        if let Some((src, from)) = self.cast_source(inner) {
                            let s = &self.text[src.span().byte_range()];
                            let (ty, ptr, raw, kind) = if r.mutability.is_some() {
                                (self.w.unique(), "as_mut_ptr", "from_raw_parts_mut", "*mut")
                            } else {
                                (self.w.shared(), "as_ptr", "from_raw_parts", "*const")
                            };
                            let new = if from == self.w.elem {
                                format!("{ty}::r2r_of({s})")
                            } else {
                                format!(
                                    "{{\n            let count = {s}.len();\n            {ty}::r2r_of(::core::slice::{raw}({s}.{ptr}() as {kind} {}, count))\n        }}",
                                    self.w.elem
                                )
                            };
                            self.out.push((e.span().byte_range(), new));
                            return;
                        }
                    }
                }
                syn::Expr::Call(c) if toks(&c.func).replace(' ', "").ends_with("mem::transmute") && c.args.len() == 1 => {
                    let s = &self.text[c.args[0].span().byte_range()];
                    self.out.push((e.span().byte_range(), format!("{}::r2r_of({s})", self.w.shared())));
                    return;
                }
                _ => {}
            }
        }
        if let syn::Expr::MethodCall(m) = e
            && self.by_slice
            && toks(&m.receiver) == "self"
            && SLICE.contains(&m.method.to_string().as_str())
            && !self.w.methods.contains(&m.method.to_string())
        {
            let end = m.receiver.span().byte_range().end;
            self.out.push((end..end, ".r2r_slice()".into()));
        }
        visit::visit_expr(self, e);
    }

    /// `let r: &Self = other.as_ref();` → `let r = &other.r2r_as_x();`
    fn visit_local(&mut self, l: &'ast syn::Local) {
        if !self.value
            && let syn::Pat::Type(p) = &l.pat
            && matches!(toks(&p.ty).as_str(), t if t == "& Self" || t == format!("{} < '_ >", self.w.shared()))
            && let Some(init) = &l.init
            && let syn::Expr::MethodCall(m) = &*init.expr
            && m.method == "as_ref"
        {
            let recv = &self.text[m.receiver.span().byte_range()];
            let amp = if toks(&p.ty) == "& Self" { "&" } else { "" };
            self.out.push((l.span().byte_range(), format!("let {} = {amp}{recv}.r2r_as_{}();", toks(&p.pat), self.w.name.to_lowercase())));
            return;
        }
        visit::visit_local(self, l);
    }

    /// `Self::kurucu` → `X::kurucu`.
    fn visit_path(&mut self, p: &'ast syn::Path) {
        if !self.value && p.segments.len() == 2 && p.segments[0].ident == "Self" && self.w.statics.contains(&p.segments[1].ident.to_string()) {
            self.out.push((p.segments[0].ident.span().byte_range(), self.w.name.clone()));
        }
        visit::visit_path(self, p);
    }
}

/// Yöntemin metni, gövdesi çevrilmiş; `sig`: imzadaki düzenlemeler.
fn method_text(text: &str, f: &syn::ImplItemFn, w: &Wrap, mut edits: Vec<Edit>) -> String {
    let mut b = Body { text, w, by_slice: w.derefs, out: vec![], value: false };
    b.visit_block(&f.block);
    edits.extend(b.out);
    let s = f.attrs.iter().filter(|a| !a.path().is_ident("doc")).map(|a| a.span().byte_range().start).min();
    let sig = [toks(&f.vis).is_empty().then(|| f.sig.span().byte_range().start), (!toks(&f.vis).is_empty()).then(|| f.vis.span().byte_range().start), s];
    let start = sig.into_iter().flatten().min().unwrap_or(0);
    let end = f.span().byte_range().end;
    let moved = edits.into_iter().filter(|(r, _)| r.start >= start && r.end <= end).map(|(r, t)| (r.start - start..r.end - start, t)).collect();
    apply(&text[start..end], moved)
}

fn inherent_twins(text: &str, i: &syn::ItemImpl, w: &Wrap) -> String {
    let (mut fixed, mut shared, mut unique) = (vec![], vec![], vec![]);
    for x in &i.items {
        let syn::ImplItem::Fn(f) = x else {
            fixed.push(text[x.span().byte_range()].to_string());
            continue;
        };
        // Dönüşte `&Self` = `&X`.
        let own = |lt: &str| -> Vec<Edit> {
            struct S<'a>(&'a Wrap, &'a str, Vec<Edit>);
            impl<'ast> Visit<'ast> for S<'_> {
                fn visit_type_reference(&mut self, r: &'ast syn::TypeReference) {
                    let t = toks(&r.elem);
                    let lt = r.lifetime.as_ref().map_or(self.1.to_string(), |l| l.to_string());
                    if t == "Self" || t == self.0.name {
                        let n = if r.mutability.is_some() { self.0.unique() } else { self.0.shared() };
                        self.2.push((r.span().byte_range(), format!("{n}<{lt}>")));
                        return;
                    }
                    if r.lifetime.is_none() && self.1 != "'_" {
                        let at = r.and_token.span().byte_range().end;
                        self.2.push((at..at, format!("{} ", self.1)));
                    }
                    visit::visit_type_reference(self, r);
                }
                fn visit_lifetime(&mut self, l: &'ast syn::Lifetime) {
                    if l.ident == "_" && self.1 != "'_" {
                        self.2.push((l.span().byte_range(), self.1.to_string()));
                    }
                }
            }
            let mut s = S(w, lt, vec![]);
            s.visit_return_type(&f.sig.output);
            // Girdilerde kısa ömür yeter.
            s.1 = "'_";
            for a in &f.sig.inputs {
                if let syn::FnArg::Typed(t) = a {
                    s.visit_type(&t.ty);
                }
            }
            s.2
        };
        match f.sig.receiver() {
            None => fixed.push(method_text(text, f, w, own("'_"))),
            Some(r) if r.mutability.is_some() && r.reference.is_some() => unique.push(method_text(text, f, w, own("'_"))),
            Some(r) => {
                unique.push(method_text(text, f, w, own("'_")));
                // `&self` → `self` (kopyalanan referans): dönen ömür içindekinin ömrü. Adlı ömür de odur.
                let mut e = own("'r2r");
                e.push((r.span().byte_range(), "self".into()));
                let mut t = method_text(text, f, w, e);
                if let Some(Some(l)) = r.reference.as_ref().map(|(_, l)| l.clone()) {
                    let l = l.to_string();
                    t = t.replacen(&format!("<{l}>"), "", 1).replacen(&format!("<{l}, "), "<", 1).replace(&l, "'r2r");
                }
                shared.push(t);
            }
        }
    }
    let mut out = String::new();
    let mut emit = |head: String, fns: Vec<String>| {
        if !fns.is_empty() {
            out.push_str(&format!("\n\n{ON}\n#[allow(dead_code, unused_unsafe)]\n{head} {{\n    {}\n}}", fns.join("\n\n    ")));
        }
    };
    emit(format!("impl {}", w.name), fixed);
    emit(format!("impl<'r2r> {}<'r2r>", w.shared()), shared);
    emit(format!("impl {}<'_>", w.unique()), unique);
    out
}

/// `impl Tr for X` → `XRef` ve `XMut` için; aralıkla dizinleme (`Output = Self`) ve `ToOwned` Rattle'da yazılamaz.
fn trait_twins(text: &str, i: &syn::ItemImpl, w: &Wrap, bare: bool) -> String {
    let (_, path, _) = i.trait_.as_ref().unwrap();
    let name = path.segments.last().map(|s| s.ident.to_string()).unwrap_or_default();
    let whole = i.items.iter().any(|x| matches!(x, syn::ImplItem::Type(t) if t.ident == "Output" && (toks(&t.ty) == "Self" || toks(&t.ty) == w.name)));
    let args = path.segments.last().map(|s| toks(&s.arguments)).unwrap_or_default();
    // `PartialEq<[u8]>`: boyutsuz karşı taraf tip parametresi olamaz; `PartialEq<&[u8]>` olan ikizi kalır.
    let other_unsized = args == "< str >" || args.starts_with("< [");
    if whole || other_unsized || name == "ToOwned" || (name == "IndexMut" && args.contains("Range")) {
        return String::new();
    }
    let writes = i.items.iter().any(|x| matches!(x, syn::ImplItem::Fn(f) if f.sig.receiver().is_some_and(|r| r.mutability.is_some())));
    let start = start_of(&i.attrs, i.span());
    let end = i.span().byte_range().end;
    let mut out = String::new();
    for (ty, only_unique) in [(w.shared(), false), (w.unique(), true)] {
        let foreign = !args.is_empty() && args != "< Self >" && args != "< usize >" && !(args.contains("[") && name == "AsRef");
        if writes && !only_unique || only_unique && foreign {
            continue;
        }
        let mut b = Body { text, w, by_slice: w.derefs, out: vec![], value: false };
        i.items.iter().for_each(|x| b.visit_impl_item(x));
        let mut edits = b.out;
        if toks(&i.self_ty) == w.name {
            edits.push((i.self_ty.span().byte_range(), format!("{ty}<'r2r>")));
        }
        let at = i.impl_token.span().byte_range().end;
        match i.generics.lt_token {
            Some(l) => {
                let p = l.span().byte_range().end;
                edits.push((p..p, "'r2r, ".into()));
            }
            None => edits.push((at..at, "<'r2r>".into())),
        }
        if bare {
            // `PartialEq<X>`: karşı taraf da referans yapısı; yöntem `&XRef` alır.
            struct R<'a>(&'a str, String, Vec<Edit>);
            impl<'ast> Visit<'ast> for R<'_> {
                fn visit_type_path(&mut self, t: &'ast syn::TypePath) {
                    if t.path.is_ident(self.0) {
                        self.2.push((t.span().byte_range(), self.1.clone()));
                    } else if t.path.segments.last().is_some_and(|s| self.1.starts_with(&format!("{}<", s.ident))) {
                        self.2.push((t.span().byte_range(), format!("&{}", self.1)));
                    }
                }
            }
            let mut r = R(&w.name, format!("{ty}<'r2r>"), vec![]);
            r.visit_path(path);
            for x in &i.items {
                if let syn::ImplItem::Fn(f) = x {
                    r.visit_signature(&f.sig);
                }
            }
            edits.extend(r.2);
        }
        let moved = edits.into_iter().map(|(r, t)| (r.start - start..r.end - start, t)).collect();
        out.push_str(&format!("\n\n{ON}\n#[allow(unused_unsafe)]\n{}", apply(&text[start..end], moved)));
    }
    out
}

// ---------------------------------------------------------------- kullanım yerleri

/// Rattle biçimini rustc'ye derletip hataların gösterdiği yerleri uyarlar: tipi rustc bilir.
/// - `d[..n]` (E0608) → `d.r2r_index(..n)`; Rust'ta da aynı işi yapan yöntem.
/// - `&[T]` beklenen yerde `XRef` (E0308) → `.r2r_slice()`.
/// - değişmez bağ (E0596) → `let mut`.
fn follow_errors(dir: &Path, wraps: &[Wrap]) -> usize {
    follow(dir, &|m| one_fix(dir, m, wraps))
}

/// (dosya, bayt aralığı, yeni metin)
pub(crate) type Fix = (PathBuf, (usize, usize), String);

/// `--features rattle` derlemesinin hatalarını `fix`'e sorup düzeltme kalmayana kadar uygular.
pub(crate) fn follow(dir: &Path, fix: &dyn Fn(&serde_json::Value) -> Option<Fix>) -> usize {
    follow_with(dir, &["--features".into(), "rattle".into()], fix)
}

/// `follow`, verilen özelliklerle (ör. `port::proof_args`: kanıtlı hedefin derlemesi).
pub(crate) fn follow_with(dir: &Path, features: &[String], fix: &dyn Fn(&serde_json::Value) -> Option<Fix>) -> usize {
    let mut fixed = 0;
    for _ in 0..12 {
        let cargo = std::env::var("RUST2RATTLE_CARGO").unwrap_or_else(|_| "cargo".into());
        let mut edits: BTreeMap<PathBuf, BTreeMap<(usize, usize), String>> = BTreeMap::new();
        for extra in [&["--lib"][..], &["--lib", "--profile", "test"][..]] {
            let Ok(out) = std::process::Command::new(&cargo)
                .args(["check", "-q", "--message-format=json"])
                .args(features)
                .args(extra)
                .current_dir(dir)
                .stderr(std::process::Stdio::null())
                .output()
            else {
                return fixed;
            };
            for line in String::from_utf8_lossy(&out.stdout).lines() {
                let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else { continue };
                if let Some((f, r, new)) = v.get("message").and_then(fix) {
                    let of = edits.entry(f).or_default();
                    // İç içe iki düzeltme aynı turda yapılmaz; içteki sonraki tura kalır.
                    if !of.keys().any(|&(a, b)| r.0 < b && a < r.1) {
                        of.insert(r, new);
                    }
                }
            }
            if !edits.is_empty() {
                break;
            }
        }
        if edits.is_empty() {
            break;
        }
        for (f, e) in edits {
            let Ok(t) = std::fs::read_to_string(&f) else { continue };
            fixed += e.len();
            let e = e.into_iter().map(|((a, b), n)| (a..b, n)).collect();
            std::fs::write(&f, apply(&t, e)).ok();
        }
    }
    fixed
}

/// Kütüphane derleniyor ama bir `#[test]` derlenmiyorsa (`actual.partial_cmp(input)`: karşı taraf boyutsuz) yalnız
/// o test Rattle'da kapanır.
pub(crate) fn close_tests(dir: &Path) -> usize {
    let mut n = 0;
    for _ in 0..4 {
        let lib = errors(dir, &["--lib"]);
        let all = errors(dir, &["--lib", "--profile", "test"]);
        if !lib.is_empty() || all.is_empty() {
            break;
        }
        let mut at: BTreeMap<PathBuf, BTreeSet<usize>> = BTreeMap::new();
        for (f, pos) in all {
            let Ok(src) = std::fs::read_to_string(&f) else { continue };
            let Ok(ast) = syn::parse_file(&src) else { continue };
            struct T(usize, Option<usize>);
            impl<'ast> Visit<'ast> for T {
                fn visit_item_fn(&mut self, i: &'ast syn::ItemFn) {
                    let r = i.span().byte_range();
                    if i.attrs.iter().any(|a| a.path().is_ident("test")) && r.contains(&self.0) {
                        self.1 = Some(start_of(&i.attrs, i.span()));
                    }
                }
            }
            let mut t = T(pos, None);
            t.visit_file(&ast);
            at.entry(f).or_default().extend(t.1);
        }
        if at.values().all(BTreeSet::is_empty) {
            break;
        }
        for (f, s) in at {
            let Ok(t) = std::fs::read_to_string(&f) else { continue };
            n += s.len();
            std::fs::write(&f, apply(&t, s.into_iter().map(|p| (p..p, format!("{OFF}\n    "))).collect())).ok();
        }
    }
    n
}

/// `--features rattle` ile çıkan hataların yerleri.
/// cargo dosyayı workspace köküne göre adlandırır; crate onun altındaysa üst dizinlerde aranır.
pub(crate) fn named(dir: &Path, name: &str) -> Option<PathBuf> {
    dir.ancestors().map(|d| d.join(name)).find(|p| p.is_file())
}

pub(crate) fn errors(dir: &Path, extra: &[&str]) -> Vec<(PathBuf, usize)> {
    let cargo = std::env::var("RUST2RATTLE_CARGO").unwrap_or_else(|_| "cargo".into());
    let Ok(out) = std::process::Command::new(cargo)
        .args(["check", "-q", "--message-format=json", "--features", "rattle"])
        .args(extra)
        .current_dir(dir)
        .stderr(std::process::Stdio::null())
        .output()
    else {
        return vec![];
    };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| {
            let v = serde_json::from_str::<serde_json::Value>(l).ok()?;
            let m = v.get("message")?;
            if m.get("level")?.as_str()? != "error" {
                return None;
            }
            let mut s = m.get("spans")?.as_array()?.iter().find(|s| s.get("is_primary") == Some(&serde_json::Value::Bool(true)))?.clone();
            // `assert_eq!` içindeki hata: kaynaktaki çağrının yeri.
            while let Some(call) = s.get("expansion").and_then(|e| e.get("span")).cloned() {
                s = call;
            }
            let f = named(dir, s.get("file_name")?.as_str()?)?;
            Some((f, s.get("byte_start")?.as_u64()? as usize))
        })
        .collect()
}

/// Hatanın kodu, iletisi, asıl yeri (dosya, metni, bayt aralığı, etiketi). Makro içindekiler yok.
pub(crate) struct At {
    pub code: String,
    pub text: String,
    pub file: PathBuf,
    pub src: String,
    pub range: (usize, usize),
    pub label: String,
}

pub(crate) fn read_error(dir: &Path, m: &serde_json::Value) -> Option<At> {
    let code = m.get("code")?.get("code")?.as_str()?;
    let text = m.get("message")?.as_str()?;
    let span = m.get("spans")?.as_array()?.iter().find(|s| s.get("is_primary") == Some(&serde_json::Value::Bool(true)))?;
    // Makro içinden gelen hatanın yeri çağrıdır; dokunulmaz.
    let macro_name = span.get("expansion").and_then(|e| e.get("macro_decl_name")).and_then(|n| n.as_str());
    // (`1..` de derleyicide bir açılımdır, ama kaynaktaki yerindedir.)
    if macro_name.is_some_and(|n| !n.starts_with("desugaring")) {
        return None;
    }
    let name = span.get("file_name")?.as_str()?;
    let file = named(dir, name)?;
    let src = std::fs::read_to_string(&file).ok()?;
    let (a, b) = (span.get("byte_start")?.as_u64()? as usize, span.get("byte_end")?.as_u64()? as usize);
    let label = span.get("label").and_then(|l| l.as_str()).unwrap_or("").to_string();
    Some(At { code: code.into(), text: text.into(), file, src, range: (a, b), label })
}

fn one_fix(dir: &Path, m: &serde_json::Value, wraps: &[Wrap]) -> Option<Fix> {
    let At { code, text, file, src, range: (a, b), label } = read_error(dir, m)?;
    let text = text.as_str();
    match code.as_str() {
        "E0608" => {
            let w = wraps.iter().find(|w| mentions(text, &w.shared()) || mentions(text, &w.unique()))?;
            let unique = mentions(text, &w.unique());
            // Hatanın yeri yalnız `[..]` kısmı: bittiği yerden bulunur.
            let start = index_ending(&src, b)?;
            index_fix(&src, start, b, unique).map(|(r, n)| (file, r, n))
        }
        "E0308" => {
            // Yapıda yalnız `Index<usize>` var, aralık verilmiş.
            if label.contains("expected `usize`") && label.contains("found `Range") {
                let (start, end) = index_holding(&src, a, b)?;
                return index_fix(&src, start, end, false).map(|(r, n)| (file, r, n));
            }
            let found = wraps.iter().any(|w| label.contains(&format!("found `{}", w.shared())) || label.contains(&format!("found `{}", w.unique())));
            (found && label.contains("expected `&[")).then(|| (file, (b, b), ".r2r_slice()".to_string()))
        }
        // Yerel bağın ödüncü döndürülüyor (`&mut bytes[..end]`): bağın kendisi tüketilir, ömür içindekinin.
        "E0515" => {
            let call = src.get(a..b)?;
            let i = a + call.find(".r2r_index_mut(")?;
            Some((file, (i, i + ".r2r_index_mut".len()), ".r2r_into_index_mut".into()))
        }
        "E0596" => {
            // Önerinin kendisi: bağın önüne `mut `.
            let fix = m
                .get("children")?
                .as_array()?
                .iter()
                .flat_map(|c| c.get("spans").and_then(|s| s.as_array()).cloned().unwrap_or_default())
                .find(|s| s.get("suggested_replacement").and_then(|x| x.as_str()) == Some("mut "))?;
            let at = fix.get("byte_start")?.as_u64()? as usize;
            // Rust'ta bağ zaten referans, `mut` gereksiz: uyarı susturulur.
            let line = src[..at].rfind('\n').map_or(0, |p| p + 1);
            let head = &src[line..at];
            let indent: String = head.chars().take_while(|c| c.is_whitespace()).collect();
            if head.trim_start() != "let " {
                return None;
            }
            Some((file, (line, at), format!("{indent}#[allow(unused_mut)] // rattle-tr: Rattle'da bağ bir yapı\n{head}mut ")))
        }
        _ => None,
    }
}

/// `b`'de biten `d[r]`'nin başı.
fn index_ending(src: &str, b: usize) -> Option<usize> {
    find_index(src, |i| i.span().byte_range().end == b).map(|r| r.0)
}

/// Dizini `a..b` olan `d[r]`'nin yeri.
fn index_holding(src: &str, a: usize, b: usize) -> Option<(usize, usize)> {
    find_index(src, |i| i.index.span().byte_range() == (a..b))
}

fn find_index(src: &str, want: impl Fn(&syn::ExprIndex) -> bool) -> Option<(usize, usize)> {
    struct V<F>(F, Option<(usize, usize)>);
    impl<'ast, F: Fn(&syn::ExprIndex) -> bool> Visit<'ast> for V<F> {
        fn visit_expr_index(&mut self, i: &'ast syn::ExprIndex) {
            if (self.0)(i) {
                let r = i.span().byte_range();
                self.1 = Some((r.start, r.end));
            }
            visit::visit_expr_index(self, i);
        }
    }
    let ast = syn::parse_file(src).ok()?;
    let mut v = V(want, None);
    v.visit_file(&ast);
    v.1
}

/// `at..end`'deki `d[r]`: `&d[r]`/`&mut d[r]` ise başvurunun tamamı değişir.
fn index_fix(src: &str, at: usize, end: usize, unique: bool) -> Option<((usize, usize), String)> {
    struct V<'a>(&'a str, (usize, usize), bool, Option<((usize, usize), String)>);
    impl V<'_> {
        fn is(&self, ix: &syn::ExprIndex) -> bool {
            let r = ix.span().byte_range();
            (r.start, r.end) == self.1
        }
        fn call(&self, ix: &syn::ExprIndex, unique: bool) -> String {
            let m = if unique { "r2r_index_mut" } else { "r2r_index" };
            format!("{}.{m}({})", &self.0[ix.expr.span().byte_range()], &self.0[ix.index.span().byte_range()])
        }
    }
    impl<'ast> Visit<'ast> for V<'_> {
        fn visit_expr(&mut self, e: &'ast syn::Expr) {
            let r = e.span().byte_range();
            if let syn::Expr::Reference(x) = e
                && let syn::Expr::Index(ix) = &*x.expr
                && self.is(ix)
            {
                self.3 = Some(((r.start, r.end), self.call(ix, x.mutability.is_some())));
            } else if let syn::Expr::Index(ix) = e
                && self.is(ix)
            {
                self.3 = Some(((r.start, r.end), self.call(ix, self.2)));
            }
            if self.3.is_none() {
                visit::visit_expr(self, e);
            }
        }
    }
    let ast = syn::parse_file(src).ok()?;
    let mut v = V(src, (at, end), unique, None);
    v.visit_file(&ast);
    v.3
}

#[cfg(test)]
mod tests {
    use super::*;

    const SRC: &str = "pub struct X([u8]);\nimpl X {\n    pub fn new(s: &[u8]) -> &X { unsafe { &*(s as *const [u8] as *const X) } }\n    pub fn len(&self) -> usize { self.0.len() }\n    pub fn all(&self) -> &[u8] { &self.0 }\n    pub fn cut(&mut self, n: usize) -> &mut X { &mut self[..n] }\n}\nimpl AsRef<X> for str { fn as_ref(&self) -> &X { X::new(self.as_bytes()) } }\n";

    fn wrap() -> Wrap {
        find(&vec![(PathBuf::from("src/lib.rs"), SRC.to_string())]).remove(0)
    }

    #[test]
    fn yapi_bulunur() {
        let w = wrap();
        assert_eq!((w.name.as_str(), w.field.as_str(), w.elem.as_str()), ("X", "0", "u8"));
        assert!(w.statics.contains("new") && w.methods.contains("len") && !w.derefs);
        // Aynı ad iki kez tanımlıysa dokunulmaz.
        assert!(find(&vec![("a.rs".into(), SRC.into()), ("b.rs".into(), "struct X(u8);".into())]).is_empty());
    }

    #[test]
    fn referanslar_takma_ad_olur() {
        let t =
            alias_refs("use a::{Y, X};\nfn f<'a>(x: &'a mut X, y: &a::X) -> &X { &X::new() }\nmacro_rules! m { () => { fn g(&mut self) -> &mut X; } }", &wrap(), false).unwrap();
        assert!(t.contains("x: XMut<'a>, y: a::XRef<'_>) -> XRef<'_> { &X::new() }"), "{t}");
        assert!(t.contains("-> XMut<'_>; }") && t.contains("{Y, X, XMut, XRef}"), "{t}");
    }

    #[test]
    fn impller_bolunur() {
        let w = wrap();
        let t = split_impls(&alias_refs(SRC, &w, true).unwrap(), &w).unwrap();
        assert!(syn::parse_file(&t).is_ok(), "{t}");
        assert!(t.contains("XRef::r2r_of(s)") && t.contains("pub fn all(self) -> &'r2r [u8] { self.r2r_slice() }"), "{t}");
        assert!(t.contains("impl R2rAsX for str"), "{t}");
    }

    #[test]
    fn dizin_yonteme_doner() {
        let s = "fn f() { d[..2].g(); h(&mut d[1..]); }";
        assert_eq!(index_fix(s, 9, 15, true).unwrap().1, "d.r2r_index_mut(..2)");
        let a = s.find("d[1").unwrap();
        assert_eq!(index_fix(s, a, a + 6, false).unwrap(), ((a - 5, a + 6), "d.r2r_index_mut(1..)".into()));
    }
}
