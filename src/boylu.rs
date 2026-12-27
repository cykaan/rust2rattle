//! Boyu tipte duran dizi (hybrid-array: `#[repr(transparent)] struct Array<T, U: ArraySize>(pub U::ArrayType<T>)`).
//! Bellekte `[T; N]` ile aynı olduğuna güvenen gövdeler (`unsafe { &*slice.as_ptr().cast() }`) kanıtlanamaz: trait bunu
//! söylemez. Rattle'da bu gövdeler trait'in kendi işlevlerinden geçer; onları boyu belli `[T; N]` için std'nin kanıtlı
//! işlevleri (`as_array`, `as_chunks`, `as_flattened`, `array::from_fn`) yapar. Hangi gövdenin ne yaptığı imzasından
//! okunur; imzası tanınmayan işlev olduğu gibi kalır. Rust'ta hiçbir şey değişmez.
//!
//! Geriye alanı saran ve açan dönüşümler (`&U::ArrayType<T>` → `&Array<T, U>`) kalır: `scripts/sarma-kaniti.py` onların
//! kanıtını yazar, burada yalnız gövdeleri o kanıtın beklediği biçime gelir.
//!
//! `aile`'den sonra çalışır (`r2r_as_ref`, `r2r_as_mut`, `r2r_into_iter` ondan gelir).

use crate::aile::{ON, twin, within};
use crate::dilim::{Texts, items_deep};
use crate::sargi::start_of;
use crate::soyut::{Edit, apply, each_crate, proof_feature, toks};
use crate::uyum::off_in_rattle;
use std::collections::HashMap;
use syn::spanned::Spanned;

/// Trait (`ArraySize`), tipi (`ArrayType`) ve saran tip (`Array`).
struct Sized_ {
    of: String,
    ty: String,
    wrapper: String,
}

/// `type SplitResult<T, U, N> = (..)`: adı, parametreleri, karşılığı.
type Aliases = HashMap<String, (Vec<String>, String)>;

/// Tanınan işlevlerin adları (`as_slice`, `slice_as_array`, ..).
type Roles = HashMap<&'static str, String>;

pub(crate) fn run(root: &std::path::Path) -> Vec<String> {
    each_crate(root, |before: &Texts, li, attempt| {
        let all: Vec<&str> = before.iter().map(|(_, t)| t.as_str()).collect();
        let s = found(&all)?;
        let (texts, n, closes) = port(before, &s)?;
        if closes {
            proof_feature(before, li)?;
        }
        Some(if attempt(&texts) {
            Ok(format!("`{}`: bellek düzenine güvenen {n} gövde Rattle'da `{}`'in kendi işlevlerinden geçiyor", s.wrapper, s.of))
        } else {
            Err("boyu tipte duran dizinin gövdeleri değiştirilemedi")
        })
    })
}

fn port(before: &Texts, s: &Sized_) -> Option<(Texts, usize, bool)> {
    let mut aliases = Aliases::new();
    for (_, t) in before {
        collect_aliases(t, &mut aliases);
    }
    let mut roles = Roles::new();
    for (_, t) in before {
        each_fn(t, s, |im, f, own| {
            if im.trait_.is_none()
                && let Some(r) = role(f, own, s, &aliases)
            {
                roles.entry(r).or_insert_with(|| f.sig.ident.to_string());
            }
        });
    }
    let (mut texts, mut n, mut closes) = (before.clone(), 0, false);
    for (_, t) in &mut texts {
        let mut edits = vec![];
        declared(t, s, &mut edits);
        if let Ok(tokens) = t.parse() {
            values(t, tokens, s, &mut edits);
        }
        bodies(t, s, &aliases, &roles, &mut edits, &mut n, &mut closes);
        markers(t, s, &mut edits);
        *t = apply(t, edits);
    }
    (n > 0).then_some((texts, n, closes))
}

fn flat(t: &impl quote::ToTokens) -> String {
    toks(t).replace(' ', "")
}

