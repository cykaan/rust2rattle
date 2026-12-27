//! İlk değersiz bayt tamponu, boyu tipte (block-buffer: `buffer: MaybeUninit<Array<u8, BS>>`). Yazıp okuyan gövdeler tamponun
//! başından sayılan ham işaretçiyle çalışır: `ptr::copy_nonoverlapping(src.as_ptr(), buf.as_mut_ptr().cast().add(pos), n)`.
//! Rattle'da tampon sıfırla başlar ve aynı işler dilimle yapılır (`buf[pos..][..n].copy_from_slice(&src[..])`). Bir baytın
//! yazılmış olup olmadığı dışarıdan görünmediği için sonuç aynıdır. Tanınmayan bir ham işlem kalırsa crate'e dokunulmaz.
//!
//! Aynı crate'in iki engeli daha burada kalkar, ikisi de `ArraySize`'ın tip alan ilişkili tipinden gelir:
//! - trait'in `fn m<N: BlockSizes>(buf: &Array<u8, N>)` yöntemleri: gövdeler sıradan ilişkili tipli bir ara trait'e geçer,
//!   her impl'inki ayrı adla (`m_0`, `m_1`). `aile`'deki `extensions` tek impl içindir, bu ilişkisiz işlevler ve çok impl için;
//! - `struct S<BS: BlockSizes> { b: Array<u8, BS> }`: `BlockSizes: ArraySize` olduğu yapıda açıkça da yazılır.
//!
//! Rust'ta hiçbir şey değişmez.

use crate::aile::{ON, renamed, twin, with_lifetime};
use crate::dilim::{Texts, items_deep};
use crate::sargi::start_of;
use crate::soyut::{Edit, apply, each_crate, toks};
use crate::uyum::off_in_rattle;
use std::collections::{HashMap, HashSet};
use syn::spanned::Spanned;
use syn::visit::Visit;

const SIZE: &str = "ArraySize";

pub(crate) fn run(root: &std::path::Path) -> Vec<String> {
    each_crate(root, |before: &Texts, _, attempt| {
        let texts = port(before)?;
        Some(if attempt(&texts) {
            Ok("boyu tipte duran ilk değersiz bayt tamponu Rattle'da sıfırla başlıyor, ham işaretçiler dilim oldu".into())
        } else {
            Err("ilk değersiz bayt tamponu dilime çevrilemedi")
        })
    })
}

fn last(p: &syn::Path) -> String {
    p.segments.last().map_or_else(String::new, |s| s.ident.to_string())
}

fn bound_names(b: &syn::punctuated::Punctuated<syn::TypeParamBound, syn::Token![+]>) -> Vec<String> {
    b.iter().filter_map(|b| if let syn::TypeParamBound::Trait(t) = b { Some(last(&t.path)) } else { None }).collect()
}

/// Crate'in tamamından toplananlar.
#[derive(Default)]
struct Seen {
    /// `ArraySize` ve crate'te onu üst trait edinenler.
    sizes: HashSet<String>,
    /// Yapı → alan adları.
    fields: HashMap<String, Vec<String>>,
    /// `type Block<N> = Array<u8, N>` (`MaybeUninit`'i soyulmuş).
    aliases: HashMap<String, (String, String)>,
    /// Ara trait'ten geçen yöntemler.
    via: HashSet<String>,
}

fn size_param<'a>(g: &'a syn::Generics, seen: &Seen) -> Option<&'a syn::TypeParam> {
    g.type_params().find(|t| bound_names(&t.bounds).iter().any(|b| seen.sizes.contains(b)))
}

