//! Shared per-frame executor for pipeline implementations.

use std::sync::Arc;

use anyhow::Result;

#[cfg(feature = "profile")]
use tracing::{Level, event, span};

use crate::analyze::compositor::OrderedSceneProgram;
use crate::analyze::fingerprint::compute_display_tree_fingerprints;
use crate::display::build::DisplayBuildSession;
use crate::frame_ctx::{FrameCtx, ScriptFrameCtx};
use crate::ir::{DrawOpFrame, FrameMediaPlan};
use crate::ir::draw_op::DrawOp;
use crate::ir::draw_types::{ImageRef, RuntimeEffectChildRef};
use crate::ir::generated_image::GeneratedImageId;
use crate::layout::LayoutSession;
use crate::parse::composition::Composition;
use crate::probe::catalog::PreparedResourceCatalog;
use crate::render::RenderCtx;
use crate::render::builder::DrawOpBuilder;
use crate::render::media_plan::build_media_plan;

/// The document's author-asserted video color-matrix overrides
/// (`data-color-matrix`), keyed by canonical asset id — the media-plan input
/// that routes host video decoding to an asset's real YUV→RGB encoding.
fn video_color_matrices(
    catalog: &PreparedResourceCatalog,
) -> std::collections::BTreeMap<String, crate::media::VideoColorMatrix> {
    catalog
        .videos
        .iter()
        .filter_map(|(id, meta)| meta.color_matrix.map(|m| (id.key.clone(), m)))
        .collect()
}
use crate::resolve::resolve::resolve_ui_tree_with_script_cache;
use crate::script::ScriptHost;
use crate::text::DefaultFontProvider;

/// Intermediate trees produced by the shared resolve + layout pass that both
/// [`render_frame_with_state`] and inspection consume. Geometry here is exactly
/// what the real pipeline uses for the given frame.
///
/// Crate-private: hosts consume [`crate::ir::RenderFrame`] and
/// [`super::DefaultPipeline::inspect_frame`], not this intermediate type.
pub(crate) struct FrameEvaluation {
    pub frame_ctx: FrameCtx,
    /// Composition root node for this frame (source tree before resolve).
    pub source_root: crate::parse::node::Node,
    pub element_root: crate::resolve::tree::ElementNode,
    pub layout_tree: crate::layout::tree::LayoutTree,
    /// OC_FRAME_TIMING=1 时的子段耗时（ms）；未开启时全 0。
    pub timings: FrameSubTimings,
}

/// 纯插桩（OC_FRAME_TIMING=1 才累计）：script 相位内部子段，ms/帧。
#[derive(Default, Clone, Copy)]
pub(crate) struct FrameSubTimings {
    pub src: f64,
    pub js: f64,
    pub probe: f64,
    pub drv: f64,
    pub meas: f64,
    pub meas_n: u64,
    pub slab1: u64,
    pub slabn: u64,
    pub tree: f64,
    pub layout: f64,
    pub display: f64,
    pub ops: f64,
}