/// Bütün değerleri `[T; N]` olan bir aile ve onu saran tek tip.
fn found(texts: &[&str]) -> Option<Sized_> {
    let asts: Vec<syn::File> = texts.iter().filter_map(|t| syn::parse_file(t).ok()).collect();
    let mut items = vec![];
    for a in &asts {
        items_deep(&a.items, &mut items);
    }
    let families = items.iter().filter_map(|i| {
        let syn::Item::Trait(tr) = i else { return None };
        let has = |n: &str| tr.items.iter().any(|x| matches!(x, syn::TraitItem::Fn(f) if f.sig.ident == n));
        if off_in_rattle(&tr.attrs) || !["r2r_as_ref", "r2r_as_mut", "r2r_into_iter"].iter().all(|n| has(n)) || has("r2r_from_fn") {
            return None;
        }
        let ty = tr
            .items
            .iter()
            .find_map(|x| if let syn::TraitItem::Type(t) = x { (t.generics.params.len() == 1 && t.ident != "R2rIter").then(|| t.ident.to_string()) } else { None })?;
        Some((tr.ident.to_string(), ty))
    });
    for (of, ty) in families {
        let mut arrays = (0, 0);
        for t in texts {
            if let Ok(t) = t.parse() {
                each_value(t, &ty, &mut |_, _, v| {
                    arrays.0 += 1;
                    arrays.1 += usize::from(array(v).is_some());
                });
            }
        }
        if arrays.0 == 0 || arrays.0 != arrays.1 {
            continue;
        }
        let wrappers: Vec<String> = items
            .iter()
            .filter_map(|i| {
                let syn::Item::Struct(st) = i else { return None };
                let ps: Vec<String> = st.generics.type_params().map(|p| p.ident.to_string()).collect();
                let ([t, u], syn::Fields::Unnamed(f)) = (&ps[..], &st.fields) else { return None };
                let clear = st.attrs.iter().any(|a| flat(a) == "#[repr(transparent)]");
                (clear && st.generics.params.len() == 2 && f.unnamed.len() == 1 && flat(&f.unnamed[0].ty) == format!("{u}::{ty}<{t}>")).then(|| st.ident.to_string())
            })
            .collect();
        if let [wrapper] = &wrappers[..] {
            return Some(Sized_ { of, ty, wrapper: wrapper.clone() });
        }
    }
    None
}

/// `type ArrayType<T> = <değer>;` yazan her yer; makroların gövdesinde de. (`;`'ün sonu, `T`, değer)
fn each_value(tokens: proc_macro2::TokenStream, ty: &str, found: &mut dyn FnMut(usize, &str, &[proc_macro2::TokenTree])) {
    use proc_macro2::TokenTree;
    let t: Vec<TokenTree> = tokens.into_iter().collect();
    let is = |i: usize, s: &str| t.get(i).is_some_and(|x| x.to_string() == s);
    for (i, x) in t.iter().enumerate() {
        if let TokenTree::Group(g) = x {
            each_value(g.stream(), ty, found);
        }
        if is(i, "type")
            && is(i + 1, ty)
            && is(i + 2, "<")
            && is(i + 4, ">")
            && is(i + 5, "=")
            && let Some(end) = (i + 6..t.len()).find(|j| is(*j, ";"))
        {
            found(t[end].span().byte_range().end, &t[i + 3].to_string(), &t[i + 6..end]);
        }
    }
}

/// `[T; N]`'in `N`'inin yeri.
fn array(v: &[proc_macro2::TokenTree]) -> Option<std::ops::Range<usize>> {
    let [proc_macro2::TokenTree::Group(g)] = v else { return None };
    if g.delimiter() != proc_macro2::Delimiter::Bracket {
        return None;
    }
    let inner: Vec<_> = g.stream().into_iter().collect();
    let at = inner.iter().position(|x| x.to_string() == ";")?;
    Some(inner.get(at + 1)?.span().byte_range().start..inner.last()?.span().byte_range().end)
}

fn declared(text: &str, s: &Sized_, out: &mut Vec<Edit>) {
    let Ok(ast) = syn::parse_file(text) else { return };
    let mut items = vec![];
    items_deep(&ast.items, &mut items);
    for i in items {
        let syn::Item::Trait(tr) = i else { continue };
        if tr.ident != s.of || off_in_rattle(&tr.attrs) {
            continue;
        }
        let Some(last) = tr.items.last() else { continue };
        let at = last.span().byte_range().end;
        let a = &s.ty;
        let new: String = [
            "fn r2r_len() -> usize".to_string(),
            format!("fn r2r_of_ref<T>(part: &[T]) -> Option<&Self::{a}<T>>"),
            format!("fn r2r_of_mut<T>(part: &mut [T]) -> Option<&mut Self::{a}<T>>"),
            format!("fn r2r_flat<T>(all: &[Self::{a}<T>]) -> &[T]"),
            format!("fn r2r_flat_mut<T>(all: &mut [Self::{a}<T>]) -> &mut [T]"),
            format!("fn r2r_chunks<T>(all: &[T]) -> (&[Self::{a}<T>], &[T])"),
            format!("fn r2r_chunks_mut<T>(all: &mut [T]) -> (&mut [Self::{a}<T>], &mut [T])"),
            format!("fn r2r_from_fn<T, F: FnMut(usize) -> T>(f: F) -> Self::{a}<T>"),
        ]
        .iter()
        .map(|f| format!("\n    #[doc(hidden)]\n    {f};"))
        .collect();
        out.push((at..at, new));
    }
}

