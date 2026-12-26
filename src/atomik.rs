//! crossbeam-utils'in `AtomicCell<T>`'si: değeri boyuna göre bir atomik tipin gösterimiyle ya da sıra numaralı bir kilitle,
//! ham göstericiden okur; `ShardedLock<T>`'si sekiz kilidin arkasındaki ham bir hücreyi açar. Kanıtlı hedefte değer bir `Mutex`'tedir: yöntemlerin sonuçları aynıdır, kilitsiz değildir
//! (`is_lock_free` `false` der) ve ham gösterici veren `as_ptr` ile `const` olan `into_inner`'ın `const`'u orada yoktur.

use crate::dilim::Texts;
use crate::sargi::start_of;
use crate::soyut::{Edit, PROOF_FEATURE, apply, each_crate, proof_feature, toks};
use std::path::Path;
use syn::spanned::Spanned;

/// Tanınan modül: dosyası, içinde aranan parçalar, adı, kanıtlı ikizi, söylenecek söz.
struct Kind {
    file: &'static str,
    marks: &'static [&'static str],
    name: &'static str,
    twin: &'static str,
    done: &'static str,
}

const KINDS: [Kind; 2] = [
    Kind {
        file: "atomic_cell.rs",
        marks: &[
            "pub struct AtomicCell<T> {",
            "value: UnsafeCell<MaybeUninit<T>>,",
            "pub fn fetch_update<F>(&self",
            "impl AtomicCell<bool> {",
            "unsafe { atomic_swap(self.as_ptr(), val) }",
        ],
        name: "atomic_cell",
        twin: CELL,
        done: "`AtomicCell` kanıtlı hedefte kilitli değer (`as_ptr` orada yok)",
    },
    Kind {
        file: "sharded_lock.rs",
        marks: &[
            "pub struct ShardedLock<T: ?Sized> {",
            "write_guard: UnsafeCell<MaybeUninit<RwLockWriteGuard<'static, ()>>>,",
            "shards: Box<[CachePadded<Shard>]>,",
            "pub fn try_write(&self) -> TryLockResult<ShardedLockWriteGuard<'_, T>>",
        ],
        name: "sharded_lock",
        twin: SHARDED,
        done: "`ShardedLock` kanıtlı hedefte tek bir `RwLock`",
    },
];

pub(crate) fn run(root: &Path) -> Vec<String> {
    let mut out = vec![];
    for k in &KINDS {
        out.extend(each_crate(root, |before: &Texts, li, attempt| {
            // Tür tanınan biçimde değilse dokunulmaz.
            before.iter().find(|(f, t)| f.ends_with(k.file) && k.marks.iter().all(|m| t.contains(m)))?;
            let mut texts = before.clone();
            let decl = format!("mod {};", k.name);
            let (_, t) = texts.iter_mut().find(|(_, t)| t.contains(&decl))?;
            let edits = module_edits(t, k);
            if edits.is_empty() {
                return None;
            }
            *t = apply(t, edits);
            proof_feature(before, li)?;
            Some(if attempt(&texts) { Ok(k.done.into()) } else { Err(k.done) })
        }));
    }
    out.extend(each_crate(root, |before: &Texts, li, attempt| {
        let mut texts = before.clone();
        let mut done = vec![];
        for (what, find) in SMALL {
            for (_, t) in &mut texts {
                let edits = find(t, before);
                if !edits.is_empty() {
                    *t = apply(t, edits);
                    done.push(what);
                }
            }
        }
        if done.is_empty() {
            return None;
        }
        proof_feature(before, li)?;
        Some(if attempt(&texts) { Ok(format!("kanıtlı hedefte {}", done.join("; "))) } else { Err("eşzamanlılık parçaları kanıtlı hedefte güvenli yazılamadı") })
    }));
    out
}

