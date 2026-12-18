use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

pub use crate::ir::asset_id::{AssetId, ResourceKind};
use crate::lottie::LottieMeta;
pub use crate::parse::primitives::VideoSource;
use crate::parse::primitives::{AudioSource, ImageSource, LottieSource};
use crate::svg_asset::SvgDocument;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct LottieRequest {
    pub source: LottieSource,
}

#[derive(Default, Clone, Debug)]
pub struct ResourceRequests {
    pub images: HashSet<ImageSource>,
    pub videos: HashSet<VideoSource>,
    pub audios: HashSet<AudioSource>,
    pub lotties: HashSet<LottieRequest>,
    pub svgs: HashSet<PathBuf>,
}

#[derive(Default, Clone, Debug)]
pub struct PreparedResourceCatalog {
    pub images: HashMap<AssetId, ImageMeta>,
    pub videos: HashMap<AssetId, VideoInfoMeta>,
    pub audios: HashSet<AssetId>,
    pub lotties: HashMap<AssetId, LottieMeta>,
    pub svgs: HashMap<AssetId, SvgDocument>,
    pub aliases: HashMap<AssetId, AssetId>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImageMeta {
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoInfoMeta {
    pub width: u32,
    pub height: u32,
    pub duration_micros: Option<crate::time::DurationMicros>,
    pub color_matrix: Option<crate::media::VideoColorMatrix>,
}

impl VideoInfoMeta {
    pub fn duration_secs(&self) -> Option<f64> {
        self.duration_micros
            .map(|d| crate::time::timestamp_micros_to_secs(d.0))
    }
}

impl PreparedResourceCatalog {
    pub fn svg(&self, id: &AssetId) -> Option<&SvgDocument> {
        self.svgs.get(id)
    }

    pub fn resolve_image(&self, src: &ImageSource) -> anyhow::Result<AssetId> {
        match crate::ir::asset_id::asset_id_for_image(src) {
            Some(id) => Ok(id),
            None => anyhow::bail!("unset image source"),
        }
    }

    pub fn register_dimensions(&mut self, locator: &str, width: u32, height: u32) -> AssetId {
        let id = AssetId::new(ResourceKind::Image, locator.to_owned());
        self.images
            .entry(id.clone())
            .or_insert(ImageMeta { width, height });
        id
    }

    pub fn register_video_dimensions(
        &mut self,
        locator: &str,
        width: u32,
        height: u32,
        duration_secs: Option<f64>,
    ) -> AssetId {
        let id = AssetId::new(ResourceKind::Video, locator.to_owned());
        let duration_micros = crate::time::optional_secs_to_duration_micros(duration_secs);
        self.videos.entry(id.clone()).or_insert(VideoInfoMeta {
            width,
            height,
            duration_micros,
            color_matrix: None,
        });
        id
    }

    pub fn set_video_color_matrix(&mut self, id: &AssetId, matrix: crate::media::VideoColorMatrix) {
        if let Some(meta) = self.videos.get_mut(id) {
            meta.color_matrix = Some(matrix);
        }
    }

    pub fn register_audio(&mut self, locator: &str) -> AssetId {
        let id = AssetId::new(ResourceKind::Audio, locator.to_owned());
        self.audios.insert(id.clone());
        id
    }

    pub fn alias(&mut self, alias: AssetId, target: &AssetId) -> anyhow::Result<()> {
        let kind = self
            .canonical_kind(target)
            .ok_or_else(|| anyhow::anyhow!("alias target {target:?} is not a declared asset"))?;
        match kind {
            CanonicalKind::Image => {
                let meta = self.images.get(target).copied().expect("checked above");
                self.images.insert(alias.clone(), meta);
            }
            CanonicalKind::Video => {
                let meta = self.videos.get(target).cloned().expect("checked above");
                self.videos.insert(alias.clone(), meta);
            }
            CanonicalKind::Audio => {
                self.audios.insert(alias.clone());
            }
            CanonicalKind::Lottie => {
                let meta = self.lotties.get(target).cloned().expect("checked above");
                self.lotties.insert(alias.clone(), meta);
            }
        }
        self.aliases.insert(alias, target.clone());
        Ok(())
    }

    pub fn dimensions(&self, id: &AssetId) -> (u32, u32) {
        self.images
            .get(id)
            .map(|m| (m.width, m.height))
            .or_else(|| self.videos.get(id).map(|m| (m.width, m.height)))
            .unwrap_or((0, 0))
    }

    pub fn video_info(&self, id: &AssetId) -> Option<VideoInfoMeta> {
        self.videos.get(id).copied()
    }

    pub fn resolve_lottie(&self, src: &LottieSource) -> anyhow::Result<AssetId> {
        crate::ir::asset_id::asset_id_for_lottie(src)
            .ok_or_else(|| anyhow::anyhow!("unset lottie source"))
    }

    pub fn lottie_meta(&self, id: &AssetId) -> Option<LottieMeta> {
        self.lotties.get(id).cloned()
    }

    pub fn resolve_alias(&self, alias: &AssetId) -> Option<AssetId> {
        self.aliases.get(alias).cloned()
    }

    pub fn is_known_asset(&self, id: &AssetId) -> bool {
        self.canonical_kind(id).is_some() || self.aliases.contains_key(id)
    }

    pub fn canonical_kind(&self, id: &AssetId) -> Option<CanonicalKind> {
        if self.images.contains_key(id) {
            Some(CanonicalKind::Image)
        } else if self.videos.contains_key(id) {
            Some(CanonicalKind::Video)
        } else if self.audios.contains(id) {
            Some(CanonicalKind::Audio)
        } else if self.lotties.contains_key(id) {
            Some(CanonicalKind::Lottie)
        } else {
            None
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CanonicalKind {
    Image,
    Video,
    Audio,
    Lottie,
}
