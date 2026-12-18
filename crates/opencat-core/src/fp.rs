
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

#[cfg(test)]
mod tests {
    use super::*;

    fp_struct! {
        #[derive(Debug)]
        struct Toy {
            a: u32 => [Layout, Paint],
            b: f32 => [Paint] bits,
            c: Option<f32> => [Layout] opt_bits,
            skipped: String => [],
        }
    }

    #[test]
    fn dims_filter_fields_in_declaration_order() {
        let toy = Toy { a: 7, b: 1.5, c: Some(2.5), skipped: "x".into() };

        let mut h = ahash::AHasher::default();
        toy.fp_hash_dim(FpDim::Layout, &mut h);
        let layout = h.finish();

        let mut h = ahash::AHasher::default();
        toy.fp_hash_dim(FpDim::Paint, &mut h);
        let paint = h.finish();

        assert_ne!(layout, paint);

        let mut h = ahash::AHasher::default();
        toy.a.hash(&mut h);
        toy.c.map(FpF32).hash(&mut h);
        assert_eq!(h.finish(), layout);

        let mut h = ahash::AHasher::default();
        toy.a.hash(&mut h);
        FpF32(toy.b).hash(&mut h);
        assert_eq!(h.finish(), paint);
    }

    fp_struct! {
        @impl_hash [Paint]
        #[derive(Debug)]
        struct ToySingle {
            p: u32 => [Paint],
            q: f32 => [Paint] bits,
            dropped: bool => [],
        }
    }

    #[test]
    fn single_dim_impl_hash_delegates_and_excludes_unmarked() {
        let toy = ToySingle { p: 3, q: 0.5, dropped: true };
        let mut h = ahash::AHasher::default();
        toy.hash(&mut h);
        let via_hash = h.finish();

        let mut h = ahash::AHasher::default();
        toy.fp_hash_dim(FpDim::Paint, &mut h);
        assert_eq!(h.finish(), via_hash);

        let other = ToySingle { p: 3, q: 0.5, dropped: !toy.dropped };
        let mut h = ahash::AHasher::default();
        other.hash(&mut h);
        assert_eq!(h.finish(), via_hash);
    }
}
