
use std::path::Path;
use std::sync::Arc;

use anyhow::Result;
use rayon::prelude::*;

use opencat_core::fonts::font_asset_id;
use opencat_core::ir::RenderFrame;
use opencat_core::ir::asset_id::asset_id_for_lottie;
use opencat_core::lifecycle::{CompositionDraft, HostInputs, PrepareError, ResourceKind};
use opencat_core::parse::ParsedComposition;
use opencat_core::parse::preflight::collect_resource_requests_from_parsed;
use opencat_core::parse::primitives::LottieSource;
use opencat_core::pipeline::DefaultPipeline;

use crate::EnginePipeline;
use crate::fonts::engine_default_font_faces;
use crate::resource::loader::EngineLoader;
use crate::script::EngineJsContext;

type CorePipeline = DefaultPipeline<EngineJsContext>;

pub struct EnginePipelineHost {
    pub pipeline: CorePipeline,
    pub loader: Arc<EngineLoader>,
}

impl EnginePipelineHost {
    pub fn pipeline(&mut self) -> &mut CorePipeline {
        &mut self.pipeline
    }

    pub fn loader(&self) -> &EngineLoader {
        &self.loader
    }

    pub fn loader_arc(&self) -> &Arc<EngineLoader> {
        &self.loader
    }

    pub fn info(&self) -> &opencat_core::ir::CompositionInfo {
        use opencat_core::pipeline::Pipeline;
        self.pipeline.info()
    }

    pub fn composition(&self) -> &opencat_core::parse::composition::Composition {
        self.pipeline.composition()
    }

    pub fn render_frame(&mut self, idx: u32) -> Result<RenderFrame> {
        use opencat_core::pipeline::Pipeline;
        self.pipeline.render_frame(idx)
    }

    pub fn inspect_frame(
        &mut self,
        idx: u32,
    ) -> Result<Vec<opencat_core::pipeline::FrameElementRect>> {
        self.pipeline.inspect_frame(idx)
    }
}

pub fn open_engine_pipeline(input: &str, base_dir: Option<&Path>) -> Result<EnginePipeline> {
    use crate::script::bridge::{install_asset_bridge, install_glsl_reflector};
    use crate::script::EngineJsContext;
    use opencat_core::script::js_context::JsContext;

    let cache_base = dirs::home_dir().unwrap_or_else(|| std::env::current_dir().unwrap_or_default());
    let loader = EngineLoader::new(
        base_dir.unwrap_or(&cache_base).to_path_buf(),
        cache_base.join(".opencat").join("assets"),
    )?;
    let ctx = EngineJsContext::new()?;
    install_glsl_reflector(&ctx);
    install_asset_bridge(&ctx, loader.base_dir());
    open(input, loader, ctx)
}

pub fn open(
    input: &str,
    mut loader: EngineLoader,
    scripts: EngineJsContext,
) -> Result<EnginePipeline> {
    let base_dir = loader
        .base_dir()
        .canonicalize()
        .unwrap_or_else(|_| loader.base_dir().to_path_buf());
    if !input.trim_start().starts_with('<') {
        anyhow::bail!(
            "opencat accepts HTML/dist documents only; compile JSX/Remotion sources to HTML/JS first"
        );
    }
    let timing = std::env::var_os("OC_FRAME_TIMING").is_some();
    let t0 = timing.then(std::time::Instant::now);
    let parsed = crate::script::html::parse_with_base_dir(input, Some(&base_dir))?;
    if let Some(t) = t0 {
        eprintln!("[timing-open] parse={:.0}ms", t.elapsed().as_secs_f64() * 1e3);
    }
    let font_bytes = loader.load_font_manifest(&parsed.font_manifest)?;
    loader.register_font_handles(&parsed.font_manifest, &font_bytes)?;
    if let Some(t) = t0 {
        eprintln!("[timing-open] fonts={:.0}ms", t.elapsed().as_secs_f64() * 1e3);
    }
    let host = open_parsed_host_owned_with_fonts(
        parsed,
        loader,
        scripts,
        engine_default_font_faces(),
        font_bytes,
    )?;
    Ok(host)
}

