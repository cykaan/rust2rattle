//! Bir kez yazılan ham hücreler (once_cell): `UnsafeCell<Option<T>>`, bekleme kuyruklu `AtomicPtr<Waiter>`, sahipli ya da ödünç
//! `AtomicPtr<T>`. Kanıtlı hedefte yerlerini std'nin kanıtlı `OnceCell`'i ile `OnceLock`'u alır. Öbür hedeflerde kod değişmez.
//! Türler adlarıyla değil, alanlarının biçimiyle tanınır.

use crate::dilim::Texts;
use crate::sargi::start_of;
use crate::soyut::{Edit, PROOF_FEATURE, apply, each_crate, proof_feature, toks};
use std::collections::HashMap;
use std::path::Path;
use syn::spanned::Spanned;

pub(crate) fn run(root: &Path) -> Vec<String> {
    each_crate(root, written_once)
}

const LOCKS: &str = r#"
// rust2rattle: kilidi alan çağrı Rattle'da doğrudan bekçiyi, Rust'ta `Result` verir; ikisi de aynı yazılsın.
#[cfg(feature = "r2r_kanit")]
pub(crate) mod __r2r_kilit {
    pub(crate) trait Held {
        type Guard;
        fn guard(self) -> Self::Guard;
    }
    impl<'a, T> Held for std::sync::MutexGuard<'a, T> {
        type Guard = Self;
        fn guard(self) -> Self {
            self
        }
    }
    impl<G, E> Held for Result<G, E> {
        type Guard = G;
        fn guard(self) -> G {
            match self {
                Ok(guard) => guard,
                Err(_) => unreachable!(),
            }
        }
    }
    pub(crate) fn held<L: Held>(lock: L) -> L::Guard {
        lock.guard()
    }
}
"#;

fn written_once(before: &Texts, li: usize, attempt: &dyn Fn(&Texts) -> bool) -> Option<Result<String, &'static str>> {
    let mut texts = before.clone();
    let mut names = vec![];
    for (_, t) in &mut texts {
        let (found, edits) = once_edits(t);
        names.extend(found);
        *t = apply(t, edits);
    }
    if names.is_empty() {
        return None;
    }
    if texts.iter().any(|(_, t)| t.contains("crate::__r2r_kilit::")) {
        texts[li].1.push_str(LOCKS);
    }
    proof_feature(before, li)?;
    if !attempt(&texts) {
        return Some(Err("bir kez yazılan hücre kanıtlı hedef için std'ninkiyle kurulamadı"));
    }
    names.sort();
    names.dedup();
    Some(Ok(format!("bir kez yazılan hücre kanıtlı hedefte std'nin `OnceCell`/`OnceLock`'u (`{}`)", names.join("`, `"))))
}

fn on() -> String {
    format!("#[cfg(feature = \"{PROOF_FEATURE}\")]")
}

fn off() -> String {
    format!("#[cfg(not(feature = \"{PROOF_FEATURE}\"))]")
}

fn squeeze(t: &impl quote::ToTokens) -> String {
    toks(t).replace(' ', "")
}

fn both(old: &str, new: &str) -> String {
    format!("{{\n{}\n{old}\n{}\n{{\n{new}\n}}\n}}", off(), on())
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    /// `{ x: UnsafeCell<Option<T>> }`
    Plain,
    /// `{ queue: AtomicPtr<Waiter>, value: UnsafeCell<Option<T>> }`
    Waited,
    /// `{ x: AtomicPtr<T>, ghost: PhantomData<UnsafeCell<&'a T>> }`
    Lent,
    /// `{ x: AtomicPtr<T>, ghost: PhantomData<Option<Box<T>>> }`
    Boxed,
}

