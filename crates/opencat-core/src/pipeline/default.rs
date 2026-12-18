use std::sync::Arc;

use anyhow::Result;

use crate::display::build::DisplayBuildSession;
use crate::ir::{CompositionInfo, GeneratedImageTable, RenderFrame};
use crate::layout::LayoutSession;
use crate::parse::composition::Composition;
use crate::probe::catalog::PreparedResourceCatalog;
use crate::script::js_context::JsContext;

use super::Pipeline;

const DEFAULT_GENERATED_IMAGE_MAX_AGE: usize = 2;

pub struct DefaultPipeline<S: JsContext> {
    composition: Composition,
    info: CompositionInfo,
    catalog: PreparedResourceCatalog,
    scripts: crate::script::ScriptRealm<S>,
    layout_session: LayoutSession,
    display_build_session: DisplayBuildSession,
    font_db: Arc<fontdb::Database>,
    generated_images: GeneratedImageTable,
    gpu_targets_executed: std::collections::HashSet<String>,
}

impl<S: JsContext> DefaultPipeline<S> {
    pub(crate) fn open_with_prepared_catalog(
        parsed: crate::parse::ParsedComposition,
        catalog: PreparedResourceCatalog,
        scripts: S,
        font_db: Arc<fontdb::Database>,
    ) -> Result<Self> {
        let (composition, info, live_host) = build_pipeline_state(parsed, scripts)?;

        Ok(Self {
            composition,
            info,
            catalog,
            scripts: live_host,
            layout_session: LayoutSession::new(),
            display_build_session: DisplayBuildSession::new(),
            font_db,
            generated_images: GeneratedImageTable::with_max_age(DEFAULT_GENERATED_IMAGE_MAX_AGE),
            gpu_targets_executed: std::collections::HashSet::new(),
        })
    }

    pub fn composition(&self) -> &Composition {
        &self.composition
    }

    pub fn catalog(&self) -> &PreparedResourceCatalog {
        &self.catalog
    }

    pub fn scripts(&self) -> &crate::script::ScriptRealm<S> {
        &self.scripts
    }

    pub fn set_document_base(&mut self, base: &str) {
        self.scripts.set_document_base(base);
    }

    pub fn inspect_frame(
        &mut self,
        frame_index: u32,
    ) -> Result<Vec<super::inspect::FrameElementRect>> {
        let evaluation = self.evaluate_frame(frame_index)?;
        super::inspect::collect_frame_element_rects(
            &evaluation.source_root,
            &evaluation.element_root,
            &evaluation.layout_tree,
        )
    }

    pub(crate) fn evaluate_frame(
        &mut self,
        frame_index: u32,
    ) -> Result<super::frame::FrameEvaluation> {
        super::frame::evaluate_frame_layout(
            &self.composition,
            frame_index,
            &mut self.layout_session,
            &self.font_db,
            &mut self.catalog,
            &mut self.scripts,
        )
    }
}

fn build_pipeline_state<S: JsContext>(
    parsed: crate::parse::ParsedComposition,
    scripts: S,
) -> Result<(Composition, CompositionInfo, crate::script::ScriptRealm<S>)> {
    let root_node = parsed.root;
    let composition = Composition::new("pipeline")
        .size(parsed.width, parsed.height)
        .fps(parsed.fps as u32)
        .duration(parsed.duration)
        .root(move |_ctx| root_node.clone())
        .audio_sources(parsed.audio_sources)
        .html_build(parsed.html_build)
        .build()?;

    let audio_plan = crate::media::collect_audio_plan(&composition);
    let info = CompositionInfo {
        width: composition.width as u32,
        height: composition.height as u32,
        fps: composition.fps,
        duration: composition.duration,
        audio_plan,
    };

    let realm = crate::script::ScriptRealm::new(scripts)?;

    Ok((composition, info, realm))
}

impl<S: JsContext> Pipeline for DefaultPipeline<S> {
    type Scripts = S;

    fn info(&self) -> &CompositionInfo {
        &self.info
    }

    fn render_frame(&mut self, frame_index: u32) -> Result<RenderFrame> {
        let (draw, media, gpu) = super::frame::render_frame_with_state(
            &self.composition,
            frame_index,
            &mut self.layout_session,
            &mut self.display_build_session,
            &self.font_db,
            &mut self.catalog,
            &mut self.scripts,
            &mut self.generated_images,
            &mut self.gpu_targets_executed,
        )?;
        Ok(RenderFrame { draw, media, gpu })
    }
}