fn values(text: &str, tokens: proc_macro2::TokenStream, s: &Sized_, out: &mut Vec<Edit>) {
    each_value(tokens, &s.ty, &mut |at, p, v| {
        let Some(n) = array(v) else { return };
        let (n, a) = (&text[n], &text[v[0].span().byte_range()]);
        let new: String = [
            ("r2r_len() -> usize".to_string(), n.to_string()),
            (format!("r2r_of_ref<{p}>(part: &[{p}]) -> Option<&{a}>"), "part.as_array()".into()),
            (format!("r2r_of_mut<{p}>(part: &mut [{p}]) -> Option<&mut {a}>"), "part.as_mut_array()".into()),
            (format!("r2r_flat<{p}>(all: &[{a}]) -> &[{p}]"), "all.as_flattened()".into()),
            (format!("r2r_flat_mut<{p}>(all: &mut [{a}]) -> &mut [{p}]"), "all.as_flattened_mut()".into()),
            (format!("r2r_chunks<{p}>(all: &[{p}]) -> (&[{a}], &[{p}])"), format!("all.as_chunks::<{{ {n} }}>()")),
            (format!("r2r_chunks_mut<{p}>(all: &mut [{p}]) -> (&mut [{a}], &mut [{p}])"), format!("all.as_chunks_mut::<{{ {n} }}>()")),
            (format!("r2r_from_fn<{p}, F: FnMut(usize) -> {p}>(f: F) -> {a}"), "core::array::from_fn(f)".into()),
        ]
        .iter()
        .map(|(head, body)| format!("\n    {ON}\n    #[inline]\n    fn {head} {{\n        {body}\n    }}"))
        .collect();
        out.push((at..at, new));
    });
}

fn collect_aliases(text: &str, out: &mut Aliases) {
    let Ok(ast) = syn::parse_file(text) else { return };
    let mut items = vec![];
    items_deep(&ast.items, &mut items);
    for i in items {
        if let syn::Item::Type(t) = i {
            out.insert(t.ident.to_string(), (t.generics.type_params().map(|p| p.ident.to_string()).collect(), plain(&t.ty)));
        }
    }
}

/// Tipin boşluksuz, ömürsüz yazısı.
fn plain(t: &impl quote::ToTokens) -> String {
    let mut s = String::new();
    let written = toks(t);
    let mut skip = false;
    for w in written.split(' ') {
        // `'a` ve ardındaki `,`
        if w.starts_with('\'') {
            skip = true;
            continue;
        }
        if !(skip && w == ",") {
            if w == "mut" || w == "dyn" || w == "impl" {
                s.push_str(w);
                s.push(' ');
            } else {
                s.push_str(w);
            }
        }
        skip = false;
    }
    s
}

/// `plain`, tip adları açılmış ve `Self` yerine tipin kendisi ile.
fn shape(t: &syn::Type, own: &str, aliases: &Aliases) -> String {
    if let syn::Type::Path(p) = t
        && let Some(last) = p.path.segments.last()
        && let Some((params, body)) = aliases.get(&last.ident.to_string())
        && let syn::PathArguments::AngleBracketed(a) = &last.arguments
    {
        let given: Vec<String> = a.args.iter().filter(|a| matches!(a, syn::GenericArgument::Type(_))).map(plain).collect();
        if given.len() == params.len()
            && let Ok(ts) = body.parse::<proc_macro2::TokenStream>()
        {
            fn put(ts: proc_macro2::TokenStream, map: &HashMap<&str, &str>) -> proc_macro2::TokenStream {
                ts.into_iter()
                    .flat_map(|x| match x {
                        proc_macro2::TokenTree::Group(g) => {
                            let g = proc_macro2::Group::new(g.delimiter(), put(g.stream(), map));
                            proc_macro2::TokenStream::from(proc_macro2::TokenTree::Group(g))
                        }
                        proc_macro2::TokenTree::Ident(i) if map.contains_key(i.to_string().as_str()) => map[i.to_string().as_str()].parse().unwrap_or_default(),
                        x => x.into(),
                    })
                    .collect()
            }
            let map = params.iter().map(String::as_str).zip(given.iter().map(String::as_str)).collect();
            return plain(&put(ts, &map));
        }
    }
    let s = plain(t);
    // `Self::Out` kalır.
    let mut out = String::new();
    let mut rest = &s[..];
    while let Some(i) = rest.find("Self") {
        let after = &rest[i + 4..];
        out.push_str(&rest[..i]);
        out.push_str(if after.starts_with("::") { "Self" } else { own });
        rest = after;
    }
    out + rest
}

/// Saran tipin (`Array<T, U>`) kendi yazısı: (`T`, `U`, tamamı).
struct Own {
    t: String,
    u: String,
    whole: String,
    /// `&` ya da `&mut ` ile tutulan (`impl TryFrom<..> for &'a Array<T, U>`).
    held: &'static str,
}