fn kind(s: &syn::ItemStruct) -> Option<Kind> {
    let syn::Fields::Named(f) = &s.fields else { return None };
    let t = s.generics.type_params().next()?.ident.to_string();
    let tys: Vec<String> = f.named.iter().map(|f| squeeze(&f.ty)).collect();
    let cell = format!("UnsafeCell<Option<{t}>>");
    let ptr = format!("AtomicPtr<{t}>");
    match &tys[..] {
        [a] if *a == cell => Some(Kind::Plain),
        [a, b] if *b == cell && a.starts_with("AtomicPtr<") && *a != ptr => Some(Kind::Waited),
        [a, b] if *a == ptr && *b == format!("PhantomData<Option<Box<{t}>>>") => Some(Kind::Boxed),
        [a, b] if *a == ptr => {
            let l = &s.generics.lifetimes().next()?.lifetime;
            (*b == format!("PhantomData<UnsafeCell<&{l}{t}>>")).then_some(Kind::Lent)
        }
        _ => None,
    }
}

fn fields(k: Kind, s: &syn::ItemStruct) -> String {
    let t = &s.generics.type_params().next().unwrap().ident;
    match k {
        // `with_value` sabit işlevdir, `OnceCell` ise sabitte doldurulamaz: hazır değer ayrı durur.
        Kind::Plain => format!("ready: Option<{t}>, {} cell: core::cell::OnceCell<{t}>", on()),
        Kind::Waited => format!("ready: Option<{t}>, {0} cell: std::sync::OnceLock<{t}>, {0} turn: std::sync::Mutex<()>", on()),
        Kind::Lent => format!("cell: std::sync::OnceLock<&{} {t}>", s.generics.lifetimes().next().unwrap().lifetime),
        Kind::Boxed => format!("cell: std::sync::OnceLock<Box<{t}>>"),
    }
}

/// Yöntemin yeni gövdesi; `S` türün adı, `$0` ilk parametredir.
fn body(k: Kind, tr: &str, name: &str) -> Option<&'static str> {
    use Kind::*;
    Some(match (k, tr, name) {
        (Plain, "", "new") => "S { ready: None, cell: core::cell::OnceCell::new() }",
        (Plain, "", "with_value") => "S { ready: Some($0), cell: core::cell::OnceCell::new() }",
        (Plain, "", "get") => "match &self.ready { Some(value) => Some(value), None => self.cell.get() }",
        (Plain | Waited, "", "get_mut") => "if self.ready.is_some() { self.ready.as_mut() } else { self.cell.get_mut() }",
        (Plain | Waited, "", "into_inner") => "match self.ready { Some(value) => Some(value), None => self.cell.into_inner() }",
        (Plain, "", "try_insert") => "if let Some(old) = self.get() { return Err((old, $0)); }\nOk(self.cell.get_or_init(|| $0))",
        (Waited, "", "new") => "S { ready: None, cell: std::sync::OnceLock::new(), turn: std::sync::Mutex::new(()) }",
        (Waited, "", "with_value") => "S { ready: Some($0), cell: std::sync::OnceLock::new(), turn: std::sync::Mutex::new(()) }",
        (Waited, "", "is_initialized") => "self.ready.is_some() || self.cell.get().is_some()",
        // `f` düşerse hücre boş kalır, sırayı bekleyen dener.
        (Waited, "", "initialize") => {
            "let turn = crate::__r2r_kilit::held(self.turn.lock());\nif !self.is_initialized() {\nlet value = $0()?;\nlet _ = self.cell.set(value);\n}\ndrop(turn);\nOk(())"
        }
        (Waited, "", "wait") => "if self.ready.is_none() { let _ = self.cell.wait(); }",
        (Waited, "", "get_unchecked") => "match &self.ready { Some(value) => value, None => match self.cell.get() { Some(value) => value, None => unreachable!() } }",
        (Lent | Boxed, "", "new") => "S { cell: std::sync::OnceLock::new() }",
        (Lent | Boxed, "Debug", "fmt") => "$0.write_str(if self.cell.get().is_some() { \"S(set)\" } else { \"S(unset)\" })",
        (Lent, "", "get") => "self.cell.get().copied()",
        (Lent, "", "set") => "self.cell.set($0).map_err(|_| ())",
        (Lent, "", "init") => "let value = $0()?;\nOk(*self.cell.get_or_init(|| value))",
        (Boxed, "", "with_value") => "let cell = std::sync::OnceLock::new();\nlet _ = cell.set($0);\nS { cell }",
        (Boxed, "", "get") => "self.cell.get().map(|it| &**it)",
        (Boxed, "", "set") => "self.cell.set($0)",
        (Boxed, "", "init") => "let value = $0()?;\nOk(&**self.cell.get_or_init(|| value))",
        _ => return None,
    })
}

