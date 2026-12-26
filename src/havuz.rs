//! Ham göstericiyle tek seferlik kurulan değer (`Lazy`: `AtomicPtr<T>`) ve sahibine ayrı yer tutan havuz (`Pool`:
//! `UnsafeCell<Option<T>>`), regex-automata. Kanıtlı hedefte `Lazy` bir `OnceLock`'tur; `Pool`'da sahibin değeri
//! kilitli bir gözdedir. Davranış aynıdır, yalnız hız değişir.

use crate::dilim::{Texts, items_deep};
use crate::sargi::start_of;
use crate::soyut::{Edit, PROOF_FEATURE, apply, each_crate, proof_feature, toks};
use std::path::Path;
use syn::spanned::Spanned;

pub(crate) fn run(root: &Path) -> Vec<String> {
    let mut out = each_crate(root, |b, li, a| one(b, li, a, lazy_edits, "`AtomicPtr` ile tek seferlik kurulan `Lazy` kanıtlı hedefte `OnceLock`"));
    out.extend(each_crate(root, |b, li, a| one(b, li, a, pool_edits, "havuzda sahibin değeri kanıtlı hedefte kilitli bir gözde")));
    out
}

fn one(before: &Texts, li: usize, attempt: &dyn Fn(&Texts) -> bool, find: fn(&str) -> Vec<Edit>, what: &'static str) -> Option<Result<String, &'static str>> {
    let mut texts = before.clone();
    let mut hit = false;
    for (_, t) in &mut texts {
        let edits = find(t);
        hit |= !edits.is_empty();
        *t = apply(t, edits);
    }
    if !hit {
        return None;
    }
    proof_feature(before, li)?;
    if !attempt(&texts) {
        return Some(Err(what));
    }
    Some(Ok(what.into()))
}

fn off() -> String {
    format!("#[cfg(not(feature = \"{PROOF_FEATURE}\"))]")
}

fn on() -> String {
    format!("#[cfg(feature = \"{PROOF_FEATURE}\")]")
}

fn squeeze(t: &impl quote::ToTokens) -> String {
    toks(t).replace(' ', "")
}

/// `mod x { struct Lazy { data: AtomicPtr<T>, create: F, owned: PhantomData<Box<T>> } .. }`: tür ve gösterici izleyen
/// impl'leri kapanır, ikizi aynı modüle yazılır.
fn lazy_edits(text: &str) -> Vec<Edit> {
    let Some(ast) = text.contains("AtomicPtr<T>").then(|| syn::parse_file(text).ok()).flatten() else { return vec![] };
    let mut all = vec![];
    items_deep(&ast.items, &mut all);
    for m in ast.items.iter().chain(all) {
        let syn::Item::Mod(syn::ItemMod { content: Some((brace, items)), .. }) = m else { continue };
        let known = items.iter().find_map(|i| match i {
            syn::Item::Struct(s) if s.fields.iter().map(|f| squeeze(&f.ty)).eq(["AtomicPtr<T>", "F", "PhantomData<Box<T>>"]) => Some(s),
            _ => None,
        });
        let Some(s) = known else { continue };
        let (name, vis) = (s.ident.to_string(), &text[s.vis.span().byte_range()]);
        let mut out: Vec<Edit> = vec![];
        let mut found = vec![];
        for i in items {
            let attrs = match i {
                syn::Item::Struct(x) if x.ident == s.ident => &x.attrs,
                syn::Item::Impl(im) if squeeze(&im.self_ty).starts_with(&format!("{name}<")) => {
                    if im.trait_.as_ref().is_some_and(|(_, p, _)| squeeze(p).ends_with("Debug")) {
                        continue;
                    }
                    found.extend(im.items.iter().filter_map(|x| if let syn::ImplItem::Fn(f) = x { Some(f.sig.ident.to_string()) } else { None }));
                    &im.attrs
                }
                _ => continue,
            };
            let at = start_of(attrs, i.span());
            out.push((at..at, format!("{}\n    ", off())));
        }
        if toks(m).contains(PROOF_FEATURE) || found != ["new", "get", "poll", "drop"] {
            continue;
        }
        let end = brace.span.close().byte_range().start;
        out.push((end..end, LAZY.replace("NAME", &name).replace("VIS", vis).replace("ON\n", &(on() + "\n"))));
        return out;
    }
    vec![]
}

const LAZY: &str = r#"
    // rust2rattle: kanıtlı hedefte değer ham göstericide değil, `OnceLock`'ta. Yarışta ilk konan kalır.
    ON
    VIS struct NAME<T, F> {
        data: ::std::sync::OnceLock<T>,
        create: F,
    }

    ON
    impl<T, F> NAME<T, F> {
        VIS const fn new(create: F) -> NAME<T, F> {
            NAME { data: ::std::sync::OnceLock::new(), create }
        }
    }

    ON
    impl<T, F: Fn() -> T> NAME<T, F> {
        VIS fn get(&self) -> &T {
            if let Some(data) = self.data.get() {
                return data;
            }
            // Kurulum kilit dışında: kendini çağırırsa takılmaz.
            let data = (self.create)();
            let _ = self.data.set(data);
            match self.data.get() {
                Some(data) => data,
                None => unreachable!(),
            }
        }

        fn poll(&self) -> Option<&T> {
            self.data.get()
        }
    }
"#;

/// Sahibin değeri kanıtlı hedefte ham hücrede değil, kilitli bir gözde durur: bekçi onu alır, düşerken aynı göze koyar.
/// Sahip yine kendi değerini geri alır.
fn pool_edits(text: &str) -> Vec<Edit> {
    if !text.contains("owner_val: UnsafeCell<Option<T>>,") || text.contains("rust2rattle: sahibin gözü") {
        return vec![];
    }
    let (off, on) = (off(), on());
    // Eski ve kanıtlı hâl yan yana. Her parça bir kez geçmeli, yoksa bilinen biçim değildir.
    let two = |old: &str, new: &str| format!("{off}\n{{ {old} }}\n{on}\n{{ {new} }}");
    let arm = |t: &str| (t.to_string(), two(t, "unreachable!()"));
    let both = |old: &str, new: &str| (old.to_string(), format!("{off}\n        {old}\n        {on}\n        {new}"));
    // Denetimsiz erişim kuralı önce koştuysa son çağrı onun yardımcısıdır.
    let get = |by: &str| {
        let raw = format!("(*self.pool.owner_val.get()).{by}().unwrap_unchecked()");
        if text.contains(&raw) { raw } else { format!("crate::__r2r_denetim::some((*self.pool.owner_val.get()).{by}())") }
    };
    let owned = "PoolGuard { pool: self, value: Err(caller), discard: false }";
    let guard = |discard: &str| {
        let old = format!("PoolGuard {{ pool: self, value: Ok(value), discard: {discard} }}");
        (old.clone(), two(&old, &format!("PoolGuard {{ pool: self, value: Ok(value), discard: {discard}, owner: THREAD_ID_UNOWNED }}")))
    };
    let first = "*self.owner_val.get() = Some((self.create)());";
    let changes = [
        both("owner_val: UnsafeCell<Option<T>>,", "owner_val: Mutex<Option<Box<T>>>, // rust2rattle: sahibin gözü"),
        both("let owner_val = UnsafeCell::new(None);", "let owner_val = Mutex::new(None);"),
        (first.to_string(), two(first, "self.r2r_keep(Box::new((self.create)()));")),
        (
            owned.to_string(),
            two(
                owned,
                "let kept = match self.owner_val.lock() { Ok(mut slot) => slot.take(), Err(e) => e.into_inner().take() };
                let value = match kept { Some(value) => value, None => Box::new((self.create)()) };
                PoolGuard { pool: self, value: Ok(value), discard: false, owner: caller }",
            ),
        ),
        guard("false"),
        guard("true"),
        arm(&get("as_ref")),
        arm(&get("as_mut")),
    ];
    let mut out: Vec<Edit> = vec![];
    for (from, to) in changes {
        let mut at = text.match_indices(&from);
        let (Some((i, _)), None) = (at.next(), at.next()) else { return vec![] };
        out.push((i..i + from.len(), to));
    }
    let Ok(ast) = syn::parse_file(text) else { return vec![] };
    let mut all = vec![];
    items_deep(&ast.items, &mut all);
    let mut done = [false; 3];
    for i in ast.items.iter().chain(all) {
        match i {
            // Bekçi, değerin sahibin gözünden geldiğini bilir.
            syn::Item::Struct(s) if s.ident == "PoolGuard" && s.fields.iter().map(|f| squeeze(&f.ty)).eq(["&'aPool<T,F>", "Result<Box<T>,usize>", "bool"]) => {
                let syn::Fields::Named(f) = &s.fields else { continue };
                let at = f.brace_token.span.close().byte_range().start;
                out.push((at..at, format!("    {on}\n        owner: usize,\n    ")));
                done[0] = true;
            }
            syn::Item::Impl(im) if im.trait_.is_none() => {
                for x in &im.items {
                    let syn::ImplItem::Fn(f) = x else { continue };
                    if f.sig.ident == "guard_owned" {
                        let at = start_of(&f.attrs, f.span());
                        out.push((
                            at..at,
                            format!(
                                "{on}\n        fn r2r_keep(&self, value: Box<T>) {{
            match self.owner_val.lock() {{
                Ok(mut slot) => *slot = Some(value),
                Err(e) => *e.into_inner() = Some(value),
            }}
        }}\n\n        "
                            ),
                        ));
                        done[1] = true;
                    }
                    if f.sig.ident == "put_imp"
                        && let Some(at) = text[f.span().byte_range()].find("Ok(value) => {").map(|a| f.span().byte_range().start + a + "Ok(value) => {".len())
                    {
                        out.push((
                            at..at,
                            format!(
                                "
                    {on}
                    if self.owner != THREAD_ID_UNOWNED {{
                        self.pool.r2r_keep(value);
                        self.pool.owner.store(self.owner, Ordering::Release);
                        return;
                    }}"
                            ),
                        ));
                        done[2] = true;
                    }
                }
            }
            _ => {}
        }
    }
    if done == [true; 3] { out } else { vec![] }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lazy_is_a_once_lock_when_proved() {
        let t = "mod lazy { pub(super) struct Lazy<T, F> { data: AtomicPtr<T>, create: F, owned: PhantomData<Box<T>>, }
unsafe impl<T: Send + Sync, F: Send + Sync> Sync for Lazy<T, F> {}
impl<T, F> Lazy<T, F> { pub(super) const fn new(create: F) -> Lazy<T, F> { a() } }
impl<T, F: Fn() -> T> Lazy<T, F> { pub(super) fn get(&self) -> &T { b() } fn poll(&self) -> Option<&T> { c() } }
impl<T: fmt::Debug, F: Fn() -> T> fmt::Debug for Lazy<T, F> {}
impl<T, F> Drop for Lazy<T, F> { fn drop(&mut self) {} } }";
        let new = apply(t, lazy_edits(t));
        syn::parse_file(&new).unwrap();
        assert!(new.matches("#[cfg(not(").count() == 5 && new.contains("pub(super) struct Lazy<T, F> {\n        data: ::std::sync::OnceLock<T>"), "{new}");
        assert!(lazy_edits(&new).is_empty());
    }
}
