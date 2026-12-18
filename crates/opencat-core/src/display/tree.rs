use crate::analyze::fingerprint::SubtreeSnapshotFingerprint;
use crate::canvas::paint::ImageFilterSpec;
use crate::display::list::{DisplayClip, DisplayItem, DisplayRect, DisplayTransform, DrawScriptDisplayItem};
use crate::layout::tree::LayoutOutputFingerprint;
use crate::resolve::tree::ElementId;
use crate::semantic::fingerprint::ElementInputFingerprints;

#[derive(Clone, Debug)]
pub struct DisplayTree {
    pub root: DisplayNode,
}

#[derive(Clone, Debug)]
pub struct HiddenChildDisplayNode {
    pub node: DisplayNode,
    pub owner_id: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct DisplayRecordedSubtreeFingerprint(pub u64);

#[derive(Clone, Debug)]
pub struct DisplayNode {
    pub element_id: ElementId,
    pub input_fingerprints: ElementInputFingerprints,
    pub layout_output_fingerprint: LayoutOutputFingerprint,
    pub recorded_subtree_fingerprint: DisplayRecordedSubtreeFingerprint,
    pub transform: DisplayTransform,
    pub opacity: f32,
    pub blend_mode: crate::canvas::paint::BlendMode,
    pub isolate: bool,
    pub subtree_has_blend: bool,
    pub css_filter_image: Option<ImageFilterSpec>,
    pub backdrop_blur_sigma: Option<f32>,
    pub backdrop_filter_image: Option<ImageFilterSpec>,
    pub backdrop_root: bool,
    pub mask_image: Option<crate::style::BackgroundFill>,
    pub paint_clip: Option<DisplayClip>,
    pub clip: Option<DisplayClip>,
    pub item: DisplayItem,
    pub layer_bounds: DisplayRect,
    pub paint_fingerprint: Option<u64>,
    pub snapshot_fingerprint: Option<SubtreeSnapshotFingerprint>,
    pub children: Vec<DisplayNode>,
    pub draw_slot: Option<DrawScriptDisplayItem>,
    pub hidden_subtree: Vec<HiddenChildDisplayNode>,
}
