use std::collections::HashSet;

use anyhow::Result;

use crate::frame_ctx::ScriptFrameCtx;
use crate::script::ScriptTextSource;
use crate::script::mutations::StyleMutations;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ScriptDriverId(pub u64);

pub fn driver_id_from_source(source: &str) -> ScriptDriverId {
    use ahash::AHasher;
    use std::hash::{Hash, Hasher};
    let mut h = AHasher::default();
    source.hash(&mut h);
    ScriptDriverId(h.finish())
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ScriptNodeFacts {
    pub tag: String,
    pub parent: String,
    pub path_data: String,
}

#[derive(Clone, Debug, Default)]
pub struct ScriptTargetRegistry {
    pub visual_ids: HashSet<String>,
    pub canvas_ids: HashSet<String>,
    pub non_visual_ids: HashSet<String>,
    pub facts: std::collections::HashMap<String, ScriptNodeFacts>,
    pub declared_nodes: Vec<crate::script::tree::DeclaredNode>,
    pub text_styles: std::sync::Arc<
        std::collections::HashMap<String, crate::style::ComputedTextStyle>,
    >,
}

impl ScriptTargetRegistry {
    pub fn facts(&self, id: &str) -> Option<&ScriptNodeFacts> {
        self.facts.get(id)
    }

    pub fn targets_eq(&self, other: &Self) -> bool {
        self.visual_ids == other.visual_ids
            && self.canvas_ids == other.canvas_ids
            && self.non_visual_ids == other.non_visual_ids
            && self.facts == other.facts
    }
}

pub trait ScriptHost {
    fn install(&mut self, source: &str) -> Result<ScriptDriverId>;
    fn register_text_source(&mut self, node_id: &str, source: ScriptTextSource);
    fn clear_text_sources(&mut self);
    fn run_frame(
        &mut self,
        driver: ScriptDriverId,
        frame_ctx: &ScriptFrameCtx,
        current_node_id: Option<&str>,
    ) -> Result<Vec<StyleMutations>>;
    fn set_target_registry(&mut self, registry: ScriptTargetRegistry);
    fn set_svg_filters(
        &mut self,
        _defs: Option<std::sync::Arc<std::collections::HashMap<String, (f32, f32)>>>,
    ) {
    }
    fn ensure_target_registry(&mut self, _root_key: u64) -> bool {
        false
    }
    fn cache_target_registry(&mut self, _root_key: u64, _registry: ScriptTargetRegistry) {}
    fn wants_target_registry(&self) -> bool {
        true
    }
    fn text_styles(
        &self,
    ) -> &std::sync::Arc<std::collections::HashMap<String, crate::style::ComputedTextStyle>> {
        static EMPTY: std::sync::OnceLock<
            std::sync::Arc<std::collections::HashMap<String, crate::style::ComputedTextStyle>>,
        > = std::sync::OnceLock::new();
        EMPTY.get_or_init(Default::default)
    }
    fn set_initial_style_from_node(&mut self, _id: &str, _style: &crate::style::NodeStyle) {}
    fn push_computed_style(&mut self, _id: &str, _style: &crate::style::NodeStyle) {}
    fn text_leaf_ranges(&mut self, _id: &str) -> Vec<(Vec<String>, usize, usize)> {
        Vec::new()
    }
    fn take_frame_generated_images(&mut self) -> Vec<crate::ir::FrameGeneratedImage> {
        Vec::new()
    }
    fn take_gpu_streams(&mut self) -> Option<crate::ir::GpuSection> {
        None
    }
}