/// Boşluksuz metinde kalkan alana dokunan bir şey var mı?
fn uses_old(text: &str, old: &[String]) -> bool {
    old.iter().any(|f| text.contains(&format!("self.{f}.")))
}

fn first_param(f: &syn::ImplItemFn) -> String {
    let name = f.sig.inputs.iter().find_map(|a| match a {
        syn::FnArg::Typed(t) => match &*t.pat {
            syn::Pat::Ident(p) => Some(p.ident.to_string()),
            _ => None,
        },
        _ => None,
    });
    name.unwrap_or_default()
}

fn target(i: &syn::ItemImpl) -> String {
    match &*i.self_ty {
        syn::Type::Path(p) => p.path.segments.last().map(|s| s.ident.to_string()).unwrap_or_default(),
        _ => String::new(),
    }
}

fn trait_of(i: &syn::ItemImpl) -> String {
    i.trait_.as_ref().and_then(|(_, p, _)| p.segments.last()).map(|s| s.ident.to_string()).unwrap_or_default()
}

fn once_edits(text: &str) -> (Vec<String>, Vec<Edit>) {
    if !(text.contains("Cell<MaybeUninit<") || text.contains("UnsafeCell<") || text.contains("AtomicPtr<") || text.contains("unsafe impl")) || text.contains(PROOF_FEATURE) {
        return (vec![], vec![]);
    }
    let Ok(ast) = syn::parse_file(text) else { return (vec![], vec![]) };
    let (mut names, mut out) = (vec![], vec![]);
    if !level(text, &ast.items, &mut names, &mut out) {
        return (vec![], vec![]);
    }
    if !names.is_empty() {
        unchecked_getters(text, &ast.items, &mut out);
        lasting_defaults(text, &ast.items, &mut out);
    }
    (names, out)
}

/// Bir modülün öğeleri: aynı ad başka modülde başka tür olabilir (`unsync::OnceCell`, `sync::OnceCell`).
fn level(text: &str, items: &[syn::Item], names: &mut Vec<String>, out: &mut Vec<Edit>) -> bool {
    let mut kinds: HashMap<String, (Kind, Vec<String>)> = HashMap::new();
    for i in items {
        match i {
            syn::Item::Mod(m) if !crate::uyum::off_in_rattle(&m.attrs) => {
                if let Some((_, inner)) = &m.content
                    && !level(text, inner, names, out)
                {
                    return false;
                }
            }
            syn::Item::Struct(s) => {
                if let Some(e) = once_pair(text, s, items) {
                    out.extend(e);
                    names.push(s.ident.to_string());
                    continue;
                }
                let Some(k) = kind(s) else { continue };
                let syn::Fields::Named(f) = &s.fields else { continue };
                let old = f.named.iter().filter_map(|f| f.ident.as_ref()).map(ToString::to_string).collect();
                for f in &f.named {
                    let at = start_of(&f.attrs, f.span());
                    out.push((at..at, format!("{} ", off())));
                }
                let open = f.brace_token.span.open().byte_range().end;
                out.push((open..open, format!("\n{} {},\n", on(), fields(k, s))));
                names.push(s.ident.to_string());
                kinds.insert(s.ident.to_string(), (k, old));
            }
            _ => {}
        }
    }
    let waited = kinds.values().any(|(k, _)| *k == Kind::Waited);
    for i in items {
        let syn::Item::Impl(i) = i else {
            // Bekleme kuyruğunun parçaları yalnız eski hücreye hizmet eder.
            let part = matches!(i, syn::Item::Const(_) | syn::Item::Fn(_) | syn::Item::Enum(_) | syn::Item::Struct(_))
                || matches!(i, syn::Item::Mod(m) if !m.attrs.iter().any(|a| squeeze(a) == "#[cfg(test)]"));
            let own = matches!(i, syn::Item::Struct(s) if kinds.contains_key(&s.ident.to_string()));
            if waited && part && !own {
                let at = i.span().byte_range().start;
                out.push((at..at, format!("{}\n", off())));
            }
            continue;
        };
        let at = i.span().byte_range().start;
        let (name, tr) = (target(i), trait_of(i));
        let Some((k, old)) = kinds.get(&name) else {
            if waited {
                out.push((at..at, format!("{}\n", off())));
            }
            continue;
        };
        if matches!(tr.as_str(), "Send" | "Sync" | "Drop") {
            out.push((at..at, format!("{}\n", off())));
            continue;
        }
        for f in &i.items {
            let syn::ImplItem::Fn(f) = f else { continue };
            let r = f.block.span().byte_range();
            if let Some(b) = body(*k, &tr, &f.sig.ident.to_string()) {
                // `S` yalnız tür adı olarak geçer: `S {` ve `"S(`.
                let new = b.replace("S {", &format!("{name} {{")).replace("\"S(", &format!("\"{name}(")).replace("$0", &first_param(f));
                out.push((r.clone(), both(&text[r], &new)));
            } else if uses_old(&squeeze(&f.block), old) {
                // Tanınmayan ham yöntem: özelse kapanır, dışa açıksa kural hiç uygulanmaz.
                if !matches!(f.vis, syn::Visibility::Inherited) || !tr.is_empty() {
                    return false;
                }
                let at = start_of(&f.attrs, f.span());
                out.push((at..at, format!("{}\n", off())));
            }
        }
    }
    lazy_locks(text, items, out)
}