type Small = (&'static str, fn(&str, &Texts) -> Vec<Edit>);

const SMALL: [Small; 3] = [
    ("`WaitGroup::wait` alanını ham okumaz, kopyalayıp kendini bırakır", |t, _| {
        let read = "let inner = unsafe {
            let slf = ManuallyDrop::new(self);
            core::ptr::read(&slf.inner)
        };";
        let (from, to) = ("if inner.count.fetch_sub(1, Ordering::AcqRel) == 1 {", "inner.cvar.notify_all();\n            return;\n        }");
        let Some(at) = t.find(read) else { return vec![] };
        let Some(last) = t[at..].find(from).map(|i| at + i) else { return vec![] };
        let Some(end) = t[last..].find(to).map(|i| last + i + to.len()) else { return vec![] };
        // Bırakılınca olan zaten budur: sayacı düşürür, sonuncuysa bekleyenleri uyandırır; sonuncu olan döngüde beklemez.
        let drops = "fn drop(&mut self) { if self . inner . count . fetch_sub (1 , Ordering :: Release) == 1 { drop (self . inner . lock . lock () . unwrap ()) ; self . inner . cvar . notify_all () ; } }";
        let same = |a: &str, b: &str| a.split_whitespace().collect::<String>() == b.split_whitespace().collect::<String>();
        let known = syn::parse_file(t).is_ok_and(|f| {
            f.items.iter().any(|i| {
                matches!(i, syn::Item::Impl(im) if im.trait_.as_ref().is_some_and(|(_, p, _)| p.is_ident("Drop"))
                    && im.items.iter().any(|x| matches!(x, syn::ImplItem::Fn(f) if same(&toks(f), drops))))
            })
        });
        if !known {
            return vec![];
        }
        let (off, on) = gates();
        vec![
            (at..at, format!("{off}\n        ")),
            (last..last, format!("{off}\n        ")),
            (end..end, format!("\n        {on}\n        let inner = self.inner.clone();\n        {on}\n        drop(self);")),
        ]
    }),
    ("`Unparker`'ın ham gösterici çevirileri yok", |t, _| {
        if !t.contains("inner: Arc::from_raw(ptr.cast::<Inner>()),") || !t.contains("Arc::into_raw(this.inner).cast::<()>()") {
            return vec![];
        }
        let mut out = methods(t, "Unparker", &["into_raw", "from_raw"]);
        out.extend(methods(t, "Parker", &["into_raw", "from_raw"]));
        out
    }),
    // Ödünç alan kapanışın ömrü `transmute` ile silinir; std'nin `thread::scope`'u aynı işi görür.
    ("`thread` modülü (`scope`) yok, std'ninki var", |t, all| {
        if !all.iter().any(|(f, x)| f.ends_with("thread.rs") && x.contains("unsafe { mem::transmute(closure) }") && x.contains("pub struct Scope<'env>")) {
            return vec![];
        }
        let Ok(ast) = syn::parse_file(t) else { return vec![] };
        let gone = ast.items.iter().filter_map(|i| if let syn::Item::Mod(m) = i { Some(m) } else { None });
        gone.filter(|m| m.ident == "thread" && m.content.is_none() && !toks(m).contains(PROOF_FEATURE))
            .map(|m| start_of(&m.attrs, m.span()))
            .map(|at| (at..at, format!("{}\n", gates().0)))
            .collect()
    }),
];

fn gates() -> (String, String) {
    (format!("#[cfg(not(feature = \"{PROOF_FEATURE}\"))]"), format!("#[cfg(feature = \"{PROOF_FEATURE}\")]"))
}

/// Türün kendi impl'indeki bu adlı yöntemler kapanır.
fn methods(text: &str, ty: &str, names: &[&str]) -> Vec<Edit> {
    let Ok(ast) = syn::parse_file(text) else { return vec![] };
    let mut out = vec![];
    for i in &ast.items {
        let syn::Item::Impl(im) = i else { continue };
        if im.trait_.is_some() || toks(&im.self_ty) != ty {
            continue;
        }
        for x in &im.items {
            if let syn::ImplItem::Fn(f) = x
                && names.iter().any(|n| f.sig.ident == n)
                && !toks(f).contains(PROOF_FEATURE)
            {
                let at = start_of(&f.attrs, f.span());
                out.push((at..at, format!("{}\n    ", gates().0)));
            }
        }
    }
    out
}

