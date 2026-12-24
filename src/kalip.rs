//! Rattle'ın derlediği ama kanıtını kuramadığı güvenli ya da neredeyse güvenli kalıplar (itertools, either). Kanıtlı hedefte
//! aynı işi yapan ikizleri kullanılır; öbür hedeflerde kod değişmez.

use crate::dilim::{Texts, items_deep};
use crate::sargi::start_of;
use crate::soyut::{Edit, PROOF_FEATURE, apply, each_crate, proof_feature, toks};
use std::collections::HashSet;
use std::path::Path;
use syn::spanned::Spanned;
use syn::visit::Visit;

pub(crate) fn run(root: &Path) -> Vec<String> {
    let mut out = each_crate(root, |before, li, attempt| {
        file_rules(
            before,
            li,
            attempt,
            &[
                (flipped_bounds, "çevrilmiş tür koşulu (`T: Tuple<Item = Self::Item>`)"),
                (flat_windows, "içteki yineleyicinin alanları açık"),
                (plain_counts, "sayım döngüyle"),
                (fn_pointer_params, "işlev göstericisi yerine genel parametre"),
                (option_array, "ilk değersiz dizi yerine `Option` dizisi"),
                (moved_in_place, "değeri yerinden alan yöntemler kapalı"),
                (dyn_writer_params, "iç işlev `&mut dyn` yerine genel tür alıyor"),
                (path_views, "`AsRef<Path>` kapalı (belirtim ister)"),
                (lasting_params, "ömrü belli olmayan tür parametresi `'static`"),
            ],
        )
    });
    out.extend(each_crate(root, few_pins));
    out
}

type Rule = (fn(&str) -> Vec<Edit>, &'static str);

fn file_rules(before: &Texts, li: usize, attempt: &dyn Fn(&Texts) -> bool, rules: &[Rule]) -> Option<Result<String, &'static str>> {
    let mut texts = before.clone();
    let mut done = vec![];
    for (rule, what) in rules {
        let mut n = 0;
        for (_, t) in &mut texts {
            let edits = rule(t);
            n += edits.len();
            *t = apply(t, edits);
        }
        if n > 0 {
            done.push(*what);
        }
    }
    if done.is_empty() {
        return None;
    }
    // `Option` dizisi öğelerini kendisi bırakır: ham bırakma yardımcısının tek kullananı oysa yardımcı da kapanır.
    const DROPS: &str = "pub(crate) mod __r2r_birak {";
    if done.iter().any(|d| d.contains("`Option` dizisi")) && before.iter().map(|(_, t)| t.matches("__r2r_birak::").count()).sum::<usize>() == 1 {
        for (_, t) in &mut texts {
            *t = t.replace(DROPS, &format!("{}\n{DROPS}", off()));
        }
    }
    proof_feature(before, li)?;
    if !attempt(&texts) {
        return Some(Err("kanıtı kurulamayan kalıplar kanıtlı hedef için yazılamadı"));
    }
    Some(Ok(format!("kanıtlı hedefte {}", done.join("; "))))
}

fn on() -> String {
    format!("#[cfg(feature = \"{PROOF_FEATURE}\")]")
}

fn off() -> String {
    format!("#[cfg(not(feature = \"{PROOF_FEATURE}\"))]")
}

/// Önceki çalıştırmada kapıya alınmış.
fn gated(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|a| squeeze(a).contains(PROOF_FEATURE))
}

fn squeeze(t: &impl quote::ToTokens) -> String {
    toks(t).replace(' ', "")
}

fn both(old: &str, new: &str) -> String {
    format!("{{\n{}\n{old}\n{}\n{{\n{new}\n}}\n}}", off(), on())
}

