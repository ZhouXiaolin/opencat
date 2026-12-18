#[derive(Clone, Copy, Debug)]
pub struct LayoutRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct TextFragment {
    pub start: usize,
    pub end: usize,
    pub rect: LayoutRect,
}

#[derive(Clone, Debug)]
pub struct LayoutNode {
    pub id: String,
    pub rect: LayoutRect,
    pub output_fingerprint: LayoutOutputFingerprint,
    pub children: Vec<LayoutNode>,
    pub inline_fragments: Option<std::sync::Arc<[TextFragment]>>,
    pub baseline: Option<f32>,
    pub wrap_width: Option<f32>,
}

#[derive(Clone, Debug)]
pub struct LayoutTree {
    pub root: LayoutNode,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct LayoutOutputFingerprint {
    pub local: u64,
    pub subtree: u64,
    pub record_size: u64,
}
