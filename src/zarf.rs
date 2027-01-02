//! `struct Slice<K, V> { entries: [Bucket<K, V>] }` (indexmap): dilimi saran boyutsuz tip. Rattle'da böyle yapı yok, tip
//! kapanır. Ama crate onu kendi içinde yalnız yöntem çağırmak için de kurar: `self.as_slice().is_sorted()`,
//! `let s = Slice::from_slice(&x); s.binary_search_keys(k)`. O yöntemler yalnız içteki dilimi kullanıyorsa Rattle ikizinde
//! elemanın ilişkili işlevi olur (`Bucket::r2r0_is_sorted(self.as_entries())`) ve çağıran yöntem açık kalır.

use crate::aile::{ON, twin, within};
use crate::dilim::{Texts, items_deep};
use crate::soyut::{Edit, apply, each_crate, toks};
use crate::uyum::off_in_rattle;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use syn::spanned::Spanned;
use syn::visit::{self, Visit};

/// Dilimi saran tip.
struct Wrap {
    file: usize,
    name: String,
    field: String,
    /// `Bucket<K, V>` ve adı.
    item: String,
    item_name: String,
    /// `&[E]` ya da `&mut [E]` alıp tipi veren işlevler (`from_slice`).
    makers: BTreeSet<String>,
    /// Yöntem → (imzası ve gövdesiyle ikizi, çağırdığı öteki yöntemler).
    methods: BTreeMap<String, (String, Vec<String>)>,
    /// impl'in `<K, V>`'si.
    generics: String,
}

pub(crate) fn run(root: &Path) -> Vec<String> {
    each_crate(root, |before: &Texts, _, attempt| {
        let (texts, n) = port(before)?;
        Some(if attempt(&texts) {
            Ok(format!("dilimi saran boyutsuz tipi yalnız yöntem çağırmak için kuran {n} yer Rattle'da doğrudan içteki dilimle"))
        } else {
            Err("dilimi saran boyutsuz tipin yöntemleri içteki dilime indirilemedi")
        })
    })
}

/// `--kismi`: son alanı boyutsuz tip (ve ona bağlı olanlar) sonda değil burada kapanır. Açık dururken Rattle biçimi
/// derlenmez, aradaki kuralların denemeleri de geçmez.
pub(crate) fn close(root: &Path) -> Vec<String> {
    let mut crates = vec![];
    crate::find_crates(root, &mut crates);
    let dirs = crates.iter().map(|c| c.dir.clone()).collect();
    let mut input = String::new();
    for c in &crates {
        for (file, t) in crate::dilim::crate_texts(&c.dir, &dirs) {
            let Ok(ast) = syn::parse_file(&t) else { continue };
            let mut items = vec![];
            items_deep(&ast.items, &mut items);
            for i in items {
                let syn::Item::Struct(s) = i else { continue };
                let unsized_tail = s.fields.iter().next_back().is_some_and(|f| matches!(&f.ty, syn::Type::Slice(_) | syn::Type::TraitObject(_)) || toks(&f.ty) == "str");
                if unsized_tail && !off_in_rattle(&s.attrs) {
                    let file = file.strip_prefix(root).unwrap_or(&file).display();
                    input += &format!("{file}:{} `struct {}`: son alanı boyutsuz; Rattle'da boyutsuz yapı yok\n", s.ident.span().start().line, s.ident);
                }
            }
        }
    }
    if input.is_empty() { vec![] } else { crate::kismi::close_at(root, &input) }
}