fn port(before: &Texts) -> Option<Texts> {
    let all: String = before.iter().map(|(_, t)| t.as_str()).collect();
    if !all.contains("MaybeUninit<Array<u8,") || !all.contains("hybrid_array") {
        return None;
    }
    let files: Vec<Option<syn::File>> = before.iter().map(|(_, t)| syn::parse_file(t).ok()).collect();
    let mut seen = Seen { sizes: [SIZE.to_string()].into(), ..Seen::default() };
    let mut items = vec![];
    for (f, (_, t)) in files.iter().zip(before) {
        let mut own = vec![];
        if let Some(f) = f {
            items_deep(&f.items, &mut own);
        }
        items.extend(own.into_iter().map(|i| (i, t.as_str())));
    }
    for _ in 0..4 {
        for (i, _) in &items {
            if let syn::Item::Trait(t) = i
                && bound_names(&t.supertraits).iter().any(|b| seen.sizes.contains(b))
            {
                seen.sizes.insert(t.ident.to_string());
            }
        }
    }
    for (i, t) in &items {
        match i {
            syn::Item::Struct(s) => {
                seen.fields.insert(s.ident.to_string(), s.fields.iter().filter_map(|f| f.ident.as_ref().map(ToString::to_string)).collect());
            }
            syn::Item::Type(a) => {
                if let Some(p) = a.generics.type_params().next() {
                    let r = a.ty.span().byte_range();
                    let mut v = Bodies::new(t, &seen, None);
                    v.visit_type(&a.ty);
                    seen.aliases.insert(a.ident.to_string(), (p.ident.to_string(), crate::aile::within(t, r, v.edits)));
                }
            }
            _ => {}
        }
    }
    let mut whole: HashMap<usize, String> = HashMap::new();
    for (k, (i, t)) in items.iter().enumerate() {
        let syn::Item::Trait(tr) = i else { continue };
        let ims: Vec<(usize, &syn::ItemImpl, &str)> = items
            .iter()
            .enumerate()
            .filter_map(
                |(n, (i, t))| {
                    if let syn::Item::Impl(m) = i { m.trait_.as_ref().is_some_and(|(_, p, _)| tr.ident == last(p)).then_some((n, m, *t)) } else { None }
                },
            )
            .collect();
        if let Some(new) = through(k, tr, t, &ims, &mut seen) {
            whole.extend(new);
        }
    }
    let (mut texts, mut k, mut n) = (before.clone(), 0, 0);
    for ((_, text), f) in texts.iter_mut().zip(&files) {
        let Some(f) = f else { continue };
        let (mut own, mut edits) = (vec![], vec![]);
        items_deep(&f.items, &mut own);
        for i in own {
            if let Some(new) = whole.get(&k) {
                let (attrs, span) = match i {
                    syn::Item::Trait(t) => (&t.attrs, t.span()),
                    syn::Item::Impl(m) => (&m.attrs, m.span()),
                    _ => unreachable!("yalnız trait ve impl"),
                };
                twin(text, attrs, span, new.clone(), &mut edits);
                n += 1;
            } else {
                n += single(text, i, &seen, &mut edits)?;
            }
            k += 1;
        }
        *text = apply(text, edits);
    }
    (n > 0).then_some(texts)
}

/// Rattle'da kalan ham işlem.
fn is_raw(s: &str) -> bool {
    ["as_mut_ptr", "as_ptr", "MaybeUninit", "from_raw_parts", "copy_nonoverlapping", "assume_init", "unreachable_unchecked", "ptr :: ", "ptr::"].iter().any(|w| s.contains(w))
}

/// Tek öğenin Rattle ikizi. Ham işlem kalıyorsa `None`.
fn single(text: &str, i: &syn::Item, seen: &Seen, out: &mut Vec<Edit>) -> Option<usize> {
    let mut put = |attrs: &[syn::Attribute], span: proc_macro2::Span, edits: Vec<Edit>| -> Option<usize> {
        if off_in_rattle(attrs) {
            return Some(0);
        }
        let new = crate::aile::within(text, start_of(attrs, span)..span.byte_range().end, edits.clone());
        if is_raw(&new.parse::<proc_macro2::TokenStream>().ok()?.to_string()) {
            return None;
        }
        if edits.is_empty() {
            return Some(0);
        }
        twin(text, attrs, span, new, out);
        Some(1)
    };
    match i {
        syn::Item::Struct(s) => {
            let mut v = Bodies::new(text, seen, None);
            v.visit_item_struct(s);
            let holds = |t: &syn::TypeParam| s.fields.iter().any(|f| toks(&f.ty).split(|c: char| !c.is_alphanumeric() && c != '_').any(|w| t.ident == w));
            if let Some(t) = size_param(&s.generics, seen)
                && holds(t)
                && !bound_names(&t.bounds).iter().any(|b| b == SIZE)
            {
                let at = t.bounds.span().byte_range().end;
                v.edits.push((at..at, format!(" + hybrid_array::{SIZE}")));
            }
            put(&s.attrs, s.span(), v.edits)
        }
        syn::Item::Type(a) => {
            let mut v = Bodies::new(text, seen, None);
            v.visit_type(&a.ty);
            put(&a.attrs, a.span(), v.edits)
        }
        syn::Item::Fn(f) => {
            let mut v = Bodies::new(text, seen, size_param(&f.sig.generics, seen).map(|p| p.ident.to_string()));
            v.visit_item_fn(f);
            put(&f.attrs, f.span(), v.edits)
        }
        syn::Item::Impl(im) if !off_in_rattle(&im.attrs) => {
            let p = size_param(&im.generics, seen).map(|p| p.ident.to_string());
            let mut n = 0;
            for x in &im.items {
                let syn::ImplItem::Fn(f) = x else { continue };
                let mut v = Bodies::new(text, seen, p.clone());
                if let syn::Type::Path(t) = &*im.self_ty {
                    v.of = last(&t.path);
                }
                v.visit_impl_item_fn(f);
                n += put(&f.attrs, f.span(), v.edits)?;
            }
            Some(n)
        }
        _ => Some(0),
    }
}