fn module_edits(text: &str, k: &Kind) -> Vec<Edit> {
    if text.contains(k.twin) {
        return vec![];
    }
    let Ok(ast) = syn::parse_file(text) else { return vec![] };
    let decl = format!("mod {};", k.name);
    let mut out = vec![];
    for i in &ast.items {
        let syn::Item::Mod(m) = i else { continue };
        if m.ident == k.name && m.content.is_none() && matches!(m.vis, syn::Visibility::Inherited) {
            let r = m.span().byte_range();
            let at = start_of(&m.attrs, m.span());
            let attrs = &text[at..r.end - decl.len()];
            out.push((at..r.end, format!("#[cfg(not(feature = \"{PROOF_FEATURE}\"))]\n{attrs}{decl}\n{attrs}#[cfg(feature = \"{PROOF_FEATURE}\")]\n{}", k.twin)));
        }
    }
    out
}

const SHARDED: &str = r#"/// rust2rattle: kanıtlı hedefin `ShardedLock`'u, sekiz yerine tek kilit. Okuyanlar birbirini beklemez, yazan yalnızdır.
mod sharded_lock {
    use ::core::fmt;
    use ::core::ops::{Deref, DerefMut};
    use ::std::sync::{LockResult, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard, TryLockError, TryLockResult};

    /// A sharded reader-writer lock.
    pub struct ShardedLock<T: ?Sized> {
        value: RwLock<T>,
    }

    impl<T> ShardedLock<T> {
        /// Creates a new sharded reader-writer lock.
        pub fn new(value: T) -> ShardedLock<T> {
            ShardedLock { value: RwLock::new(value) }
        }

        /// Consumes this lock, returning the underlying data.
        pub fn into_inner(self) -> LockResult<T> {
            self.value.into_inner()
        }
    }

    impl<T: ?Sized> ShardedLock<T> {
        /// Returns `true` if the lock is poisoned.
        pub fn is_poisoned(&self) -> bool {
            self.value.is_poisoned()
        }

        /// Returns a mutable reference to the underlying data.
        pub fn get_mut(&mut self) -> LockResult<&mut T> {
            self.value.get_mut()
        }

        /// Attempts to acquire this lock with shared read access.
        pub fn try_read(&self) -> TryLockResult<ShardedLockReadGuard<'_, T>> {
            match self.value.try_read() {
                Ok(guard) => Ok(ShardedLockReadGuard { guard }),
                Err(TryLockError::Poisoned(e)) => Err(TryLockError::Poisoned(PoisonError::new(ShardedLockReadGuard { guard: e.into_inner() }))),
                Err(TryLockError::WouldBlock) => Err(TryLockError::WouldBlock),
            }
        }

