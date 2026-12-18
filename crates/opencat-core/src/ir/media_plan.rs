use std::sync::Arc;

use super::draw_types::{EffectRef, ImageRef};
use super::generated_image::GeneratedImageId;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrameGeneratedImage {
    pub id: GeneratedImageId,
    pub width: u32,
    pub height: u32,
    pub rgba: Arc<[u8]>,
    pub gpu: Option<crate::ir::generated_image::GpuImageHandle>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrameEncodedImage {
    pub data: crate::ir::draw_types::BytesRangeId,
    pub width: u32,
    pub height: u32,
    pub bytes: Arc<[u8]>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FrameMediaPlan {
    pub images: Vec<ImageRef>,
    pub video_frames: Vec<ImageRef>,
    pub lottie_bundles: Vec<String>,
    pub runtime_effects: Vec<EffectRef>,
    pub generated_images: Vec<FrameGeneratedImage>,
    pub encoded_images: Vec<FrameEncodedImage>,
    pub video_color_matrices: std::collections::BTreeMap<String, crate::media::VideoColorMatrix>,
    pub image_draw_sizes: std::collections::HashMap<ImageRef, (u32, u32)>,
}

pub struct MediaHint<'a> {
    pub asset_id: &'a str,
    pub time_micros: u64,
    pub draw_size: Option<(u32, u32)>,
    pub color_matrix: Option<crate::media::VideoColorMatrix>,
}

impl FrameMediaPlan {
    pub fn media_hints(&self) -> impl Iterator<Item = MediaHint<'_>> {
        self.video_frames.iter().filter_map(|image_ref| match image_ref {
            ImageRef::VideoFrame {
                asset_id,
                time_micros,
            } => Some(MediaHint {
                asset_id,
                time_micros: *time_micros,
                draw_size: self.image_draw_sizes.get(image_ref).copied(),
                color_matrix: self.video_color_matrices.get(asset_id).copied(),
            }),
            _ => None,
        })
    }
}


pub mod wire_spec {
    pub const FIELDS: &[(&str, &str)] = &[
        ("videoFrames", "{ assetId: string; timeMicros: number }[]"),
        ("images", "{ assetId: string }[]"),
        ("lottieBundles", "{ bundleId: string }[]"),
        ("generatedImages", "{ id: number; width: number; height: number }[]"),
        ("videoColorMatrices", "Record<string, 'bt601' | 'bt709'>"),
    ];
}

impl FrameMediaPlan {
    pub fn to_wire_json(&self) -> String {
        use serde_json::{Value, json};

        let video_frames: Vec<Value> = self
            .video_frames
            .iter()
            .filter_map(|r| match r {
                ImageRef::VideoFrame {
                    asset_id,
                    time_micros,
                } => Some(json!({
                    "assetId": asset_id,
                    "timeMicros": time_micros,
                })),
                _ => None,
            })
            .collect();
        let images: Vec<Value> = self
            .images
            .iter()
            .filter_map(|r| match r {
                ImageRef::Static { asset_id } => Some(json!({ "assetId": asset_id })),
                _ => None,
            })
            .collect();
        let lottie_bundles: Vec<Value> = self
            .lottie_bundles
            .iter()
            .map(|id| json!({ "bundleId": id }))
            .collect();
        let generated_images: Vec<Value> = self
            .generated_images
            .iter()
            .map(|g| {
                json!({
                    "id": g.id.0,
                    "width": g.width,
                    "height": g.height,
                })
            })
            .collect();
        let video_color_matrices: std::collections::BTreeMap<&str, &str> = self
            .video_color_matrices
            .iter()
            .map(|(id, m)| {
                (
                    id.as_str(),
                    match m {
                        crate::media::VideoColorMatrix::Bt601 => "bt601",
                        crate::media::VideoColorMatrix::Bt709 => "bt709",
                    },
                )
            })
            .collect();
        json!({
            "videoFrames": video_frames,
            "images": images,
            "lottieBundles": lottie_bundles,
            "generatedImages": generated_images,
            "videoColorMatrices": video_color_matrices,
        })
        .to_string()
    }
}

#[test]
fn wire_json_matches_spec() {
    let mut plan = FrameMediaPlan::default();
    plan.images.push(ImageRef::Static {
        asset_id: "img".into(),
    });
    plan.video_frames.push(ImageRef::VideoFrame {
        asset_id: "vid".into(),
        time_micros: 1234,
    });
    plan.lottie_bundles.push("lot".into());
    plan.generated_images.push(FrameGeneratedImage {
        id: GeneratedImageId(7),
        width: 2,
        height: 3,
        rgba: Arc::from([] as [u8; 0]),
        gpu: None,
    });
    plan.video_color_matrices.insert(
        "vid".into(),
        crate::media::VideoColorMatrix::Bt709,
    );

    let v: serde_json::Value = serde_json::from_str(&plan.to_wire_json()).unwrap();
    let obj = v.as_object().expect("wire JSON 顶层是对象");
    let mut keys: Vec<_> = obj.keys().map(|k| k.as_str()).collect();
    let mut want: Vec<_> = wire_spec::FIELDS.iter().map(|(k, _)| *k).collect();
    keys.sort_unstable();
    want.sort_unstable();
    assert_eq!(keys, want, "顶层键集与 wire_spec 漂移");
    assert_eq!(obj["videoFrames"][0]["assetId"], "vid");
    assert_eq!(obj["videoFrames"][0]["timeMicros"], 1234);
    assert_eq!(obj["images"][0]["assetId"], "img");
    assert_eq!(obj["lottieBundles"][0]["bundleId"], "lot");
    assert_eq!(obj["generatedImages"][0]["id"], 7);
    assert_eq!(obj["videoColorMatrices"]["vid"], "bt709");
}