/// Resolve scripts + layout for one frame using the pipeline's live sessions.
///
/// This is the single resolve/layout path shared by render and inspection so
/// diagnostic rects cannot drift from the trees that produce [`RenderFrame`].
#[allow(clippy::too_many_arguments)]
pub(crate) fn evaluate_frame_layout(
    composition: &Composition,
    frame_index: u32,
    layout_session: &mut LayoutSession,
    font_db: &Arc<fontdb::Database>,
    catalog: &mut PreparedResourceCatalog,
    script: &mut dyn ScriptHost,
) -> Result<FrameEvaluation> {
    #[cfg(feature = "profile")]
    let _resolve_span = span!(target: "render.scene", Level::TRACE, "resolve_ui_tree").entered();
    let frame_ctx = FrameCtx {
        frame: frame_index,
        fps: composition.fps,
        width: composition.width,
        height: composition.height,
        frames: composition.frames,
    };
    let script_frame_ctx = ScriptFrameCtx::global(&frame_ctx);
    let timing = std::env::var_os("OC_FRAME_TIMING").is_some();
    let ts_src = timing.then(std::time::Instant::now);
    let source_root = composition.root_node(&frame_ctx);
    let src = ts_src
        .map(|t| t.elapsed().as_secs_f64() * 1e3)
        .unwrap_or(0.0);
    #[cfg(feature = "profile")]
    let _script_span = span!(target: "render.pipeline", Level::TRACE, "script").entered();
    let ts_tree = timing.then(std::time::Instant::now);
    let element_root = crate::text::scope_font_db(font_db, || {
        resolve_ui_tree_with_script_cache(
            &source_root,
            &frame_ctx,
            &script_frame_ctx,
            catalog,
            None,
            script,
            composition.html_build.clone(),
            None,
        )
    })?;
    let tree = ts_tree
        .map(|t| t.elapsed().as_secs_f64() * 1e3)
        .unwrap_or(0.0);
    let (js, probe, drv, meas, meas_n, slab1, slabn) = if timing {
        crate::resolve::resolve::take_script_timings()
    } else {
        (0.0, 0.0, 0.0, 0.0, 0, 0, 0)
    };
    if timing {
        let (sty, mut_, ast, fpu, cln, n_res, n_sty, dsum, dn) =
            crate::resolve::resolve::take_tree_breakdown();
        let other = tree - js - probe - sty - mut_ - ast - fpu - cln;
        eprintln!(
            "[timing-tree] f{} sty={:.2} mut={:.2} ast={:.2} fp={:.2} cln={:.2} other={:.2} (tree={:.2} js={:.2} probe={:.2}) nodes={} stycalls={} avgstack={:.1}",
            frame_index,
            sty,
            mut_,
            ast,
            fpu,
            cln,
            other,
            tree,
            js,
            probe,
            n_res,
            n_sty,
            if dn > 0 { dsum as f64 / dn as f64 } else { 0.0 },
        );
        let (seed, init, cln2, fs, inst, n_seed) =
            crate::resolve::resolve::take_tree_breakdown2();
        let other2 = other - seed - init - cln2 - fs - inst;
        eprintln!(
            "[timing-tree2] f{} seed={:.2} init={:.2} cln2={:.2} fs={:.2} inst={:.2} rest2={:.2} scopes={}",
            frame_index, seed, init, cln2, fs, inst, other2, n_seed,
        );
        let (kinds, entry, root, chd, ihs, idt, en, shk) =
            crate::resolve::resolve::take_tree_breakdown3();
        eprintln!(
            "[timing-tree3] f{} entry={:.2} root={:.2} chd={:.2} ihs={:.2} idt={:.2} en={:.2} shk={:.2} div={:.2} text={:.2} svg={:.2}",
            frame_index, entry, root, chd, ihs, idt, en, shk, kinds[0], kinds[1], kinds[4],
        );
    }
    #[cfg(feature = "profile")]
    drop(_script_span);
    #[cfg(feature = "profile")]
    drop(_resolve_span);

    let provider = DefaultFontProvider::from_arc(font_db.clone());
    let ts_layout = timing.then(std::time::Instant::now);
    let (layout_tree, layout_pass) =
        layout_session.compute_layout_with_provider(&element_root, &frame_ctx, &provider)?;
    let layout = ts_layout
        .map(|t| t.elapsed().as_secs_f64() * 1e3)
        .unwrap_or(0.0);
    #[cfg(not(feature = "profile"))]
    let _ = layout_pass;

    #[cfg(feature = "profile")]
    {
        event!(target: "render.layout", Level::TRACE, kind = "layout", name = "reused_nodes", result = "count", amount = layout_pass.reused_nodes as u64);
        event!(target: "render.layout", Level::TRACE, kind = "layout", name = "input_merkle_full_hit_subtrees", result = "count", amount = layout_pass.input_merkle_full_hit_subtrees as u64);
        event!(target: "render.layout", Level::TRACE, kind = "layout", name = "input_merkle_full_hit_nodes", result = "count", amount = layout_pass.input_merkle_full_hit_nodes as u64);
        event!(target: "render.layout", Level::TRACE, kind = "layout", name = "layout_merkle_skipped_subtrees", result = "count", amount = layout_pass.layout_merkle_skipped_subtrees as u64);
        event!(target: "render.layout", Level::TRACE, kind = "layout", name = "layout_merkle_skipped_nodes", result = "count", amount = layout_pass.layout_merkle_skipped_nodes as u64);
        event!(target: "render.layout", Level::TRACE, kind = "layout", name = "layout_dirty", result = "count", amount = layout_pass.layout_dirty_nodes as u64);
        event!(target: "render.layout", Level::TRACE, kind = "layout", name = "raster_dirty", result = "count", amount = layout_pass.raster_dirty_nodes as u64);
        event!(target: "render.layout", Level::TRACE, kind = "layout", name = "structure_rebuild", result = "count", amount = layout_pass.structure_rebuild as u64);
    }

    Ok(FrameEvaluation {
        frame_ctx,
        source_root,
        element_root,
        layout_tree,
        timings: FrameSubTimings {
            src,
            js,
            probe,
            drv,
            meas,
            meas_n,
            slab1,
            slabn,
            tree,
            layout,
            display: 0.0,
            ops: 0.0,
        },
    })
}

