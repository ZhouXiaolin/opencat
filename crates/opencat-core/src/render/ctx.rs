
use crate::analyze::compositor::OrderedSceneProgram;
use crate::display::tree::DisplayTree;
use crate::frame_ctx::FrameCtx;
use crate::ir::GeneratedImageTable;
use crate::probe::catalog::PreparedResourceCatalog;
use crate::render::builder::DrawOpBuilder;

pub struct RenderCtx<'a> {
    pub catalog: &'a PreparedResourceCatalog,
    pub frame_ctx: &'a FrameCtx,
    pub display_tree: &'a DisplayTree,
    pub ordered_scene: &'a OrderedSceneProgram<'a>,
    pub builder: &'a mut DrawOpBuilder,
    pub font_db: &'a fontdb::Database,
    pub hidden_picture_stack: Vec<String>,
    pub generated_images: &'a mut GeneratedImageTable,
    pub space3: crate::render::dispatch::Space3,
}
