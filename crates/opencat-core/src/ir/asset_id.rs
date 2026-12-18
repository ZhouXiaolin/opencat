use std::fmt;
use std::hash::{Hash, Hasher};
use std::path::Path;

use crate::parse::primitives::{
    AudioSource, ImageSource, LottieSource, OpenverseQuery, VideoSource,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ResourceKind {
    Image,
    Video,
    Audio,
    Lottie,
    Font,
    Script,
    Svg,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct AssetId {
    pub kind: ResourceKind,
    pub key: String,
}

impl AssetId {
    pub fn new(kind: ResourceKind, key: impl Into<String>) -> Self {
        Self {
            kind,
            key: key.into(),
        }
    }

    pub fn as_str(&self) -> &str {
        &self.key
    }
}

impl fmt::Display for AssetId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.key)
    }
}

impl serde::Serialize for AssetId {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.key)
    }
}

impl<'de> serde::Deserialize<'de> for AssetId {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let key = <String as serde::Deserialize>::deserialize(deserializer)?;
        let kind = kind_from_canonical_str(&key);
        Ok(AssetId { kind, key })
    }
}

pub fn kind_from_canonical_str(key: &str) -> ResourceKind {
    if let Some(rest) = key.strip_prefix("video:") {
        let _ = rest;
        ResourceKind::Video
    } else if key.starts_with("audio:") {
        ResourceKind::Audio
    } else if key.starts_with("lottie:") {
        ResourceKind::Lottie
    } else if key.starts_with("font:") {
        ResourceKind::Font
    } else if key.starts_with("script:") {
        ResourceKind::Script
    } else if key.starts_with("svg:") {
        ResourceKind::Svg
    } else {
        ResourceKind::Image
    }
}

pub fn asset_id_for_url(url: &str) -> AssetId {
    AssetId::new(ResourceKind::Image, format!("url:{url}"))
}

pub fn asset_id_for_query(query: &OpenverseQuery) -> AssetId {
    let key = if let Some(ar) = &query.aspect_ratio {
        format!(
            "openverse:q={};count={};aspect_ratio={}",
            query.query, query.count, ar
        )
    } else {
        format!("openverse:q={};count={}", query.query, query.count)
    };
    AssetId::new(ResourceKind::Image, key)
}

pub fn asset_id_for_audio_url(url: &str) -> AssetId {
    AssetId::new(ResourceKind::Audio, format!("audio:url:{url}"))
}

pub fn asset_id_for_video_url(url: &str) -> AssetId {
    AssetId::new(ResourceKind::Video, format!("video:url:{url}"))
}


fn path_str(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

pub fn asset_id_for_image(src: &ImageSource) -> Option<AssetId> {
    match src {
        ImageSource::Unset => None,
        ImageSource::Path(p) => Some(AssetId::new(ResourceKind::Image, p.clone())),
        ImageSource::Url(u) => Some(asset_id_for_url(u)),
        ImageSource::Query(q) => Some(asset_id_for_query(q)),
    }
}

pub fn asset_id_for_video(src: &VideoSource) -> AssetId {
    match src {
        VideoSource::Path(p) => AssetId::new(ResourceKind::Video, format!("video:path:{p}")),
        VideoSource::Url(u) => asset_id_for_video_url(u),
    }
}

pub fn asset_id_for_audio(src: &AudioSource) -> Option<AssetId> {
    match src {
        AudioSource::Unset => None,
        AudioSource::Path(p) => Some(AssetId::new(
            ResourceKind::Audio,
            format!("audio:path:{}", path_str(p)),
        )),
        AudioSource::Url(u) => Some(asset_id_for_audio_url(u)),
    }
}

pub fn asset_id_for_lottie(src: &LottieSource) -> Option<AssetId> {
    match src {
        LottieSource::Unset => None,
        LottieSource::Path(p) => Some(AssetId::new(
            ResourceKind::Lottie,
            format!("lottie:path:{p}"),
        )),
        LottieSource::Url(u) => Some(AssetId::new(
            ResourceKind::Lottie,
            format!("lottie:url:{u}"),
        )),
    }
}

pub fn asset_id_for_svg(src: &Path) -> AssetId {
    AssetId::new(ResourceKind::Svg, format!("svg:path:{}", path_str(src)))
}

pub fn stable_hash(value: &str) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}