/// `fn tuples<T>(self) where Self: Sized + Iterator<Item = T::Item>, T: Tuple`: Rattle `Self`'e bağlı koşulu kanıtta
/// taşıyamıyor (yöntem kapalı). Aynı koşul `T`'den yazılınca (`T: Tuple<Item = Self::Item>`) taşıyor. Yalnız `Iterator`'ın alt trait'inde.
fn flipped_bounds(text: &str) -> Vec<Edit> {
    if !text.contains("Iterator<Item = ") || !text.contains(PROOF_FEATURE) || text.contains("/// Kanıtlı hedefte: aynı koşul öbür yönden.") {
        return vec![];
    }
    let Ok(ast) = syn::parse_file(text) else { return vec![] };
    let mut out = vec![];
    for i in &ast.items {
        let syn::Item::Trait(tr) = i else { continue };
        if !tr.supertraits.iter().any(|b| squeeze(b) == "Iterator") {
            continue;
        }
        for f in &tr.items {
            let syn::TraitItem::Fn(f) = f else { continue };
            let closed = f.attrs.iter().any(|a| squeeze(a) == format!("#[cfg(not(feature=\"{PROOF_FEATURE}\"))]"));
            let (Some(w), Some(_)) = (&f.sig.generics.where_clause, &f.default) else { continue };
            if !closed {
                continue;
            }
            let pred = |name: &str| {
                w.predicates.iter().find_map(|p| match p {
                    syn::WherePredicate::Type(t) if squeeze(&t.bounded_ty) == name => Some(t),
                    _ => None,
                })
            };
            let Some(own) = pred("Self") else { continue };
            let Some(param) = f.sig.generics.type_params().map(|p| p.ident.to_string()).find(|p| {
                let b: Vec<String> = own.bounds.iter().map(squeeze).collect();
                b.len() == 2 && b.contains(&"Sized".to_string()) && b.contains(&format!("Iterator<Item={p}::Item>"))
            }) else {
                continue;
            };
            let Some(syn::TypeParamBound::Trait(first)) = pred(&param).and_then(|p| p.bounds.first()) else { continue };
            if first.path.segments.last().is_none_or(|s| !s.arguments.is_empty()) {
                continue;
            }
            // Belge ve kapı dışındaki öznitelikler ikizde de durur.
            let whole = f.span().byte_range();
            let start = f.attrs.last().map_or(whole.start, |a| a.span().byte_range().end);
            let keep: String = f
                .attrs
                .iter()
                .map(squeeze)
                .zip(&f.attrs)
                .filter(|(s, _)| !s.starts_with("#[doc") && !s.contains(PROOF_FEATURE))
                .map(|(_, a)| format!("{}\n", &text[a.span().byte_range()]))
                .collect();
            let (r, at) = (own.bounds.span().byte_range(), first.span().byte_range().end);
            let twin = apply(&text[start..whole.end], vec![(r.start - start..r.end - start, "Sized".into()), (at - start..at - start, "<Item = Self::Item>".into())]);
            out.push((whole.end..whole.end, format!("\n\n    /// Kanıtlı hedefte: aynı koşul öbür yönden.\n    {}\n    {keep}    {}", on(), twin.trim_start())));
        }
    }
    out
}