fn port(before: &Texts) -> Option<(Texts, usize)> {
    let parsed: Vec<Option<syn::File>> = before.iter().map(|(_, t)| syn::parse_file(t).ok()).collect();
    let all: Vec<Vec<&syn::Item>> = parsed
        .iter()
        .map(|f| {
            let mut items = vec![];
            if let Some(f) = f {
                items_deep(&f.items, &mut items);
            }
            items
        })
        .collect();
    let wraps = wrappers(before, &all);
    if wraps.is_empty() {
        return None;
    }
    // Elemanın asıl adı başka dosyada olabilir: `crate::Bucket`.
    let home = |name: &str| {
        all.iter()
            .enumerate()
            .find_map(|(i, items)| items.iter().any(|x| matches!(x, syn::Item::Struct(s) if s.ident == name)).then(|| format!("{}::{name}", module(&before[i].0))))
    };
    let mut used: Vec<BTreeSet<String>> = wraps.iter().map(|_| BTreeSet::new()).collect();
    let mut edits: Vec<Vec<Edit>> = before.iter().map(|_| vec![]).collect();
    let mut n = 0;
    for (fi, items) in all.iter().enumerate() {
        let text = &before[fi].1;
        let own = accessors(text, &before[fi].0, items, &wraps, before);
        for i in items {
            let syn::Item::Impl(im) = i else { continue };
            let Some(ty) = last(&im.self_ty) else { continue };
            if off_in_rattle(&im.attrs) || wraps.iter().any(|w| w.file == fi && w.name == ty) {
                continue;
            }
            for x in &im.items {
                let syn::ImplItem::Fn(f) = x else { continue };
                if off_in_rattle(&f.attrs) {
                    continue;
                }
                let mut v = Sites { text, path: &before[fi].0, ty: &ty, own: &own, wraps: &wraps, before, home: &home, lets: HashMap::new(), edits: vec![], used: &mut used, n: 0 };
                v.visit_block(&f.block);
                if v.n == 0 {
                    continue;
                }
                n += v.n;
                let at = crate::sargi::start_of(&f.attrs, f.span())..f.span().byte_range().end;
                let new = within(text, at, v.edits);
                twin(text, &f.attrs, f.span(), new, &mut edits[fi]);
            }
        }
    }
    if n == 0 {
        return None;
    }
    for (k, w) in wraps.iter().enumerate() {
        let mut need: Vec<String> = used[k].iter().cloned().collect();
        let mut done = BTreeSet::new();
        let mut code = String::new();
        while let Some(m) = need.pop() {
            if done.insert(m.clone()) {
                let (body, more) = &w.methods[&m];
                code += &format!("\n    {}\n", body.replace("r2r_", &format!("r2r{k}_")));
                need.extend(more.iter().cloned());
            }
        }
        if !code.is_empty() {
            let end = before[w.file].1.len();
            edits[w.file].push((
                end..end,
                format!(
                    "\n// rust2rattle: `{}` Rattle'da yok (son alanı boyutsuz); içeride kullanılan yöntemleri dilimin kendisiyle.\n{ON}\n#[allow(unused_parens)]\nimpl{} {} {{{code}}}\n",
                    w.name, w.generics, w.item
                ),
            ));
        }
    }
    let texts = before.iter().zip(edits).map(|((p, t), e)| (p.clone(), apply(t, e))).collect();
    Some((texts, n))
}

fn last(t: &syn::Type) -> Option<String> {
    let syn::Type::Path(p) = t else { return None };
    Some(p.path.segments.last()?.ident.to_string())
}

/// `src/map/slice.rs` → `crate::map::slice`.
fn module(path: &Path) -> String {
    let mut out = "crate".to_string();
    for p in parts(path) {
        out += &format!("::{p}");
    }
    out
}

fn parts(path: &Path) -> Vec<String> {
    let all: Vec<String> = path.with_extension("").components().map(|c| c.as_os_str().to_string_lossy().to_string()).collect();
    let from = all.iter().rposition(|p| p == "src").map_or(0, |i| i + 1);
    all[from..].iter().filter(|p| !["lib", "main", "mod"].contains(&p.as_str())).cloned().collect()
}

/// `path` dosyasında `written` diye yazılan tipin hangi sarmalayıcı olduğu. Aynı adlı iki tip modül adıyla ayrılır.
fn which(wraps: &[Wrap], before: &Texts, path: &Path, written: &syn::Path) -> Option<usize> {
    let segs: Vec<String> = written.segments.iter().map(|s| s.ident.to_string()).collect();
    let (name, lead) = segs.split_last()?;
    let found: Vec<usize> = (0..wraps.len()).filter(|k| wraps[*k].name == *name).collect();
    if let [one] = found[..] {
        return Some(one);
    }
    let hint = lead.iter().rfind(|s| !["crate", "super", "self"].contains(&s.as_str())).cloned().or_else(|| parts(path).first().cloned())?;
    let near: Vec<usize> = found.into_iter().filter(|k| parts(&before[wraps[*k].file].0).contains(&hint)).collect();
    if let [one] = near[..] { Some(one) } else { None }
}