#[allow(clippy::too_many_arguments)]
pub fn render_frame_with_state(
    composition: &Composition,
    frame_index: u32,
    layout_session: &mut LayoutSession,
    display_build_session: &mut DisplayBuildSession,
    font_db: &Arc<fontdb::Database>,
    catalog: &mut PreparedResourceCatalog,
    script: &mut dyn ScriptHost,
    generated_images: &mut crate::ir::GeneratedImageTable,
    gpu_targets_executed: &mut std::collections::HashSet<String>,
) -> Result<(DrawOpFrame, FrameMediaPlan, Option<crate::ir::GpuSection>)> {
    #[cfg(feature = "profile")]
    let _frame_span = span!(
        target: "render.pipeline",
        Level::TRACE,
        "frame",
        frame = frame_index,
        width = composition.width as i64,
        height = composition.height as i64,
        fps = composition.fps as i64,
        mode = "scene"
    )
    .entered();

    // Retire entries no frame has refreshed. Declared at the top of the frame
    // so every insert below is stamped with the composition frame index that
    // asked for it — that is what makes out-of-order and repeated renders
    // (preview scrubbing) expire correctly instead of by call count.
    generated_images.advance_frame(frame_index as u64);

    let phase_debug = std::env::var("OC_PHASE_DEBUG").as_deref() == Ok("1");
    let phase_started = phase_debug.then(std::time::Instant::now);
    let timing_sub = std::env::var_os("OC_FRAME_TIMING").is_some();
    let evaluation = evaluate_frame_layout(
        composition,
        frame_index,
        layout_session,
        font_db,
        catalog,
        script,
    )?;
    let resolve_ms = phase_started.map(|t| t.elapsed().as_millis());
    // Scripts may have generated RGBA images this frame (canvas putImageData
    // / surface auto-bake path). Land them in the pipeline table BEFORE
    // the media plan is built so hosts receive the payloads for this frame.
    for image in script.take_frame_generated_images() {
        // GPU-resident entries carry no CPU pixels (see `FrameGeneratedImage`);
        // stream placeholders ship none either — the executing host backfills
        // from this frame's render payload before drawing.
        match (image.gpu, image.rgba.is_empty()) {
            (Some(gpu), _) => {
                generated_images.insert_gpu(image.id, image.width, image.height, gpu)?
            }
            (None, true) => {
                generated_images.insert_placeholder(image.id, image.width, image.height)?
            }
            (None, false) => {
                generated_images.insert(image.id, image.width, image.height, image.rgba)?
            }
        }
    }
    // GPU 命令流段（getContext 录制面 + 占位 DrawOps 已在 draw 流）。
    let mut gpu = script.take_gpu_streams();
    let frame_ctx = evaluation.frame_ctx;
    let element_root = evaluation.element_root;
    let layout_tree = evaluation.layout_tree;

    #[cfg(feature = "profile")]
    let _display_span = span!(target: "render.scene", Level::TRACE, "build_display_tree").entered();
    let display_started = phase_started.map(|_| std::time::Instant::now());
    let ts_display = timing_sub.then(std::time::Instant::now);
    let (display_tree, display_stats) =
        display_build_session.build_with_cache(&element_root, &layout_tree, &frame_ctx)?;
    let display_ms = display_started.map(|t| t.elapsed().as_millis());
    #[cfg(feature = "profile")]
    {
        event!(target: "render.display", Level::TRACE, kind = "display", name = "display_merkle_skipped_subtrees", result = "count", amount = display_stats.subtree_full_hit_subtrees as u64);
        event!(target: "render.display", Level::TRACE, kind = "display", name = "display_merkle_skipped_nodes", result = "count", amount = display_stats.subtree_full_hit_nodes as u64);
        event!(target: "render.display", Level::TRACE, kind = "display", name = "display_rebuilt_nodes", result = "count", amount = display_stats.rebuilt_nodes as u64);
        event!(target: "render.display", Level::TRACE, kind = "display", name = "display_apply_only_nodes", result = "count", amount = display_stats.apply_only_nodes as u64);
    }
    #[cfg(not(feature = "profile"))]
    let _ = display_stats;
    let mut display_tree = display_tree;
    compute_display_tree_fingerprints(&mut display_tree);
    let mut timings = evaluation.timings;
    if let Some(t) = ts_display {
        timings.display = t.elapsed().as_secs_f64() * 1e3;
    }
    // 临时调试（OC_DBG_DISPLAY=1）：打印 display 层所有带 transform 的节点。
    if std::env::var_os("OC_DBG_DISPLAY").is_some() {
        fn dump_display(n: &crate::display::tree::DisplayNode, depth: usize) {
            if !n.transform.transforms.is_empty() {
                eprintln!(
                    "[dbg-display] num={} depth={} transforms={:?} local_m4={} filter={}",
                    n.element_id.0,
                    depth,
                    n.transform.transforms,
                    n.transform.local_m4.is_some(),
                    n.css_filter_image.is_some()
                );
            }
            for c in &n.children {
                dump_display(c, depth + 1);
            }
        }
        dump_display(&display_tree.root, 0);
    }
    #[cfg(feature = "profile")]
    drop(_display_span);

    let ordered_scene = OrderedSceneProgram::build(&display_tree);
    let ts_ops = timing_sub.then(std::time::Instant::now);

    let mut builder = DrawOpBuilder::default();
    let mut ctx = RenderCtx {
        catalog: &*catalog,
        frame_ctx: &frame_ctx,
        display_tree: &display_tree,
        ordered_scene: &ordered_scene,
        builder: &mut builder,
        font_db: font_db.as_ref(),
        hidden_picture_stack: Vec::new(),
        generated_images,
        space3: crate::render::dispatch::Space3::root(),
    };

    crate::text::scope_font_db(font_db, || {
        crate::render::dispatch::render_display_tree(&mut ctx)
    })?;

    let mut frame = builder.finish();
    // core 唯一生产 hook：pattern-tile 可见区整理（engine/web 共同消费同一
    // 裁减结果；合同见 render::cull）。OC_PATTERN_CULL=0 关闭（AB knob），
    // OC_PATTERN_CULL_STATS=1 按帧打印计数（纯诊断，不进 schema）。
    let cull_stats =
        crate::render::cull::cull_pattern_tiles(&mut frame, (frame_ctx.width, frame_ctx.height));
    if std::env::var_os("OC_PATTERN_CULL_STATS").is_some() {
        eprintln!("[pattern-cull] frame={frame_index} {cull_stats:?}");
    }
    // 临时调试（OC_DBG_OPS=1：大位移统计；=2：dump 一帧的中段 op 序列；
    // =3：气泡 RRect 的全局累计位移——变换栈模拟）。
    if let Ok(mode) = std::env::var("OC_DBG_OPS") {
        match mode.as_str() {
            "3" => {
                let mut stack: Vec<(f32, f32)> = Vec::new();
                let (mut tx, mut ty) = (0.0f32, 0.0f32);
                for (i, op) in frame.ops.iter().enumerate() {
                    match op {
                        crate::ir::draw_op::DrawOp::Save
                        | crate::ir::draw_op::DrawOp::SaveLayer { .. }
                        | crate::ir::draw_op::DrawOp::SaveBackdropLayer { .. } => {
                            stack.push((tx, ty));
                        }
                        crate::ir::draw_op::DrawOp::Restore => {
                            if let Some((x, y)) = stack.pop() {
                                tx = x;
                                ty = y;
                            }
                        }
                        crate::ir::draw_op::DrawOp::Translate { x, y } => {
                            tx += x;
                            ty += y;
                        }
                        crate::ir::draw_op::DrawOp::RRect { rect, .. } => {
                            if rect.width > 590.0 && rect.width < 600.0 {
                                eprintln!(
                                    "[dbg-rr] f{f} depth={d} acc=({tx:.1},{ty:.1}) rect={rect:?}",
                                    f = frame_ctx.frame,
                                    d = stack.len(),
                                );
                            }
                        }
                        _ => {}
                    }
                }
            }
            "2" => {
                for (i, op) in frame.ops.iter().enumerate().skip(140).take(120) {
                    let dbg = format!("{:?}", op);
                    eprintln!("[dbg-ops2] op[{i}] = {}", &dbg[..dbg.len().min(72)]);
                }
            }
            _ => {
                let mut shown = 0;
                for (i, op) in frame.ops.iter().enumerate() {
                    if let crate::ir::draw_op::DrawOp::Translate { x, y } = op {
                        if (*y < -400.0 || *x < -400.0) && shown < 8 {
                            shown += 1;
                            eprintln!("[dbg-ops] op[{i}] Translate x={x} y={y}");
                        }
                    }
                }
            }
        }
    }
    if phase_debug {
        eprintln!(
            "[phase] frame {} resolve_ms={:?} display_ms={:?} scene_raster_ms={}",
            frame_index,
            resolve_ms,
            display_ms,
            phase_started.map(|t| t.elapsed().as_millis()).unwrap_or(0)
        );
    }
    if std::env::var_os("OC_DBG_STACK").is_some() {
        debug_stack_balance(&frame.ops);
    }
    let media_plan = build_media_plan(&frame, generated_images, &video_color_matrices(catalog));
    generated_images
        .note_plan_refs(media_plan.generated_images.iter().map(|g| g.id));
    prune_unconsumed_gpu_streams(&frame, &mut gpu, gpu_targets_executed);
    if let Some(t) = ts_ops {
        timings.ops = t.elapsed().as_secs_f64() * 1e3;
        eprintln!(
            "[timing-sub] f{} src={:.1} js={:.1} probe={:.1} drv={:.1} meas={:.1}x{} tree={:.1} layout={:.1} display={:.1} ops={:.1} slabs={:.1}x{:.1}",
            frame_index,
            timings.src,
            timings.js,
            timings.probe,
            timings.drv,
            timings.meas,
            timings.meas_n,
            timings.tree,
            timings.layout,
            timings.display,
            timings.ops,
            timings.slab1 as f64,
            timings.slabn as f64,
        );
    }
    Ok((frame, media_plan, gpu))
}