        /// Locks with shared read access, blocking the current thread until it can be acquired.
        pub fn read(&self) -> LockResult<ShardedLockReadGuard<'_, T>> {
            match self.value.read() {
                Ok(guard) => Ok(ShardedLockReadGuard { guard }),
                Err(e) => Err(PoisonError::new(ShardedLockReadGuard { guard: e.into_inner() })),
            }
        }

        /// Attempts to acquire this lock with exclusive write access.
        pub fn try_write(&self) -> TryLockResult<ShardedLockWriteGuard<'_, T>> {
            match self.value.try_write() {
                Ok(guard) => Ok(ShardedLockWriteGuard { guard }),
                Err(TryLockError::Poisoned(e)) => Err(TryLockError::Poisoned(PoisonError::new(ShardedLockWriteGuard { guard: e.into_inner() }))),
                Err(TryLockError::WouldBlock) => Err(TryLockError::WouldBlock),
            }
        }

        /// Locks with exclusive write access, blocking the current thread until it can be acquired.
        pub fn write(&self) -> LockResult<ShardedLockWriteGuard<'_, T>> {
            match self.value.write() {
                Ok(guard) => Ok(ShardedLockWriteGuard { guard }),
                Err(e) => Err(PoisonError::new(ShardedLockWriteGuard { guard: e.into_inner() })),
            }
        }
    }

    impl<T: ?Sized + fmt::Debug> fmt::Debug for ShardedLock<T> {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            match self.try_read() {
                Ok(guard) => f.debug_struct("ShardedLock").field("data", &&*guard).finish(),
                Err(TryLockError::Poisoned(err)) => f.debug_struct("ShardedLock").field("data", &&**err.get_ref()).finish(),
                Err(TryLockError::WouldBlock) => f.debug_struct("ShardedLock").field("data", &format_args!("<locked>")).finish(),
            }
        }
    }

    impl<T: Default> Default for ShardedLock<T> {
        fn default() -> ShardedLock<T> {
            ShardedLock::new(Default::default())
        }
    }

    impl<T> From<T> for ShardedLock<T> {
        fn from(t: T) -> Self {
            ShardedLock::new(t)
        }
    }

    /// A guard used to release the shared read access of a [`ShardedLock`] when dropped.
    pub struct ShardedLockReadGuard<'a, T: ?Sized> {
        guard: RwLockReadGuard<'a, T>,
    }

    impl<T: ?Sized> Deref for ShardedLockReadGuard<'_, T> {
        type Target = T;

        fn deref(&self) -> &T {
            &self.guard
        }
    }

    impl<T: ?Sized + fmt::Debug> fmt::Debug for ShardedLockReadGuard<'_, T> {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.debug_struct("ShardedLockReadGuard").field("data", &&**self).finish()
        }
    }

    impl<T: ?Sized + fmt::Display> fmt::Display for ShardedLockReadGuard<'_, T> {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            (**self).fmt(f)
        }
    }

    /// A guard used to release the exclusive write access of a [`ShardedLock`] when dropped.
    pub struct ShardedLockWriteGuard<'a, T: ?Sized> {
        guard: RwLockWriteGuard<'a, T>,
    }

    impl<T: ?Sized + fmt::Debug> fmt::Debug for ShardedLockWriteGuard<'_, T> {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.debug_struct("ShardedLockWriteGuard").field("data", &&**self).finish()
        }
    }

    impl<T: ?Sized + fmt::Display> fmt::Display for ShardedLockWriteGuard<'_, T> {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            (**self).fmt(f)
        }
    }

    impl<T: ?Sized> Deref for ShardedLockWriteGuard<'_, T> {
        type Target = T;

        fn deref(&self) -> &T {
            &self.guard
        }
    }

    impl<T: ?Sized> DerefMut for ShardedLockWriteGuard<'_, T> {
        fn deref_mut(&mut self) -> &mut T {
            &mut self.guard
        }
    }
}"#;

const CELL: &str = r#"/// rust2rattle: kanıtlı hedefin `AtomicCell`'i, değeri kilit altında tutar.
mod atomic_cell {
    use ::core::fmt;
    use ::std::sync::{Mutex, MutexGuard};

    /// A thread-safe mutable memory location.
    pub struct AtomicCell<T> {
        value: Mutex<T>,
    }

    impl<T> AtomicCell<T> {
        /// Creates a new atomic cell initialized with `val`.
        pub const fn new(val: T) -> AtomicCell<T> {
            AtomicCell { value: Mutex::new(val) }
        }

        fn open(&self) -> MutexGuard<'_, T> {
            match self.value.lock() {
                Ok(v) => v,
                Err(e) => e.into_inner(),
            }
        }

        /// Consumes the atomic and returns the contained value.
        pub fn into_inner(self) -> T {
            match self.value.into_inner() {
                Ok(v) => v,
                Err(e) => e.into_inner(),
            }
        }

        /// Returns `true` if operations on values of this type are lock-free.
        pub const fn is_lock_free() -> bool {
            false
        }

        /// Stores `val` into the atomic cell.
        pub fn store(&self, val: T) {
            // Eski değer kilit bırakıldıktan sonra düşer.
            drop(self.swap(val));
        }

