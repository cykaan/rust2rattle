//! Boyutsuz karşı tarafla karşılaştırma: `impl PartialEq<[u8]> for Bytes`, `impl PartialEq<str> for HeaderValue`.
//! Rattle'da `[T]` ve `str` tip parametresi olamaz. Karşılaştırmanın gövdesi tipin kendi yöntemine taşınır
//! (`r2r_eq_str`), trait impl'i Rust'ta aynen kalır. Rattle'da:
//! - `&str` için impl yazılır (`deger == "x"` çalışır); crate'in genel `impl<T: ?Sized> PartialEq<&T> for B where
//!   B: PartialEq<T>` impl'i Rattle'da boyutsuz `T`'yi kapsamadığı için her somut tip için ayrı yazılır,
//! - crate'in içindeki `*self == other[..]` o yöntemi çağırır (tipi rustc söyler).

use crate::dilim::{Texts, items_deep, write_all};
use crate::sargi::{At, Fix, close_tests, follow, read_error, start_of};
use crate::soyut::{Edit, apply, each_crate, toks};
use std::collections::{BTreeSet, HashSet};
use std::path::Path;
use syn::spanned::Spanned;
use syn::visit::{self, Visit};

const ON: &str = "#[cfg(feature = \"rattle\")]";
const OFF: &str = "#[cfg(not(feature = \"rattle\"))] // rattle-tr: Rattle boyutsuz tipi bu trait'in argümanı olarak almıyor";

pub(crate) fn run(root: &Path) -> Vec<String> {
    each_crate(root, compare)
}

/// Bir `impl PartialEq<U> for B`.
struct Cmp<'a> {
    item: &'a syn::ItemImpl,
    /// `B`, `PartialEq`, `U` (belirteç metni; `Self` → `B`).
    ty: String,
    tr: String,
    rhs: String,
}

fn read(i: &syn::ItemImpl) -> Option<Cmp<'_>> {
    let (_, path, _) = i.trait_.as_ref()?;
    let s = path.segments.last()?;
    if s.ident != "PartialEq" && s.ident != "PartialOrd" {
        return None;
    }
    let ty = toks(&i.self_ty);
    let rhs = match &s.arguments {
        syn::PathArguments::AngleBracketed(a) => toks(a.args.first()?),
        _ => ty.clone(),
    };
    let rhs = if rhs == "Self" { ty.clone() } else { rhs };
    Some(Cmp { item: i, ty, tr: s.ident.to_string(), rhs })
}

/// `[u8]` → `slice`, `str` → `str`; başkası boyutlu.
fn kind(rhs: &str) -> Option<&'static str> {
    if rhs == "str" {
        Some("str")
    } else if rhs.starts_with('[') && syn::parse_str::<syn::TypeSlice>(rhs).is_ok() {
        Some("slice")
    } else {
        None
    }
}

fn method(tr: &str, kind: &str) -> String {
    format!("r2r_{}_{kind}", if tr == "PartialEq" { "eq" } else { "cmp" })
}

/// `impl<'a, T: ?Sized> PartialEq<&'a T> for B where B: PartialEq<T>` mi.
fn over_refs(c: &Cmp) -> bool {
    c.item.generics.type_params().any(|p| {
        let bare = c.rhs.trim_start_matches('&').trim_start();
        let bare = if bare.starts_with('\'') { bare.split_once(' ').map_or("", |x| x.1) } else { bare };
        c.rhs.starts_with('&') && p.ident == bare && toks(&c.item.generics).contains("? Sized")
    })
}

fn is_ref_to(rhs: &str, to: &str) -> bool {
    let Some(b) = rhs.strip_prefix('&') else { return false };
    let b = b.trim_start();
    let b = if b.starts_with('\'') { b.split_once(' ').map_or("", |x| x.1) } else { b };
    b == to
}

