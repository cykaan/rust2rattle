//! Elle kurulmuş hata tablosu (anyhow): tek gözlü `Error`, türü silinmiş `ErrorImpl`'e ham göstericidir, işlevleri `ErrorVTable`'dadır.
//! Kanıtlı hedefte `Error` bir `Box<dyn Held>` tutar ve tablonun her işlevi trait yöntemidir: aynı hata, aynı zincir, aynı
//! `downcast`. Öbür hedeflerde kod değişmez. `[MaybeUninit<u8>; N]` tutan küçük metin tamponu da sıfırla başlar.

use crate::dilim::Texts;
use crate::sargi::start_of;
use crate::soyut::{Edit, PROOF_FEATURE, apply, each_crate, proof_feature, toks};
use std::path::Path;
use syn::spanned::Spanned;

pub(crate) fn run(root: &Path) -> Vec<String> {
    each_crate(root, error_object)
}

/// Kanıtlı hedefin nesnesi. `Parts`, hatanın kurulduğu biçimi (düz, iletili, bağlamlı) bilir; `Held` onu saklar.
const OBJECT: &str = r#"

// rust2rattle: kanıtlı hedefte işlev tablosunun yerine `dyn`.
#[cfg(feature = "r2r_kanit")]
pub(crate) use __r2r_nesne::{Held, Shown};
#[cfg(feature = "r2r_kanit")]
use __r2r_nesne::{BoxedPart, Chained, Contexted, DisplayPart, MessagePart, Std};
#[cfg(feature = "r2r_kanit")]
mod __r2r_nesne {
    use super::*;
    use crate::wrapper::{BoxedError, DisplayError, MessageError};
    use core::any::Any;

    pub(crate) trait Held: Send + Sync {
        fn error(&self) -> &(dyn StdError + Send + Sync + 'static);
        fn error_mut(&mut self) -> &mut (dyn StdError + Send + Sync + 'static);
        fn backtrace(&self) -> Option<&Backtrace>;
        fn boxed(self: Box<Self>) -> Box<dyn StdError + Send + Sync + 'static>;
        fn bare(self: Box<Self>) -> Box<dyn StdError + Send + Sync + 'static>;
        fn part(&self, target: TypeId) -> Option<&dyn Any>;
        fn part_mut(&mut self, target: TypeId) -> Option<&mut dyn Any>;
        fn into_part(self: Box<Self>, target: TypeId) -> Option<Box<dyn Any>>;
    }

    pub(crate) trait Parts: Send + Sync + Sized + 'static {
        fn error(&self) -> &(dyn StdError + Send + Sync + 'static);
        fn error_mut(&mut self) -> &mut (dyn StdError + Send + Sync + 'static);
        fn inner_backtrace(&self) -> Option<&Backtrace> {
            None
        }
        fn bare(self) -> Box<dyn StdError + Send + Sync + 'static>;
        fn part(&self, target: TypeId) -> Option<&dyn Any>;
        fn part_mut(&mut self, target: TypeId) -> Option<&mut dyn Any>;
        fn into_part(self, target: TypeId) -> Option<Box<dyn Any>>;
    }

    struct Object<O> {
        backtrace: Option<Backtrace>,
        object: O,
    }

    impl<O: Parts> Held for Object<O> {
        fn error(&self) -> &(dyn StdError + Send + Sync + 'static) {
            self.object.error()
        }
        fn error_mut(&mut self) -> &mut (dyn StdError + Send + Sync + 'static) {
            self.object.error_mut()
        }
        fn backtrace(&self) -> Option<&Backtrace> {
            match &self.backtrace {
                Some(backtrace) => Some(backtrace),
                None => self.object.inner_backtrace(),
            }
        }
        fn boxed(self: Box<Self>) -> Box<dyn StdError + Send + Sync + 'static> {
            self
        }
        fn bare(self: Box<Self>) -> Box<dyn StdError + Send + Sync + 'static> {
            let object = *self;
            object.object.bare()
        }
        fn part(&self, target: TypeId) -> Option<&dyn Any> {
            self.object.part(target)
        }
        fn part_mut(&mut self, target: TypeId) -> Option<&mut dyn Any> {
            self.object.part_mut(target)
        }
        fn into_part(self: Box<Self>, target: TypeId) -> Option<Box<dyn Any>> {
            let object = *self;
            object.object.into_part(target)
        }
    }

