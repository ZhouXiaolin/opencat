use super::draw_op::DrawOp;
use super::media_plan::FrameMediaPlan;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DrawOpFrame {
    pub ops: Vec<DrawOp>,
    pub subtrees: Vec<Vec<DrawOp>>,
    pub paints: Vec<crate::canvas::paint::PaintSpec>,
    pub paths: Vec<super::draw_types::EncodedPath>,
    pub children: Vec<super::draw_types::RuntimeEffectChildRef>,
    pub strings: Vec<String>,
    pub bytes: Vec<u8>,
    pub byte_ranges: Vec<super::draw_types::TableRange>,
    pub f32_pool: Vec<f32>,
    pub ranges: Vec<super::draw_types::DrawOpRange>,
    pub resources: Vec<super::draw_types::ResourceRef>,
    pub effects: Vec<super::draw_types::EffectRef>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RenderFrame {
    pub draw: DrawOpFrame,
    pub media: FrameMediaPlan,
    pub gpu: Option<crate::ir::gpu_stream::GpuSection>,
}

#[derive(Default)]
pub struct DrawFrameScratch {
    pub ops: Vec<DrawOp>,
    pub subtrees: Vec<Vec<DrawOp>>,
    pub encoded_ops: Vec<u8>,
    pub encoded_subtrees: Vec<u8>,
    pub children: Vec<super::draw_types::RuntimeEffectChildRef>,
    pub encoded_children: Vec<u8>,
    pub f32_pool: Vec<f32>,
    pub bytes: Vec<u8>,
    pub byte_ranges: Vec<super::draw_types::TableRange>,
    pub strings_utf8: Vec<u8>,
    pub string_ranges: Vec<super::draw_types::TableRange>,
}

impl DrawFrameScratch {
    pub fn clear(&mut self) {
        self.ops.clear();
        self.subtrees.clear();
        self.encoded_ops.clear();
        self.encoded_subtrees.clear();
        self.children.clear();
        self.encoded_children.clear();
        self.f32_pool.clear();
        self.bytes.clear();
        self.byte_ranges.clear();
        self.strings_utf8.clear();
        self.string_ranges.clear();
    }
}