fn wrappers(before: &Texts, all: &[Vec<&syn::Item>]) -> Vec<Wrap> {
    let mut out = vec![];
    for (fi, items) in all.iter().enumerate() {
        let text = &before[fi].1;
        for i in items {
            let syn::Item::Struct(s) = i else { continue };
            let fields: Vec<_> = s.fields.iter().collect();
            let [f] = fields[..] else { continue };
            let (Some(field), syn::Type::Slice(inner)) = (&f.ident, &f.ty) else { continue };
            let Some(item_name) = last(&inner.elem) else { continue };
            if off_in_rattle(&s.attrs) {
                continue;
            }
            let mut w = Wrap {
                file: fi,
                name: s.ident.to_string(),
                field: field.to_string(),
                item: text[inner.elem.span().byte_range()].to_string(),
                item_name,
                makers: BTreeSet::new(),
                methods: BTreeMap::new(),
                generics: String::new(),
            };
            for i in items {
                let syn::Item::Impl(im) = i else { continue };
                if im.trait_.is_some() || last(&im.self_ty).as_ref() != Some(&w.name) || im.generics.where_clause.is_some() {
                    continue;
                }
                w.generics = toks(&im.generics);
                for x in &im.items {
                    let syn::ImplItem::Fn(f) = x else { continue };
                    if let Some(syn::FnArg::Typed(a)) = f.sig.inputs.first()
                        && let syn::Type::Reference(r) = &*a.ty
                        && toks(&r.elem) == toks(&f_ty(inner))
                        && f.sig.inputs.len() == 1
                    {
                        w.makers.insert(f.sig.ident.to_string());
                    } else if let Some(m) = method(text, f, &w) {
                        w.methods.insert(f.sig.ident.to_string(), m);
                    }
                }
            }
            // Çağırdığı bir yöntemin ikizi yoksa onunki de yok.
            while let Some(gone) = w.methods.iter().find(|(_, (_, more))| more.iter().any(|m| !w.methods.contains_key(m))).map(|(n, _)| n.clone()) {
                w.methods.remove(&gone);
            }
            if !w.makers.is_empty() && !w.methods.is_empty() {
                out.push(w);
            }
        }
    }
    out
}

fn f_ty(s: &syn::TypeSlice) -> syn::Type {
    syn::Type::Slice(s.clone())
}

/// `fn m(&self, ..) { self.entries.f(..) }` → `fn r2r_m(all: &[E], ..) { (*all).f(..) }`.
fn method(text: &str, f: &syn::ImplItemFn, w: &Wrap) -> Option<(String, Vec<String>)> {
    struct Body<'a>(&'a Wrap, Vec<Edit>, Vec<String>, usize);
    impl<'v> Visit<'v> for Body<'_> {
        fn visit_expr_field(&mut self, e: &'v syn::ExprField) {
            if toks(&e.base) == "self" && toks(&e.member) == self.0.field {
                self.1.push((e.span().byte_range(), "(*all)".into()));
                self.3 += 1;
            } else {
                visit::visit_expr_field(self, e);
            }
        }
        fn visit_expr_method_call(&mut self, e: &'v syn::ExprMethodCall) {
            if toks(&e.receiver) == "self" {
                let r = e.receiver.span().byte_range().start..e.paren_token.span.open().byte_range().end;
                let comma = if e.args.is_empty() { "" } else { ", " };
                self.1.push((r, format!("Self::r2r_{}(all{comma}", e.method)));
                self.2.push(e.method.to_string());
                self.3 += 1;
                e.args.iter().for_each(|a| self.visit_expr(a));
            } else {
                visit::visit_expr_method_call(self, e);
            }
        }
    }
    let Some(syn::FnArg::Receiver(r)) = f.sig.inputs.first() else { return None };
    let (_, life) = r.reference.as_ref()?;
    if off_in_rattle(&f.attrs) {
        return None;
    }
    let code = toks(&f.sig) + &toks(&f.block);
    if crate::soyut::words(&code).any(|x| x == "Self" || x == w.name) {
        return None;
    }
    let life = life.as_ref().map(|l| format!("{l} ")).unwrap_or_default();
    let mutable = if r.mutability.is_some() { "mut " } else { "" };
    let mut v = Body(w, vec![], vec![], 0);
    v.visit_block(&f.block);
    // Gövdedeki her `self` tanınmış olmalı.
    if crate::soyut::words(&toks(&f.block)).filter(|x| *x == "self").count() != v.3 {
        return None;
    }
    v.1.push((r.span().byte_range(), format!("all: &{life}{mutable}[{}]", w.item)));
    v.1.push((f.sig.ident.span().byte_range(), format!("r2r_{}", f.sig.ident)));
    let whole = f.sig.span().byte_range().start..f.span().byte_range().end;
    Some((format!("pub(crate) {}", within(text, whole, v.1)), v.2))
}

