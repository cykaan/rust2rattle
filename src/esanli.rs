//! Eş zamansız testler (`#[tokio::test]`): Rattle'da `tokio` ve `futures-util` yok, bu yüzden testler ya derlenmiyor ya da bütün
//! modül kapanıyordu. Kural testlere iki küçük yardımcı verir: future'ı bitene kadar yoklayan bir döngü ve `futures_util`'den
//! testlerin en çok kullandığı birkaç ad. Rust'ta aynı adlar gerçek `tokio`/`futures-util`'dir, testler orada değişmeden koşar.

use crate::dilim::Texts;
use crate::sargi::start_of;
use crate::soyut::{Edit, apply, each_crate, toks};
use syn::spanned::Spanned;
use syn::visit::{self, Visit};

const OFF: &str = crate::aile::OFF;
const ON: &str = crate::aile::ON;
pub(crate) const NAME: &str = "__r2r_async";

const RUN: &str = r#"
// rust2rattle: eş zamansız testlerin Rattle'daki yardımcıları (tokio ve futures-util yok).
#[cfg(test)]
#[allow(dead_code, unused_imports, missing_docs, unreachable_pub)]
pub(crate) mod __r2r_async {
    #[cfg(feature = "rattle")]
    use ::core::{future::Future, pin::Pin, task::{Context, Poll, Waker}};

    /// Future'ı bitene kadar yoklar.
    #[cfg(feature = "rattle")]
    pub(crate) fn run<F: Future>(future: F) -> F::Output {
        let mut future = ::core::pin::pin!(future);
        let mut cx = Context::from_waker(Waker::noop());
        loop {
            if let Poll::Ready(value) = future.as_mut().poll(&mut cx) {
                return value;
            }
        }
    }

    #[cfg(feature = "rattle")]
    pub(crate) struct YieldNow(bool);
    #[cfg(feature = "rattle")]
    impl Future for YieldNow {
        type Output = ();
        fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
            if self.0 {
                return Poll::Ready(());
            }
            self.0 = true;
            cx.waker().wake_by_ref();
            Poll::Pending
        }
    }
    #[cfg(feature = "rattle")]
    pub(crate) fn yield_now() -> YieldNow {
        YieldNow(false)
    }
//YIELD//FUTURES}
"#;

const FUTURES: &str = r#"
    #[cfg(not(feature = "rattle"))]
    pub(crate) use ::futures_util as fut;
    #[cfg(feature = "rattle")]
    pub(crate) mod fut {
        #[allow(unused_macros)]
        macro_rules! pin_mut {
            ($($x:ident),* $(,)?) => { $(let mut $x = ::core::pin::pin!($x);)* };
        }
        pub(crate) use pin_mut;

        pub(crate) mod task {
            pub(crate) fn noop_waker() -> ::core::task::Waker {
                ::core::task::Waker::noop().clone()
            }
        }
//STREAM    }
"#;

const STREAM: &str = r#"
        pub(crate) use stream::StreamExt;

        pub(crate) mod stream {
            use ::core::{future::Future, pin::Pin, task::{Context, Poll}};
            use ::futures_core::Stream;
            use ::std::{boxed::Box, vec};

            pub(crate) struct Iter<I>(I);
            impl<I> Unpin for Iter<I> {}
            impl<I: Iterator> Stream for Iter<I> {
                type Item = I::Item;
                fn poll_next(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Option<I::Item>> {
                    Poll::Ready(self.0.next())
                }
            }
            pub(crate) fn iter<I: IntoIterator>(items: I) -> Iter<I::IntoIter> {
                Iter(items.into_iter())
            }

            pub(crate) struct Once<F>(Option<Pin<Box<F>>>);
            impl<F: Future> Stream for Once<F> {
                type Item = F::Output;
                fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<F::Output>> {
                    let Some(future) = self.0.as_mut() else {
                        return Poll::Ready(None);
                    };
                    match future.as_mut().poll(cx) {
                        Poll::Ready(value) => {
                            self.0 = None;
                            Poll::Ready(Some(value))
                        }
                        Poll::Pending => Poll::Pending,
                    }
                }
            }
            pub(crate) fn once<F: Future>(future: F) -> Once<F> {
                Once(Some(Box::pin(future)))
            }

            pub(crate) struct Chain<A, B>(Option<Pin<Box<A>>>, Pin<Box<B>>);
            impl<A: Stream, B: Stream<Item = A::Item>> Stream for Chain<A, B> {
                type Item = A::Item;
                fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<A::Item>> {
                    if let Some(first) = self.0.as_mut() {
                        match first.as_mut().poll_next(cx) {
                            Poll::Ready(None) => {}
                            other => return other,
                        }
                    }
                    self.0 = None;
                    self.1.as_mut().poll_next(cx)
                }
            }

            pub(crate) struct Next<'a, S>(&'a mut S);
            impl<S: Stream + Unpin> Future for Next<'_, S> {
                type Output = Option<S::Item>;
                fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<S::Item>> {
                    Pin::new(&mut *self.0).poll_next(cx)
                }
            }

            pub(crate) trait StreamExt: Stream + Sized {
                fn next(&mut self) -> Next<'_, Self>
                where
                    Self: Unpin,
                {
                    Next(self)
                }
                fn chain<B: Stream<Item = Self::Item>>(self, other: B) -> Chain<Self, B> {
                    Chain(Some(Box::pin(self)), Box::pin(other))
                }
            }
            impl<S: Stream> StreamExt for S {}
        }