fn compare(before: &Texts, li: usize, attempt: &dyn Fn(&Texts) -> bool) -> Option<Result<String, &'static str>> {
    let dir = before[li].0.parent()?.parent()?.to_path_buf();
    let asts: Vec<Option<syn::File>> = before.iter().map(|(_, t)| syn::parse_file(t).ok()).collect();
    let mut all: Vec<(usize, Cmp)> = vec![];
    for (k, a) in asts.iter().enumerate() {
        let Some(a) = a else { continue };
        let mut items = vec![];
        items_deep(&a.items, &mut items);
        all.extend(
            items.into_iter().filter_map(|i| if let syn::Item::Impl(i) = i { read(i) } else { None }).filter(|c| !crate::uyum::off_in_rattle(&c.item.attrs)).map(|c| (k, c)),
        );
    }
    let mut edits: Vec<Vec<Edit>> = before.iter().map(|_| vec![]).collect();
    let mut helpers: HashSet<(String, String)> = HashSet::new();
    let mut n = 0;
    for (k, c) in &all {
        let text = &before[*k].1;
        let Some(kind) = kind(&c.rhs) else { continue };
        // İki ayrı öğe tipi (`[u8]` ve `[char]`) aynı ada düşer: ilki alınır.
        let m = method(&c.tr, kind);
        let Some(f) = c.item.items.iter().find_map(|x| if let syn::ImplItem::Fn(f) = x { Some(f) } else { None }) else { continue };
        if c.item.items.len() != 1 || !helpers.insert((c.ty.clone(), m.clone())) {
            continue;
        }
        let at = start_of(&c.item.attrs, c.item.span());
        let end = c.item.span().byte_range().end;
        let sig = text[f.sig.span().byte_range()].replacen(&format!("fn {}", f.sig.ident), &format!("fn {m}"), 1);
        let body = &text[f.block.span().byte_range()];
        let (g, w) = (toks(&c.item.generics), toks(&c.item.generics.where_clause));
        let cfgs: String = c.item.attrs.iter().filter(|a| a.path().is_ident("cfg")).map(|a| toks(a) + "\n").collect();
        let mut new = format!(
            "\n\n// rattle-tr: karşı tarafı boyutsuz karşılaştırmanın gövdesi; Rattle'da trait'le yazılamıyor (rust2rattle).\n{cfgs}#[allow(dead_code)]\nimpl{g} {} {w} {{\n    pub(crate) {sig} {body}\n}}",
            c.ty
        );
        // `&U` için impl: zaten açıkça yazılmışsa gerekmez.
        if !all.iter().any(|(_, o)| o.ty == c.ty && o.tr == c.tr && is_ref_to(&o.rhs, &c.rhs)) {
            let g2 = if g.is_empty() { "<'r2r>".to_string() } else { g.replacen('<', "<'r2r, ", 1) };
            let out = toks(&f.sig.output);
            new.push_str(&format!(
                "\n\n{ON}\n{cfgs}impl{g2} {} <&'r2r {}> for {} {w} {{\n    fn {}(&self, other: &&'r2r {}) {out} {{\n        self.{m}(*other)\n    }}\n}}",
                toks(&path_only(&c.item.trait_.as_ref().unwrap().1)),
                c.rhs,
                c.ty,
                f.sig.ident,
                c.rhs
            ));
        }
        edits[*k].push((at..at, format!("{OFF}\n")));
        edits[*k].push((end..end, new));
        n += 1;
    }
    if n == 0 {
        return None;
    }
    // Genel `&T` impl'i: boyutlu tipler için tek tek.
    for (k, c) in &all {
        if !over_refs(c) || !helpers.iter().any(|(t, m)| *t == c.ty && m.starts_with(if c.tr == "PartialEq" { "r2r_eq" } else { "r2r_cmp" })) {
            continue;
        }
        let Some(syn::ImplItem::Fn(f)) = c.item.items.first() else { continue };
        let mut new = String::new();
        let sized: BTreeSet<&str> = all
            .iter()
            .filter(|(_, o)| o.ty == c.ty && o.tr == c.tr && kind(&o.rhs).is_none() && !o.rhs.starts_with('&') && o.item.generics.params.is_empty())
            .map(|(_, o)| o.rhs.as_str())
            .collect();
        for r in sized {
            new.push_str(&format!(
                "\n\n{ON}\nimpl<'r2r> {} <&'r2r {r}> for {} {{\n    fn {}(&self, other: &&'r2r {r}) {} {{\n        {}::{}(self, *other)\n    }}\n}}",
                toks(&path_only(&c.item.trait_.as_ref().unwrap().1)),
                c.ty,
                f.sig.ident,
                toks(&f.sig.output),
                toks(&path_only(&c.item.trait_.as_ref().unwrap().1)),
                f.sig.ident,
            ));
        }
        let at = start_of(&c.item.attrs, c.item.span());
        let end = c.item.span().byte_range().end;
        edits[*k].push((at..at, format!("{OFF}\n")));
        edits[*k].push((end..end, new));
    }
    let texts: Texts = before.iter().zip(edits).map(|((f, t), e)| (f.clone(), apply(t, e))).collect();
    let toml = dir.join("Cargo.toml");
    crate::kapat::ensure_rattle_feature(&toml);
    crate::sistem::ensure_check_cfg(&toml);
    write_all(&texts);
    let used = follow(&dir, &|m| to_method(&dir, m, &helpers));
    let closed = close_tests(&dir);
    let done: Texts = texts.iter().map(|(f, _)| (f.clone(), std::fs::read_to_string(f).unwrap_or_default())).collect();
    if !attempt(&done) {
        crate::sargi::trace("r2r_kiyas", &dir, &done);
        return Some(Err("boyutsuz karşı taraflı karşılaştırmalar yönteme taşınamadı"));
    }
    let tests = if closed > 0 { format!(", {closed} test Rattle'da kapalı") } else { String::new() };
    Some(Ok(format!("{n} boyutsuz karşı taraflı karşılaştırma (`PartialEq<str>`, `PartialEq<[T]>`) Rattle'da tipin yöntemiyle ve `&` ile ({used} kullanım yeri{tests})")))
}

