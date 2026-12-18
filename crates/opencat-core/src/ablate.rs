
use std::sync::OnceLock;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Ablation {
    LayoutMerkle,
    DisplayMerkle,
    FontSystem,
    Swash,
    VideoFrames,
    RuntimeEffects,
    GlyphRasters,
    GeneratedImages,
}

const TOKENS: &[(Ablation, &str)] = &[
    (Ablation::LayoutMerkle, "layout_merkle"),
    (Ablation::DisplayMerkle, "display_merkle"),
    (Ablation::FontSystem, "font_system"),
    (Ablation::Swash, "swash"),
    (Ablation::VideoFrames, "video_frames"),
    (Ablation::RuntimeEffects, "runtime_effects"),
    (Ablation::GlyphRasters, "glyph_rasters"),
    (Ablation::GeneratedImages, "generated_images"),
];

fn mask() -> u32 {
    static MASK: OnceLock<u32> = OnceLock::new();
    *MASK.get_or_init(|| {
        let Ok(value) = std::env::var("OC_ABLATE") else {
            return 0;
        };
        let all = TOKENS
            .iter()
            .fold(0, |mask, (variant, _)| mask | 1 << *variant as u32);
        let mut mask = 0;
        for token in value.split(',').map(str::trim).filter(|t| !t.is_empty()) {
            if token == "all" {
                mask |= all;
                continue;
            }
            match TOKENS.iter().find(|(_, name)| *name == token) {
                Some((variant, _)) => mask |= 1 << *variant as u32,
                None => log::warn!("unknown OC_ABLATE token `{token}`; ignoring"),
            }
        }
        mask
    })
}

pub fn ablated(which: Ablation) -> bool {
    mask() & (1 << which as u32) != 0
}

pub fn active() -> Vec<&'static str> {
    TOKENS
        .iter()
        .filter(|(variant, _)| ablated(*variant))
        .map(|(_, name)| *name)
        .collect()
}