/// Debug-only (`OC_DBG_STACK=1`): report the save/restore balance of a
/// finished frame. A non-zero final depth means a composite/tree Paint leaked
/// its canvas transform into following siblings.
fn debug_stack_balance(ops: &[crate::ir::draw_op::DrawOp]) {
    use crate::ir::draw_op::DrawOp;
    let mut depth: i64 = 0;
    let mut min_depth: i64 = 0;
    let mut first_neg: Option<usize> = None;
    for (i, op) in ops.iter().enumerate() {
        match op {
            DrawOp::Save | DrawOp::SaveLayer { .. } | DrawOp::SaveBackdropLayer { .. } => {
                depth += 1;
            }
            DrawOp::Restore => {
                depth -= 1;
                if depth < min_depth {
                    min_depth = depth;
                    if first_neg.is_none() {
                        first_neg = Some(i);
                    }
                }
            }
            _ => {}
        }
    }
    eprintln!(
        "[stack] ops={} final_depth={} min_depth={} first_negative_op={:?}",
        ops.len(),
        depth,
        min_depth,
        first_neg
    );
    if depth != 0 || min_depth < 0 {
        report_first_negative(ops, first_neg);
    }
}

fn report_first_negative(ops: &[crate::ir::draw_op::DrawOp], first_neg: Option<usize>) {
    if let Some(i) = first_neg {
        let lo = i.saturating_sub(6);
        for (j, op) in ops[lo..=i].iter().enumerate() {
            eprintln!("[stack]   op[{}] = {:?}", lo + j, op);
        }
    }
}

