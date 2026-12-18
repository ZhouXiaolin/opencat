use std::sync::Arc;
use crate::ir::asset_id::AssetId;
use crate::media::VideoFrameTiming;
use crate::parse::transition::TransitionKind;
use crate::script::TextUnitOverrideBatch;
use crate::semantic::fingerprint::ElementInputFingerprints;
use crate::style::ComputedTextStyle;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct ElementId(pub u64);

#[derive(Clone, Debug, Default)]
pub struct ElementDrawSlot {
    pub commands: Arc<Vec<crate::script::canvas_op::CanvasOp>>,
}

#[derive(Clone, Debug)]
pub struct ElementNode {
    pub id: ElementId,
    pub kind: ElementKind,
    pub style: super::style::ComputedStyle,
    pub children: Arc<Vec<ElementNode>>,
    pub draw_slot: ElementDrawSlot,
    pub fingerprints: ElementInputFingerprints,
}

#[derive(Clone, Debug)]
pub enum ElementKind {
    Div(ElementDiv),
    Timeline(ElementTimeline),
    Text(ElementText),
    Bitmap(ElementBitmap),
    Lottie(ElementLottie),
    Canvas(ElementCanvas),
    SvgPath(ElementSvgPath),
    Svg(ElementSvg),
}

#[derive(Clone, Debug, Default)]
pub struct ElementDiv;

#[derive(Clone, Debug)]
pub struct ElementTimeline {
    pub transition: Option<ElementTimelineTransition>,
}

#[derive(Clone, Debug)]
pub struct ElementTimelineTransition {
    pub progress: f32,
    pub kind: TransitionKind,
}

#[derive(Clone, Debug)]
pub struct ElementText {
    pub text: String,
    pub text_style: ComputedTextStyle,
    pub text_unit_overrides: Option<TextUnitOverrideBatch>,
}

#[derive(Clone, Debug)]
pub struct ElementBitmap {
    pub asset_id: AssetId,
    pub width: u32,
    pub height: u32,
    pub attr_size: Option<(f32, f32)>,
    pub video_timing: Option<VideoFrameTiming>,
}

#[derive(Clone, Debug)]
pub struct ElementLottie {
    pub bundle_id: AssetId,
    pub width: u32,
    pub height: u32,
    pub fps: f32,
    pub in_frame: f32,
    pub out_frame: f32,
    pub timing: VideoFrameTiming,
}

#[derive(Clone, Debug)]
pub struct ElementCanvas {
    pub commands: Arc<Vec<crate::script::canvas_op::CanvasOp>>,
    pub bitmap: Option<(f32, f32)>,
}

#[derive(Clone, Debug)]
pub struct ElementSvgPath {
    pub path_data: Vec<String>,
    pub view_box: [f32; 4],
    pub intrinsic_size: Option<(f32, f32)>,
}

#[derive(Clone, Debug)]
pub struct ElementSvg {
    pub src: std::path::PathBuf,
    pub inline: Option<std::sync::Arc<str>>,
    pub width: Option<f32>,
    pub height: Option<f32>,
    pub preserve_aspect_ratio: Option<String>,
    pub intrinsic_size: Option<(f32, f32)>,
}

impl ElementNode {}