/// `struct L<T: Sync>(Cell<MaybeUninit<T>>, Once)` (lazy_static): `call_once` ile yazıp ham okuyan `get`, `OnceLock`'un
/// `get_or_init`'idir. `OnceLock` paylaşılmak için `T: Send` de ister.
fn once_pair(text: &str, s: &syn::ItemStruct, items: &[syn::Item]) -> Option<Vec<Edit>> {
    let syn::Fields::Unnamed(f) = &s.fields else { return None };
    let t = s.generics.type_params().next()?.ident.to_string();
    let tys: Vec<String> = f.unnamed.iter().map(|f| squeeze(&f.ty)).collect();
    if tys != [format!("Cell<MaybeUninit<{t}>>"), "Once".to_string()] {
        return None;
    }
    let name = s.ident.to_string();
    let mut out: Vec<Edit> = f.unnamed.iter().map(|f| f.span().byte_range().start).map(|at| (at..at, format!("{} ", off()))).collect();
    let end = f.unnamed.last()?.span().byte_range().end;
    out.push((end..end, format!(", {} std::sync::OnceLock<{t}>", on())));
    let empty = format!("{name}(Cell::new(MaybeUninit::uninit()),ONCE_INIT)");
    let mut done = 0;
    for i in items {
        let syn::Item::Impl(i) = i else { continue };
        if target(i) != name {
            continue;
        }
        if i.unsafety.is_some() {
            let at = i.span().byte_range().start;
            out.push((at..at, format!("{}\n", off())));
            continue;
        }
        for f in &i.items {
            let syn::ImplItem::Fn(f) = f else { continue };
            let b = squeeze(&f.block);
            let p = first_param(f);
            let new = if b == format!("{{{empty}}}") {
                format!("{name}(std::sync::OnceLock::new())")
            } else if b == format!("{{self.1.call_once(||{{self.0.set(MaybeUninit::new({p}()));}});unsafe{{&*(*self.0.as_ptr()).as_ptr()}}}}") {
                format!("self.0.get_or_init({p})")
            } else {
                return None;
            };
            let r = f.block.span().byte_range();
            out.push((r.clone(), both(&text[r], &new)));
            done += 1;
        }
    }
    (done == 2).then_some(out)
}