/// `struct C<I, T> { iter: W<Cycle<I>, T>, .. }`, `W { iter, last: Option<T> }`: kanıt, içteki türün koşulunu dıştakinden
/// çıkaramıyor. İçteki türün alanları açık durur, her adımda içteki tür kurulup kullanılır.
fn flat_windows(text: &str) -> Vec<Edit> {
    if text.contains("__r2r_last") {
        return vec![];
    }
    let Ok(ast) = syn::parse_file(text) else { return vec![] };
    let structs: Vec<&syn::ItemStruct> = ast.items.iter().filter_map(|i| if let syn::Item::Struct(s) = i { Some(s) } else { None }).collect();
    let mut out = vec![];
    for s in &structs {
        let Some((field, inner, wrapped, t)) = s.fields.iter().find_map(|f| {
            let syn::Type::Path(p) = &f.ty else { return None };
            let l = p.path.segments.last()?;
            let syn::PathArguments::AngleBracketed(a) = &l.arguments else { return None };
            let a: Vec<&syn::GenericArgument> = a.args.iter().collect();
            let [w, t] = a[..] else { return None };
            let def = structs.iter().find(|x| x.ident == l.ident)?;
            let fields: Vec<String> = def.fields.iter().map(|f| squeeze(&f.ident)).collect();
            (squeeze(w).starts_with("Cycle<") && fields == ["iter", "last"]).then(|| (f, l.ident.to_string(), squeeze(w), squeeze(t)))
        }) else {
            continue;
        };
        let id = squeeze(&field.ident);
        let r = field.span().byte_range();
        out.push((r.clone(), format!("{} {},\n    {} {id}: {wrapped},\n    {} __r2r_last: Option<{t}>", off(), &text[r], on(), on())));
        struct Uses<'a> {
            text: &'a str,
            owner: String,
            id: String,
            inner: String,
            out: Vec<Edit>,
        }
        impl<'ast> Visit<'ast> for Uses<'_> {
            fn visit_item_fn(&mut self, f: &'ast syn::ItemFn) {
                // `let iter = tuple_windows(iter.cycle()); C { iter, len }`
                let made = f.block.stmts.iter().find_map(|s| match s {
                    syn::Stmt::Local(l) if squeeze(&l.pat) == self.id => match &*l.init.as_ref()?.expr {
                        syn::Expr::Call(c) if c.args.len() == 1 && squeeze(&c.args[0]).ends_with(".cycle()") => Some((c.span().byte_range(), c.args[0].span().byte_range())),
                        _ => None,
                    },
                    _ => None,
                });
                let built = f.block.stmts.iter().find_map(|s| match s {
                    syn::Stmt::Expr(syn::Expr::Struct(e), None) if e.path.is_ident(&self.owner) => Some(e.brace_token.span.open().byte_range().end),
                    _ => None,
                });
                if let (Some((c, a)), Some(open)) = (made, built) {
                    let r = f.block.span().byte_range();
                    let new = apply(
                        &self.text[r.clone()],
                        vec![(c.start - r.start..c.end - r.start, self.text[a].to_string()), (open - r.start..open - r.start, " __r2r_last: None,".into())],
                    );
                    self.out.push((r.clone(), both(&self.text[r], &new)));
                }
            }
            fn visit_item_impl(&mut self, i: &'ast syn::ItemImpl) {
                if !squeeze(&i.self_ty).starts_with(&format!("{}<", self.owner)) {
                    return;
                }
                for f in &i.items {
                    let syn::ImplItem::Fn(f) = f else { continue };
                    let r = f.block.span().byte_range();
                    let old = &self.text[r.clone()];
                    let call = format!("self.{}.next()", self.id);
                    if old.contains(&call) {
                        let step = format!(
                            "{{ let mut whole = {} {{ iter: self.{}.by_ref(), last: self.__r2r_last.take() }}; let result = whole.next(); self.__r2r_last = whole.last; result }}",
                            self.inner, self.id
                        );
                        self.out.push((r, both(old, &old.replace(&call, &step))));
                    }
                }
            }
        }
        let mut u = Uses { text, owner: s.ident.to_string(), id, inner, out: vec![] };
        u.visit_file(&ast);
        out.extend(u.out);
    }
    out
}

/// `self.counts_with_hasher(Default::default())` (itertools): kanıtın türü denetçinin derinlik sınırını aşıyor; aynı sayım döngüyle.
fn plain_counts(text: &str) -> Vec<Edit> {
    if !text.contains("_with_hasher(") {
        return vec![];
    }
    let Ok(ast) = syn::parse_file(text) else { return vec![] };
    let mut out = vec![];
    for i in &ast.items {
        let syn::Item::Trait(tr) = i else { continue };
        for f in &tr.items {
            let syn::TraitItem::Fn(syn::TraitItemFn { default: Some(b), .. }) = f else { continue };
            let (key, bind) = match squeeze(b).as_str() {
                "{self.counts_with_hasher(Default::default())}" => ("item", ""),
                "{self.counts_by_with_hasher(f,Default::default())}" => ("f(item)", "let mut f = f;\n"),
                _ => continue,
            };
            let r = b.span().byte_range();
            out.push((r.clone(), both(&text[r], &format!("{bind}let mut counts = HashMap::new();\nfor item in self {{\n*counts.entry({key}).or_default() += 1;\n}}\ncounts"))));
        }
    }
    out
}

/// Özel yöntemin `cb: fn(&I::Item) -> R` parametresi: genel türü anan göstericinin kanıtı yok, `impl Fn(..)`'ınki var.
fn fn_pointer_params(text: &str) -> Vec<Edit> {
    let Ok(ast) = syn::parse_file(text) else { return vec![] };
    let mut out = vec![];
    for i in &ast.items {
        let syn::Item::Impl(im) = i else { continue };
        if im.trait_.is_some() {
            continue;
        }
        let params: Vec<String> = im.generics.type_params().map(|p| format!("{}::", p.ident)).collect();
        for f in &im.items {
            let syn::ImplItem::Fn(f) = f else { continue };
            if !matches!(f.vis, syn::Visibility::Inherited) || crate::uyum::off_in_rattle(&f.attrs) {
                continue;
            }
            for a in &f.sig.inputs {
                let syn::FnArg::Typed(a) = a else { continue };
                let syn::Type::BareFn(b) = &*a.ty else { continue };
                if b.unsafety.is_some() || b.abi.is_some() || !a.attrs.is_empty() || !params.iter().any(|p| squeeze(b).contains(p)) {
                    continue;
                }
                let r = a.span().byte_range();
                let t = b.fn_token.span().byte_range();
                let new = apply(&text[r.clone()], vec![(t.start - r.start..t.end - r.start, "impl Fn".into())]);
                out.push((r.clone(), format!("{} {}, {} {new}", off(), &text[r], on())));
            }
        }
    }
    out
}

