//! Alanda ya da yerelde tutulan ham dilim göstericisi: `entries: *mut [Bucket<T>]` (http `Drain`, `RawLinks`).
//! Rattle'da boyutsuz tipe gösterici yok. Tip `crate::__r2r_dilim::Mut<T>` olur: Rust'ta `*mut [T]`'nin takma adı,
//! Rattle'da gösterici + uzunluk. `(*p)[i]` → `(*at(p, i))`: sınır denetimi aynı, başvuru kurulmaz.

use crate::dilim::{Texts, write_all};
use crate::sargi::{At, Fix, follow, read_error};
use crate::soyut::{Edit, apply, each_crate, toks};
use std::path::Path;
use syn::spanned::Spanned;
use syn::visit::{self, Visit};

pub(crate) fn run(root: &Path) -> Vec<String> {
    each_crate(root, slices)
}

const MODULE: &str = r#"
// rust2rattle: `*mut [T]` ve `*const [T]`; Rattle'da boyutsuz tipe gösterici yok, orada gösterici + uzunluk.
#[doc(hidden)]
#[allow(dead_code, missing_docs, missing_debug_implementations)]
pub(crate) mod __r2r_dilim {
    #[cfg(not(feature = "rattle"))]
    pub(crate) type Mut<T> = *mut [T];
    #[cfg(not(feature = "rattle"))]
    pub(crate) type Const<T> = *const [T];

    #[cfg(feature = "rattle")]
    pub(crate) struct Mut<T> {
        first: *mut T,
        count: usize,
    }
    #[cfg(feature = "rattle")]
    pub(crate) struct Const<T> {
        first: *const T,
        count: usize,
    }
    #[cfg(feature = "rattle")]
    impl<T> Clone for Mut<T> {
        fn clone(&self) -> Self {
            *self
        }
    }
    #[cfg(feature = "rattle")]
    impl<T> Copy for Mut<T> {}
    #[cfg(feature = "rattle")]
    impl<T> Clone for Const<T> {
        fn clone(&self) -> Self {
            *self
        }
    }
    #[cfg(feature = "rattle")]
    impl<T> Copy for Const<T> {}
    #[cfg(feature = "rattle")]
    impl<T> ::core::fmt::Debug for Mut<T> {
        fn fmt(&self, f: &mut ::core::fmt::Formatter<'_>) -> ::core::fmt::Result {
            ::core::fmt::Debug::fmt(&self.first, f)
        }
    }
    #[cfg(feature = "rattle")]
    impl<T> ::core::fmt::Debug for Const<T> {
        fn fmt(&self, f: &mut ::core::fmt::Formatter<'_>) -> ::core::fmt::Result {
            ::core::fmt::Debug::fmt(&self.first, f)
        }
    }

    #[cfg(not(feature = "rattle"))]
    #[inline]
    pub(crate) fn of_mut<T>(slice: &mut [T]) -> Mut<T> {
        slice
    }
    #[cfg(feature = "rattle")]
    #[inline]
    pub(crate) fn of_mut<T>(slice: &mut [T]) -> Mut<T> {
        let count = slice.len();
        Mut { first: slice.as_mut_ptr(), count }
    }
    #[cfg(not(feature = "rattle"))]
    #[inline]
    pub(crate) fn of<T>(slice: &[T]) -> Const<T> {
        slice
    }
    #[cfg(feature = "rattle")]
    #[inline]
    pub(crate) fn of<T>(slice: &[T]) -> Const<T> {
        Const { first: slice.as_ptr(), count: slice.len() }
    }

    #[inline]
    pub(crate) fn len_mut<T>(slice: Mut<T>) -> usize {
        #[cfg(not(feature = "rattle"))]
        return slice.len();
        #[cfg(feature = "rattle")]
        return slice.count;
    }
    #[inline]
    pub(crate) fn len<T>(slice: Const<T>) -> usize {
        #[cfg(not(feature = "rattle"))]
        return slice.len();
        #[cfg(feature = "rattle")]
        return slice.count;
    }

    /// `&raw mut (*slice)[index]`; dilime ya da öğeye başvuru kurmaz.
    #[inline]
    pub(crate) unsafe fn at_mut<T>(slice: Mut<T>, index: usize) -> *mut T {
        assert!(index < len_mut(slice), "index out of bounds");
        #[cfg(not(feature = "rattle"))]
        let first = slice as *mut T;
        #[cfg(feature = "rattle")]
        let first = slice.first;
        unsafe { first.add(index) }
    }
    #[inline]
    pub(crate) unsafe fn at<T>(slice: Const<T>, index: usize) -> *const T {
        assert!(index < len(slice), "index out of bounds");
        #[cfg(not(feature = "rattle"))]
        let first = slice as *const T;
        #[cfg(feature = "rattle")]
        let first = slice.first;
        unsafe { first.add(index) }
    }
}
"#;

/// `*mut [T]` → (değiştirilebilir mi, `T`)
fn slice_ptr(t: &syn::Type) -> Option<(bool, String)> {
    let syn::Type::Ptr(p) = t else { return None };
    let syn::Type::Slice(s) = &*p.elem else { return None };
    Some((p.mutability.is_some(), toks(&s.elem)))
}