/// `fn as_slice(&self) -> &Slice<K, V> { Slice::from_slice(self.as_entries()) }`: (tip, yöntem) → (sarmalayıcı, içteki dilim).
fn accessors(text: &str, path: &Path, items: &[&syn::Item], wraps: &[Wrap], before: &Texts) -> HashMap<(String, String), (usize, String)> {
    let mut out = HashMap::new();
    for i in items {
        let syn::Item::Impl(im) = i else { continue };
        let Some(ty) = last(&im.self_ty) else { continue };
        for x in &im.items {
            let syn::ImplItem::Fn(f) = x else { continue };
            let [syn::Stmt::Expr(e, None)] = f.block.stmts.as_slice() else { continue };
            if f.sig.inputs.len() == 1
                && let Some((k, inner)) = made(text, path, e, wraps, before)
            {
                out.insert((ty.clone(), f.sig.ident.to_string()), (k, inner));
            }
        }
    }
    out
}

/// `yol::Slice::from_slice(x)` → (sarmalayıcı, `x`).
fn made(text: &str, path: &Path, e: &syn::Expr, wraps: &[Wrap], before: &Texts) -> Option<(usize, String)> {
    let syn::Expr::Call(c) = e else { return None };
    let syn::Expr::Path(p) = &*c.func else { return None };
    let mut ty = p.path.clone();
    let maker = ty.segments.pop()?.into_value().ident.to_string();
    ty.segments.pop_punct();
    let k = which(wraps, before, path, &ty)?;
    (wraps[k].makers.contains(&maker) && c.args.len() == 1).then(|| (k, text[c.args[0].span().byte_range()].to_string()))
}

struct Sites<'a> {
    text: &'a str,
    path: &'a Path,
    ty: &'a str,
    own: &'a HashMap<(String, String), (usize, String)>,
    wraps: &'a [Wrap],
    before: &'a Texts,
    home: &'a dyn Fn(&str) -> Option<String>,
    /// `let slice = Slice::from_slice(x)`.
    lets: HashMap<String, usize>,
    edits: Vec<Edit>,
    used: &'a mut Vec<BTreeSet<String>>,
    n: usize,
}

impl Sites<'_> {
    /// `alici.m(args)` → `E::r2r0_m(ic, args)`.
    fn call(&mut self, k: usize, inner: &str, e: &syn::ExprMethodCall) -> bool {
        let (w, m) = (&self.wraps[k], e.method.to_string());
        if !w.methods.contains_key(&m) {
            return false;
        }
        // Eleman bu dosyada görünmüyorsa tam yoluyla.
        let name = &w.item_name;
        let item = if crate::soyut::words(self.text).any(|x| x == name) { name.clone() } else { (self.home)(name).unwrap_or_else(|| name.clone()) };
        let r = e.span().byte_range().start..e.paren_token.span.open().byte_range().end;
        let comma = if e.args.is_empty() { "" } else { ", " };
        self.edits.push((r, format!("{item}::r2r{k}_{m}({inner}{comma}")));
        self.used[k].insert(m);
        self.n += 1;
        true
    }
}