        /// Stores `val` into the atomic cell and returns the previous value.
        pub fn swap(&self, val: T) -> T {
            let mut now = self.open();
            ::core::mem::replace(&mut *now, val)
        }
    }

    impl<T: Default> AtomicCell<T> {
        /// Takes the value of the atomic cell, leaving `Default::default()` in its place.
        pub fn take(&self) -> T {
            self.swap(Default::default())
        }
    }

    impl<T: Copy> AtomicCell<T> {
        /// Loads a value from the atomic cell.
        pub fn load(&self) -> T {
            *self.open()
        }
    }

    impl<T: Copy + Eq> AtomicCell<T> {
        /// If the current value equals `current`, stores `new` into the atomic cell.
        #[deprecated(note = "Use `compare_exchange` instead")]
        pub fn compare_and_swap(&self, current: T, new: T) -> T {
            match self.compare_exchange(current, new) {
                Ok(v) => v,
                Err(v) => v,
            }
        }

        /// If the current value equals `current`, stores `new` into the atomic cell.
        pub fn compare_exchange(&self, current: T, new: T) -> Result<T, T> {
            let mut now = self.open();
            let old = *now;
            if old == current {
                *now = new;
                Ok(old)
            } else {
                Err(old)
            }
        }

        /// Fetches the value, and applies a function to it that returns an optional new value.
        pub fn fetch_update<F>(&self, mut f: F) -> Result<T, T>
        where
            F: FnMut(T) -> Option<T>,
        {
            let mut prev = self.load();
            while let Some(next) = f(prev) {
                match self.compare_exchange(prev, next) {
                    Ok(x) => return Ok(x),
                    Err(next_prev) => prev = next_prev,
                }
            }
            Err(prev)
        }
    }

    macro_rules! numbers {
        ($($t:ty)*) => {$(
            impl AtomicCell<$t> {
                /// Increments the current value by `val` and returns the previous value.
                pub fn fetch_add(&self, val: $t) -> $t {
                    let mut now = self.open();
                    let old = *now;
                    *now = old.wrapping_add(val);
                    old
                }

                /// Decrements the current value by `val` and returns the previous value.
                pub fn fetch_sub(&self, val: $t) -> $t {
                    let mut now = self.open();
                    let old = *now;
                    *now = old.wrapping_sub(val);
                    old
                }

                /// Applies the maximum of the current value and `val`, and returns the previous value.
                pub fn fetch_max(&self, val: $t) -> $t {
                    let mut now = self.open();
                    let old = *now;
                    *now = if old > val { old } else { val };
                    old
                }

                /// Applies the minimum of the current value and `val`, and returns the previous value.
                pub fn fetch_min(&self, val: $t) -> $t {
                    let mut now = self.open();
                    let old = *now;
                    *now = if old < val { old } else { val };
                    old
                }
            }
        )*};
    }

    macro_rules! bits {
        ($($t:ty)*) => {$(
            impl AtomicCell<$t> {
                /// Applies bitwise "and" to the current value and returns the previous value.
                pub fn fetch_and(&self, val: $t) -> $t {
                    let mut now = self.open();
                    let old = *now;
                    *now = old & val;
                    old
                }

                /// Applies bitwise "nand" to the current value and returns the previous value.
                pub fn fetch_nand(&self, val: $t) -> $t {
                    let mut now = self.open();
                    let old = *now;
                    *now = !(old & val);
                    old
                }

                /// Applies bitwise "or" to the current value and returns the previous value.
                pub fn fetch_or(&self, val: $t) -> $t {
                    let mut now = self.open();
                    let old = *now;
                    *now = old | val;
                    old
                }

                /// Applies bitwise "xor" to the current value and returns the previous value.
                pub fn fetch_xor(&self, val: $t) -> $t {
                    let mut now = self.open();
                    let old = *now;
                    *now = old ^ val;
                    old
                }
            }
        )*};
    }

    numbers! { u8 i8 u16 i16 u32 i32 u64 i64 u128 i128 usize isize }
    bits! { u8 i8 u16 i16 u32 i32 u64 i64 u128 i128 usize isize bool }

    impl<T: Default> Default for AtomicCell<T> {
        fn default() -> AtomicCell<T> {
            AtomicCell::new(T::default())
        }
    }

    impl<T> From<T> for AtomicCell<T> {
        fn from(val: T) -> AtomicCell<T> {
            AtomicCell::new(val)
        }
    }

    impl<T: Copy + fmt::Debug> fmt::Debug for AtomicCell<T> {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.debug_struct("AtomicCell").field("value", &self.load()).finish()
        }
    }
}"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_modules_get_a_locked_twin() {
        for k in &KINDS {
            let t = format!("#[cfg(target_has_atomic = \"ptr\")]\nmod {};\nmod other;\n", k.name);
            let new = apply(&t, module_edits(&t, k));
            syn::parse_file(&new).unwrap();
            assert!(new.matches(&format!("mod {}", k.name)).count() == 2 && new.matches("target_has_atomic").count() == 2, "{new}");
            assert!(module_edits(&new, k).is_empty() && !k.marks.iter().all(|m| k.twin.contains(m)));
        }
    }
}