/// `struct B<T, const N: usize> { arr: [MaybeUninit<T>; N], len: usize }` (itertools'un `ArrayBuilder`'ı): `new`, `push`, `take`.
fn option_array(text: &str) -> Vec<Edit> {
    let Ok(ast) = syn::parse_file(text) else { return vec![] };
    let mut out = vec![];
    let Some((name, arr)) = ast.items.iter().find_map(|i| {
        let syn::Item::Struct(s) = i else { return None };
        let f: Vec<&syn::Field> = s.fields.iter().collect();
        let [a, l] = f[..] else { return None };
        let t = s.generics.type_params().next()?.ident.to_string();
        if !squeeze(&a.ty).starts_with(&format!("[MaybeUninit<{t}>;")) || squeeze(&l.ty) != "usize" {
            return None;
        }
        let at = start_of(&a.attrs, a.span());
        let end = a.span().byte_range().end;
        let id = squeeze(&a.ident);
        out.push((at..at, format!("{}\n    ", off())));
        out.push((end..end, format!(",\n    {}\n    {id}: {}", on(), text[a.ty.span().byte_range()].replace(&format!("MaybeUninit<{t}>"), &format!("Option<{t}>")))));
        Some((s.ident.to_string(), id))
    }) else {
        return vec![];
    };
    let _ = arr;
    let mut raw = HashSet::new();
    let (mut takes, mut news) = (0, 0);
    for i in &ast.items {
        let syn::Item::Impl(im) = i else { continue };
        if !squeeze(&im.self_ty).starts_with(&format!("{name}<")) {
            continue;
        }
        if im.trait_.is_some() {
            // `Drop` ve `AsMut`: öğelerini `Option` kendisi bırakır, dilime çeviren yalnız `Drop`'tu.
            let at = im.span().byte_range().start;
            out.push((at..at, format!("{}\n", off())));
            raw.extend(ast.items.iter().filter_map(|x| match x {
                syn::Item::Fn(f) if f.sig.unsafety.is_some() && squeeze(im).contains(&format!("{}(", f.sig.ident)) => Some(f.span().byte_range().start),
                _ => None,
            }));
            continue;
        }
        for f in &im.items {
            let syn::ImplItem::Fn(f) = f else { continue };
            let r = f.block.span().byte_range();
            let old = &text[r.clone()];
            let new = old
                .replace("MaybeUninit::uninit()", "None")
                .replace("MaybeUninit::new(", "Some(")
                .replace("unsafe { v.assume_init() }", "match v {\nSome(v) => v,\nNone => unreachable!(),\n}");
            takes += usize::from(old.contains("v.assume_init()"));
            news += usize::from(old.contains("MaybeUninit::new("));
            if new != old {
                out.push((r, both(old, &new)));
            }
        }
    }
    if takes != 1 || news != 1 {
        return vec![];
    }
    out.extend(raw.into_iter().map(|at| (at..at, format!("{}\n", off()))));
    // Kullanılmayan ham yardımcı kip.
    for i in &ast.items {
        if let syn::Item::Use(u) = i
            && squeeze(&u.tree) == "core::mem::{self,MaybeUninit}"
        {
            let r = u.span().byte_range();
            out.push((r.clone(), format!("{}\n{}\n{}\nuse core::mem;", off(), &text[r], on())));
        }
    }
    out
}