/// `Lazy { cell, init: Cell<Option<F>> }` ve `unsafe impl Sync for Lazy`: `init` kilit altına girer, `Sync` kendiliğinden gelir.
fn lazy_locks(text: &str, items: &[syn::Item], out: &mut Vec<Edit>) -> bool {
    for i in items {
        let syn::Item::Struct(s) = i else { continue };
        let syn::Fields::Named(f) = &s.fields else { continue };
        let name = s.ident.to_string();
        let Some((field, ty)) = f.named.iter().find_map(|f| {
            let inner = squeeze(&f.ty).strip_prefix("Cell<Option<")?.strip_suffix(">>")?.to_string();
            Some((f, inner))
        }) else {
            continue;
        };
        let id = field.ident.as_ref().unwrap().to_string();
        let impls: Vec<&syn::ItemImpl> = items.iter().filter_map(|i| if let syn::Item::Impl(i) = i { Some(i) } else { None }).filter(|i| target(i) == name).collect();
        let Some(sync) = impls.iter().find(|i| i.unsafety.is_some() && trait_of(i) == "Sync") else { continue };
        let at = sync.span().byte_range().start;
        out.push((at..at, format!("{}\n", off())));
        let r = field.span().byte_range();
        out.push((r.clone(), format!("{} {}, {} {id}: std::sync::Mutex<Option<{ty}>>", off(), &text[r], on())));
        for f in impls.iter().flat_map(|i| &i.items) {
            let syn::ImplItem::Fn(f) = f else { continue };
            let r = f.block.span().byte_range();
            let old = &text[r.clone()];
            let mut new = old.replace(&format!("{id}: Cell::new("), &format!("{id}: std::sync::Mutex::new("));
            for (a, b) in [(format!("this.{id}.take()"), format!("this.{id}")), (format!("this.{id}.get_mut().take()"), format!("this.{id}"))] {
                new = new.replace(&a, &format!("crate::__r2r_kilit::held({b}.lock()).take()"));
            }
            // `let init = this.init;` ile taşınan hücre.
            if old.contains(&format!("let {id} = this.{id};")) {
                new = new.replace(&format!(" {id}.take()"), &format!(" crate::__r2r_kilit::held({id}.lock()).take()"));
            }
            if new != old {
                out.push((r, both(old, &new)));
            }
        }
    }
    true
}

/// `unsafe fn get_unchecked(&self) -> X`, yanında `fn get(&self) -> Option<X>`: denetimlisi. `get` onu çağırıyorsa dokunulmaz.
fn unchecked_getters(text: &str, items: &[syn::Item], out: &mut Vec<Edit>) {
    let mut all = vec![];
    crate::dilim::items_deep(items, &mut all);
    for i in all {
        let syn::Item::Impl(i) = i else { continue };
        let fns: Vec<&syn::ImplItemFn> = i.items.iter().filter_map(|x| if let syn::ImplItem::Fn(f) = x { Some(f) } else { None }).collect();
        let ret = |f: &syn::ImplItemFn| if let syn::ReturnType::Type(_, t) = &f.sig.output { squeeze(t) } else { String::new() };
        let Some(u) = fns.iter().find(|f| f.sig.ident == "get_unchecked" && f.sig.unsafety.is_some() && f.sig.inputs.len() == 1) else { continue };
        let safe = fns.iter().any(|f| f.sig.ident == "get" && ret(f) == format!("Option<{}>", ret(u)) && !toks(&f.block).contains("get_unchecked"));
        let r = u.block.span().byte_range();
        if safe && !out.iter().any(|(x, _)| x.start == r.start) {
            out.push((r.clone(), both(&text[r], "match self.get() {\nSome(value) => value,\nNone => unreachable!(),\n}")));
        }
    }
}