fn own(ty: &syn::Type, s: &Sized_) -> Option<Own> {
    let (ty, held) = match ty {
        syn::Type::Reference(r) => (&*r.elem, if r.mutability.is_some() { "&mut " } else { "&" }),
        t => (t, ""),
    };
    let syn::Type::Path(p) = ty else { return None };
    let last = p.path.segments.last().filter(|x| x.ident == s.wrapper)?;
    let syn::PathArguments::AngleBracketed(a) = &last.arguments else { return None };
    let [t, u] = &a.args.iter().map(plain).collect::<Vec<_>>()[..] else { return None };
    Some(Own { t: t.clone(), u: u.clone(), whole: format!("{}<{t},{u}>", s.wrapper), held })
}

fn each_fn(text: &str, s: &Sized_, mut f: impl FnMut(&syn::ItemImpl, &syn::ImplItemFn, &Own)) {
    let Ok(ast) = syn::parse_file(text) else { return };
    let mut items = vec![];
    items_deep(&ast.items, &mut items);
    for i in items {
        let syn::Item::Impl(im) = i else { continue };
        let Some(o) = own(&im.self_ty, s).filter(|_| !off_in_rattle(&im.attrs)) else { continue };
        for x in &im.items {
            if let syn::ImplItem::Fn(g) = x
                && !off_in_rattle(&g.attrs)
            {
                f(im, g, &o);
            }
        }
    }
}

/// İşlevin girdileri ve çıktısı, tek satırda.
fn signature(f: &syn::ImplItemFn, o: &Own, aliases: &Aliases) -> String {
    let ins: Vec<String> = f
        .sig
        .inputs
        .iter()
        .map(|a| match a {
            syn::FnArg::Receiver(r) => match (&r.reference, r.mutability) {
                (Some(_), Some(_)) => "&mut self".into(),
                (Some(_), None) => "&self".into(),
                _ => "self".into(),
            },
            syn::FnArg::Typed(t) => shape(&t.ty, &o.whole, aliases),
        })
        .collect();
    let out = if let syn::ReturnType::Type(_, t) = &f.sig.output { shape(t, &o.whole, aliases) } else { String::new() };
    format!("{}->{out}", ins.join(","))
}

fn role(f: &syn::ImplItemFn, o: &Own, s: &Sized_, aliases: &Aliases) -> Option<&'static str> {
    let body = toks(&f.block);
    let (t, u, w, a) = (&o.t, &o.u, &o.whole, format!("{}::{}<{}>", o.u, s.ty, o.t));
    let wr = &s.wrapper;
    let sig = signature(f, o, aliases);
    // Bu ikisini imza tek başına belirlemez (sıra), adları da aranır.
    if f.sig.ident == "from_fn" && sig == format!("impl FnMut(usize)->{t}->{w}") {
        return Some("from_fn");
    }
    if f.sig.ident == "try_from_fn"
        && let Some(e) = sig.strip_prefix(&format!("impl FnMut(usize)->Result<{t},")).and_then(|r| r.split_once(">->Result<")).map(|x| x.0)
        && sig.ends_with(&format!("->Result<{w},{e}>"))
    {
        return Some("try_from_fn");
    }
    if !body.contains("unsafe") || f.sig.unsafety.is_some() {
        return None;
    }
    let measured = body.contains(". len () ==");
    let table = [
        ("read", format!("&self->&[{t}]"), true),
        ("write", format!("&mut self->&mut [{t}]"), true),
        ("of_ref", format!("&[{t}]->Option<&{w}>"), measured),
        ("of_mut", format!("&mut [{t}]->Option<&mut {w}>"), measured),
        ("chunks", format!("&[{t}]->(&[{w}],&[{t}])"), true),
        ("chunks_mut", format!("&mut [{t}]->(&mut [{w}],&mut [{t}])"), true),
        ("flat", format!("&[{w}]->&[{t}]"), true),
        ("flat_mut", format!("&mut [{w}]->&mut [{t}]"), true),
        ("wrap", format!("&{a}->&{w}"), true),
        ("wrap_mut", format!("&mut {a}->&mut {w}"), true),
        ("wrap_all", format!("&[{a}]->&[{w}]"), true),
        ("wrap_all_mut", format!("&mut [{a}]->&mut [{w}]"), true),
        ("open_all", format!("&[{w}]->&[{a}]"), true),
        ("open_all_mut", format!("&mut [{w}]->&mut [{a}]"), true),
        ("uninit", format!("->{wr}<MaybeUninit<{t}>,{u}>"), true),
        // `impl Array<MaybeUninit<T>, U>`'nun içinde.
        ("uninit", format!("->{w}"), t.starts_with("MaybeUninit<")),
    ];
    if let Some((r, ..)) = table.iter().find(|(_, x, ok)| *ok && *x == sig) {
        return Some(r);
    }
    // `N` ile bölme ve ekleme: `Sum<U, N>`, `Diff<U, N>`.
    let n = f.sig.generics.type_params().next()?.ident.to_string();
    let part = format!("{wr}<{t},{n}>");
    let table = [
        ("concat", format!("self,{part}->{wr}<{t},Sum<{u},{n}>>")),
        ("split", format!("self->({part},{wr}<{t},Diff<{u},{n}>>)")),
        ("split_ref", format!("&self->(&{part},&{wr}<{t},Diff<{u},{n}>>)")),
        ("split_mut", format!("&mut self->(&mut {part},&mut {wr}<{t},Diff<{u},{n}>>)")),
    ];
    table.iter().find(|(_, x)| *x == sig).map(|x| x.0)
}