/// Argümansız yol: `core::cmp::PartialEq<[u8]>` → `core::cmp::PartialEq`.
fn path_only(p: &syn::Path) -> syn::Path {
    let mut p = p.clone();
    if let Some(s) = p.segments.last_mut() {
        s.arguments = syn::PathArguments::None;
    }
    p
}

/// `can't compare `Bytes` with `[u8]``: `a == b` → `(a).r2r_eq_slice(&(b))`.
fn to_method(dir: &Path, m: &serde_json::Value, helpers: &HashSet<(String, String)>) -> Option<Fix> {
    if let Some(f) = in_assert(dir, m, helpers) {
        return Some(f);
    }
    let At { code, text, file, src, range, .. } = read_error(dir, m)?;
    if code != "E0277" {
        return None;
    }
    let (left, right, true) = sides(&text)? else { return None };
    let name = helper(helpers, &left, &right)?;
    struct V<'a>(&'a str, (usize, usize), &'a str, Option<((usize, usize), String)>);
    impl<'ast> Visit<'ast> for V<'_> {
        fn visit_expr_binary(&mut self, b: &'ast syn::ExprBinary) {
            let o = b.op.span().byte_range();
            if (o.start, o.end) == self.1 {
                let not = match b.op {
                    syn::BinOp::Eq(_) => "",
                    syn::BinOp::Ne(_) => "!",
                    _ => return,
                };
                let r = b.span().byte_range();
                let (l, x) = (&self.0[b.left.span().byte_range()], &self.0[b.right.span().byte_range()]);
                self.3 = Some(((r.start, r.end), format!("{not}({l}).{}(&({x}))", self.2)));
                return;
            }
            visit::visit_expr_binary(self, b);
        }
    }
    let ast = syn::parse_file(&src).ok()?;
    let mut v = V(&src, range, &name, None);
    v.visit_file(&ast);
    v.3.map(|(r, t)| (file, r, t))
}

