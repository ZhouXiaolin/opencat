
macro_rules! hf_attrs {
    ($($name:ident => $key:literal),* $(,)?) => {
        pub const HF_ATTRS: &[(&str, &str)] = &[$((stringify!($name), $key)),*];
        $(
            pub const $name: &str = $key;
        )*
    };
}

hf_attrs! {
    TRACK_INDEX => "data-track-index",
    FROM => "data-from",
    TO => "data-to",
    EFFECT => "data-effect",
    DIRECTION => "data-direction",
    TIMING => "data-timing",
    DAMPING => "data-damping",
    STIFFNESS => "data-stiffness",
    MASS => "data-mass",
    SEED => "data-seed",
    HUE_SHIFT => "data-hueShift",
    MASK_SCALE => "data-maskScale",
}

pub const HF_EVENTS: &[(&str, &str)] = &[("SEEK", "hf-seek")];

pub mod attr {
    pub use super::super::shared::attr::*;
    pub use super::{DAMPING, DIRECTION, EFFECT, FROM, HUE_SHIFT, MASK_SCALE, MASS, SEED, STIFFNESS, TIMING, TO, TRACK_INDEX};
}

pub use super::shared::{AttrSource, ElementProtocol};