    impl<O: Parts> StdError for Object<O> {
        fn source(&self) -> Option<&(dyn StdError + 'static)> {
            self.object.error().source()
        }
    }

    impl<O: Parts> Debug for Object<O> {
        fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
            Shown::debug(self, formatter)
        }
    }

    impl<O: Parts> Display for Object<O> {
        fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
            Display::fmt(self.object.error(), formatter)
        }
    }

    pub(crate) struct Shown;

    impl Shown {
        pub(crate) fn error(this: &dyn Held) -> &(dyn StdError + Send + Sync + 'static) {
            this.error()
        }
        pub(crate) fn backtrace(this: &dyn Held) -> &Backtrace {
            this.backtrace().expect("backtrace capture failed")
        }
        pub(crate) fn chain(this: &dyn Held) -> Chain<'_> {
            Chain::new(this.error())
        }
    }

    impl Error {
        pub(crate) fn held<O: Parts>(object: O, backtrace: Option<Backtrace>) -> Self {
            Error { inner: Box::new(Object { backtrace, object }) }
        }
    }

@ONE
    pub(crate) struct Contexted<C, E>(pub(crate) ContextError<C, E>);

    impl<C, E> Parts for Contexted<C, E>
    where
        C: Display + Send + Sync + 'static + Any,
        E: StdError + Send + Sync + 'static + Any,
    {
        fn error(&self) -> &(dyn StdError + Send + Sync + 'static) {
            &self.0
        }
        fn error_mut(&mut self) -> &mut (dyn StdError + Send + Sync + 'static) {
            &mut self.0
        }
        fn bare(self) -> Box<dyn StdError + Send + Sync + 'static> {
            Box::new(self.0)
        }
        fn part(&self, target: TypeId) -> Option<&dyn Any> {
            if TypeId::of::<C>() == target {
                Some(&self.0.context)
            } else if TypeId::of::<E>() == target {
                Some(&self.0.error)
            } else {
                None
            }
        }
        fn part_mut(&mut self, target: TypeId) -> Option<&mut dyn Any> {
            if TypeId::of::<C>() == target {
                Some(&mut self.0.context)
            } else if TypeId::of::<E>() == target {
                Some(&mut self.0.error)
            } else {
                None
            }
        }
        fn into_part(self, target: TypeId) -> Option<Box<dyn Any>> {
            let ContextError { context, error } = self.0;
            if TypeId::of::<C>() == target {
                Some(Box::new(context))
            } else if TypeId::of::<E>() == target {
                Some(Box::new(error))
            } else {
                None
            }
        }
    }

    pub(crate) struct Chained<C>(pub(crate) ContextError<C, Error>);

    impl<C> Parts for Chained<C>
    where
        C: Display + Send + Sync + 'static + Any,
    {
        fn error(&self) -> &(dyn StdError + Send + Sync + 'static) {
            &self.0
        }
        fn error_mut(&mut self) -> &mut (dyn StdError + Send + Sync + 'static) {
            &mut self.0
        }
        fn inner_backtrace(&self) -> Option<&Backtrace> {
            self.0.error.inner.backtrace()
        }
        fn bare(self) -> Box<dyn StdError + Send + Sync + 'static> {
            Box::new(self.0)
        }
        fn part(&self, target: TypeId) -> Option<&dyn Any> {
            if TypeId::of::<C>() == target {
                Some(&self.0.context)
            } else {
                self.0.error.inner.part(target)
            }
        }
        fn part_mut(&mut self, target: TypeId) -> Option<&mut dyn Any> {
            if TypeId::of::<C>() == target {
                Some(&mut self.0.context)
            } else {
                self.0.error.inner.part_mut(target)
            }
        }
        fn into_part(self, target: TypeId) -> Option<Box<dyn Any>> {
            let ContextError { context, error } = self.0;
            if TypeId::of::<C>() == target {
                Some(Box::new(context))
            } else {
                error.inner.into_part(target)
            }
        }
    }
}
"#;

