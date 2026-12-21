
use std::path::Path;

use anyhow::{Context, Result, anyhow};
use nom_exif::{EntryValue, MediaParser, MediaSource, TrackInfoTag};
use serde::Deserialize;

use opencat_core::probe::{ImageMeta, VideoInfoMeta};

#[derive(Deserialize)]
struct LottieAsset {
    #[serde(default)]
    p: Option<String>,
    #[serde(default)]
    u: Option<String>,
    #[serde(default)]
    #[allow(dead_code)]
    e: Option<String>,
}

pub fn probe_image(bytes: &[u8]) -> Result<ImageMeta> {
    if let Some((w, h)) = opencat_core::svg_asset::svg_dims(bytes) {
        return Ok(ImageMeta {
            width: w,
            height: h,
        });
    }
    let dims = imagesize::blob_size(bytes).context("imagesize: failed to read image dimensions")?;
    Ok(ImageMeta {
        width: dims.width as u32,
        height: dims.height as u32,
    })
}

pub fn probe_video(bytes: &[u8]) -> Result<VideoInfoMeta> {
    let ms = MediaSource::from_memory(bytes.to_vec())
        .context("nom-exif: failed to wrap bytes as MediaSource")?;
    video_info(ms)
}

pub fn probe_video_path(path: &Path) -> Result<VideoInfoMeta> {
    let ms = MediaSource::open(path).context("nom-exif: failed to open video")?;
    video_info(ms)
}

fn video_info<R: std::io::Read>(ms: MediaSource<R>) -> Result<VideoInfoMeta> {
    let mut parser = MediaParser::new();
    let info = parser
        .parse_track(ms)
        .context("nom-exif: parse_track failed")?;

    let width = info
        .get(TrackInfoTag::Width)
        .and_then(entry_u32)
        .ok_or_else(|| anyhow!("video: width tag missing"))?;
    let height = info
        .get(TrackInfoTag::Height)
        .and_then(entry_u32)
        .ok_or_else(|| anyhow!("video: height tag missing"))?;
    let duration_ms = info.get(TrackInfoTag::DurationMs).and_then(entry_u64);
    let duration_micros = duration_ms.map(opencat_core::time::ms_to_duration_micros);

    Ok(VideoInfoMeta {
        width,
        height,
        duration_micros,
        color_matrix: None,
    })
}

pub fn parse_lottie_meta(json: &str) -> Result<opencat_core::lottie::LottieMeta> {
    #[derive(Deserialize)]
    struct LottieRoot {
        #[serde(default)]
        w: Option<f64>,
        #[serde(default)]
        h: Option<f64>,
        #[serde(default)]
        fr: Option<f64>,
        #[serde(default)]
        ip: Option<f64>,
        #[serde(default)]
        op: Option<f64>,
        #[serde(default)]
        assets: Vec<LottieAsset>,
    }

    let root: LottieRoot = serde_json::from_str(json).context("parse lottie json for meta")?;
    let dependencies = external_dependency_names(&root.assets);
    Ok(opencat_core::lottie::LottieMeta {
        width: root.w.unwrap_or(0.0).round().max(0.0) as u32,
        height: root.h.unwrap_or(0.0).round().max(0.0) as u32,
        fps: root.fr.unwrap_or(0.0) as f32,
        in_frame: root.ip.unwrap_or(0.0) as f32,
        out_frame: root.op.unwrap_or(0.0) as f32,
        dependencies,
    })
}

pub fn scan_lottie_dependencies(json: &str) -> Result<Vec<String>> {
    #[derive(Deserialize)]
    struct LottieRoot {
        #[serde(default)]
        assets: Vec<LottieAsset>,
    }

    let root: LottieRoot =
        serde_json::from_str(json).context("parse lottie json for asset scan")?;
    Ok(external_dependency_names(&root.assets))
}

fn external_dependency_names(assets: &[LottieAsset]) -> Vec<String> {
    let mut names = Vec::new();
    for asset in assets {
        let p = asset.p.as_deref().unwrap_or("");
        if p.starts_with("data:") {
            continue;
        }
        let candidate = if !p.is_empty() {
            Some(p)
        } else {
            asset.u.as_deref().filter(|u| !u.is_empty())
        };
        let Some(raw) = candidate else {
            continue;
        };
        let name = raw.rsplit('/').next().unwrap_or(raw).to_string();
        if !name.is_empty() && !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

fn entry_u32(v: &EntryValue) -> Option<u32> {
    match v {
        EntryValue::U32(n) => Some(*n),
        _ => None,
    }
}

fn entry_u64(v: &EntryValue) -> Option<u64> {
    match v {
        EntryValue::U64(n) => Some(*n),
        _ => None,
    }
}