/// Gövdenin ilk satırı denetimse (`assert!(..)`) durur.
fn check(text: &str, b: &syn::Block) -> String {
    match b.stmts.first() {
        Some(syn::Stmt::Macro(m)) if m.mac.path.is_ident("assert") => format!("{}\n        ", &text[m.span().byte_range()]),
        _ => String::new(),
    }
}

fn bodies(text: &str, s: &Sized_, aliases: &Aliases, roles: &Roles, out: &mut Vec<Edit>, n: &mut usize, closes: &mut bool) {
    let wr = &s.wrapper;
    let name = |r: &str| roles.get(r).cloned();
    each_fn(text, s, |im, f, o| {
        let (t, u, w, a) = (&o.t, &o.u, &o.whole, format!("{}::{}<{}>", o.u, s.ty, o.t));
        let arg = |i: usize| {
            f.sig
                .inputs
                .iter()
                .nth(i)
                .and_then(|a| if let syn::FnArg::Typed(p) = a { if let syn::Pat::Ident(i) = &*p.pat { Some(i.ident.to_string()) } else { None } } else { None })
        };
        let r = if im.trait_.is_none() { role(f, o, s, aliases) } else { None };
        let x = || arg(0);
        // `scripts/sarma-kaniti.py` işlevi bu satırdan tanır; doldurulmayan değişken kanıta saran tipin yerleşimini verir.
        let empty = format!("// sarma: {}\n        let _r2r_empty: [{w}; 0];\n        ", r.unwrap_or_default());
        let made = |f: &str| name("from_fn").map(|n| format!("{wr}::{n}({f})"));
        let new: Option<String> = (|| {
            Some(match r? {
                "read" => format!("{u}::r2r_as_ref(&self.0)"),
                "write" => format!("{u}::r2r_as_mut(&mut self.0)"),
                k @ ("of_ref" | "of_mut") => {
                    let wrap = name(if k == "of_ref" { "wrap" } else { "wrap_mut" })?;
                    format!("match {u}::r2r_{k}({}) {{\n            Some(all) => Some(Self::{wrap}(all)),\n            None => None,\n        }}", x()?)
                }
                k @ ("chunks" | "chunks_mut") => {
                    let wrap = name(if k == "chunks" { "wrap_all" } else { "wrap_all_mut" })?;
                    format!("{}let (whole, rest) = {u}::r2r_{k}({});\n        (Self::{wrap}(whole), rest)", check(text, &f.block), x()?)
                }
                k @ ("flat" | "flat_mut") => format!("{u}::r2r_{k}(Self::{}({}))", name(if k == "flat" { "open_all" } else { "open_all_mut" })?, x()?),
                "wrap" => format!("{empty}unsafe {{ &*({} as *const {a} as *const {w}) }}", x()?),
                "wrap_mut" => format!("{empty}unsafe {{ &mut *({} as *mut {a} as *mut {w}) }}", x()?),
                k @ ("wrap_all" | "open_all") => {
                    let x = x()?;
                    let to = if k == "wrap_all" { w.clone() } else { a.clone() };
                    format!("{empty}let len = {x}.len();\n        let start = {x}.as_ptr();\n        unsafe {{ core::slice::from_raw_parts(start as *const {to}, len) }}")
                }
                k @ ("wrap_all_mut" | "open_all_mut") => {
                    let x = x()?;
                    let (to, also) = if k == "wrap_all_mut" { (w.clone(), String::new()) } else { (a.clone(), format!("let _r2r_empty_part: [{a}; 0];\n        ")) };
                    format!(
                        "{empty}{also}let len = {x}.len();\n        let start = {x}.as_mut_ptr();\n        unsafe {{ core::slice::from_raw_parts_mut(start as *mut {to}, len) }}"
                    )
                }
                "from_fn" => format!("{wr}({u}::r2r_from_fn({}))", x()?),
                "try_from_fn" => format!(
                    "let mut f = {};\n        let mut failed = None;\n        let made = {u}::r2r_from_fn(|i| {{\n            if failed.is_some() {{\n                return None;\n            }}\n            match f(i) {{\n                Ok(item) => Some(item),\n                Err(e) => {{\n                    failed = Some(e);\n                    None\n                }}\n            }}\n        }});\n        match failed {{\n            Some(e) => Err(e),\n            None => {{\n                let mut made = {u}::r2r_into_iter(made);\n                Ok({})\n            }}\n        }}",
                    x()?,
                    made("|_| made.next().unwrap().unwrap()")?
                ),
                "uninit" => made("|_| MaybeUninit::uninit()")?,
                "concat" => format!("let mut items = self.into_iter().chain({});\n        {}", arg(1)?, made("|_| items.next().unwrap()")?),
                "split" => {
                    let one = made("|_| items.next().unwrap()")?;
                    format!("let mut items = self.into_iter();\n        let head = {one};\n        let tail = {one};\n        (head, tail)")
                }
                k @ ("split_ref" | "split_mut") => {
                    let (read, of, at) = if k == "split_ref" { ("read", "of_ref", "split_at") } else { ("write", "of_mut", "split_at_mut") };
                    let (read, of, n) = (name(read)?, name(of)?, &f.sig.generics.type_params().next()?.ident);
                    format!("let (head, tail) = self.{read}().{at}({n}::r2r_len());\n        ({wr}::{of}(head).unwrap(), {wr}::{of}(tail).unwrap())")
                }
                _ => return None,
            })
        })();
        let new = new.or_else(|| in_trait(im, f, o, s, aliases, &name));
        let on = im.attrs.iter().chain(&f.attrs).any(|a| flat(a) == ON.replace(' ', ""));
        let whole = start_of(&f.attrs, f.span())..f.span().byte_range().end;
        let mut mine: Vec<Edit> = vec![];
        if let Some(new) = new {
            *n += 1;
            mine.push((f.block.span().byte_range(), format!("{{\n        {new}\n    }}")));
            // Trait işlevi çağıran gövde `const` olamaz.
            if let Some(c) = f.sig.constness
                && !r.is_some_and(|r| r.starts_with("wrap") || r.starts_with("open"))
            {
                mine.push((c.span().byte_range().start..next(f), String::new()));
            }
            for a in &f.sig.inputs {
                if let syn::FnArg::Typed(p) = a
                    && let syn::Pat::Ident(i) = &*p.pat
                    && let Some(m) = i.mutability
                {
                    mine.push((m.span().byte_range().start..i.ident.span().byte_range().start, String::new()));
                }
            }
        } else if f.sig.unsafety.is_some() && signature(f, o, aliases) == format!("self->{wr}<{},{u}>", t.trim_start_matches("MaybeUninit<").trim_end_matches('>')) {
            // `unsafe fn assume_init(self)`: sözleşmesi yok, kanıtlı derlemede bulunmaz.
            *closes = true;
            *n += 1;
            out.push((whole.start..whole.start, format!("#[cfg(not(all(feature = \"rattle\", feature = \"{}\")))]\n    ", crate::soyut::PROOF_FEATURE)));
            return;
        } else {
            through(text, &f.block, u, roles, &mut mine);
        }
        if mine.is_empty() {
        } else if on {
            out.extend(mine);
        } else {
            twin(text, &f.attrs, f.span(), within(text, whole, mine), out);
        }
    });
}