/// Tek parçalı biçimler: (ad, genel parametreler, sakladığı, aranan tür, ona giden yol, çıplak hâli).
const ONE: &[(&str, &str, &str, &str, &str, &str)] = &[
    ("Std", "<E: StdError + Send + Sync + 'static + Any>", "E", "E", "self.0", "Box::new(self.0)"),
    ("MessagePart", "<M: Display + Debug + Send + Sync + 'static + Any>", "MessageError<M>", "M", "self.0.0", "Box::new(self.0)"),
    ("DisplayPart", "<M: Display + Send + Sync + 'static + Any>", "DisplayError<M>", "M", "self.0.0", "Box::new(self.0)"),
    // Rattle `Box<dyn ..>`'ın `Any` olduğunu kanıtlayamıyor; kanıtlı program bu türü `downcast` ile isteyemez de.
    ("BoxedPart", "", "BoxedError", "", "", "self.0.0"),
];

fn object() -> String {
    let one: String = ONE
        .iter()
        .map(|(name, generics, held, target, path, bare)| {
            let args = generics.split([':', '<']).nth(1).map(|g| format!("<{g}>")).unwrap_or_default();
            let found = |part: String| {
                if target.is_empty() {
                    return "let _ = target;\n            None".to_string();
                }
                format!("if TypeId::of::<{target}>() == target {{ Some({part}) }} else {{ None }}")
            };
            let (by_ref, by_mut, by_box) = (found(format!("&{path}")), found(format!("&mut {path}")), found(format!("Box::new({path})")));
            format!(
                "    pub(crate) struct {name}{args}(pub(crate) {held});

    impl{generics} Parts for {name}{args} {{
        fn error(&self) -> &(dyn StdError + Send + Sync + 'static) {{
            &self.0
        }}
        fn error_mut(&mut self) -> &mut (dyn StdError + Send + Sync + 'static) {{
            &mut self.0
        }}
        fn bare(self) -> Box<dyn StdError + Send + Sync + 'static> {{
            {bare}
        }}
        fn part(&self, target: TypeId) -> Option<&dyn Any> {{
            {by_ref}
        }}
        fn part_mut(&mut self, target: TypeId) -> Option<&mut dyn Any> {{
            {by_mut}
        }}
        fn into_part(self, target: TypeId) -> Option<Box<dyn Any>> {{
            {by_box}
        }}
    }}

"
            )
        })
        .collect();
    OBJECT.replace("@ONE\n", &one)
}

fn body(name: &str) -> Option<&'static str> {
    Some(match name {
        "construct_from_std" => "Error::held(Std(error), backtrace)",
        "construct_from_adhoc" => "Error::held(MessagePart(crate::wrapper::MessageError(message)), backtrace)",
        "construct_from_display" => "Error::held(DisplayPart(crate::wrapper::DisplayError(message)), backtrace)",
        "construct_from_context" => "Error::held(Contexted(ContextError { context, error }), backtrace)",
        "construct_from_boxed" => "Error::held(BoxedPart(crate::wrapper::BoxedError(error)), backtrace)",
        "context" => "Error::held(Chained(ContextError { context, error: self }), None)",
        "backtrace" => "Shown::backtrace(&*self.inner)",
        "chain" => "Shown::chain(&*self.inner)",
        "downcast" => {
            "let target = TypeId::of::<E>();\nif self.inner.part(target).is_none() {\nreturn Err(self);\n}\nmatch self.inner.into_part(target) {\nSome(part) => match part.downcast::<E>() {\nOk(part) => Ok(*part),\nErr(_) => unreachable!(),\n},\nNone => unreachable!(),\n}"
        }
        "downcast_ref" => "self.inner.part(TypeId::of::<E>())?.downcast_ref::<E>()",
        "downcast_mut" => "self.inner.part_mut(TypeId::of::<E>())?.downcast_mut::<E>()",
        "into_boxed_dyn_error" => "self.inner.boxed()",
        "reallocate_into_boxed_dyn_error_without_backtrace" => "self.inner.bare()",
        _ => return None,
    })
}