fn open_parsed_host_owned_with_fonts(
    parsed: ParsedComposition,
    mut loader: EngineLoader,
    scripts: EngineJsContext,
    font_bytes: Vec<Vec<u8>>,
    font_bytes_by_face_id: std::collections::HashMap<String, Vec<u8>>,
) -> Result<EnginePipelineHost> {
    let draft = CompositionDraft::from_parsed(parsed);
    let requests = collect_resource_requests_from_parsed(draft.parsed());

    let timing = std::env::var_os("OC_FRAME_TIMING").is_some();
    let t0 = timing.then(std::time::Instant::now);
    loader.load_all(&requests)?;
    if let Some(t) = t0 {
        eprintln!("[timing-open] load_all={:.0}ms", t.elapsed().as_secs_f64() * 1e3);
    }
    let t1 = timing.then(std::time::Instant::now);

    let mut inputs = HostInputs::empty()
        .with_base_font_faces(font_bytes)
        .with_sans_serif_family("Noto Sans SC")
        .with_font_fallback_dirs(crate::fonts::engine_font_fallback_dirs());

    let mut image_bytes: Vec<(opencat_core::ir::asset_id::AssetId, Vec<u8>)> =
        Vec::with_capacity(requests.images.len());
    for src in &requests.images {
        let Some(id) = opencat_core::ir::asset_id::asset_id_for_image(src) else {
            continue;
        };
        if loader.handle(&id).is_none() {
            loader.register_missing_placeholder(&id)?;
        }
        if let Some(handle) = loader.handle(&id)
            && let Ok(bytes) = handle.read_bytes()
        {
            image_bytes.push((id, bytes.into_owned()));
        }
    }
    let image_metas: Vec<Option<opencat_core::probe::ImageMeta>> = image_bytes
        .par_iter()
        .map(|(_, bytes)| crate::probe::probe_image(bytes).ok())
        .collect();
    for ((id, _), meta) in image_bytes.into_iter().zip(image_metas) {
        if let Some(meta) = meta {
            inputs.insert_image(id, meta).map_err(prepare_err)?;
        }
    }

    for src in &requests.videos {
        let id = opencat_core::ir::asset_id::asset_id_for_video(src);
        if let Some(handle) = loader.handle(&id) {
            if let Ok(bytes) = handle.read_bytes() {
                if let Ok(meta) = crate::probe::probe_video(&bytes) {
                    inputs.insert_video(id, meta).map_err(prepare_err)?;
                }
            }
        }
    }

    for src in &requests.svgs {
        if let Some(document) = loader.load_svg_document(src) {
            inputs
                .insert_svg(opencat_core::ir::asset_id::asset_id_for_svg(src), document)
                .map_err(prepare_err)?;
        }
    }

    for req in &requests.lotties {
        let Some(bundle_id) = asset_id_for_lottie(&req.source) else {
            continue;
        };
        let source_id = match &req.source {
            LottieSource::Path(p) => opencat_core::ir::asset_id::AssetId::new(
                opencat_core::ir::asset_id::ResourceKind::Image,
                p.clone(),
            ),
            LottieSource::Url(u) => opencat_core::ir::asset_id::asset_id_for_url(u),
            LottieSource::Unset => continue,
        };
        if let Some(handle) = loader.handle(&source_id) {
            if let Ok(bytes) = handle.read_bytes() {
                if let Ok(json) = std::str::from_utf8(&bytes) {
                    if let Ok(meta) = crate::probe::parse_lottie_meta(json) {
                        inputs.insert_lottie(bundle_id, meta).map_err(prepare_err)?;
                    }
                }
            }
        }
    }

    for src in &requests.audios {
        if let Some(id) = opencat_core::ir::asset_id::asset_id_for_audio(src) {
            inputs.insert_audio(id).map_err(prepare_err)?;
        }
    }

    for req in draft.requirements().requests() {
        if req.kind != ResourceKind::Font {
            continue;
        }
        let face_id = draft
            .parsed()
            .font_manifest
            .faces
            .iter()
            .find(|f| font_asset_id(&f.source) == req.asset_id.key)
            .map(|f| f.id.as_str());
        let Some(face_id) = face_id else {
            continue;
        };
        let Some(font_bytes) = font_bytes_by_face_id.get(face_id) else {
            continue;
        };
        inputs
            .insert_document_font(req.asset_id.clone(), font_bytes.clone())
            .map_err(prepare_err)?;
    }

    let prepared = draft.prepare(inputs).map_err(prepare_err)?;
    if let Some(t) = t1 {
        eprintln!("[timing-open] probe_insert={:.0}ms", t.elapsed().as_secs_f64() * 1e3);
    }
    let t2 = timing.then(std::time::Instant::now);
    let mut pipeline = prepared.open_pipeline(scripts)?;
    if let Some(t) = t2 {
        eprintln!("[timing-open] open_pipeline={:.0}ms", t.elapsed().as_secs_f64() * 1e3);
    }
    pipeline.set_document_base(&loader.base_dir().to_string_lossy());

    let composition = pipeline.composition().clone();
    loader.register_canvas_asset_aliases(&composition);

    Ok(EnginePipelineHost {
        pipeline,
        loader: Arc::new(loader),
    })
}

fn prepare_err(err: PrepareError) -> anyhow::Error {
    anyhow::anyhow!(err)
}