/// `fn write(raw: &mut dyn Write, ..)`'ı `write(&mut self.raw.as_locked_write(), ..)` çağırıyor (anstream): verilen değerin türü
/// ömürlü bir ilişkili tür (`type Write<'w>`), Rattle onu `dyn`'in arkasına koymanın kanıtını kurmuyor. Özel işlev genel tür alır.
fn dyn_writer_params(text: &str) -> Vec<Edit> {
    if !text.contains(".as_locked_write()") {
        return vec![];
    }
    let Ok(ast) = syn::parse_file(text) else { return vec![] };
    let mut out = vec![];
    for i in &ast.items {
        let syn::Item::Fn(f) = i else { continue };
        if !matches!(f.vis, syn::Visibility::Inherited) || crate::uyum::off_in_rattle(&f.attrs) {
            continue;
        }
        let Some(syn::FnArg::Typed(a)) = f.sig.inputs.first() else { continue };
        let syn::Type::Reference(r) = &*a.ty else { continue };
        let syn::Type::TraitObject(t) = &*r.elem else { continue };
        let (Some(d), true) = (&t.dyn_token, a.attrs.is_empty()) else { continue };
        let (whole, d) = (a.span().byte_range(), d.span().byte_range());
        let old = &text[whole.clone()];
        let new = apply(old, vec![(d.start - whole.start..d.end - whole.start, "impl".into())]);
        out.push((whole.clone(), format!("{} {old}, {} {new}", off(), on())));
    }
    out
}

/// `impl<F, T, E> Parser for F where E: Into<Box<dyn Error>>` (clap; `trait Parser: 'static`) ve boş yineleyici veren
/// `impl<T> Default` (`.map(|_| unreachable!())`): kanıt `E`'nin, `T`'nin ne kadar yaşadığını soruyor. İkizde `'static` ister.
fn lasting_params(text: &str) -> Vec<Edit> {
    let Ok(ast) = syn::parse_file(text) else { return vec![] };
    let lasting = |b: &syn::punctuated::Punctuated<syn::TypeParamBound, syn::Token![+]>| b.iter().any(|b| squeeze(b) == "'static");
    let traits: HashSet<String> = ast.items.iter().filter_map(|i| if let syn::Item::Trait(t) = i { lasting(&t.supertraits).then(|| t.ident.to_string()) } else { None }).collect();
    let mut out = vec![];
    for i in &ast.items {
        let syn::Item::Impl(im) = i else { continue };
        let Some((_, tr, _)) = &im.trait_ else { continue };
        let whole = im.span().byte_range();
        let body = &text[whole.clone()];
        let empty = squeeze(tr) == "Default" && body.contains(".map(|_| unreachable!())");
        let parser = traits.contains(&squeeze(tr));
        if !(empty || parser) || gated(&im.attrs) || crate::uyum::off_in_rattle(&im.attrs) {
            continue;
        }
        let mut edits: Vec<Edit> = vec![];
        for p in im.generics.type_params() {
            let name = p.ident.to_string();
            let preds: Vec<&syn::PredicateType> = im
                .generics
                .where_clause
                .iter()
                .flat_map(|w| &w.predicates)
                .filter_map(|w| if let syn::WherePredicate::Type(t) = w { (squeeze(&t.bounded_ty) == name).then_some(t) } else { None })
                .collect();
            let known = |b: &syn::TypeParamBound| {
                let b = squeeze(b);
                b == "'static" || b.ends_with("::Any") || traits.contains(&b)
            };
            if p.bounds.iter().any(known) || preds.iter().any(|w| w.bounds.iter().any(known)) {
                continue;
            }
            let (at, add) = match preds.first() {
                Some(w) => (w.bounds.span().byte_range().end, " + 'static"),
                None if p.bounds.is_empty() => (p.ident.span().byte_range().end, ": 'static"),
                None => (p.bounds.span().byte_range().end, " + 'static"),
            };
            edits.push((at - whole.start..at - whole.start, add.into()));
        }
        if edits.is_empty() {
            continue;
        }
        out.push((whole.start..whole.start, format!("{}\n", off())));
        out.push((whole.end..whole.end, format!("\n\n{}\n{}", on(), apply(body, edits))));
    }
    out
}

/// `impl AsRef<Path> for OsStr` (clap): Rattle bu impl'den metnin ne olduğunu söyleyen bir belirtim (specs/) istiyor.
fn path_views(text: &str) -> Vec<Edit> {
    if !text.contains("Path> for ") {
        return vec![];
    }
    let Ok(ast) = syn::parse_file(text) else { return vec![] };
    ast.items
        .iter()
        .filter_map(|i| if let syn::Item::Impl(im) = i { Some(im) } else { None })
        .filter(|im| im.trait_.as_ref().is_some_and(|(_, p, _)| matches!(squeeze(p).as_str(), "AsRef<std::path::Path>" | "AsRef<Path>" | "AsRef<::std::path::Path>")))
        .filter(|im| !gated(&im.attrs) && !crate::uyum::off_in_rattle(&im.attrs))
        .map(|im| (im.span().byte_range().start..im.span().byte_range().start, format!("{}\n", off())))
        .collect()
}