"#;

pub(crate) fn run(root: &std::path::Path) -> Vec<String> {
    each_crate(root, |before: &Texts, lib, attempt| {
        if before.iter().any(|(_, t)| t.contains(NAME)) || !before.iter().any(|(_, t)| t.contains("#[tokio::test]")) {
            return None;
        }
        let dir = before[lib].0.parent()?.parent()?;
        let toml: toml::Table = std::fs::read_to_string(dir.join("Cargo.toml")).ok()?.parse().ok()?;
        let has = |section: &str, name: &str| toml.get(section).and_then(|d| d.get(name)).is_some();
        for unpin in [true, false] {
            let mut texts = before.clone();
            let mut n = 0;
            for (_, t) in &mut texts {
                if let Some((new, k)) = port(t, unpin) {
                    *t = new;
                    n += k;
                }
            }
            let any = |w: &str| texts.iter().any(|(_, t)| t.contains(w));
            let yields = if any("__r2r_async::yield_now") { "    #[cfg(not(feature = \"rattle\"))]\n    pub(crate) use ::tokio::task::yield_now;\n" } else { "" };
            let stream = if has("dependencies", "futures-core") { STREAM } else { "" };
            let futures = if any("__r2r_async::fut") { FUTURES.replace("//STREAM", stream) } else { String::new() };
            let module = RUN.replace("//YIELD", yields).replace("//FUTURES", &futures);
            texts[lib].1 += &module;
            if attempt(&texts) {
                return Some(Ok(format!("{n} eş zamansız test Rattle'da küçük bir yoklama döngüsüyle koşuyor")));
            }
        }
        Some(Err("eş zamansız testler çevrilemedi"))
    })
}

fn port(text: &str, unpin: bool) -> Option<(String, usize)> {
    let file = syn::parse_file(text).ok()?;
    let mut out: Vec<Edit> = vec![];
    let mut n = 0;
    walk(&file.items, text, (false, unpin), &mut out, &mut n);
    (!out.is_empty()).then(|| (apply(text, out), n))
}

fn walk(items: &[syn::Item], text: &str, (test, unpin): (bool, bool), out: &mut Vec<Edit>, n: &mut usize) {
    for i in items {
        match i {
            syn::Item::Mod(m) => {
                let test = test || m.attrs.iter().any(|a| toks(a).replace(' ', "").starts_with("#[cfg(test") || toks(a).replace(' ', "").starts_with("#[cfg(all(test"));
                if let Some((_, inner)) = &m.content {
                    walk(inner, text, (test, unpin), out, n);
                }
            }
            syn::Item::Fn(f) if test => {
                let r = start_of(&f.attrs, f.span())..f.span().byte_range().end;
                let new = paths(&text[r.clone()]);
                let marked = f.attrs.iter().position(|a| toks(a).replace(' ', "") == "#[tokio::test]");
                match marked {
                    Some(k) if f.sig.asyncness.is_some() && matches!(f.sig.output, syn::ReturnType::Default) => {
                        let mark = &text[f.attrs[k].span().byte_range()];
                        let twin = new.replacen(mark, "#[test]", 1).replacen("async fn", "fn", 1);
                        // Her `.await` yerinde sonuna kadar yoklanır; tanınmayan bir biçim varsa gövde bir eş zamansız bloğa girer.
                        let twin = if let Some(twin) = waits(&twin) {
                            twin
                        } else {
                            let Some(at) = twin.find('{') else { continue };
                            format!("{}{{\n        crate::{NAME}::run(async {})\n    }}", &twin[..at], &twin[at..])
                        };
                        out.push((r, format!("{OFF}\n    {new}\n\n    {ON}\n    {twin}")));
                        *n += 1;
                    }
                    // `fn body() -> impl Body`: Rust'ta gizli tipin `Unpin`'i görünür, Rattle'da yazılması gerekir.
                    None if unpin
                        && let syn::ReturnType::Type(_, t) = &f.sig.output
                        && let syn::Type::ImplTrait(t) = &**t =>
                    {
                        let at = t.span().byte_range().end - r.start;
                        let mut twin = text[r.clone()].to_string();
                        twin.insert_str(at, " + Unpin");
                        out.push((r, format!("{OFF}\n    {new}\n\n    {ON}\n    {}", paths(&twin))));
                    }
                    _ if new != text[r.clone()] => out.push((r, new)),
                    _ => {}
                }
            }
            i if test => {
                let r = i.span().byte_range();
                let new = paths(&text[r.clone()]);
                if new != text[r.clone()] {
                    out.push((r, new));
                }
            }
            _ => {}
        }
    }
}

