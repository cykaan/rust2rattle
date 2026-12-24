//! `Pin`'in denetimsiz yöntemleri (`get_unchecked_mut`, `map_unchecked_mut`, `Pin::new_unchecked`): Rattle'da
//! sabitleme dilin parçası (`&pin mut T`), bu yöntemler yok. Çağrılar `crate::__r2r_pin`'e döner: Rust'ta aynı
//! yöntemi çağırır; Rattle'da `&pin mut T` ile `&mut T` aynı baytlar olduğu için `transmute`.
//! Alanı `pin` işaretlemek (Rattle'ın önerisi) kaynağın Rust'ta derlenmesini bozardı.

use crate::dilim::Texts;
use crate::soyut::{Edit, apply, each_crate, toks};
use std::path::Path;
use syn::spanned::Spanned;
use syn::visit::{self, Visit};

pub(crate) fn run(root: &Path) -> Vec<String> {
    each_crate(root, unchecked_pins)
}

const MODULE: &str = r#"
// rust2rattle: `Pin`'in denetimsiz yöntemleri; Rattle'da `Pin<&mut T>` dilin `&pin mut T`'si, bunlar yok.
#[doc(hidden)]
#[allow(dead_code, missing_docs, clippy::missing_safety_doc)]
pub(crate) mod __r2r_pin {
    use ::core::pin::Pin;

    /// `Pin::new_unchecked`.
    pub(crate) trait Make: Sized {
        type Pinned;
        unsafe fn make(self) -> Self::Pinned;
    }

    #[cfg(any(not(feature = "rattle"), r2r_rustc))]
    mod with {
        use super::{Make, Pin};
        #[inline(always)]
        pub(crate) unsafe fn get_mut<T: ?Sized>(pinned: Pin<&mut T>) -> &mut T {
            unsafe { pinned.get_unchecked_mut() }
        }
        #[inline(always)]
        pub(crate) fn get_unpin<T: ?Sized + Unpin>(pinned: Pin<&mut T>) -> &mut T {
            pinned.get_mut()
        }
        #[inline(always)]
        pub(crate) fn get_ref<T: ?Sized>(pinned: Pin<&T>) -> &T {
            pinned.get_ref()
        }
        #[inline(always)]
        pub(crate) unsafe fn map_mut<'a, T: ?Sized, U: ?Sized, F: FnOnce(&mut T) -> &mut U>(pinned: Pin<&'a mut T>, part: F) -> Pin<&'a mut U> {
            unsafe { pinned.map_unchecked_mut(part) }
        }
        #[inline(always)]
        pub(crate) unsafe fn map<'a, T: ?Sized, U: ?Sized, F: FnOnce(&T) -> &U>(pinned: Pin<&'a T>, part: F) -> Pin<&'a U> {
            unsafe { pinned.map_unchecked(part) }
        }
        impl<P: ::core::ops::Deref> Make for P {
            type Pinned = Pin<P>;
            #[inline(always)]
            unsafe fn make(self) -> Pin<P> {
                unsafe { Pin::new_unchecked(self) }
            }
        }
    }

    // `&pin mut T` ile `&mut T` aynı baytlar.
    #[cfg(all(feature = "rattle", not(r2r_rustc)))]
    mod with {
        use super::{Make, Pin};
        #[inline(always)]
        pub(crate) unsafe fn get_mut<'a, T>(pinned: Pin<&'a mut T>) -> &'a mut T {
            unsafe { ::core::mem::transmute::<Pin<&'a mut T>, &'a mut T>(pinned) }
        }
        #[inline(always)]
        pub(crate) fn get_unpin<'a, T: Unpin>(pinned: Pin<&'a mut T>) -> &'a mut T {
            unsafe { ::core::mem::transmute::<Pin<&'a mut T>, &'a mut T>(pinned) }
        }
        #[inline(always)]
        pub(crate) fn get_ref<'a, T>(pinned: Pin<&'a T>) -> &'a T {
            unsafe { ::core::mem::transmute::<Pin<&'a T>, &'a T>(pinned) }
        }
        #[inline(always)]
        pub(crate) unsafe fn map_mut<'a, T, U, F: FnOnce(&mut T) -> &mut U>(pinned: Pin<&'a mut T>, part: F) -> Pin<&'a mut U> {
            unsafe { Make::make(part(get_mut(pinned))) }
        }
        #[inline(always)]
        pub(crate) unsafe fn map<'a, T, U, F: FnOnce(&T) -> &U>(pinned: Pin<&'a T>, part: F) -> Pin<&'a U> {
            unsafe { Make::make(part(get_ref(pinned))) }
        }
        impl<'a, T> Make for &'a mut T {
            type Pinned = Pin<&'a mut T>;
            #[inline(always)]
            unsafe fn make(self) -> Pin<&'a mut T> {
                unsafe { ::core::mem::transmute::<&'a mut T, Pin<&'a mut T>>(self) }
            }
        }
        impl<'a, T> Make for &'a T {
            type Pinned = Pin<&'a T>;
            #[inline(always)]
            unsafe fn make(self) -> Pin<&'a T> {
                unsafe { ::core::mem::transmute::<&'a T, Pin<&'a T>>(self) }
            }
        }
    }
    #[allow(unused_imports)]
    pub(crate) use with::{get_mut, get_ref, get_unpin, map, map_mut};
}
"#;

