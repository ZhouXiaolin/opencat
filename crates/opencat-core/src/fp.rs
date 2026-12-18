
use std::hash::{Hash, Hasher};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FpDim {
    Layout,
    Paint,
    Apply,
    TextLayout,
    TextPaint,
    TextPaintDisplay,
}

pub struct FpF32(pub f32);

impl Hash for FpF32 {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.to_bits().hash(state);
    }
}

#[macro_export]
macro_rules! fp_hash_expr {
    ($sf:expr, bits, $st:ident) => {
        std::hash::Hash::hash(&$crate::fp::FpF32($sf), $st);
    };
    ($sf:expr, opt_bits, $st:ident) => {
        std::hash::Hash::hash(&$sf.map($crate::fp::FpF32), $st);
    };
}

#[macro_export]
macro_rules! fp_struct {
    (@field $sf:expr, $dim:ident, $st:ident ; [ $($d:ident),* ]) => {
        $( if $dim == $crate::fp::FpDim::$d { std::hash::Hash::hash(&$sf, $st); } )*
    };
    (@field $sf:expr, $dim:ident, $st:ident $m:ident ; [ $($d:ident),* ]) => {
        $( if $dim == $crate::fp::FpDim::$d { $crate::fp_hash_expr!($sf, $m, $st); } )*
    };
    (
        @impl_hash [$single:ident]
        $(#[$meta:meta])*
        $vis:vis struct $name:ident {
            $(
                $(#[$fmeta:meta])*
                $fvis:vis $fname:ident : $fty:ty
                    => [ $($dim:ident),* ] $($mode:ident)?
            ),* $(,)?
        }
    ) => {
        $crate::fp_struct! {
            $(#[$meta])*
            $vis struct $name {
                $(
                    $(#[$fmeta])*
                    $fvis $fname : $fty => [ $($dim),* ] $($mode)?,
                )*
            }
        }
        impl std::hash::Hash for $name {
            fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
                self.fp_hash_dim($crate::fp::FpDim::$single, state);
            }
        }
    };
    (
        $(#[$meta:meta])*
        $vis:vis struct $name:ident {
            $(
                $(#[$fmeta:meta])*
                $fvis:vis $fname:ident : $fty:ty
                    => [ $($dim:ident),* ] $($mode:ident)?
            ),* $(,)?
        }
    ) => {
        $(#[$meta])*
        $vis struct $name {
            $(
                $(#[$fmeta])*
                $fvis $fname : $fty,
            )*
        }

        impl $name {
            pub fn fp_hash_dim<H: std::hash::Hasher>(
                &self,
                dim: $crate::fp::FpDim,
                state: &mut H,
            ) {
                $(
                    $crate::fp_struct!(
                        @field self.$fname, dim, state $($mode)? ;
                        [ $($dim),* ]
                    );
                )*
                let _ = dim; // 全字段 `=> []` 的结构体也需要 dim 形参
            }
        }
    };
}
