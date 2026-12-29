extern crate std;

use crate::pin_project;
use core::pin::Pin;
use core::marker::PhantomData;

pin_project! {
    #[project = StructProj]
    #[project_ref = StructProjRef]
    #[project_replace = StructProjReplace]
    struct Struct<T, U> {
        #[pin]
        f1: T,
        f2: U,
    }
}
pin_project! {
    struct Plain<T, U> {
        #[pin]
        f1: T,
        pub(crate) f2: U,
    }
}
pin_project! {
    #[project = EnumProj]
    #[project_ref = EnumProjRef]
    enum Enum<C, D> {
        Struct {
            #[pin]
            f1: C,
            f2: D,
        },
        Unit,
    }
}

#[test]
fn projection() {
    let mut s = Struct { f1: 1, f2: 2 };
    let mut s = Pin::new(&mut s);
    {
        let StructProj { f1, f2 } = s.as_mut().project();
        let _: Pin<&mut i32> = f1;
        let _: &mut i32 = f2;
        *f2 = 5;
    }
    {
        let StructProjRef { f1, f2 } = s.as_ref().project_ref();
        let _: Pin<&i32> = f1;
        assert_eq!(*f2, 5);
    }
    {
        let StructProjReplace { f1: PhantomData, f2 } = s.as_mut().project_replace(Struct { f1: 0, f2: 0 });
        assert_eq!(f2, 5);
        let StructProj { f1, f2 } = s.project();
        assert_eq!(*f1, 0);
        assert_eq!(*f2, 0);
    }
}

#[test]
fn enums() {
    let mut e = Enum::Struct { f1: 1, f2: 2 };
    let mut e = Pin::new(&mut e);
    match e.as_mut().project() {
        EnumProj::Struct { f1, f2 } => { assert_eq!(*f1, 1); *f2 = 7; }
        EnumProj::Unit => unreachable!(),
    }
    match e.as_ref().project_ref() {
        EnumProjRef::Struct { f2, .. } => assert_eq!(*f2, 7),
        EnumProjRef::Unit => unreachable!(),
    }
    let mut p = Plain { f1: 1, f2: 2 };
    let p = Pin::new(&mut p);
    assert_eq!(*p.project().f2, 2);
}

use core::cell::Cell;
use core::marker::PhantomPinned;

struct D<'a>(&'a Cell<usize>, usize);
impl Drop for D<'_> {
    fn drop(&mut self) {
        let old = self.0.replace(self.1);
        assert_eq!(old, self.1 - 1);
    }
}
pin_project! {
    #[project_replace = StructPinnedProjReplace]
    struct StructPinned<'a> {
        #[pin]
        f1: D<'a>,
        #[pin]
        f2: D<'a>,
    }
}
pin_project! {
    #[project_replace = StructUnpinnedProjReplace]
    struct StructUnpinned<'a> {
        f1: D<'a>,
        f2: D<'a>,
    }
}
pin_project! {
    #[project_replace = MixedReplace]
    struct Mixed<'a> {
        f1: D<'a>,
        #[pin]
        f2: D<'a>,
    }
}

/// Özgün `drop_order.rs`.
#[test]
fn drop_order() {
    {
        let c = Cell::new(0);
        let mut x = StructPinned { f1: D(&c, 1), f2: D(&c, 2) };
        let y = Pin::new(&mut x);
        let _z = y.project_replace(StructPinned { f1: D(&c, 3), f2: D(&c, 4) });
    }
    {
        let c = Cell::new(0);
        let mut x = StructUnpinned { f1: D(&c, 1), f2: D(&c, 2) };
        let y = Pin::new(&mut x);
        let _z = y.project_replace(StructUnpinned { f1: D(&c, 3), f2: D(&c, 4) });
    }
    {
        let c = Cell::new(0);
        let mut x = Mixed { f1: D(&c, 2), f2: D(&c, 1) };
        let y = Pin::new(&mut x);
        let _z = y.project_replace(Mixed { f1: D(&c, 3), f2: D(&c, 4) });
    }
}

pin_project! {
    pub struct Dropped<'a> {
        was_dropped: &'a mut bool,
        #[pin]
        field: u8,
    }
    impl PinnedDrop for Dropped<'_> {
        fn drop(this: Pin<&mut Self>) {
            **this.project().was_dropped = true;
        }
    }
}
trait Service<Request> {
    type Error;
}
impl Service<u8> for u16 {
    type Error = u32;
}
pin_project! {
    struct Dropped3<'a, T, Request>
    where
        T: Service<Request>,
        T::Error: Copy,
    {
        was_dropped: &'a mut bool,
        #[pin]
        field: T,
        req: Request,
    }

    /// dox1
    impl<T, Request> PinnedDrop for Dropped3<'_, T, Request>
    where
        T: Service<Request>,
        T::Error: Copy,
    {
        /// dox2
        fn drop(mut this: Pin<&mut Self>) {
            **this.as_mut().project().was_dropped = true;
        }
    }
}
pin_project! {
    /// Sabit alanı olmayan tipin yıkıcısı.
    struct Loose<'a> {
        was_dropped: &'a mut bool,
    }
    impl PinnedDrop for Loose<'_> {
        fn drop(this: Pin<&mut Self>) {
            **this.project().was_dropped = true;
        }
    }
}