/// `Error`'un trait'lerindeki gövdeler.
const PASSED: &[(&str, &str)] = &[
    ("{unsafe{ErrorImpl::error(self.inner.by_ref())}}", "self.inner.error()"),
    ("{unsafe{ErrorImpl::error_mut(self.inner.by_mut())}}", "self.inner.error_mut()"),
    ("{unsafe{ErrorImpl::display(self.inner.by_ref(),formatter)}}", "Shown::display(&*self.inner, formatter)"),
    ("{unsafe{ErrorImpl::debug(self.inner.by_ref(),formatter)}}", "Shown::debug(&*self.inner, formatter)"),
    ("{Some(unsafe{crate::ErrorImpl::error(self.error.inner.by_ref())})}", "Some(self.error.inner.error())"),
];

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

fn error_object(before: &Texts, li: usize, attempt: &dyn Fn(&Texts) -> bool) -> Option<Result<String, &'static str>> {
    let ei = before.iter().position(|(_, t)| t.contains("struct ErrorVTable {") && t.contains("struct ErrorImpl<E = ()> {") && !t.contains(PROOF_FEATURE))?;
    let mut texts = before.clone();
    for (i, (_, t)) in texts.iter_mut().enumerate() {
        let mut edits = passed(t);
        if i == ei {
            edits = object_edits(t)?;
        } else {
            edits.extend(shown(t));
            edits.extend(holder(t));
            edits.extend(softer_lints(t));
            edits.extend(small_buffer(t));
        }
        let mut new = apply(t, edits);
        if i == ei {
            new.push_str(&object());
        }
        *t = new;
    }
    proof_feature(before, li)?;
    if !attempt(&texts) {
        return Some(Err("hata tablosu kanıtlı hedef için `dyn` ile kurulamadı"));
    }
    Some(Ok("hata tablosu kanıtlı hedefte `Box<dyn ..>` (ham gösterici yerine)".into()))
}

fn blocks(i: &syn::ItemImpl) -> impl Iterator<Item = &syn::ImplItemFn> {
    i.items.iter().filter_map(|x| if let syn::ImplItem::Fn(f) = x { Some(f) } else { None })
}

fn passed(text: &str) -> Vec<Edit> {
    let Ok(ast) = syn::parse_file(text) else { return vec![] };
    let mut out = vec![];
    for i in &ast.items {
        let syn::Item::Impl(i) = i else { continue };
        for f in blocks(i) {
            let b = squeeze(&f.block);
            if let Some((_, new)) = PASSED.iter().find(|(old, _)| *old == b) {
                let r = f.block.span().byte_range();
                out.push((r.clone(), both(&text[r], new)));
            }
        }
    }
    out
}