/// `const`'tan sonraki sözcüğün başı.
fn next(f: &syn::ImplItemFn) -> usize {
    f.sig.unsafety.map_or(f.sig.fn_token.span().byte_range().start, |u| u.span().byte_range().start)
}

/// `U::r2r_as_ref(&x.0)` yerine `x.as_slice()`: çağıranın `T: PartialEq` gibi sınırları varken yalnız böyle kanıtlanıyor.
fn through(text: &str, b: &syn::Block, u: &str, roles: &Roles, out: &mut Vec<Edit>) {
    struct V<'a>(&'a str, &'a str, &'a Roles, &'a mut Vec<Edit>);
    impl<'ast> syn::visit::Visit<'ast> for V<'_> {
        fn visit_expr_call(&mut self, c: &'ast syn::ExprCall) {
            let path = flat(&c.func);
            for (k, r) in [("ref", "read"), ("mut", "write")] {
                if path == format!("{}::r2r_as_{k}", self.1)
                    && let Some(name) = self.2.get(r)
                    && let Some(syn::Expr::Reference(x)) = c.args.first()
                    && let syn::Expr::Field(f) = &*x.expr
                {
                    self.3.push((c.span().byte_range(), format!("{}.{name}()", &self.0[f.base.span().byte_range()])));
                    return;
                }
            }
            syn::visit::visit_expr_call(self, c);
        }
    }
    syn::visit::Visit::visit_block(&mut V(text, u, roles, out), b);
}