/// `impl<T: Default> Default for Lazy<T> { .. Lazy::new(T::default) }`: işlev göstericisinin kanıtı `T: 'static` ister.
fn lasting_defaults(text: &str, items: &[syn::Item], out: &mut Vec<Edit>) {
    let mut all = vec![];
    crate::dilim::items_deep(items, &mut all);
    for i in all {
        let syn::Item::Impl(i) = i else { continue };
        let Some(p) = i.generics.type_params().next().filter(|_| i.generics.params.len() == 1 && trait_of(i) == "Default") else { continue };
        let r = i.span().byte_range();
        let whole = &text[r.clone()];
        if !whole.contains(&format!("({}::default)", p.ident)) || p.bounds.is_empty() {
            continue;
        }
        let end = p.bounds.span().byte_range().end - r.start;
        let twin = apply(whole, vec![(end..end, " + 'static".into())]);
        out.push((r.start..r.start, format!("{}\n", off())));
        out.push((r.end..r.end, format!("\n\n{}\n{twin}", on())));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn port(src: &str) -> String {
        let t = apply(src, once_edits(src).1);
        syn::parse_file(&t).unwrap_or_else(|e| panic!("{e}: {t}"));
        t
    }

    #[test]
    fn plain_cell_uses_std() {
        let src = "mod a { struct C<T> { inner: UnsafeCell<Option<T>> }
impl<T> C<T> { fn get(&self) -> Option<&T> { unsafe { &*self.inner.get() }.as_ref() } fn len(&self) -> usize { 0 } } }
mod b { struct C<T>(Imp<T>); impl<T> C<T> { fn get(&self) -> Option<&T> { self.0.get() } } }";
        let t = port(src);
        assert!(t.contains("cell: core::cell::OnceCell<T>") && t.contains("None => self.cell.get()"), "{t}");
        // Öteki modülün aynı adlı türü değişmez.
        assert!(t.contains("{ self.0.get() } } }"));
        // Tanımadığı, dışa açık ham yöntem varsa hiç dokunmaz.
        assert_eq!(port(&src.replace("fn len(&self) -> usize { 0 }", "pub fn p(&self) -> *mut T { unsafe { raw(self.inner.get()) } }")).matches("r2r_kanit").count(), 0);
    }

    #[test]
    fn lazy_sync_comes_from_a_lock() {
        let src = "struct C<T> { q: AtomicPtr<W>, v: UnsafeCell<Option<T>> } const N: usize = 0; mod strict { fn a() {} }
struct L<T, F> { cell: C<T>, init: Cell<Option<F>> } unsafe impl<T, F: Send> Sync for L<T, F> {}
impl<T, F> L<T, F> { fn new(f: F) -> Self { L { cell: C::new(), init: Cell::new(Some(f)) } } fn go(this: &Self) { match this.init.take() { _ => {} } } }";
        let t = port(src);
        assert!(t.contains("init: std::sync::Mutex<Option<F>>") && t.contains("init: std::sync::Mutex::new(Some(f))"), "{t}");
        assert!(t.contains("match crate::__r2r_kilit::held(this.init.lock()).take()"));
        assert!(t.contains(&format!("{}\nmod strict", off())) && t.contains(&format!("{}\nconst N", off())));
    }

    #[test]
    fn once_pair_is_a_once_lock() {
        let src = "struct L<T: Sync>(Cell<MaybeUninit<T>>, Once); unsafe impl<T: Sync> Sync for L<T> {}
impl<T: Sync> L<T> { const fn new() -> Self { L(Cell::new(MaybeUninit::uninit()), ONCE_INIT) }
fn get<F: FnOnce() -> T>(&'static self, f: F) -> &T { self.1.call_once(|| { self.0.set(MaybeUninit::new(f())); }); unsafe { &*(*self.0.as_ptr()).as_ptr() } } }";
        let t = port(src);
        assert!(t.contains("self.0.get_or_init(f)") && t.contains("L(std::sync::OnceLock::new())"), "{t}");
        assert!(!port(&src.replace("f()))", "g()))")).contains("r2r_kanit"));
    }

    #[test]
    fn unchecked_getter_is_checked() {
        let src = "struct C<T> { inner: UnsafeCell<Option<T>> } impl N { fn get(&self) -> Option<U> { x() } unsafe fn get_unchecked(&self) -> U { y() } }";
        assert!(port(src).contains("match self.get() {\nSome(value) => value"));
        assert!(!port(&src.replace("{ x() }", "{ self.get_unchecked() }")).contains("match self.get()"));
    }
}