fn object_edits(text: &str) -> Option<Vec<Edit>> {
    let ast = syn::parse_file(text).ok()?;
    let mut out = passed(text);
    let mut found = 0;
    for i in &ast.items {
        let at = i.span().byte_range().start;
        let gate = match i {
            syn::Item::Impl(im) => {
                let ty = squeeze(&im.self_ty);
                let tr = im.trait_.as_ref().map(|(_, p, _)| squeeze(p)).unwrap_or_default();
                if ty == "Error" && tr.is_empty() {
                    for f in blocks(im) {
                        let name = f.sig.ident.to_string();
                        let r = f.block.span().byte_range();
                        if name == "construct" {
                            let at = start_of(&f.attrs, f.span());
                            out.push((at..at, format!("{}\n    ", off())));
                        } else if let Some(new) = body(&name) {
                            out.push((r.clone(), both(&text[r], new)));
                            found += 1;
                        }
                    }
                }
                tr == "Drop" || ty.starts_with("ErrorImpl") || ty.starts_with("__R2rDynRef")
            }
            syn::Item::Struct(s) => s.ident != "ContextError",
            syn::Item::Fn(_) | syn::Item::Type(_) => true,
            syn::Item::Use(u) => squeeze(&u.tree).starts_with("crate::ptr::"),
            _ => false,
        };
        if gate {
            out.push((at..at, format!("{}\n", off())));
        }
    }
    (found == 13).then_some(out)
}

/// `impl ErrorImpl { unsafe fn display(this: Ref<Self>, ..) }`: aynı gövde, `&dyn Held` ile.
fn shown(text: &str) -> Vec<Edit> {
    let Ok(ast) = syn::parse_file(text) else { return vec![] };
    let mut out = vec![];
    for i in &ast.items {
        let r = i.span().byte_range();
        let gate = match i {
            syn::Item::Impl(im) if im.trait_.is_none() && squeeze(&im.self_ty) == "ErrorImpl" => {
                let twin = text[r.clone()].replace("impl ErrorImpl", "impl crate::error::Shown").replace("Ref<Self>", "&dyn crate::error::Held").replace("unsafe fn", "fn");
                let twin = twin.replace("unsafe { Self::error(this) }", "Self::error(this)").replace("unsafe { Self::chain(this) }", "Self::chain(this)");
                out.push((r.end..r.end, format!("\n\n{}\n{}", on(), twin.replace("unsafe { Self::backtrace(this) }", "Self::backtrace(this)"))));
                true
            }
            syn::Item::Use(u) => ["crate::ptr::", "crate::error::ErrorImpl"].iter().any(|p| squeeze(&u.tree).starts_with(p)),
            syn::Item::Mod(m) => m.ident == "ptr" && m.content.is_none(),
            _ => false,
        };
        if gate {
            out.push((r.start..r.start, format!("{}\n", off())));
        }
    }
    out
}

/// `#![deny(dead_code, unused_imports)]`: kapanan kod geride kullanılmayan `use`ler bırakır; kanıtlı hedefte uyarı kalır.
fn softer_lints(text: &str) -> Vec<Edit> {
    let mut out = vec![];
    for (at, _) in text.match_indices("#![deny(") {
        let Some(end) = text[at..].find(")]").map(|n| at + n + 2) else { continue };
        let line = &text[at..end];
        if ["unused_imports", "dead_code"].iter().any(|l| line.contains(l)) && !line.contains('\n') {
            out.push((at..end, format!("#![cfg_attr(not(feature = \"{PROOF_FEATURE}\"), {})]", &line[3..line.len() - 1])));
        }
    }
    out
}

/// `pub struct Error { inner: Own<ErrorImpl> }`
fn holder(text: &str) -> Vec<Edit> {
    let Ok(ast) = syn::parse_file(text) else { return vec![] };
    for i in &ast.items {
        if let syn::Item::Struct(s) = i
            && let syn::Fields::Named(f) = &s.fields
            && f.named.len() == 1
            && squeeze(&f.named[0]) == "inner:Own<ErrorImpl>"
        {
            let (at, end) = (f.named[0].span().byte_range().start, f.named[0].span().byte_range().end);
            return vec![(at..at, format!("{} ", off())), (end..end, format!(",\n    {} inner: alloc::boxed::Box<dyn crate::error::Held>", on()))];
        }
    }
    vec![]
}