/// `assert_eq!(&deger, "GET")` (`Method == str`) → `assert!((&deger).r2r_eq_str("GET"))`: iki dilde de aynı yöntem.
/// Çağrı bir test makrosunun gövdesinde de olabilir; yeri kaynaktaki yeridir.
fn in_assert(dir: &Path, m: &serde_json::Value, helpers: &HashSet<(String, String)>) -> Option<Fix> {
    let (left, right, first) = sides(m.get("message")?.as_str()?)?;
    let (ty, other) = if first { (left, right) } else { (right, left) };
    let name = helper(helpers, &ty, &other)?;
    let s = m.get("spans")?.as_array()?.iter().find(|s| s.get("is_primary") == Some(&serde_json::Value::Bool(true)))?;
    let e = s.get("expansion")?;
    let not = match e.get("macro_decl_name")?.as_str()? {
        "assert_eq!" => "",
        "assert_ne!" => "!",
        _ => return None,
    };
    let call = e.get("span")?;
    let file = crate::sargi::named(dir, call.get("file_name")?.as_str()?)?;
    let src = std::fs::read_to_string(&file).ok()?;
    let (a, b) = (call.get("byte_start")?.as_u64()? as usize, call.get("byte_end")?.as_u64()? as usize);
    let text = src.get(a..b)?;
    let mac: syn::Macro = syn::parse_str(text).ok()?;
    let args: Vec<syn::Expr> = mac.parse_body_with(syn::punctuated::Punctuated::<syn::Expr, syn::Token![,]>::parse_terminated).ok()?.into_iter().collect();
    if args.len() < 2 {
        return None;
    }
    let of = |k: usize| text.get(args[k].span().byte_range());
    let (x, y) = if first { (0, 1) } else { (1, 0) };
    // İki yan da başvuruysa karşılaştırılan içleridir; değilse boyutsuz yan `*alt` gibi bir yerdir.
    let amp = if matches!(args[x], syn::Expr::Reference(_)) { "" } else { "&" };
    let rest: String = (2..args.len()).filter_map(of).map(|t| format!(", {t}")).collect();
    let new = format!("assert!({not}({}).{name}({amp}{}){rest})", of(x)?, if amp.is_empty() { of(y)?.to_string() } else { format!("({})", of(y)?) });
    Some((file, (a, b), new))
}

/// `can't compare `A` with `B``: (`A`, `B`, boyutsuz olan `B` mi).
fn sides(text: &str) -> Option<(String, String, bool)> {
    let rest = text.strip_prefix("can't compare `")?;
    let (left, rest) = rest.split_once("` with `")?;
    let right = rest.split('`').next()?;
    match (kind(left), kind(right)) {
        (None, Some(_)) => Some((left.into(), right.into(), true)),
        (Some(_), None) => Some((left.into(), right.into(), false)),
        _ => None,
    }
}

/// `ty`'nin `other`'la karşılaştırma yöntemi, yazıldıysa.
fn helper(helpers: &HashSet<(String, String)>, ty: &str, other: &str) -> Option<String> {
    let name = method("PartialEq", kind(other)?);
    let base = ty.split('<').next()?.rsplit("::").next()?;
    helpers.iter().any(|(t, h)| *h == name && t.split(' ').next() == Some(base)).then_some(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hata_iletisi_okunur() {
        assert_eq!(sides("can't compare `a::B` with `str`"), Some(("a::B".into(), "str".into(), true)));
        assert_eq!(sides("can't compare `[u8]` with `B`"), Some(("[u8]".into(), "B".into(), false)));
        assert_eq!(sides("can't compare `A` with `B`"), None);
    }

    #[test]
    fn genel_referans_impli_taninir() {
        let f = |s: &str| {
            let i: syn::ItemImpl = syn::parse_str(s).unwrap();
            over_refs(&read(&i).unwrap())
        };
        assert!(f("impl<'a, T: ?Sized> PartialEq<&'a T> for B where B: PartialEq<T> { fn eq(&self, o: &&'a T) -> bool { true } }"));
        assert!(!f("impl<'a> PartialEq<&'a str> for B { fn eq(&self, o: &&'a str) -> bool { true } }"));
        assert!(is_ref_to("& 'a [u8]", "[u8]") && is_ref_to("& str", "str") && !is_ref_to("str", "str"));
    }
}
