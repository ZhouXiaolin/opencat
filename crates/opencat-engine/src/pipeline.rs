//! Open compositions on a host-owned resource pipeline.
//!
//! The engine is the host: it owns fetch/cache and probes media metadata, then
//! feeds metadata into core's explicit lifecycle
//! (`CompositionDraft` → `HostInputs` → `prepare` → `open_pipeline`). Core never
//! sees ordinary media bytes and never re-derives AssetIds.
//!
//! [`EnginePipelineHost`] bundles the resulting core pipeline together with the
//! engine resource owner ([`EngineLoader`]) so render/audio code can reach the
//! cached bytes for the current [`FrameMediaPlan`] without going through core.

use std::collections::HashMap;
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

/// Core pipeline opened by the engine through the explicit lifecycle
/// (`CompositionDraft` → `HostInputs` → `prepare` →
/// [`opencat_core::lifecycle::PreparedComposition::open_pipeline`]).
type CorePipeline = DefaultPipeline<EngineJsContext>;

/// Engine host: owns the core pipeline **and** the engine resource owner.
///
/// Per issue #2 / #7, the core pipeline no longer owns an engine loader. The
/// engine fetches/caches bytes and prepares metadata itself, then opens core via
/// the lifecycle (`PreparedComposition::open_pipeline`). The [`EngineLoader`]
/// lives here so the frame consumer and audio mixer can read the cached bytes
/// for the current frame's media plan directly — they never reach through the
/// core pipeline.
pub struct EnginePipelineHost {
    /// Core pipeline (pure derivation; no loader access).
    pub pipeline: CorePipeline,
    /// Engine-owned resource owner: cached asset handles, fetcher, providers.
    /// Arc 共享：并行渲染的池线程要读缓存句柄/字节（只读，open 后不再写）。
    pub loader: Arc<EngineLoader>,
}

impl EnginePipelineHost {
    /// Borrow the core pipeline for frame rendering.
    pub fn pipeline(&mut self) -> &mut CorePipeline {
        &mut self.pipeline
    }

    /// Borrow the engine resource owner (cached bytes / handles / providers).
    pub fn loader(&self) -> &EngineLoader {
        &self.loader
    }

    /// 共享所有权克隆：并行渲染池线程各持一份（生命周期与管线解耦）。
    pub fn loader_arc(&self) -> &Arc<EngineLoader> {
        &self.loader
    }

    /// Delegate: composition info (width/height/fps/duration/audio plan).
    ///
    /// `audio_plan` on the returned [`CompositionInfo`] is the **canonical**
    /// composition-level audio schedule. All decode/mix/encode code reads from
    /// this plan; it must not re-walk the AST for segment offsets.
    pub fn info(&self) -> &opencat_core::ir::CompositionInfo {
        use opencat_core::pipeline::Pipeline;
        self.pipeline.info()
    }

    /// Delegate: composition (parsed tree, fps, frames).
    pub fn composition(&self) -> &opencat_core::parse::composition::Composition {
        self.pipeline.composition()
    }

    /// Delegate: render one frame to a deterministic [`RenderFrame`].
    pub fn render_frame(&mut self, idx: u32) -> Result<RenderFrame> {
        use opencat_core::pipeline::Pipeline;
        self.pipeline.render_frame(idx)
    }

    /// Layout inspection from the same resolve/layout sessions as render.
    pub fn inspect_frame(
        &mut self,
        idx: u32,
    ) -> Result<Vec<opencat_core::pipeline::FrameElementRect>> {
        self.pipeline.inspect_frame(idx)
    }
}

/// 一站式 engine 管线装配：`EngineLoader`（base_dir + 仓库缓存目录）+
/// JS ctx（GLSL 反射器 + 资产桥）+ [`open`]。
///
/// 装配序列曾四处手抄（probe / render / single-frame PNG / view 预览）并
/// 各自漂移——view 预览就漏装了反射器与资产桥。新入口一律走这里。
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

