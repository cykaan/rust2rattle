//! Elle kurulmuş kilitler (futures): `AtomicBool` + `UnsafeCell` deneme kilidi, `AtomicPtr` düğümlü çok üreticili kuyruk,
//! `AtomicUsize` durumlu `AtomicWaker`. Hepsinin değeri `UnsafeCell`'den ham göstericiyle alınır. Kanıtlı hedefte üçü de std
//! `Mutex`'iyle kurulur: aynı yöntemler, aynı sıra; yalnız bekleme biçimi değişir.

use crate::dilim::Texts;
use crate::sargi::start_of;
use crate::soyut::{Edit, PROOF_FEATURE, apply, each_crate, proof_feature, toks};
use std::path::Path;
use syn::spanned::Spanned;

pub(crate) fn run(root: &Path) -> Vec<String> {
    each_crate(root, locks)
}

struct Kind {
    /// Dosyayı tanıtan parçalar (boşluksuz).
    marks: &'static [&'static str],
    /// Kanıtlı hedefte kapanan türler; impl'leriyle birlikte.
    types: &'static [&'static str],
    /// Kapanan türün, ikizde aynen kalan impl'leri.
    kept: &'static [&'static str],
    twin: &'static str,
}

const KINDS: &[Kind] = &[
    Kind {
        marks: &["structLock<T>{locked:AtomicBool,data:UnsafeCell<T>,}", "structTryLock<'a,T>{__ptr:&'aLock<T>,}", "fntry_lock(&self)->Option<TryLock<'_,T>>"],
        types: &["Lock", "TryLock"],
        kept: &[],
        twin: r#"

// rust2rattle: kanıtlı hedefte kilit, değeri içinden alınan bir `Mutex<Option<T>>`; boşsa başkasındadır.
#[cfg(feature = "r2r_kanit")]
#[derive(Debug)]
pub(crate) struct Lock<T> {
    data: @std::sync::Mutex<Option<T>>,
}

#[cfg(feature = "r2r_kanit")]
pub(crate) struct TryLock<'a, T> {
    lock: &'a Lock<T>,
    value: Option<T>,
}

#[cfg(feature = "r2r_kanit")]
impl<T> Lock<T> {
    pub(crate) fn new(t: T) -> Self {
        Self { data: @std::sync::Mutex::new(Some(t)) }
    }

    pub(crate) fn try_lock(&self) -> Option<TryLock<'_, T>> {
        let value = match self.data.lock() {
            Ok(mut data) => data.take(),
            Err(e) => e.into_inner().take(),
        };
        value.map(|value| TryLock { lock: self, value: Some(value) })
    }
}

#[cfg(feature = "r2r_kanit")]
impl<T> Deref for TryLock<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        match &self.value {
            Some(value) => value,
            None => unreachable!(),
        }
    }
}

#[cfg(feature = "r2r_kanit")]
impl<T> DerefMut for TryLock<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        match &mut self.value {
            Some(value) => value,
            None => unreachable!(),
        }
    }
}

#[cfg(feature = "r2r_kanit")]
impl<T> Drop for TryLock<'_, T> {
    fn drop(&mut self) {
        let value = self.value.take();
        match self.lock.data.lock() {
            Ok(mut data) => *data = value,
            Err(e) => *e.into_inner() = value,
        }
    }
}
"#,
    },
    Kind {
        marks: &["structQueue<T>{head:AtomicPtr<Node<T>>,tail:UnsafeCell<*mutNode<T>>,}", "unsafefnpop_spin(&self)->Option<T>"],
        types: &["Queue", "Node", "PopResult"],
        kept: &[],
        twin: r#"

// rust2rattle: kanıtlı hedefte kuyruk bir `Mutex<VecDeque<T>>`; araya giren üretici olmadığı için beklemeden biter.
#[cfg(feature = "r2r_kanit")]
pub(super) struct Queue<T> {
    items: @std::sync::Mutex<@std::collections::VecDeque<T>>,
}

#[cfg(feature = "r2r_kanit")]
impl<T> Queue<T> {
    pub(super) fn new() -> Self {
        Self { items: @std::sync::Mutex::new(@std::collections::VecDeque::new()) }
    }

    pub(super) fn push(&self, t: T) {
        match self.items.lock() {
            Ok(mut items) => items.push_back(t),
            Err(e) => e.into_inner().push_back(t),
        }
    }

    pub(super) fn pop_spin(&self) -> Option<T> {
        match self.items.lock() {
            Ok(mut items) => items.pop_front(),
            Err(e) => e.into_inner().pop_front(),
        }
    }
}
"#,
    },
    Kind {
        marks: &["structAtomicWaker{state:AtomicUsize,waker:UnsafeCell<Option<Waker>>,}", "pubfnregister(&self,waker:&Waker)", "pubfntake(&self)->Option<Waker>"],
        types: &["AtomicWaker"],
        kept: &["Default", "fmt::Debug"],
        twin: r#"

// rust2rattle: kanıtlı hedefte elle tutulan durumun yerine `Mutex<Option<Waker>>`.
/// A synchronization primitive for task wakeup.
#[cfg(feature = "r2r_kanit")]
pub struct AtomicWaker {
    waker: @std::sync::Mutex<Option<Waker>>,
}

#[cfg(feature = "r2r_kanit")]
impl AtomicWaker {
    /// Create an `AtomicWaker`.
    pub const fn new() -> Self {
        Self { waker: @std::sync::Mutex::new(None) }
    }

    fn r2r_change(&self, new: Option<Waker>) -> Option<Waker> {
        match self.waker.lock() {
            Ok(mut waker) => core::mem::replace(&mut *waker, new),
            Err(e) => core::mem::replace(&mut *e.into_inner(), new),
        }
    }

    /// Registers the waker to be notified on calls to `wake`.
    pub fn register(&self, waker: &Waker) {
        // Eski uyandırıcı kilit bırakıldıktan sonra düşer.
        drop(self.r2r_change(Some(waker.clone())));
    }

    /// Calls `wake` on the last `Waker` passed to `register`.
    pub fn wake(&self) {
        if let Some(waker) = self.take() {
            waker.wake();
        }
    }

    /// Returns the last `Waker` passed to `register`, so that the user can wake it.
    pub fn take(&self) -> Option<Waker> {
        self.r2r_change(None)
    }
}
"#,
    },
];