/// Trait impl'lerindeki gövdeler: `TryFrom<&[T]>`, düzleme ve bölme.
fn in_trait(im: &syn::ItemImpl, f: &syn::ImplItemFn, o: &Own, s: &Sized_, aliases: &Aliases, name: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    let (_, tr, _) = im.trait_.as_ref()?;
    if !toks(&f.block).contains("unsafe") || f.sig.unsafety.is_some() {
        return None;
    }
    let (tr, wr, from_fn) = (plain(tr), &s.wrapper, name("from_fn")?);
    let (t, sig) = (&o.t, signature(f, o, aliases));
    // Uzunluğu yanlış dilimin hatasını eski gövdenin ilk satırı veriyor.
    for (held, of) in [("&", "of_ref"), ("&mut ", "of_mut")] {
        if o.held == held && tr == format!("TryFrom<{held}[{t}]>") {
            let [first, _] = &f.block.stmts[..] else { return None };
            let syn::FnArg::Typed(x) = f.sig.inputs.first()? else { return None };
            return (toks(first).ends_with("? ;"))
                .then(|| format!("{}\n        Ok({wr}::{}({}).unwrap())", toks(first).replace(" ? ;", "?;"), name(of).unwrap_or_default(), toks(&x.pat)))
                .filter(|_| name(of).is_some());
        }
    }
    let assoc = |n: &str| im.items.iter().find_map(|x| if let syn::ImplItem::Type(t) = x { (t.ident == n).then_some(&t.ty) } else { None });
    let (_, out) = sig.split_once("->")?;
    let out = out.strip_prefix(&format!("{wr}<"))?.strip_suffix('>')?;
    if !sig.starts_with("self->") {
        return None;
    }
    // `Array<Array<T, M>, N>` → `Array<T, ..>`
    if o.held.is_empty()
        && let Some(inner) = t.strip_prefix(&format!("{wr}<"))
        && let Some((item, _)) = inner.split_once(',')
        && out.starts_with(&format!("{item},"))
    {
        return Some(format!(
            "let mut rows = self.into_iter();\n        let mut row: Option<<{t} as IntoIterator>::IntoIter> = None;\n        {wr}::{from_fn}(|_| loop {{\n            if let Some(items) = &mut row {{\n                if let Some(item) = items.next() {{\n                    return item;\n                }}\n            }}\n            match rows.next() {{\n                Some(items) => row = Some(items.into_iter()),\n                None => panic!(\"too few items\"),\n            }}\n        }})"
        ));
    }
    // `Array<T, N>` → `Array<Array<T, ..>, M>`, sahipli ya da ödünç.
    let (part, _) = out.split_once(',')?;
    let part = assoc(part.strip_prefix("Self::")?)?;
    own(part, s).filter(|q| q.t == *t && q.held == o.held)?;
    match o.held {
        "" => Some(format!("let mut items = self.into_iter();\n        {wr}::{from_fn}(|_| {wr}::{from_fn}(|_| items.next().unwrap()))")),
        "&" => {
            let (read, of) = (name("read")?, name("of_ref")?);
            let last = if let syn::Type::Reference(r) = part { &*r.elem } else { return None };
            let syn::Type::Path(p) = last else { return None };
            let syn::PathArguments::AngleBracketed(a) = &p.path.segments.last()?.arguments else { return None };
            let size = toks(a.args.last()?);
            Some(format!(
                "let mut rest = self.{read}();\n        {wr}::{from_fn}(|_| {{\n            let (part, more) = rest.split_at(<{size}>::r2r_len());\n            rest = more;\n            {wr}::{of}(part).unwrap()\n        }})"
            ))
        }
        _ => None,
    }
}