/// Yol biçimi (`Pin::new_unchecked`, `Pin::get_unchecked_mut`) ve `self.get_unchecked_mut()`: makroların içinde de
/// (either'ın `map_both!(Pin::get_unchecked_mut(self), ..)`'u, pin-project-lite'ın ürettiği kod).
fn paths(text: &str) -> String {
    use proc_macro2::{TokenStream, TokenTree};
    fn walk(ts: TokenStream, in_macro: bool, out: &mut Vec<Edit>) {
        let v: Vec<TokenTree> = ts.into_iter().collect();
        let id = |i: usize| match v.get(i) {
            Some(TokenTree::Ident(x)) => x.to_string(),
            _ => String::new(),
        };
        let p = |i: usize, c: char| matches!(v.get(i), Some(TokenTree::Punct(x)) if x.as_char() == c);
        for i in 0..v.len() {
            if let TokenTree::Group(g) = &v[i] {
                let own = i >= 1 && id(i - 1) == "__r2r_pin";
                // `macro_rules! ad { .. }`: gövde başka crate'te açılabilir, yol `$crate` ile.
                let def = i >= 3 && !id(i - 1).is_empty() && p(i - 2, '!') && id(i - 3) == "macro_rules";
                if !own {
                    walk(g.stream(), in_macro || def, out);
                }
                continue;
            }
            if id(i) == "self" && p(i + 1, '.') && id(i + 2) == "get_unchecked_mut" && matches!(v.get(i + 3), Some(TokenTree::Group(g)) if g.stream().is_empty()) {
                // `x.self`'te değil.
                if i == 0 || !p(i - 1, '.') {
                    out.push((
                        v[i].span().byte_range().start..v[i + 3].span().byte_range().end,
                        format!("{}::__r2r_pin::get_mut(self)", if in_macro { "$crate" } else { "crate" }),
                    ));
                }
                continue;
            }
            if id(i) != "Pin" || !p(i + 1, ':') || !p(i + 2, ':') {
                continue;
            }
            let new = match id(i + 3).as_str() {
                "new_unchecked" => "Make::make",
                "get_unchecked_mut" => "get_mut",
                "get_ref" => "get_ref",
                "get_mut" => "get_unpin",
                "map_unchecked_mut" => "map_mut",
                "map_unchecked" => "map",
                _ => continue,
            };
            let mut s = i;
            while s >= 3 && p(s - 1, ':') && p(s - 2, ':') && !id(s - 3).is_empty() {
                s -= 3;
            }
            let from_crate = id(s) == "crate" && s >= 1 && p(s - 1, '$');
            let at = v[if from_crate { s - 1 } else { s }].span().byte_range().start;
            let root = if from_crate || in_macro { "$crate" } else { "crate" };
            out.push((at..v[i + 3].span().byte_range().end, format!("{root}::__r2r_pin::{new}")));
        }
    }
    let Ok(ts) = text.parse::<TokenStream>() else { return text.to_string() };
    let mut out = vec![];
    walk(ts, false, &mut out);
    apply(text, out)
}

/// `x.get_unchecked_mut()` (argümansız: dilimin aynı adlı yöntemi dizin alır), `x.map_unchecked[_mut](f)`.
pub(crate) fn unchecked_method(m: &syn::ExprMethodCall) -> Option<&'static str> {
    match (m.method.to_string().as_str(), m.args.len()) {
        ("get_unchecked_mut", 0) => Some("get_mut"),
        ("map_unchecked_mut", 1) => Some("map_mut"),
        ("map_unchecked", 1) => Some("map"),
        _ => None,
    }
}

/// `Pin::new_unchecked(..)`.
pub(crate) fn unchecked_new(c: &syn::ExprCall) -> bool {
    toks(&c.func).replace(' ', "").ends_with("Pin::new_unchecked") && c.args.len() == 1
}