/// `struct Buf { bytes: [MaybeUninit<u8>; 40], written: usize }`: yazılan baytlar dilimle kopyalanır.
fn small_buffer(text: &str) -> Vec<Edit> {
    let Ok(ast) = syn::parse_file(text) else { return vec![] };
    let mut out = vec![];
    let Some((name, bytes, written)) = ast.items.iter().find_map(|i| {
        let syn::Item::Struct(s) = i else { return None };
        let syn::Fields::Named(f) = &s.fields else { return None };
        let f: Vec<&syn::Field> = f.named.iter().collect();
        let [b, w] = f[..] else { return None };
        let ty = squeeze(&b.ty);
        if !ty.starts_with("[MaybeUninit<u8>;") || squeeze(&w.ty) != "usize" {
            return None;
        }
        let r = b.ty.span().byte_range();
        let (at, end) = (b.span().byte_range().start, b.span().byte_range().end);
        let id = b.ident.as_ref()?.to_string();
        out.push((at..at, format!("{} ", off())));
        out.push((end..end, format!(",\n    {} {id}: {}", on(), text[r].replace("MaybeUninit<u8>", "u8"))));
        Some((s.ident.to_string(), id, w.ident.as_ref()?.to_string()))
    }) else {
        return vec![];
    };
    for i in &ast.items {
        let syn::Item::Impl(i) = i else { continue };
        if squeeze(&i.self_ty) != name {
            continue;
        }
        for f in blocks(i) {
            let r = f.block.span().byte_range();
            let old = &text[r.clone()];
            let flat = squeeze(&f.block);
            let new = if flat.contains("MaybeUninit::uninit()") {
                old.replace("MaybeUninit::uninit()", "0")
            } else if flat == format!("{{unsafe{{crate::__r2r_utf8::str_(slice::from_raw_parts(self.{bytes}.as_ptr().cast::<u8>(),self.{written},))}}}}") {
                format!("match str::from_utf8(&self.{bytes}[..self.{written}]) {{\nOk(text) => text,\nErr(_) => unreachable!(),\n}}")
            } else if let Some(u) = f.block.stmts.iter().find(|s| {
                squeeze(s).trim_end_matches(';') == format!("unsafe{{ptr::copy_nonoverlapping(s.as_ptr(),self.{bytes}.as_mut_ptr().add(self.{written}).cast::<u8>(),s.len(),);}}")
            }) {
                let u = u.span().byte_range();
                apply(old, vec![(u.start - r.start..u.end - r.start, format!("self.{bytes}[self.{written}..self.{written} + s.len()].copy_from_slice(s.as_bytes());"))])
            } else {
                continue;
            };
            out.push((r, both(old, &new)));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn object_parses() {
        let t = object();
        syn::parse_file(&t).unwrap();
        assert!(t.contains("struct Std<E>(pub(crate) E);") && t.contains("struct BoxedPart(pub(crate) BoxedError);") && !t.contains('@'), "{t}");
    }

    #[test]
    fn buffer_starts_with_zeros() {
        let src = "struct B { b: [MaybeUninit<u8>; 4], n: usize } impl B { fn new() -> Self { B { b: [MaybeUninit::uninit(); 4], n: 0 } } }
impl Write for B { fn write_str(&mut self, s: &str) -> R { unsafe { ptr::copy_nonoverlapping(s.as_ptr(), self.b.as_mut_ptr().add(self.n).cast::<u8>(), s.len(),); } self.n += s.len(); Ok(()) } }";
        let t = apply(src, small_buffer(src));
        syn::parse_file(&t).unwrap();
        assert!(
            t.contains("b: [u8; 4]") && t.contains("B { b: [0; 4], n: 0 }") && t.contains("self.b[self.n..self.n + s.len()].copy_from_slice(s.as_bytes()); self.n += s.len();"),
            "{t}"
        );
    }
}