fn slices(before: &Texts, li: usize, attempt: &dyn Fn(&Texts) -> bool) -> Option<Result<String, &'static str>> {
    struct V<'a> {
        text: &'a str,
        out: Vec<Edit>,
        /// Alanda duran tip var mı: yalnız geçici dönüşümü olan crate'e dokunulmaz (öteki kurallar çözüyor).
        kept: usize,
    }
    impl<'ast> Visit<'ast> for V<'_> {
        fn visit_field(&mut self, f: &'ast syn::Field) {
            self.kept += usize::from(slice_ptr(&f.ty).is_some());
            visit::visit_field(self, f);
        }
        fn visit_expr_cast(&mut self, c: &'ast syn::ExprCast) {
            if let Some((unique, _)) = slice_ptr(&c.ty)
                && !matches!(&*c.expr, syn::Expr::Cast(_))
            {
                let f = if unique { "of_mut" } else { "of" };
                let src = &self.text[c.expr.span().byte_range()];
                self.out.push((c.span().byte_range(), format!("crate::__r2r_dilim::{f}({src})")));
                return;
            }
            visit::visit_expr_cast(self, c);
        }
        fn visit_type(&mut self, t: &'ast syn::Type) {
            if let Some((unique, elem)) = slice_ptr(t) {
                let n = if unique { "Mut" } else { "Const" };
                self.out.push((t.span().byte_range(), format!("crate::__r2r_dilim::{n}<{elem}>")));
                return;
            }
            visit::visit_type(self, t);
        }
    }
    let mut kept = 0;
    let mut texts: Texts = before
        .iter()
        .map(|(f, t)| {
            let Ok(ast) = syn::parse_file(t) else { return (f.clone(), t.clone()) };
            let mut v = V { text: t, out: vec![], kept: 0 };
            v.visit_file(&ast);
            kept += v.kept;
            (f.clone(), apply(t, v.out))
        })
        .collect();
    if kept == 0 {
        return None;
    }
    texts[li].1.push_str(MODULE);
    let dir = before[li].0.parent()?.parent()?.to_path_buf();
    let toml = dir.join("Cargo.toml");
    crate::kapat::ensure_rattle_feature(&toml);
    crate::sistem::ensure_check_cfg(&toml);
    write_all(&texts);
    let used = follow(&dir, &|m| through(&dir, m));
    let done: Texts = texts.iter().map(|(f, _)| (f.clone(), std::fs::read_to_string(f).unwrap_or_default())).collect();
    if !attempt(&done) {
        crate::sargi::trace("r2r_dilimptr", &dir, &done);
        return Some(Err("alanda tutulan ham dilim göstericisi gösterici + uzunluğa çevrilemedi"));
    }
    Some(Ok(format!("{kept} alandaki ham dilim göstericisi (`*mut [T]`) Rattle'da gösterici + uzunluk ({used} kullanım yeri)")))
}

/// `(*p)[i]` ve `(*p).len()`: `*p` yapıda yok (E0614), tipini rustc söyler.
fn through(dir: &Path, m: &serde_json::Value) -> Option<Fix> {
    let At { code, text, file, src, range, .. } = read_error(dir, m)?;
    let unique = text.contains("`__r2r_dilim::Mut<") || text.contains("::Mut<") || text.contains("`Mut<");
    if code != "E0614" || !(unique || text.contains("Const<")) {
        return None;
    }
    struct V<'a> {
        src: &'a str,
        at: (usize, usize),
        unique: bool,
        out: Option<((usize, usize), String)>,
    }
    impl V<'_> {
        /// `(*p)`, yeri hatanın yeriyse `p`'nin metni.
        fn target(&self, e: &syn::Expr) -> Option<String> {
            // Hatanın yeri parantezli de olabilir.
            let is = |e: &syn::Expr| {
                let r = e.span().byte_range();
                (r.start, r.end) == self.at
            };
            let (mut e, mut hit) = (e, is(e));
            while let syn::Expr::Paren(p) = e {
                e = &p.expr;
                hit |= is(e);
            }
            let syn::Expr::Unary(u) = e else { return None };
            (matches!(u.op, syn::UnOp::Deref(_)) && hit).then(|| self.src[u.expr.span().byte_range()].to_string())
        }
    }
    impl<'ast> Visit<'ast> for V<'_> {
        fn visit_expr(&mut self, e: &'ast syn::Expr) {
            let r = e.span().byte_range();
            let (at, len) = if self.unique { ("at_mut", "len_mut") } else { ("at", "len") };
            match e {
                syn::Expr::Index(i) => {
                    if let Some(p) = self.target(&i.expr) {
                        let k = &self.src[i.index.span().byte_range()];
                        self.out = Some(((r.start, r.end), format!("(*crate::__r2r_dilim::{at}({p}, {k}))")));
                    }
                }
                syn::Expr::MethodCall(c) if c.method == "len" => {
                    if let Some(p) = self.target(&c.receiver) {
                        self.out = Some(((r.start, r.end), format!("crate::__r2r_dilim::{len}({p})")));
                    }
                }
                _ => {}
            }
            visit::visit_expr(self, e);
        }
    }
    let ast = syn::parse_file(&src).ok()?;
    let mut v = V { src: &src, at: range, unique, out: None };
    v.visit_file(&ast);
    v.out.map(|(r, t)| (file, r, t))
}