/// `buf.as_mut_ptr().cast::<u8>().add(pos)`: tampon ve başından uzaklık.
#[derive(Clone)]
struct At {
    base: String,
    off: Option<String>,
}

impl At {
    fn item(&self) -> String {
        format!("{}[{}]", self.base, self.off.as_deref().unwrap_or("0"))
    }
    fn run(&self, n: &str) -> String {
        match &self.off {
            Some(o) => format!("{}[{o}..][..{n}]", self.base),
            None => format!("{}[..{n}]", self.base),
        }
    }
}

struct Bodies<'a> {
    text: &'a str,
    seen: &'a Seen,
    /// Çevreleyen `BS: BlockSizes`.
    param: Option<String>,
    /// impl'in tipi.
    of: String,
    points: HashMap<String, At>,
    edits: Vec<Edit>,
}

impl<'a> Bodies<'a> {
    fn new(text: &'a str, seen: &'a Seen, param: Option<String>) -> Self {
        Bodies { text, seen, param, of: String::new(), points: HashMap::new(), edits: vec![] }
    }

    fn src(&self, x: &impl Spanned) -> &'a str {
        &self.text[x.span().byte_range()]
    }

    fn at(&self, e: &syn::Expr) -> Option<At> {
        match e {
            syn::Expr::Paren(p) => self.at(&p.expr),
            syn::Expr::Path(p) => self.points.get(&last(&p.path)).cloned(),
            syn::Expr::MethodCall(m) => match m.method.to_string().as_str() {
                "as_ptr" | "as_mut_ptr" if m.args.is_empty() => Some(At { base: self.src(&m.receiver).into(), off: None }),
                "cast" if m.args.is_empty() => self.at(&m.receiver),
                "add" => {
                    let (p, n) = (self.at(&m.receiver)?, self.src(m.args.first()?));
                    let off = p.off.map_or_else(|| n.to_string(), |o| format!("{o} + {n}"));
                    Some(At { base: p.base, off: Some(off) })
                }
                _ => None,
            },
            _ => None,
        }
    }

    fn call(&self, c: &syn::ExprCall) -> Option<String> {
        let syn::Expr::Path(p) = &*c.func else { return None };
        let path: Vec<String> = p.path.segments.iter().map(|s| s.ident.to_string()).collect();
        let (name, home) = (path.last()?.as_str(), path.iter().rev().nth(1).map_or("", String::as_str));
        let a: Vec<&syn::Expr> = c.args.iter().collect();
        match (home, name, &a[..]) {
            ("ptr", "copy_nonoverlapping", [from, to, n]) => {
                let (from, to, n) = (self.at(from)?, self.at(to)?, self.src(n));
                let whole = from.off.is_none() && n.replace(' ', "") == format!("{}.len()", from.base);
                let from = if whole { format!("{}[..]", from.base) } else { from.run(n) };
                Some(format!("{}.copy_from_slice(&{from})", to.run(n)))
            }
            ("ptr", "write", [to, v]) => Some(format!("{} = {}", self.at(to)?.item(), self.src(v))),
            ("ptr", "write_bytes", [to, v, n]) => Some(format!("{}.fill({})", self.at(to)?.run(self.src(n)), self.src(v))),
            ("ptr", "read", [x]) if self.src(x) == "self" => {
                let fields: Vec<String> = self.seen.fields.get(&self.of).filter(|f| !f.is_empty())?.iter().map(|f| format!("{f}: self.{f}.clone()")).collect();
                Some(format!("Self {{ {} }}", fields.join(", ")))
            }
            ("ptr", "read", [x]) => Some(self.at(x)?.item()),
            ("slice", "from_raw_parts", [p, n]) => Some(format!("&{}", self.at(p)?.run(self.src(n)))),
            ("hint", "unreachable_unchecked", []) => Some("unreachable!()".into()),
            ("MaybeUninit", "uninit", []) => Some(format!("<Array<u8, {}>>::default()", self.param.as_ref()?)),
            ("MaybeUninit", "new", [x]) => Some(self.src(x).into()),
            _ => None,
        }
    }
}