fn calls(text: &str) -> String {
    let text = &paths(text);
    // İçten dışa: iç içe çağrılar (`Pin::new_unchecked(&mut x.get_unchecked_mut().y)`) tur tur.
    // Üçüncü alan: alıcısı `self: Pin<&mut Self>` olan yöntemin içinde miyiz (`self.get_mut()` orada `Pin`'inki).
    struct V<'a>(&'a str, Option<Edit>, bool);
    impl<'ast> Visit<'ast> for V<'_> {
        fn visit_impl_item_fn(&mut self, f: &'ast syn::ImplItemFn) {
            let outer = std::mem::replace(&mut self.2, f.sig.receiver().is_some_and(|r| toks(&r.ty).replace(' ', "").contains("Pin<&mutSelf>")));
            visit::visit_impl_item_fn(self, f);
            self.2 = outer;
        }
        fn visit_expr(&mut self, e: &'ast syn::Expr) {
            visit::visit_expr(self, e);
            if self.1.is_some() {
                return;
            }
            let of = |x: &dyn Spanned| self.0[x.span().byte_range()].to_string();
            let new = match e {
                syn::Expr::MethodCall(m) => match unchecked_method(m) {
                    Some(f) => {
                        let rest: String = m.args.iter().map(|a| format!(", {}", of(a))).collect();
                        format!("crate::__r2r_pin::{f}({}{rest})", of(&m.receiver))
                    }
                    None if self.2 && m.method == "get_mut" && m.args.is_empty() && toks(&m.receiver) == "self" => "crate::__r2r_pin::get_unpin(self)".into(),
                    None => return,
                },
                syn::Expr::Call(c) if unchecked_new(c) => format!("crate::__r2r_pin::Make::make({})", of(&c.args[0])),
                _ => return,
            };
            self.1 = Some((e.span().byte_range(), new));
        }
        fn visit_item(&mut self, i: &'ast syn::Item) {
            // Yardımcı modülün kendisi.
            if !matches!(i, syn::Item::Mod(m) if m.ident == "__r2r_pin") {
                visit::visit_item(self, i);
            }
        }
    }
    let mut t = text.to_string();
    loop {
        let Ok(ast) = syn::parse_file(&t) else { return text.to_string() };
        let mut v = V(&t, None, false);
        v.visit_file(&ast);
        let Some(e) = v.1 else { return t };
        t = apply(&t, vec![e]);
    }
}

fn unchecked_pins(before: &Texts, li: usize, attempt: &dyn Fn(&Texts) -> bool) -> Option<Result<String, &'static str>> {
    if !before.iter().any(|(_, t)| t.contains("Pin")) {
        return None;
    }
    let changed: Vec<Option<String>> = before.iter().map(|(_, t)| Some(calls(t)).filter(|n| n != t)).collect();
    let total = changed.iter().flatten().count();
    if total == 0 {
        return None;
    }
    let with = |keep: &dyn Fn(usize) -> bool| -> Texts {
        let mut out: Texts = before.iter().zip(&changed).enumerate().map(|(k, ((f, t), n))| (f.clone(), n.clone().filter(|_| keep(k)).unwrap_or_else(|| t.clone()))).collect();
        // Dışa açık makronun ürettiği kod modülü başka crate'ten çağırır.
        let public = out.iter().any(|(_, t)| t.contains("$crate::__r2r_pin"));
        out[li].1.push_str(&if public { MODULE.replace("pub(crate)", "pub") } else { MODULE.to_string() });
        out
    };
    if attempt(&with(&|_| true)) {
        return Some(Ok(format!("{total} dosyada `Pin`'in denetimsiz yöntemleri Rattle'da `transmute` ile")));
    }
    // Dosya dosya: boyutsuz ya da `Box`'lı tek kullanım ötekileri engellemesin.
    let mut good = std::collections::HashSet::new();
    for (k, c) in changed.iter().enumerate() {
        if c.is_some() {
            good.insert(k);
            if !attempt(&with(&|x| good.contains(&x))) {
                good.remove(&k);
            }
        }
    }
    if good.is_empty() {
        return Some(Err("`Pin`'in denetimsiz yöntemleri çevrilemedi"));
    }
    crate::dilim::write_all(&with(&|x| good.contains(&x)));
    Some(Ok(format!("{} dosyada `Pin`'in denetimsiz yöntemleri Rattle'da `transmute` ile ({} dosya derlenmedi, dokunulmadı)", good.len(), total - good.len())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cagrilar_doner() {
        let t = calls("fn f() { unsafe { Pin::new_unchecked(&mut self.get_unchecked_mut().a).poll(cx); s.map_unchecked_mut(|x| &mut x.0); v.get_unchecked_mut(3); } }");
        assert!(t.contains("crate::__r2r_pin::Make::make(&mut crate::__r2r_pin::get_mut(self).a).poll(cx)"), "{t}");
        let m =
            calls("macro_rules! m { ($f:ident) => { $crate::__private::Pin::new_unchecked($f) }; }\nfn g() { map_both!(Pin::get_ref(self), inner => Pin::new_unchecked(inner)) }");
        assert!(m.contains("$crate::__r2r_pin::Make::make($f)"), "{m}");
        let e = calls("macro_rules! m { () => { let Self { a } = self.get_unchecked_mut(); } }");
        assert!(e.contains("= $crate::__r2r_pin::get_mut(self);"), "{e}");
        assert!(m.contains("map_both!(crate::__r2r_pin::get_ref(self), inner => crate::__r2r_pin::Make::make(inner))"), "{m}");
        assert!(t.contains("crate::__r2r_pin::map_mut(s, |x| &mut x.0)") && t.contains("v.get_unchecked_mut(3)"), "{t}");
    }
}