fn collect_generated_image_refs(
    ops: &[DrawOp],
    into: &mut std::collections::HashSet<GeneratedImageId>,
) {
    for op in ops {
        match op {
            DrawOp::Image {
                image: ImageRef::Generated { id },
                ..
            }
            | DrawOp::ImageRect {
                image: ImageRef::Generated { id },
                ..
            } => {
                into.insert(*id);
            }
            _ => {}
        }
    }
}

fn gpu_stream_has_draw_call(ops: &[u8]) -> bool {
    use crate::ir::gpu_stream::gl_opcode::{self, PAYLOAD_LEN};
    let mut o = 0usize;
    while o < ops.len() {
        let op = ops[o];
        let Some(len) = PAYLOAD_LEN.get(op as usize).copied().flatten() else {
            return false;
        };
        if matches!(
            op,
            gl_opcode::DRAW_ARRAYS
                | gl_opcode::DRAW_ELEMENTS
                | gl_opcode::DRAW_ARRAYS_INSTANCED
                | gl_opcode::DRAW_ELEMENTS_INSTANCED
        ) {
            return true;
        }
        o += 1 + len as usize;
    }
    false
}

fn prune_unconsumed_gpu_streams(
    frame: &DrawOpFrame,
    gpu: &mut Option<crate::ir::GpuSection>,
    targets_executed: &mut std::collections::HashSet<String>,
) {
    let Some(section) = gpu.as_mut() else {
        return;
    };
    let mut consumed = std::collections::HashSet::new();
    collect_generated_image_refs(&frame.ops, &mut consumed);
    for subtree in &frame.subtrees {
        collect_generated_image_refs(subtree, &mut consumed);
    }
    for child in &frame.children {
        if let RuntimeEffectChildRef::Image(ImageRef::Generated { id }) = child {
            consumed.insert(*id);
        }
    }
    section.streams.retain(|stream| {
        let keep = consumed.contains(&stream.image_id)
            || !gpu_stream_has_draw_call(&stream.ops.ops)
            || !targets_executed.contains(&stream.target_id);
        if keep {
            targets_executed.insert(stream.target_id.clone());
        }
        keep
    });
}