impl<'ast> Visit<'ast> for Bodies<'_> {
    fn visit_type_path(&mut self, p: &'ast syn::TypePath) {
        if let Some(s) = p.path.segments.last()
            && s.ident == "MaybeUninit"
            && let syn::PathArguments::AngleBracketed(a) = &s.arguments
            && let Some(syn::GenericArgument::Type(x)) = a.args.first()
            && toks(x).replace(' ', "").starts_with("Array<u8,")
        {
            self.edits.push((p.span().byte_range(), self.src(x).into()));
        } else {
            syn::visit::visit_type_path(self, p);
        }
    }

    fn visit_block(&mut self, b: &'ast syn::Block) {
        let outer = self.points.clone();
        for s in &b.stmts {
            if let syn::Stmt::Local(l) = s
                && let Some(i) = &l.init
                && let Some(at) = self.at(&i.expr)
                && let syn::Pat::Ident(n) = (if let syn::Pat::Type(t) = &l.pat { &*t.pat } else { &l.pat })
            {
                self.points.insert(n.ident.to_string(), at);
                let r = l.span().byte_range();
                let start = self.text[..r.start].rfind(|c: char| !c.is_whitespace()).map_or(0, |i| i + 1);
                self.edits.push((start..r.end, String::new()));
            } else {
                self.visit_stmt(s);
            }
        }
        self.points = outer;
    }

    fn visit_expr_call(&mut self, c: &'ast syn::ExprCall) {
        if let Some(new) = self.call(c) {
            self.edits.push((c.span().byte_range(), new));
            return;
        }
        if let (syn::Expr::Path(p), Some(b)) = (&*c.func, &self.param)
            && p.path.segments.len() == 2
            && let Some(s) = p.path.segments.last()
            && s.arguments.is_empty()
            && self.seen.via.contains(&s.ident.to_string())
        {
            let at = s.span().byte_range().end;
            self.edits.push((at..at, format!("::<{b}>")));
        }
        syn::visit::visit_expr_call(self, c);
    }

    fn visit_expr_method_call(&mut self, m: &'ast syn::ExprMethodCall) {
        let kind = match m.method.to_string().as_str() {
            "assume_init_ref" => "&",
            "assume_init_mut" => "&mut ",
            _ => return syn::visit::visit_expr_method_call(self, m),
        };
        let star = if matches!(&*m.receiver, syn::Expr::Path(_)) { "*" } else { "" };
        self.edits.push((m.span().byte_range(), format!("{kind}{star}{}", self.src(&m.receiver))));
    }
}

/// İşlevin tiplerinde `N`'yi tutan tek tip (`Block<N>`), takma adı açılmış: (dosyadaki yerleri, `R2rU` ile yazımı).
fn held(sig: &syn::Signature, n: &str, text: &str, seen: &Seen) -> Option<(Vec<std::ops::Range<usize>>, String)> {
    struct H<'a>(&'a str, Vec<(std::ops::Range<usize>, &'a syn::TypePath)>);
    impl<'ast: 'a, 'a> Visit<'ast> for H<'a> {
        fn visit_type_path(&mut self, p: &'ast syn::TypePath) {
            let direct = p.path.segments.iter().any(|s| matches!(&s.arguments, syn::PathArguments::AngleBracketed(a) if a.args.iter().any(|a| toks(a) == self.0)));
            if direct { self.1.push((p.span().byte_range(), p)) } else { syn::visit::visit_type_path(self, p) }
        }
    }
    let mut h = H(n, vec![]);
    for i in &sig.inputs {
        h.visit_fn_arg(i);
    }
    h.visit_return_type(&sig.output);
    let mut one: Option<String> = None;
    for (r, p) in &h.1 {
        let full = match seen.aliases.get(&last(&p.path)) {
            Some((x, body)) => renamed(body, x, "R2rU"),
            None => {
                let mut v = Bodies::new(text, seen, None);
                v.visit_type_path(p);
                renamed(&crate::aile::within(text, r.clone(), v.edits), n, "R2rU")
            }
        };
        if one.get_or_insert_with(|| full.clone()) != &full {
            return None;
        }
    }
    Some((h.1.into_iter().map(|x| x.0).collect(), one?))
}