/// Parse a composition and open it on the host-owned resource pipeline.
///
/// The engine completes the full host preparation chain before opening core:
/// collect declarative [`ResourceRequests`] → fetch/cache media bytes →
/// probe media metadata locally → hand typed metadata to core prepare.
/// Core alone merges fonts and opens the pipeline.
pub fn open(
    input: &str,
    mut loader: EngineLoader,
    scripts: EngineJsContext,
) -> Result<EnginePipeline> {
    // HTML/JS dist 是唯一入口：提取宿主把文档树与 driver 装进
    // ParsedComposition，字体字节与缓存句柄随后由宿主补齐；core prepare
    // 合并字体库并打开管线。
    let base_dir = loader
        .base_dir()
        .canonicalize()
        .unwrap_or_else(|_| loader.base_dir().to_path_buf());
    // 退役源级 JSX 入口：作者侧 JSX/Remotion 先由 Vite 等打包器编译成
    // HTML/JS dist，再按标准 HTML 文档导入。引擎只保留这一条入口。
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

/// Open a [`ParsedComposition`] through the explicit lifecycle:
/// draft → host fetch → metadata HostInputs → prepare → open_pipeline.
///
/// Hosts never re-derive AssetId: every metadata insert uses the id from
/// [`CompositionDraft::requirements`]. Ordinary image bytes stay on the host;
/// prepare only consumes [`ImageMeta`] (and peers). Document font bytes are
/// content-level inputs keyed by the stable font AssetId.
fn open_parsed_host_owned_with_fonts(
    parsed: ParsedComposition,
    mut loader: EngineLoader,
    scripts: EngineJsContext,
    font_bytes: Vec<Vec<u8>>,
    font_bytes_by_face_id: std::collections::HashMap<String, Vec<u8>>,
) -> Result<EnginePipelineHost> {
    let draft = CompositionDraft::from_parsed(parsed);
    let requests = collect_resource_requests_from_parsed(draft.parsed());

    // Host fetch/cache under canonical AssetIds from core.
    let timing = std::env::var_os("OC_FRAME_TIMING").is_some();
    let t0 = timing.then(std::time::Instant::now);
    loader.load_all(&requests)?;
    if let Some(t) = t0 {
        eprintln!("[timing-open] load_all={:.0}ms", t.elapsed().as_secs_f64() * 1e3);
    }
    let t1 = timing.then(std::time::Instant::now);

    // Host probes bytes directly (issue #40) and inserts metadata into HostInputs.
    let mut inputs = HostInputs::empty()
        .with_base_font_faces(font_bytes)
        .with_sans_serif_family("Noto Sans SC")
        .with_font_fallback_dirs(crate::fonts::engine_font_fallback_dirs());

    // Image: read bytes → probe locally → insert metadata.
    let mut image_bytes: Vec<(opencat_core::ir::asset_id::AssetId, Vec<u8>)> =
        Vec::with_capacity(requests.images.len());
    for src in &requests.images {
        let Some(id) = opencat_core::ir::asset_id::asset_id_for_image(src) else {
            continue;
        };
        if loader.handle(&id).is_none() {
            // 声明了但 host 拿不到（本地文件缺失）：落 1×1 透明占位，浏览器
            // onerror 语义（空内容 + 页面继续），不让整页 fail-fast。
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

    // Video: read bytes → probe locally → insert metadata.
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

    // SVG documents: host fetches markup, pre-reads external `<image href>`
    // bytes, core parses both into DrawOps. A missing document is skipped —
    // render reports MissingResource for that item only.
    for src in &requests.svgs {
        if let Some(document) = loader.load_svg_document(src) {
            inputs
                .insert_svg(opencat_core::ir::asset_id::asset_id_for_svg(src), document)
                .map_err(prepare_err)?;
        }
    }

    // Lottie: read primary JSON bytes → parse locally → insert metadata.
    for req in &requests.lotties {
        let Some(bundle_id) = asset_id_for_lottie(&req.source) else {
            continue;
        };
        // Lottie primary JSON is cached under the source key (path or url id).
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

    // Audio: register presence only.
    for src in &requests.audios {
        if let Some(id) = opencat_core::ir::asset_id::asset_id_for_audio(src) {
            inputs.insert_audio(id).map_err(prepare_err)?;
        }
    }

    // Document fonts: map face-id bytes (from load_font_manifest) onto the
    // stable font AssetId from requirements. Core merges; host does not.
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
            // Missing bytes will fail prepare with MissingInput for this asset.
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
    // 文档 base 目录：脚本内相对资产路径对它 join——three.js GLTFLoader
    // 相对 URL 语义的 opencat 对应物。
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
