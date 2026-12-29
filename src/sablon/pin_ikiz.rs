// pin-project-lite 0.2.19 (Apache-2.0 OR MIT) makrolarının Rattle ikizleri; bkz. `src/pinmakro.rs`.

#[doc(hidden)]
#[macro_export]
macro_rules! __pin_project_reconstruct {
    (
        [$(#[$attrs:meta])* $vis:vis struct $ident:ident]
        [$($def_generics:tt)*] [$($impl_generics:tt)*]
        [$($ty_generics:tt)*] [$(where $($where_clause:tt)*)?]
        {
            $(
                $(#[$pin:ident])?
                $field_vis:vis $field:ident: $field_ty:ty
            ),+ $(,)?
        }
    ) => {
        $(#[$attrs])*
        $vis struct $ident $($def_generics)*
        $(where
            $($where_clause)*)?
        {
            $(
                $field_vis $($pin)? $field: $field_ty
            ),+
        }
    };
    (
        [$(#[$attrs:meta])* $vis:vis enum $ident:ident]
        [$($def_generics:tt)*] [$($impl_generics:tt)*]
        [$($ty_generics:tt)*] [$(where $($where_clause:tt)*)?]
        {
            $(
                $(#[$variant_attrs:meta])*
                $variant:ident $({
                    $(
                        $(#[$pin:ident])?
                        $field:ident: $field_ty:ty
                    ),+ $(,)?
                })?
            ),+ $(,)?
        }
    ) => {
        $(#[$attrs])*
        $vis enum $ident $($def_generics)*
        $(where
            $($where_clause)*)?
        {
            $(
                $(#[$variant_attrs])*
                $variant $({
                    $(
                        $($pin)? $field: $field_ty
                    ),+
                })?
            ),+
        }
    };
}

#[doc(hidden)]
#[macro_export]
macro_rules! __pin_project_struct_make_proj_method {
    ([] $($variant:tt)*) => {};
    (
        [$proj_ty_ident:ident $_ignored_default_arg:ident]
        [$proj_vis:vis]
        [$method_ident:ident $get_method:ident $($mut:ident)?]
        [$($ty_generics:tt)*]
        $($variant:tt)*
    ) => {
        $crate::__pin_project_struct_make_proj_method! {
            [$proj_ty_ident]
            [$proj_vis]
            [$method_ident $get_method $($mut)?]
            [$($ty_generics)*]
            $($variant)*
        }
    };
    (
        [$proj_ty_ident:ident]
        [$proj_vis:vis]
        [$method_ident:ident $get_method:ident $($mut:ident)?]
        [$($ty_generics:tt)*]
        {
            $(
                $(#[$pin:ident])?
                $field_vis:vis $field:ident
            ),+
        }
    ) => {
        #[doc(hidden)]
        #[inline]
        $proj_vis fn $method_ident<'__pin>(
            self: $crate::__private::Pin<&'__pin $($mut)? Self>,
        ) -> $proj_ty_ident <'__pin, $($ty_generics)*> {
            let Self { $($field),* } = self;
            $proj_ty_ident { $($field),+ }
        }
    };
}

#[doc(hidden)]
#[macro_export]
macro_rules! __pin_project_enum_make_proj_method {
    ([] $($variant:tt)*) => {};
    (
        [$proj_ty_ident:ident]
        [$proj_vis:vis]
        [$method_ident:ident $get_method:ident $($mut:ident)?]
        [$($ty_generics:tt)*]
        {
            $(
                $variant:ident $({
                    $(
                        $(#[$pin:ident])?
                        $field:ident
                    ),+
                })?
            ),+
        }
    ) => {
        #[doc(hidden)]
        #[inline]
        $proj_vis fn $method_ident<'__pin>(
            self: $crate::__private::Pin<&'__pin $($mut)? Self>,
        ) -> $proj_ty_ident <'__pin, $($ty_generics)*> {
            match self {
                $(
                    Self::$variant $({ $($field),+ })? => {
                        $proj_ty_ident::$variant $({ $($field),+ })?
                    }
                ),+
            }
        }
    };
}

#[doc(hidden)]
#[macro_export]
macro_rules! __pin_project_struct_make_proj_replace_method {
    ([] $($field:tt)*) => {};
    (
        [$proj_ty_ident:ident]
        [$proj_vis:vis]
        [$_proj_ty_ident:ident]
        [$($ty_generics:tt)*]
        {
            $(
                $(#[$pin:ident])?
                $field_vis:vis $field:ident
            ),+
        }
    ) => {
        #[doc(hidden)]
        #[inline]
        $proj_vis fn project_replace(
            self: $crate::__private::Pin<&mut Self>,
            replacement: Self,
        ) -> $proj_ty_ident <$($ty_generics)*> {
            let Self { $($field),+ } = self;
            let mut __new = replacement;
            // Taşınan alanlar önce çıkar, sabit alanlar sonra yerinde düşer: özgün sıra.
            let result = $proj_ty_ident {
                $(
                    $field: $crate::__pin_project_take_field!($(#[$pin])? $field, __new.$field)
                ),+
            };
            $( $crate::__pin_project_set_field!($(#[$pin])? $field, __new.$field); )+
            result
        }
    };
}

// Varyant değişebildiği için güvenli yazılamıyor: `unsafe` kalır, kanıtını kullanan crate ister.
// Rattle'da panik geri sarmaz (süreç biter), özgün koruma nesnelerine gerek yok.
#[doc(hidden)]
#[macro_export]
macro_rules! __pin_project_enum_make_proj_replace_method {
    ([] $($field:tt)*) => {};
    (
        [$proj_ty_ident:ident]
        [$proj_vis:vis]
        [$($ty_generics:tt)*]
        {
            $(
                $variant:ident $({
                    $(
                        $(#[$pin:ident])?
                        $field:ident
                    ),+
                })?
            ),+
        }
    ) => {
        #[doc(hidden)]
        #[inline]
        $proj_vis fn project_replace(
            self: $crate::__private::Pin<&mut Self>,
            replacement: Self,
        ) -> $proj_ty_ident <$($ty_generics)*> {
            unsafe {
                let __self_ptr: *mut Self = ::core::mem::transmute::<$crate::__private::Pin<&mut Self>, &mut Self>(self);
                let result = match &mut *__self_ptr {
                    $(
                        Self::$variant $({ $($field),+ })? => {
                            let result = $proj_ty_ident::$variant $({
                                $(
                                    $field: $crate::__pin_project_make_replace_field_proj!(
                                        $(#[$pin])? $field
                                    )
                                ),+
                            })?;
                            $($( $crate::__pin_project_drop_field!($(#[$pin])? $field); )+)?
                            result
                        }
                    ),+
                };
                $crate::__private::ptr::write(__self_ptr, replacement);
                result
            }
        }
    };
}

#[doc(hidden)]
#[macro_export]
macro_rules! __pin_project_drop_field {
    (#[pin] $field:ident) => { $crate::__private::ptr::drop_in_place($field) };
    ($field:ident) => { () };
}

#[doc(hidden)]
#[macro_export]
macro_rules! __pin_project_take_field {
    (#[pin] $field:ident, $new:expr) => { $crate::__private::PhantomData };
    ($field:ident, $new:expr) => { ::core::mem::replace($field, $new) };
}

#[doc(hidden)]
#[macro_export]
macro_rules! __pin_project_set_field {
    (#[pin] $field:ident, $new:expr) => {{ let mut __pinned = $field; __pinned.set($new) }};
    ($field:ident, $new:expr) => { () };
}

#[doc(hidden)]
#[macro_export]
macro_rules! __pin_project_make_unpin_impl {
    // Sabit alanların tipleri `Unpin` ister; öbür alanlar istemez.
    (@bounds [$($head:tt)*] [$($bounds:tt)*]) => {
        $($head)* where $($bounds)* {}
    };
    (@bounds $head:tt $bounds:tt , $($rest:tt)*) => {
        $crate::__pin_project_make_unpin_impl! { @bounds $head $bounds $($rest)* }
    };
    (@bounds $head:tt $bounds:tt $variant:ident: ($($fields:tt)*) $($rest:tt)*) => {
        $crate::__pin_project_make_unpin_impl! { @bounds $head $bounds $($fields)* , $($rest)* }
    };
    (@bounds $head:tt $bounds:tt $field:ident: $($rest:tt)*) => {
        $crate::__pin_project_make_unpin_impl! { @bounds $head $bounds $($rest)* }
    };
    (@bounds $head:tt [$($bounds:tt)*] $krate:tt :: __pin_project_make_unpin_bound!(#[pin] $field_ty:ty) $($rest:tt)*) => {
        $crate::__pin_project_make_unpin_impl! { @bounds $head [$($bounds)* $field_ty: $crate::__private::Unpin,] $($rest)* }
    };
    (@bounds $head:tt $bounds:tt $krate:tt :: __pin_project_make_unpin_bound!($field_ty:ty) $($rest:tt)*) => {
        $crate::__pin_project_make_unpin_impl! { @bounds $head $bounds $($rest)* }
    };
    // Yaşam süresi olan tipte derleyici kendi çıkarır: elle yazılan koşul yaşam süresi anamıyor.
    (
        []
        [$vis:vis $ident:ident]
        [$lifetime:lifetime $($impl_generics:tt)*] $($rest:tt)*
    ) => {};
    (
        []
        [$vis:vis $ident:ident]
        [$($impl_generics:tt)*] [$($ty_generics:tt)*] [$(where $($where_clause:tt)*)?]
        $($field:tt)*
    ) => {
        $crate::__pin_project_make_unpin_impl! {
            @bounds
            [impl<$($impl_generics)*> $crate::__private::Unpin for $ident <$($ty_generics)*>]
            [$($($where_clause)* ,)?]
            $($field)*
        }
    };
    (
        [Unpin]
        [$vis:vis $ident:ident]
        [$($impl_generics:tt)*] [$($ty_generics:tt)*] [$(where $($where_clause:tt)*)?]
        $($field:tt)*
    ) => {
        impl<$($impl_generics)*> !$crate::__private::Unpin for $ident <$($ty_generics)*>
        $(where $($where_clause)*)?
        {
        }
    };
}

#[doc(hidden)]
#[macro_export]
macro_rules! __pin_project_make_drop_impl {
    (
        [$ident:ident]
        [$($impl_generics:tt)*] [$($ty_generics:tt)*] [$(where $($where_clause:tt)*)?]
        $(#[$drop_impl_attrs:meta])*
        impl $(<
            $( $lifetime:lifetime $(: $lifetime_bound:lifetime)? ),* $(,)?
            $( $generics:ident
                $(: $generics_bound:path)?
                $(: ?$generics_unsized_bound:path)?
                $(: $generics_lifetime_bound:lifetime)?
            ),*
        >)? PinnedDrop for $self_ty:ty
        $(where
            $( $where_clause_ty:ty
                $(: $where_clause_bound:path)?
                $(: ?$where_clause_unsized_bound:path)?
                $(: $where_clause_lifetime_bound:lifetime)?
            ),* $(,)?
        )?
        {
            $(#[$drop_fn_attrs:meta])*
            fn drop($($arg:ident)+: Pin<&mut Self>) {
                $($tt:tt)*
            }
        }
        [] // PinnedDrop is incompatible with project_replace.
    ) => {
        $crate::__pin_project_make_drop_impl! {
            @pinned
            [$(#[$drop_impl_attrs])*]
            [$(<
                $( $lifetime $(: $lifetime_bound)? ,)*
                $( $generics
                    $(: $generics_bound)?
                    $(: ?$generics_unsized_bound)?
                    $(: $generics_lifetime_bound)?
                ),*
            >)?] [$self_ty]
            [$(where
                $( $where_clause_ty
                    $(: $where_clause_bound)?
                    $(: ?$where_clause_unsized_bound)?
                    $(: $where_clause_lifetime_bound)?
                ),*
            )?]
            [$(#[$drop_fn_attrs])*] [$($arg)+] { $($tt)* }
        }
    };
    (
        @pinned
        [$(#[$drop_impl_attrs:meta])*] [$($drop_generics:tt)*] [$self_ty:ty]
        [$($drop_where_clause:tt)*]
        [$(#[$drop_fn_attrs:meta])*] [$($arg:ident)+] { $($tt:tt)* }
    ) => {
        $(#[$drop_impl_attrs])*
        impl $($drop_generics)* $crate::__private::Drop for $self_ty
        $($drop_where_clause)*
        {
            $(#[$drop_fn_attrs])*
            fn drop(&pin mut self) {
                fn __drop_inner $($drop_generics)* (
                    $($arg)+: $crate::__private::Pin<&mut $self_ty>,
                )
                $($drop_where_clause)*
                {
                    fn __drop_inner() {}
                    $($tt)*
                }
                __drop_inner(self);
            }
        }
    };
    (
        [$ident:ident]
        [$($impl_generics:tt)*] [$($ty_generics:tt)*] [$($where_clause:tt)*]
        [$($_proj_replace_ident:ident)?]
    ) => {};
}