fn squeeze(t: &impl quote::ToTokens) -> String {
    toks(t).replace(' ', "")
}

fn locks(before: &Texts, li: usize, attempt: &dyn Fn(&Texts) -> bool) -> Option<Result<String, &'static str>> {
    let mut texts = before.clone();
    let mut said = vec![];
    // `no_std` crate'te std'nin adı değişik olabilir.
    let std_name = if texts[li].1.contains("extern crate std as __r2r_std;") {
        "::__r2r_std"
    } else if texts[li].1.contains("#![no_std]") {
        "crate::__r2r_kilit_std"
    } else {
        "::std"
    };
    for (_, t) in &mut texts {
        if let Some((name, new)) = replaced(t, std_name) {
            *t = new;
            said.push(name);
        }
    }
    if said.is_empty() {
        return None;
    }
    if std_name.starts_with("crate") {
        texts[li].1.push_str(&format!("\n#[cfg(feature = \"{PROOF_FEATURE}\")]\nextern crate std as __r2r_kilit_std;\n"));
    }
    proof_feature(before, li)?;
    if !attempt(&texts) {
        return Some(Err("elle kurulmuş kilit kanıtlı hedef için `Mutex` ile kurulamadı"));
    }
    Some(Ok(format!("elle kurulmuş kilitler kanıtlı hedefte std `Mutex`'iyle: `{}`", said.join("`, `"))))
}

fn replaced(text: &str, std_name: &str) -> Option<(&'static str, String)> {
    if !text.contains("UnsafeCell") {
        return None;
    }
    let ast = syn::parse_file(text).ok()?;
    let mut flat = String::new();
    for i in &ast.items {
        match i {
            syn::Item::Struct(s) => flat.push_str(&squeeze(&syn::ItemStruct { attrs: vec![], fields: bare(&s.fields), ..s.clone() })),
            other => flat.push_str(&squeeze(other)),
        }
    }
    let k = KINDS.iter().find(|k| k.marks.iter().all(|m| flat.contains(m)))?;
    if text.contains("r2r_kanit") {
        return None;
    }
    let mut out: Vec<Edit> = vec![];
    for i in &ast.items {
        let (attrs, hit) = match i {
            syn::Item::Struct(s) => (&s.attrs, k.types.contains(&s.ident.to_string().as_str())),
            syn::Item::Enum(e) => (&e.attrs, k.types.contains(&e.ident.to_string().as_str())),
            syn::Item::Use(u) => (&u.attrs, squeeze(&u.tree).starts_with("self::") && k.types.iter().any(|t| squeeze(&u.tree).contains(t))),
            syn::Item::Impl(im) => {
                let ty = squeeze(&im.self_ty);
                let tr = im.trait_.as_ref().map(|(_, p, _)| squeeze(p)).unwrap_or_default();
                (&im.attrs, k.types.contains(&ty.split('<').next().unwrap_or("")) && !k.kept.contains(&tr.as_str()))
            }
            _ => continue,
        };
        if hit {
            let at = start_of(attrs, i.span());
            out.push((at..at, format!("#[cfg(not(feature = \"{PROOF_FEATURE}\"))]\n")));
        }
    }
    Some((k.types[0], apply(text, out) + &k.twin.replace("@std", std_name)))
}

/// Alanların belge ve öznitelikleri olmadan hâli.
fn bare(f: &syn::Fields) -> syn::Fields {
    let mut f = f.clone();
    for x in &mut f {
        x.attrs.clear();
        x.vis = syn::Visibility::Inherited;
    }
    f
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locks_are_known_by_their_shape() {
        for k in KINDS {
            syn::parse_file(&k.twin.replace("@std", "::std")).unwrap();
        }
        let src = "use core::cell::UnsafeCell;
/// Kilit.
pub(crate) struct Lock<T> { locked: AtomicBool, /* değer */ data: UnsafeCell<T>, }
pub(crate) struct TryLock<'a, T> { __ptr: &'a Lock<T>, }
unsafe impl<T: Send> Sync for Lock<T> {}
impl<T> Lock<T> { pub(crate) fn try_lock(&self) -> Option<TryLock<'_, T>> { None } }";
        let (name, t) = replaced(src, "::std").unwrap();
        syn::parse_file(&t).unwrap();
        assert!(name == "Lock" && t.contains("#[cfg(not(feature = \"r2r_kanit\"))]\n/// Kilit.") && t.matches("#[cfg(not(").count() == 4, "{t}");
        assert!(replaced(&t, "::std").is_none());
    }
}
