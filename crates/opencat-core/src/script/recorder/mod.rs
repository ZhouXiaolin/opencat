
mod store;

pub use store::{GpuStreamRecord, MutationStore};

use crate::ir::draw_op::DrawOp;
use crate::script::ScriptTextSource;
use crate::script::mutations::StyleMutations;

pub trait MutationRecorder {
    fn record_draw_op(&mut self, id: &str, cmd: DrawOp) {
        self.record_canvas_op(id, crate::script::canvas_op::CanvasOp::Op(cmd));
    }

    fn record_canvas_op(&mut self, id: &str, cmd: crate::script::canvas_op::CanvasOp);

    fn reset_canvas(&mut self, id: &str) {
        let _ = id;
    }

    fn record_draw_picture(&mut self, target_id: &str, owner_id: &str, x: f32, y: f32);

    fn record_canvas_svg(&mut self, canvas_id: &str, markup: String) {
        let _ = (canvas_id, markup);
    }

    fn record_child_override(
        &mut self,
        _host_id: &str,
        _override: crate::script::mutations::ChildOverride,
    ) {
    }

    fn record_canvas_runtime_effect(
        &mut self,
        id: &str,
        sksl: String,
        uniforms_bytes: Vec<u8>,
        children: Vec<crate::ir::draw_types::ScriptRuntimeEffectChild>,
        dst: crate::ir::draw_op::Rect4,
    );

    fn reset_for_frame(&mut self, current_frame: u32, fps: u32);
    fn snapshot_mutations(&self) -> StyleMutations;

    fn read_style_value(&self, id: &str, property: &str) -> Option<serde_json::Value>;
    fn write_style_value(&mut self, id: &str, property: &str, value: serde_json::Value);

    fn register_text_source(&mut self, id: &str, source: ScriptTextSource);
    fn clear_text_sources(&mut self);
    fn get_text_source(&self, id: &str) -> Option<&ScriptTextSource>;

    fn tree_overlay(&self) -> Option<&crate::script::tree::TreeOverlay> {
        None
    }
    fn tree_overlay_mut(&mut self) -> Option<&mut crate::script::tree::TreeOverlay> {
        None
    }

    fn set_text_styles(
        &mut self,
        _styles: &std::sync::Arc<std::collections::HashMap<String, crate::style::ComputedTextStyle>>,
    ) {
    }
    fn text_style(&self, _id: &str) -> Option<&crate::style::ComputedTextStyle> {
        None
    }
    fn effective_text_style(&self, _id: &str) -> crate::style::ComputedTextStyle {
        Default::default()
    }

    fn set_viewport(&mut self, _width: f32, _height: f32) {}

    fn set_svg_filters(
        &mut self,
        _defs: Option<std::sync::Arc<std::collections::HashMap<String, (f32, f32)>>>,
    ) {
    }

    fn text_leaf_ranges(&mut self, _id: &str) -> Vec<(Vec<String>, usize, usize)> {
        Vec::new()
    }
    fn current_frame(&self) -> u32;
    fn script_frame(&self) -> u32;
    fn set_frame_override(&mut self, frame: Option<u32>);
    fn script_time_secs(&self) -> f64;
    fn set_time_override_secs(&mut self, secs: Option<f64>);
}