/// `unsafe impl<T, U: ArraySize> Send for Array<T, U> where T: Send {}`: Rattle'da alanın kendisi de `Send` olmalı.
fn markers(text: &str, s: &Sized_, out: &mut Vec<Edit>) {
    let Ok(ast) = syn::parse_file(text) else { return };
    let mut items = vec![];
    items_deep(&ast.items, &mut items);
    for i in items {
        let syn::Item::Impl(im) = i else { continue };
        let Some((_, tr, _)) = &im.trait_ else { continue };
        let tr = toks(tr);
        let Some(o) = own(&im.self_ty, s).filter(|o| o.held.is_empty()) else { continue };
        if im.unsafety.is_none() || !["Send", "Sync"].contains(&tr.as_str()) || off_in_rattle(&im.attrs) || flat(&im.generics).contains("r2r") {
            continue;
        }
        let field = format!("{}::{}<{}>: {tr}", o.u, s.ty, o.t);
        let brace = im.brace_token.span.open().byte_range().start;
        let given = match &im.generics.where_clause {
            Some(w) if w.predicates.trailing_punct() => format!("{field} "),
            Some(_) => format!(", {field} "),
            None => format!("where {field} "),
        };
        let end = im.generics.where_clause.as_ref().map_or(brace, |w| w.span().byte_range().end);
        let whole = start_of(&im.attrs, im.span())..im.span().byte_range().end;
        if im.attrs.iter().any(|a| flat(a) == ON.replace(' ', "")) {
            continue;
        }
        twin(text, &im.attrs, im.span(), within(text, whole, vec![(end..brace, given)]), out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ARRAY: &str = "#[repr(transparent)]
pub struct Array<T, U: Size>(pub U::Arr<T>);
type Split<'a, T, U, N> = (&'a Array<T, N>, &'a Array<T, Diff<U, N>>);
#[cfg(feature = \"rattle\")]
pub unsafe trait Size {
    type Arr<T>;
    type R2rIter<T>: Iterator<Item = T>;
    fn r2r_into_iter<T>(all: Self::Arr<T>) -> Self::R2rIter<T>;
    fn r2r_as_ref<T>(all: &Self::Arr<T>) -> &[T];
    fn r2r_as_mut<T>(all: &mut Self::Arr<T>) -> &mut [T];
}
macro_rules! sizes { ($($n:expr => $t:ident),*) => { $(unsafe impl Size for $t { type Arr<X> = [X; $n]; })* } }
impl<T, U> Array<T, U> where U: Size {
    /// Dilim.
    pub const fn as_slice(&self) -> &[T] { unsafe { slice::from_raw_parts(self.as_ptr(), U::USIZE) } }
    pub fn part(s: &[T]) -> Option<&Self> { if s.len() == U::to_usize() { unsafe { Some(&*s.as_ptr().cast()) } } else { None } }
    pub fn head(s: &[T]) -> Option<&Self> { if s.len() >= U::to_usize() { unsafe { Some(&*s.as_ptr().cast()) } } else { None } }
    pub const fn wrap(a: &U::Arr<T>) -> &Self { unsafe { &*(a as *const U::Arr<T>).cast() } }
    pub fn halves<N: Size>(&self) -> Split<'_, T, U, N> where U: Sub<N> { unsafe { todo(self) } }
    pub fn from_fn(mut f: impl FnMut(usize) -> T) -> Self { Self::try_from_fn(|n| Ok(f(n))) }
    pub fn other(&self) -> usize { unsafe { raw(self) } }
}
unsafe impl<T, U: Size> Send for Array<T, U> where T: Send {}
impl<T: PartialEq, U: Size> PartialEq for Array<T, U> {
    #[cfg(feature = \"rattle\")]
    fn eq(&self, o: &Self) -> bool { U::r2r_as_ref(&self.0) == U::r2r_as_ref(&o.0) }
}
";

    fn all(t: &str) -> Option<String> {
        let s = found(&[t])?;
        let (texts, ..) = port(&vec![("lib.rs".into(), t.to_string())], &s)?;
        syn::parse_file(&texts[0].1).unwrap_or_else(|e| panic!("{e}\n{}", texts[0].1));
        Some(texts[0].1.clone())
    }

    #[test]
    fn bodies_that_trust_the_layout_go_through_the_trait() {
        let t = all(ARRAY).unwrap();
        for part in [
            "fn r2r_of_ref<T>(part: &[T]) -> Option<&Self::Arr<T>>;",
            "fn r2r_chunks<X>(all: &[X]) -> (&[[X; $n]], &[X]) {\n        all.as_chunks::<{ $n }>()",
            "pub fn as_slice(&self) -> &[T] {\n        U::r2r_as_ref(&self.0)\n    }",
            "match U::r2r_of_ref(s) {\n            Some(all) => Some(Self::wrap(all)),",
            "pub const fn wrap(a: &U::Arr<T>) -> &Self {\n        // sarma: wrap\n        let _r2r_empty: [Array<T,U>; 0];",
            "self.as_slice().split_at(N::r2r_len());\n        (Array::part(head).unwrap(), Array::part(tail).unwrap())",
            "pub fn from_fn(f: impl FnMut(usize) -> T) -> Self {\n        Array(U::r2r_from_fn(f))",
            "for Array<T, U> where T: Send, U::Arr<T>: Send {}",
            "{ self.as_slice() == o.as_slice() }",
        ] {
            assert!(t.contains(part), "{part}\n---\n{t}");
        }
    }

    #[test]
    fn rust_keeps_every_body_and_an_unknown_one_stays() {
        let t = all(ARRAY).unwrap();
        for line in ARRAY.lines().filter(|l| l.contains("unsafe {") && l.contains("fn ")) {
            assert!(t.contains(line.trim()), "{line}\n---\n{t}");
        }
        // Uzunluğu denetlemeyen ve imzası tanınmayan işlevin ikizi yok.
        assert_eq!((t.matches("fn head(").count(), t.matches("fn other(").count()), (1, 1), "{t}");
    }

    #[test]
    fn it_runs_once_and_only_on_arrays() {
        assert!(all(&all(ARRAY).unwrap()).is_none());
        assert!(all(&ARRAY.replace("= [X; $n]", "= Vec<X>")).is_none());
        assert!(all(&ARRAY.replace("#[repr(transparent)]\n", "")).is_none());
    }
}