impl<'v> Visit<'v> for Sites<'_> {
    fn visit_local(&mut self, l: &'v syn::Local) {
        if let (syn::Pat::Ident(p), Some(init)) = (&l.pat, &l.init)
            && let Some((k, inner)) = made(self.text, self.path, &init.expr, self.wraps, self.before)
        {
            self.lets.insert(p.ident.to_string(), k);
            self.edits.push((init.expr.span().byte_range(), inner));
        } else {
            visit::visit_local(self, l);
        }
    }

    fn visit_expr_method_call(&mut self, e: &'v syn::ExprMethodCall) {
        let done = match &*e.receiver {
            syn::Expr::MethodCall(r) if toks(&r.receiver) == "self" && r.args.is_empty() => {
                let found = self.own.get(&(self.ty.to_string(), r.method.to_string())).cloned();
                found.is_some_and(|(k, inner)| self.call(k, &inner, e))
            }
            syn::Expr::Path(p) => {
                let found = p.path.get_ident().and_then(|i| self.lets.get(&i.to_string()).copied().map(|k| (k, i.to_string())));
                found.is_some_and(|(k, inner)| self.call(k, &inner, e))
            }
            _ => false,
        };
        if done {
            e.args.iter().for_each(|a| self.visit_expr(a));
        } else {
            visit::visit_expr_method_call(self, e);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dilimi_saran_tipin_yontemleri_dilime_iner() {
        let wrap = |p: &str| {
            format!(
                "pub struct Slice<K> {{ pub(crate) entries: [{p}<K>] }}\nimpl<K> Slice<K> {{
    pub(crate) const fn from_slice(entries: &[{p}<K>]) -> &Self {{ x(entries) }}
    /// Arar.
    pub fn find(&self, x: &K) -> usize where K: Ord {{ self.find_by(|p| p.cmp(x)) }}
    pub fn find_by<'a, F>(&'a self, f: F) -> usize where F: Fn(&'a K) -> bool {{ self.entries.find_by(f) }}
    pub fn part(&self) -> &Self {{ Self::from_slice(&self.entries[1..]) }}
}}\n"
            )
        };
        let texts: Texts = vec![
            ("src/lib.rs".into(), "struct Bucket<K> { k: K }\n".into()),
            ("src/map.rs".into(), "use crate::Bucket;\nimpl<K> Map<K> {\n    fn all(&self) -> &Slice<K> { Slice::from_slice(self.list()) }\n    fn find(&self, x: &K) -> usize where K: Ord { self.all().find(x) }\n    fn part(&self) -> usize { self.all().part().len() }\n}\n".into()),
            ("src/map/slice.rs".into(), wrap("Bucket")),
            ("src/set/slice.rs".into(), wrap("Item")),
            ("src/inner.rs".into(), "impl<K> E<K> {\n    fn add(&self, k: &K) {\n        let s = crate::map::Slice::from_slice(&self.list);\n        let i = s.find(k);\n    }\n}\n".into()),
        ];
        let (t, n) = port(&texts).unwrap();
        t.iter().for_each(|(p, t)| drop(syn::parse_file(t).unwrap_or_else(|e| panic!("{p:?} {e}\n{t}"))));
        assert_eq!(n, 2);
        assert!(t[1].1.contains("{ Bucket::r2r0_find(self.list(), x) }") && t[1].1.contains("{ self.all().find(x) }"), "{}", t[1].1);
        assert!(t[4].1.contains("let s = &self.list;\n        let i = crate::Bucket::r2r0_find(s, k);"), "{}", t[4].1);
        let twin = &t[2].1;
        assert!(twin.contains("fn r2r0_find(all: &[Bucket<K>], x: &K) -> usize where K: Ord { Self::r2r0_find_by(all, |p| p.cmp(x)) }"), "{twin}");
        assert!(twin.contains("fn r2r0_find_by<'a, F>(all: &'a [Bucket<K>], f: F)") && twin.contains("{ (*all).find_by(f) }"), "{twin}");
        assert!(!twin.contains("r2r0_part") && t[3] == texts[3]);
    }
}