#[test]
fn pinned_drop() {
    let mut was_dropped = false;
    drop(Dropped { was_dropped: &mut was_dropped, field: 42 });
    assert!(was_dropped);
    let mut was_dropped = false;
    drop(Dropped3 { was_dropped: &mut was_dropped, field: 42u16, req: 1u8 });
    assert!(was_dropped);
    let mut was_dropped = false;
    drop(Loose { was_dropped: &mut was_dropped });
    assert!(was_dropped);
}

pin_project! {
    #[project(!Unpin)]
    struct NotUnpin<U> {
        #[pin]
        u: U,
    }
}
pin_project! {
    #[project(!Unpin)]
    #[project = NotUnpinEnumProj]
    enum NotUnpinEnum<T, U> {
        V1 {
            #[pin] f1: T,
            f2: U,
        },
    }
}
pin_project! {
    struct PinRef<'a, T, U> {
        #[pin]
        f1: &'a mut T,
        f2: U,
    }
}
fn unpin<T: Unpin>() {}

#[test]
fn proper_unpin() {
    unpin::<Struct<(), PhantomPinned>>();
    unpin::<Enum<(), PhantomPinned>>();
    unpin::<PinRef<'static, PhantomPinned, PhantomPinned>>();
}

pin_project! {
    #[derive(Clone, Copy)]
    struct Copied<T> {
        f: T,
    }
}
pin_project! {
    struct Assoc<I>
    where
        I: Iterator,
    {
        #[pin]
        f1: I,
        f2: I::Item,
    }
}
pin_project! {
    pub struct Bounds<'a, 'b: 'a, T: core::fmt::Debug> {
        f: &'a mut T,
        g: &'b u8,
    }
}
pin_project! {
    pub struct S2<
        A,
        B,
    >
    where
        A: Copy,
        B: Copy,
    {
        f: (A, B),
    }
}
impl<T, U> Struct<T, U> {
    fn get_pin_ref<'a>(self: Pin<&'a Self>) -> Pin<&'a T> {
        self.project_ref().f1
    }
    fn get_pin_mut(self: Pin<&mut Self>) -> Pin<&mut T> {
        self.project().f1
    }
}

#[test]
fn others() {
    let x = Copied { f: 3u8 };
    let y = x;
    assert_eq!(x.f, y.f);
    let mut s = Struct { f1: 1u8, f2: 2u8 };
    let mut s = Pin::new(&mut s);
    assert_eq!(*s.as_ref().get_pin_ref(), 1);
    s.as_mut().get_pin_mut().set(9);
    let f1 = s.project().f1;
    assert_eq!(*f1, 9);
}
pin_project! {
    pub struct NoGenerics {
        #[pin]
        f: PhantomPinned,
    }
}

/// Varyantı değişen `project_replace`: `unsafe` kalan tek parça, kanıtlı hedefte yok.
#[cfg(not(feature = "r2r_kanit"))]
mod enum_replace {
    use super::*;
    pin_project! {
        #[project_replace = EnumProjReplace]
        enum Enum<'a> {
            StructPinned {
                #[pin]
                f1: D<'a>,
                #[pin]
                f2: D<'a>,
            },
            StructUnpinned {
                f1: D<'a>,
                f2: D<'a>,
            },
            Unit,
        }
    }
    #[test]
    fn enum_struct() {
        {
            let c = Cell::new(0);
            let mut x = Enum::StructPinned { f1: D(&c, 1), f2: D(&c, 2) };
            let y = Pin::new(&mut x);
            let _z = y.project_replace(Enum::StructPinned { f1: D(&c, 3), f2: D(&c, 4) });
        }
        {
            let c = Cell::new(0);
            let mut x = Enum::StructUnpinned { f1: D(&c, 1), f2: D(&c, 2) };
            let y = Pin::new(&mut x);
            let _z = y.project_replace(Enum::StructUnpinned { f1: D(&c, 3), f2: D(&c, 4) });
        }
        {
            let c = Cell::new(0);
            let mut x = Enum::StructUnpinned { f1: D(&c, 1), f2: D(&c, 2) };
            let y = Pin::new(&mut x);
            if let EnumProjReplace::StructUnpinned { f1, f2 } = y.project_replace(Enum::Unit) {
                assert_eq!(c.get(), 0);
                drop(f1);
                drop(f2);
            }
            assert_eq!(c.get(), 2);
        }
    }
}

pin_project! {
    /// `#[pin]` alanın tipi yaşam süresi anıyor, tipin kendisinde yaşam süresi yok.
    struct Boxed<T> {
        #[pin]
        inner: Pin<std::boxed::Box<dyn core::future::Future<Output = T> + Send + 'static>>,
    }
}

#[test]
fn unpin_with_lifetimes() {
    unpin::<Boxed<PhantomPinned>>();
}