/// `trait Sealed { fn set_pos<N: BlockSizes>(buf: &mut Block<N>, ..); }` ve parametresiz impl'leri; öğe sırası → yeni metin.
fn through(k: usize, tr: &syn::ItemTrait, text: &str, ims: &[(usize, &syn::ItemImpl, &str)], seen: &mut Seen) -> Option<Vec<(usize, String)>> {
    let mine: Vec<&syn::TraitItemFn> = tr.items.iter().filter_map(|i| if let syn::TraitItem::Fn(f) = i { size_param(&f.sig.generics, seen).map(|_| f) } else { None }).collect();
    let plain = |f: &syn::Signature| f.generics.params.len() == 1 && f.generics.where_clause.is_none() && f.receiver().is_none();
    if mine.is_empty() || ims.is_empty() || !tr.generics.params.is_empty() || off_in_rattle(&tr.attrs) || !mine.iter().all(|f| f.default.is_none() && plain(&f.sig)) {
        return None;
    }
    if ims.iter().any(|(_, m, _)| !m.generics.params.is_empty() || m.attrs.iter().any(|a| toks(a).contains("cfg"))) {
        return None;
    }
    let name = format!("R2r{}", tr.ident);
    let bound = toks(&size_param(&mine[0].sig.generics, seen)?.bounds);
    // İmzanın bir yanı: `types` yerlerindeki tip `with` olur, adsız ömürler `'r2r`.
    let types = |text: &str, f: &syn::Signature, at: &[std::ops::Range<usize>], with: &str, own: &dyn Fn(String) -> String| -> Option<(Vec<String>, String)> {
        let one = |ty: &syn::Type| -> Option<String> {
            let r = ty.span().byte_range();
            let edits = at.iter().filter(|x| x.start >= r.start && x.end <= r.end).map(|x| (x.clone(), "R2rHeld".to_string())).collect();
            let s = own(crate::aile::within(text, r, edits));
            Some(with_lifetime(&s, 0..s.len())?.replace("R2rHeld", with))
        };
        let args = f.inputs.iter().map(|a| if let syn::FnArg::Typed(t) = a { one(&t.ty) } else { None }).collect::<Option<Vec<_>>>()?;
        let ret = if let syn::ReturnType::Type(_, t) = &f.output { format!(" -> {}", one(t)?) } else { String::new() };
        Some((args, ret))
    };
    let listed = |args: &[String]| args.iter().enumerate().map(|(i, t)| format!("a{i}: {t}")).collect::<Vec<_>>().join(", ");
    let (mut declared, mut given, mut wrapper, mut out) = (String::new(), String::new(), None::<String>, vec![]);
    let mut edits: Vec<Edit> = vec![];
    for f in &mine {
        let n = f.sig.generics.type_params().next()?.ident.to_string();
        let (at, full) = held(&f.sig, &n, text, seen)?;
        if wrapper.get_or_insert_with(|| full.clone()) != &full {
            return None;
        }
        let (args, ret) = types(text, &f.sig, &at, &format!("{n}::Held"), &|s| s)?;
        let kind = if f.sig.unsafety.is_some() { "unsafe " } else { "" };
        edits.push((f.span().byte_range(), format!("{kind}fn {}<'r2r, {n}: {name}<'r2r>>({}){ret};", f.sig.ident, listed(&args))));
    }
    for (j, (at_item, im, t)) in ims.iter().enumerate() {
        let assoc: Vec<(String, String)> = im
            .items
            .iter()
            .filter_map(|x| if let syn::ImplItem::Type(a) = x { Some((format!("Self::{}", a.ident), t[a.ty.span().byte_range()].to_string())) } else { None })
            .collect();
        let own = |s: String| assoc.iter().fold(s, |s, (from, to)| s.replace(from, to));
        let mut in_impl: Vec<Edit> = vec![];
        for f in &mine {
            let g = im.items.iter().find_map(|x| if let syn::ImplItem::Fn(g) = x { (g.sig.ident == f.sig.ident).then_some(g) } else { None })?;
            if !plain(&g.sig) || g.sig.inputs.len() != f.sig.inputs.len() {
                return None;
            }
            let n = g.sig.generics.type_params().next()?.ident.to_string();
            let (at, full) = held(&g.sig, &n, t, seen)?;
            if Some(&full) != wrapper.as_ref() {
                return None;
            }
            let m = format!("{}_{j}", f.sig.ident);
            let (args, ret) = types(t, &g.sig, &at, "Self::Held", &own)?;
            declared += &format!("    fn {m}({}){ret};\n", listed(&args));
            let (args, ret) = types(t, &g.sig, &at, &full, &own)?;
            let named: Vec<String> = g
                .sig
                .inputs
                .iter()
                .zip(&args)
                .map(|(a, ty)| if let syn::FnArg::Typed(p) = a { format!("{}: {ty}", &t[p.pat.span().byte_range()]) } else { String::new() })
                .collect();
            let mut v = Bodies::new(t, seen, Some(n.clone()));
            v.visit_block(&g.block);
            let body = own(renamed(&crate::aile::within(t, g.block.span().byte_range(), v.edits), &n, "R2rU"));
            if is_raw(&body) || body.contains("Self") {
                return None;
            }
            let attrs: String = g.attrs.iter().filter(|a| !a.path().is_ident("doc")).map(|a| format!("    {}\n", &t[a.span().byte_range()])).collect();
            given += &format!("{attrs}    #[allow(unused_unsafe)]\n    fn {m}({}){ret} {body}\n", named.join(", "));
            let (args, ret) = types(t, &g.sig, &at, &format!("{n}::Held"), &|s| s)?;
            let kind = if g.sig.unsafety.is_some() { "unsafe " } else { "" };
            let pass: Vec<String> = (0..args.len()).map(|i| format!("a{i}")).collect();
            in_impl.push((
                g.sig.span().byte_range().start..g.span().byte_range().end,
                format!("{kind}fn {}<'r2r, {n}: {name}<'r2r>>({}){ret} {{\n        {n}::{m}({})\n    }}", f.sig.ident, listed(&args), pass.join(", ")),
            ));
        }
        out.push((*at_item, crate::aile::within(t, im.impl_token.span().byte_range().start..im.span().byte_range().end, in_impl)));
    }
    let head = tr.vis.span().byte_range().start.min(tr.trait_token.span().byte_range().start);
    // Belgedeki örnekler eski imzayı gösterir: Rattle ikizinde belge yok.
    let docs = tr.items.iter().flat_map(|i| if let syn::TraitItem::Fn(f) = i { f.attrs.clone() } else { vec![] }).filter(|a| a.path().is_ident("doc"));
    let covered: Vec<std::ops::Range<usize>> = edits.iter().map(|e| e.0.clone()).collect();
    edits.extend(docs.map(|a| a.span().byte_range()).filter(|r| !covered.iter().any(|c| c.start <= r.start && r.end <= c.end)).map(|r| (r, String::new())));
    let vis = if matches!(tr.vis, syn::Visibility::Inherited) { String::new() } else { format!("{} ", toks(&tr.vis)) };
    let new = crate::aile::within(text, head..tr.span().byte_range().end, edits);
    out.push((
        k,
        format!(
            "{new}\n\n/// rust2rattle: `{}`'in genel yöntemlerinin gövdeleri, impl sırasıyla.\n{ON}\n#[doc(hidden)]\n{vis}trait {name}<'r2r> {{\n    type Held: 'r2r;\n{declared}}}\n\n{ON}\nimpl<'r2r, R2rU: {bound}> {name}<'r2r> for R2rU {{\n    type Held = {};\n{given}}}",
            tr.ident, wrapper?
        ),
    ));
    seen.via.extend(mine.iter().map(|f| f.sig.ident.to_string()));
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: &str = "use hybrid_array::{Array, ArraySize};
pub trait Sizes: ArraySize {}
type Block<N> = MaybeUninit<Array<u8, N>>;
/// Tür.
pub trait Kind {
    type Pos: Clone;
    /// Yer.
    unsafe fn get<N: Sizes>(buf: &Block<N>, pos: &Self::Pos) -> usize;
    fn cut<N: Sizes>(data: &[u8]) -> (&[Array<u8, N>], &[u8]);
    fn ok(n: usize) -> bool;
}
impl Kind for A {
    type Pos = ();
    unsafe fn get<N: Sizes>(buf: &Block<N>, _p: &Self::Pos) -> usize {
        let v = unsafe { let p = buf.as_ptr().cast::<u8>(); let q = p.add(N::to_usize() - 1); ptr::read(q) };
        v as usize
    }
    fn cut<N: Sizes>(data: &[u8]) -> (&[Array<u8, N>], &[u8]) { Array::chunks(data) }
    fn ok(n: usize) -> bool { n > 0 }
}
/// Tampon.
#[derive(Debug)]
pub struct Buf<B: Sizes, K: Kind> { buffer: MaybeUninit<Array<u8, B>>, pos: K::Pos }
impl<B: Sizes, K: Kind> Buf<B, K> {
    fn new() -> Self { let mut buffer = MaybeUninit::uninit(); Self { buffer, pos: K::zero() } }
    fn copy(&self) -> Self { unsafe { ptr::read(self) } }
    fn pos(&self) -> usize { unsafe { K::get(&self.buffer, &self.pos) } }
    fn data(&self) -> &[u8] { unsafe { slice::from_raw_parts(self.buffer.as_ptr().cast(), self.pos()) } }
    fn put(&mut self, s: &[u8], at: usize) -> &mut Array<u8, B> {
        unsafe {
            let p: *mut u8 = self.buffer.as_mut_ptr().cast::<u8>().add(at);
            ptr::copy_nonoverlapping(s.as_ptr(), p, s.len());
            ptr::write(p, 1);
            ptr::write_bytes(p.add(1), 0, 3);
            self.buffer.assume_init_mut()
        }
    }
    fn n(&self) -> usize { 1 }
}
";

    fn one(s: &str) -> Option<String> {
        port(&vec![("lib.rs".into(), s.to_string())]).map(|t| t[0].1.clone())
    }

    #[test]
    fn tampon_dilim_olur() {
        let t = one(S).expect("tanınır");
        assert!(syn::parse_file(&t).is_ok(), "{t}");
        for w in [
            "type Block<N> = Array<u8, N>;",
            "pub struct Buf<B: Sizes + hybrid_array::ArraySize, K: Kind> { buffer: Array<u8, B>, pos: K::Pos }",
            "let mut buffer = <Array<u8, B>>::default();",
            "Self { buffer: self.buffer.clone(), pos: self.pos.clone() }",
            "K::get::<B>(&self.buffer, &self.pos)",
            "&self.buffer[..self.pos()]",
            "self.buffer[at..][..s.len()].copy_from_slice(&s[..]);",
            "self.buffer[at] = 1;",
            "self.buffer[at + 1..][..3].fill(0);",
            "&mut self.buffer\n",
            "unsafe fn get<'r2r, N: R2rKind<'r2r>>(a0: &'r2r N::Held, a1: &'r2r Self::Pos) -> usize;",
            "fn get_0(a0: &'r2r Self::Held, a1: &'r2r ()) -> usize;",
            "fn get_0(buf: &'r2r Array<u8, R2rU>, _p: &'r2r ()) -> usize {",
            "buf[R2rU::to_usize() - 1]",
            "N::cut_0(a0)",
            "fn cut_0(data: &'r2r [u8]) -> (&'r2r [Array<u8, R2rU>], &'r2r [u8]) { Array::chunks(data) }",
        ] {
            assert!(t.contains(w), "{w}\n----\n{t}");
        }
        assert_eq!(t.matches("fn n(&self)").count(), 1);
        assert_eq!(t.matches("#[derive(Debug)]").count(), 2);
    }

    #[test]
    fn taninmayan_ham_islem_dokunulmaz() {
        assert!(one(&S.replace("ptr::write(p, 1);", "ptr::swap(p, p);")).is_none());
        assert!(one("pub fn f() {}").is_none());
    }
}