/// `x.await` → `crate::__r2r_async::run(x)`. İç içe `async` bloklarındakiler kalır.
fn waits(f: &str) -> Option<String> {
    struct Waits(Vec<Edit>, bool);
    impl<'v> Visit<'v> for Waits {
        fn visit_expr_await(&mut self, a: &'v syn::ExprAwait) {
            let (base, all) = (a.base.span().byte_range(), a.span().byte_range());
            self.0.push((base.start..base.start, format!("crate::{NAME}::run(")));
            visit::visit_expr_await(self, a);
            self.0.push((base.end..all.end, ")".into()));
        }
        fn visit_expr_async(&mut self, _: &'v syn::ExprAsync) {}
        fn visit_macro(&mut self, m: &'v syn::Macro) {
            if !toks(&m.tokens).contains(". await") {
                return;
            }
            // Ayrıştırılan kopya yaşamaz, o yüzden düzeltmeleri ayrı toplanır.
            match m.parse_body_with(syn::punctuated::Punctuated::<syn::Expr, syn::Token![,]>::parse_terminated) {
                Ok(args) => {
                    let mut inner = Waits(vec![], false);
                    args.iter().for_each(|e| inner.visit_expr(e));
                    self.0.extend(inner.0);
                    self.1 |= inner.1;
                }
                Err(_) => self.1 = true,
            }
        }
    }
    let ast: syn::ItemFn = syn::parse_str(f).ok()?;
    let mut v = Waits(vec![], false);
    v.visit_block(&ast.block);
    if v.1 {
        return None;
    }
    let mut out = f.to_string();
    // Aynı yere iki ekleme olabilir (`a.await.b().await`); sondan başa, kararlı sırayla.
    let mut edits: Vec<_> = v.0.into_iter().enumerate().collect();
    edits.sort_by_key(|(k, (r, _))| (std::cmp::Reverse(r.start), std::cmp::Reverse(*k)));
    for (_, (r, new)) in edits {
        out.replace_range(r, &new);
    }
    Some(out)
}

fn paths(t: &str) -> String {
    t.replace("::futures_util::", "futures_util::")
        .replace("futures_util::", &format!("crate::{NAME}::fut::"))
        .replace("tokio::task::yield_now(", &format!("crate::{NAME}::yield_now("))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn beklemeler() {
        let f = |b: &str| waits(&format!("fn a() {{ {b} }}")).map(|t| t.replace("crate::__r2r_async::", ""));
        assert_eq!(f("let x = b.f().await.unwrap().g().await;").unwrap(), "fn a() { let x = run(run(b.f()).unwrap().g()); }");
        assert_eq!(f("assert!(b.f().await.is_none(), \"x\");").unwrap(), "fn a() { assert!(run(b.f()).is_none(), \"x\"); }");
        assert_eq!(f("g(async { x.await }).await;").unwrap(), "fn a() { run(g(async { x.await })); }");
        assert!(f("m!(a => b.await);").is_none());
    }

    #[test]
    fn gizli_tip_unpin() {
        let s = "#[cfg(test)]\nmod tests { fn b<I>(i: I) -> impl Body<D = u8> where I: X { i } }";
        assert!(port(s, true).unwrap().0.contains("impl Body<D = u8> + Unpin where") && port(s, false).is_none());
    }

    #[test]
    fn testler_doner() {
        let s = "pub fn a() {}
#[cfg(test)]
mod tests {
    use futures_util::StreamExt;

    #[tokio::test]
    async fn bir() {
        tokio::task::yield_now().await;
        futures_util::pin_mut!(x);
    }
    #[test]
    fn iki() {}
}
";
        let (t, n) = port(s, true).unwrap();
        assert_eq!(n, 1);
        syn::parse_file(&t).unwrap_or_else(|e| panic!("{e}\n{t}"));
        assert!(t.contains("use crate::__r2r_async::fut::StreamExt;"), "{t}");
        assert!(t.contains("#[cfg(not(feature = \"rattle\"))]\n    #[tokio::test]\n    async fn bir()"), "{t}");
        assert!(t.contains("#[cfg(feature = \"rattle\")]\n    #[test]\n    fn bir() {\n        crate::__r2r_async::run(crate::__r2r_async::yield_now());"), "{t}");
        assert!(t.contains("crate::__r2r_async::yield_now().await") && t.contains("crate::__r2r_async::fut::pin_mut!(x)"), "{t}");
        assert_eq!(t.matches("fn iki").count(), 1);
        let module = RUN.replace("//YIELD", "").replace("//FUTURES", &FUTURES.replace("//STREAM", STREAM));
        syn::parse_file(&module).unwrap();
    }
}