/// `Right(right) => { unsafe { let right = ptr::read(right as *mut B); ptr::write(self as *mut E, Both(val, right)); } .. }`:
/// başvurunun içindeki değeri boş bırakmadan almanın Rattle'da güvenli yolu yok. Yöntem ve onu çağıranlar kapanır.
fn moved_in_place(text: &str) -> Vec<Edit> {
    if !text.contains("ptr::read(") || !text.contains("ptr::write(self as *mut") {
        return vec![];
    }
    let Ok(ast) = syn::parse_file(text) else { return vec![] };
    let methods: Vec<(String, String, usize)> = ast
        .items
        .iter()
        .filter_map(|i| if let syn::Item::Impl(im) = i { im.trait_.is_none().then_some(im) } else { None })
        .flat_map(|im| &im.items)
        .filter_map(|f| if let syn::ImplItem::Fn(f) = f { (!gated(&f.attrs)).then(|| (f.sig.ident.to_string(), squeeze(&f.block), start_of(&f.attrs, f.span()))) } else { None })
        .collect();
    let mut gone: HashSet<&str> = methods.iter().filter(|(_, b, _)| b.contains("ptr::read(") && b.contains("ptr::write(selfas*mut")).map(|(n, ..)| n.as_str()).collect();
    loop {
        let n = gone.len();
        let more: Vec<&str> = methods.iter().filter(|(_, b, _)| gone.iter().any(|g| b.contains(&format!("self.{g}(")))).map(|(n, ..)| n.as_str()).collect();
        gone.extend(more);
        if gone.len() == n {
            break;
        }
    }
    methods.iter().filter(|(n, ..)| gone.contains(n.as_str())).map(|(_, _, at)| (*at..*at, format!("{}\n    ", off()))).collect()
}

/// `Pin`'i denetimsiz açan en çok üç yer (either'in `as_pin_ref`, `as_pin_mut`'u ve `Future`'ı): Rattle'da kanıtı yok, kanıtlı
/// hedefte kapanırlar. `Pin`'i asıl işi olan crate'e (futures-core, pin-project-lite) dokunulmaz.
fn few_pins(before: &Texts, li: usize, attempt: &dyn Fn(&Texts) -> bool) -> Option<Result<String, &'static str>> {
    const MOST: usize = 3;
    if !before.iter().any(|(_, t)| t.contains("mod __r2r_pin {"))
        || before.iter().any(|(_, t)| t.contains(crate::igne::SAFE))
        || before.iter().any(|(_, t)| syn::parse_file(t).is_ok_and(|f| f.items.iter().any(|i| matches!(i, syn::Item::Mod(m) if m.ident == "__r2r_pin" && gated(&m.attrs)))))
    {
        return None;
    }
    let mut gone: HashSet<String> = HashSet::new();
    let mut texts = before.clone();
    let mut said = vec![];
    // Kapanan yöntemi çağıran da kapanır.
    loop {
        let n = gone.len();
        said.clear();
        for (k, (_, t)) in texts.iter_mut().enumerate() {
            let src = &before[k].1;
            let Ok(ast) = syn::parse_file(src) else { continue };
            let mut items = vec![];
            items_deep(&ast.items, &mut items);
            let hit = |b: &syn::Block| {
                let b = squeeze(b);
                b.contains("crate::__r2r_pin::") || gone.iter().any(|g| b.contains(&format!(".{g}(")))
            };
            let mut edits: Vec<Edit> = vec![];
            let mut fresh = vec![];
            for i in items {
                match i {
                    syn::Item::Impl(im) if !crate::uyum::off_in_rattle(&im.attrs) => {
                        for f in &im.items {
                            let syn::ImplItem::Fn(f) = f else { continue };
                            if crate::uyum::off_in_rattle(&f.attrs) || !hit(&f.block) {
                                continue;
                            }
                            if let Some((_, tr, _)) = &im.trait_ {
                                let at = im.span().byte_range().start;
                                edits.push((at..at, format!("{}\n", off())));
                                said.push(format!("impl {}", squeeze(tr)));
                                break;
                            }
                            let at = start_of(&f.attrs, f.span());
                            edits.push((at..at, format!("{}\n    ", off())));
                            fresh.push(f.sig.ident.to_string());
                            said.push(f.sig.ident.to_string());
                        }
                    }
                    syn::Item::Fn(f) if hit(&f.block) => return None,
                    syn::Item::Mod(m) if m.ident == "__r2r_pin" => {
                        let at = m.span().byte_range().start;
                        edits.push((at..at, format!("{}\n", off())));
                    }
                    _ => {}
                }
            }
            *t = apply(src, edits);
            gone.extend(fresh);
        }
        if gone.len() == n {
            break;
        }
    }
    if said.is_empty() || said.len() > MOST {
        return None;
    }
    proof_feature(before, li)?;
    if !attempt(&texts) {
        return Some(Err("`Pin`'e dokunan yerler kanıtlı hedefte kapatılamadı"));
    }
    Some(Ok(format!("`Pin`'i denetimsiz açan `{}` yalnız kanıtlı hedefte kapalı", said.join("`, `"))))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn port(rule: fn(&str) -> Vec<Edit>, src: &str) -> String {
        let t = apply(src, rule(src));
        syn::parse_file(&t).unwrap_or_else(|e| panic!("{e}: {t}"));
        t
    }

    #[test]
    fn bound_is_flipped() {
        let src = "pub trait It: Iterator { #[cfg(not(feature = \"r2r_kanit\"))]\n#[doc = \"x\"]\nfn tuples<T>(self) -> Tuples<Self, T> where Self: Sized + Iterator<Item = T::Item>, T: traits::Tuple, { go(self) } }";
        let t = port(flipped_bounds, src);
        assert!(t.contains("where Self: Sized, T: traits::Tuple<Item = Self::Item>, { go(self) }") && t.matches("#[doc").count() == 1, "{t}");
        // Başka bir koşul da varsa ya da trait `Iterator`'dan türemiyorsa dokunulmaz.
        assert_eq!(port(flipped_bounds, &src.replace("Self: Sized +", "Self: Sized + Clone +")), src.replace("Self: Sized +", "Self: Sized + Clone +"));
        assert_eq!(port(flipped_bounds, &src.replace("It: Iterator", "It: Sized")), src.replace("It: Iterator", "It: Sized"));
    }

    #[test]
    fn value_moved_in_place_is_closed() {
        let src = "impl<A, B> E<A, B> { fn put(&mut self, val: A) { unsafe { let r = std::ptr::read(r as *mut B); std::ptr::write(self as *mut E<A, B>, Both(val, r)); } } fn or(&mut self, v: A) { self.or2(v) } fn or2(&mut self, v: A) { self.put(v) } fn len(&self) -> u8 { 0 } }";
        let t = port(moved_in_place, src);
        assert_eq!(t.matches("#[cfg(").count(), 3, "{t}");
        assert!(!t.contains(&format!("{}\n    fn len", off())));
    }

    #[test]
    fn unknown_lifetimes_become_static() {
        let src = "pub trait P: Clone + 'static { fn p(&self); } impl<F, T, E> P for F where F: Fn() -> Result<T, E> + 'static, E: Into<B>, T: Send + ::core::any::Any, { fn p(&self) {} } impl<'a, T: 'a> Default for V<'a, T> { fn default() -> Self { V { i: E[..].iter().map(|_| unreachable!()) } } } impl<T> Default for W<T> { fn default() -> Self { W } }";
        let t = port(lasting_params, src);
        assert!(t.contains("E: Into<B> + 'static, T: Send + ::core::any::Any, {") && t.contains("impl<'a, T: 'a + 'static> Default for V"), "{t}");
        assert_eq!(t.matches("Default for W").count(), 1);
    }

    #[test]
    fn pointer_param_is_generic() {
        let src = "impl<I: Iterator> F<I> { fn a(&self, cb: fn(&I::Item) -> R) {} pub fn b(&self, cb: fn(&I::Item) -> R) {} fn c(&self, cb: fn(u8)) {} }";
        let t = port(fn_pointer_params, src);
        assert_eq!(t.matches("impl Fn").count(), 1, "{t}");
        assert!(t.contains("cb: impl Fn(&I::Item) -> R) {} pub fn b"));
    }
}
