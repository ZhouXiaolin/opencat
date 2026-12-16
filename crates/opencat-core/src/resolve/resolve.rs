use anyhow::{Result, ensure};

use crate::{
    FrameCtx, Node,
    frame_ctx::{ScriptFrameCtx, frames_to_duration_secs},
    ir::asset_id::{AssetId, ResourceKind, asset_id_for_video_url},
    ir::draw_types::ImageRef,
    media::VideoFrameTiming,
    parse::{
        node::NodeKind,
        primitives::{Canvas, Div, Image, Lottie, Path, Svg, Text, Video, VideoSource},
        time::TimelineNode,
        time::{FrameState, TimelineOrigin, frame_state_for_root_at},
    },
    probe::catalog::{PreparedResourceCatalog, VideoInfoMeta},
    resolve::{
        path_bounds,
        style::{ComputedLayoutStyle, ComputedStyle, ComputedVisualStyle, InheritedStyle},
        tree::{
            ElementBitmap, ElementCanvas, ElementDiv, ElementDrawSlot, ElementId, ElementKind,
            ElementLottie, ElementNode, ElementSvg, ElementSvgPath, ElementText, ElementTimeline,
            ElementTimelineTransition,
        },
    },
    script::{ScriptHost, ScriptTargetRegistry, StyleMutations, TextUnitOverrideBatch},
    semantic::fingerprint::compute_element_input_fingerprints,
    style::LengthPercentageAuto,
    style::{NodeStyle, resolve_text_style},
};

use crate::ir::draw_op::DrawOp;

use std::collections::{HashMap, HashSet};

use std::sync::Arc;

use crate::css::VarLink;

#[derive(Default)]
struct ElementIdAllocator {
    next: u64,
}

impl ElementIdAllocator {
    fn alloc(&mut self) -> ElementId {
        let id = ElementId(self.next);
        self.next += 1;
        id
    }
}

struct ResolveContext<'a> {
    frame_ctx: &'a FrameCtx,
    script_frame_ctx: &'a ScriptFrameCtx,
    ids: &'a mut ElementIdAllocator,
    inherited_style: &'a InheritedStyle,
    assets: &'a mut PreparedResourceCatalog,

    script_runtime: &'a mut dyn ScriptHost,
    mutation_stack: &'a mut Vec<StyleMutations>,
    /// html 前端的构建上下文（运行期 appendChild 的子树重建用）。None =
    /// 结构不可变通道（声明树），child_overrides 不会出现。Arc 传递：布局
    /// 探针的 thread_local scope 不能存调用栈借用。
    html_build: Option<std::sync::Arc<crate::parse::document::HtmlBuildCtx>>,
    reuse: Option<ResolveReuse<'a>>,
}

pub(crate) struct ResolveReuse<'a> {
    pub prev_by_id: &'a HashMap<String, Vec<&'a crate::resolve::tree::ElementNode>>,
    pub dirty: &'a mut std::collections::HashSet<String>,
}

impl ResolveReuse<'_> {
    fn reborrow(&mut self) -> ResolveReuse<'_> {
        ResolveReuse {
            prev_by_id: self.prev_by_id,
            dirty: self.dirty,
        }
    }
}

// OC_FRAME_TIMING=1 时的纯插桩：script 相位内部子段累计（微秒）。未开启时
// 零写入，frame 路径经 take_script_timings 消费并清零。
thread_local! {
    static JS_US: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static PROBE_US: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static DRV_US: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static MEAS_US: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static MEAS_N: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static SLAB1: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static SLABN: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}
static TIMING_ON: std::sync::OnceLock<bool> = const { std::sync::OnceLock::new() };

fn frame_timing_on() -> bool {
    *TIMING_ON.get_or_init(|| std::env::var_os("OC_FRAME_TIMING").is_some())
}

pub(crate) fn add_script_js(d: std::time::Duration) {
    JS_US.with(|c| c.set(c.get() + d.as_micros() as u64));
}

pub(crate) fn add_script_probe(d: std::time::Duration) {
    PROBE_US.with(|c| c.set(c.get() + d.as_micros() as u64));
}

pub(crate) fn add_script_drv(d: std::time::Duration) {
    DRV_US.with(|c| c.set(c.get() + d.as_micros() as u64));
}

pub(crate) fn add_script_meas(d: std::time::Duration) {
    MEAS_US.with(|c| c.set(c.get() + d.as_micros() as u64));
    MEAS_N.with(|c| c.set(c.get() + 1));
}

pub(crate) fn take_script_timings() -> (f64, f64, f64, f64, u64, u64, u64) {
    let js = JS_US.with(|c| c.replace(0));
    let probe = PROBE_US.with(|c| c.replace(0));
    let drv = DRV_US.with(|c| c.replace(0));
    let meas = MEAS_US.with(|c| c.replace(0));
    let meas_n = MEAS_N.with(|c| c.replace(0));
    let slab1 = SLAB1.with(|c| c.replace(0));
    let slabn = SLABN.with(|c| c.replace(0));
    (
        js as f64 / 1e3,
        probe as f64 / 1e3,
        drv as f64 / 1e3,
        meas as f64 / 1e3,
        meas_n,
        slab1,
        slabn,
    )
}

thread_local! {
    static STY_US: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static MUT_US: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static AST_US: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static FPU_US: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static CLN_US: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static N_RES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static N_STY: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static DEPTH_SUM: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static DEPTH_N: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static SEED_US: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static INIT_US: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static CLN2_US: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static FS_US: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static INST_US: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static N_SEED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static ENTRY_US: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static KIND_STACK: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static KIND_SELF0: std::cell::Cell<i64> = const { std::cell::Cell::new(0) };
    static KIND_SELF1: std::cell::Cell<i64> = const { std::cell::Cell::new(0) };
    static KIND_SELF2: std::cell::Cell<i64> = const { std::cell::Cell::new(0) };
    static KIND_SELF3: std::cell::Cell<i64> = const { std::cell::Cell::new(0) };
    static KIND_SELF4: std::cell::Cell<i64> = const { std::cell::Cell::new(0) };
    static KIND_SELF5: std::cell::Cell<i64> = const { std::cell::Cell::new(0) };
    static KIND_SELF6: std::cell::Cell<i64> = const { std::cell::Cell::new(0) };
    static KIND_SELF7: std::cell::Cell<i64> = const { std::cell::Cell::new(0) };
    static KIND_SELF8: std::cell::Cell<i64> = const { std::cell::Cell::new(0) };
    static RES_ROOT_US: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static CHD_US: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static IHS_US: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static IDT_US: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static EN_US: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static SHK_US: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

fn kind_cell(i: u8) -> &'static std::thread::LocalKey<std::cell::Cell<i64>> {
    match i {
        0 => &KIND_SELF0,
        1 => &KIND_SELF1,
        2 => &KIND_SELF2,
        3 => &KIND_SELF3,
        4 => &KIND_SELF4,
        5 => &KIND_SELF5,
        6 => &KIND_SELF6,
        7 => &KIND_SELF7,
        _ => &KIND_SELF8,
    }
}

fn kind_idx(kind: &NodeKind) -> u8 {
    match kind {
        NodeKind::Div(_) => 0,
        NodeKind::Text(_) => 1,
        NodeKind::Image(_) => 2,
        NodeKind::Canvas(_) => 3,
        NodeKind::Svg(_) => 4,
        NodeKind::Path(_) => 5,
        NodeKind::Video(_) => 6,
        NodeKind::Lottie(_) => 7,
        NodeKind::Timeline(_) => 8,
    }
}

fn timed<T>(
    cell: &'static std::thread::LocalKey<std::cell::Cell<u64>>,
    f: impl FnOnce() -> T,
) -> T {
    if !frame_timing_on() || crate::script::layout_probe::measuring() {
        return f();
    }
    let t = std::time::Instant::now();
    let out = f();
    cell.with(|c| c.set(c.get() + t.elapsed().as_micros() as u64));
    out
}

fn cln<T: Clone>(v: &T) -> T {
    timed(&CLN_US, || v.clone())
}

pub(crate) fn take_tree_breakdown() -> (f64, f64, f64, f64, f64, u64, u64, u64, u64) {
    let sty = STY_US.with(|c| c.replace(0));
    let mut_ = MUT_US.with(|c| c.replace(0));
    let ast = AST_US.with(|c| c.replace(0));
    let fpu = FPU_US.with(|c| c.replace(0));
    let cln = CLN_US.with(|c| c.replace(0));
    let n_res = N_RES.with(|c| c.replace(0));
    let n_sty = N_STY.with(|c| c.replace(0));
    let dsum = DEPTH_SUM.with(|c| c.replace(0));
    let dn = DEPTH_N.with(|c| c.replace(0));
    (
        sty as f64 / 1e3,
        mut_ as f64 / 1e3,
        ast as f64 / 1e3,
        fpu as f64 / 1e3,
        cln as f64 / 1e3,
        n_res,
        n_sty,
        dsum,
        dn,
    )
}

pub(crate) fn take_tree_breakdown2() -> (f64, f64, f64, f64, f64, u64) {
    let seed = SEED_US.with(|c| c.replace(0));
    let init = INIT_US.with(|c| c.replace(0));
    let cln2 = CLN2_US.with(|c| c.replace(0));
    let fs = FS_US.with(|c| c.replace(0));
    let inst = INST_US.with(|c| c.replace(0));
    let n_seed = N_SEED.with(|c| c.replace(0));
    (
        seed as f64 / 1e3,
        init as f64 / 1e3,
        cln2 as f64 / 1e3,
        fs as f64 / 1e3,
        inst as f64 / 1e3,
        n_seed,
    )
}

pub(crate) fn take_tree_breakdown3() -> ([f64; 9], f64, f64, f64, f64, f64, f64, f64) {
    let mut out = [0.0f64; 9];
    for i in 0..9u8 {
        out[i as usize] = kind_cell(i).with(|c| {
            let v = c.replace(0);
            // 首帧负值来自栈顶父节点减扣跨界帧边界，钳到 0。
            (if v < 0 { 0 } else { v }) as f64 / 1e3
        });
    }
    let entry = ENTRY_US.with(|c| c.replace(0)) as f64 / 1e3;
    let root = RES_ROOT_US.with(|c| c.replace(0)) as f64 / 1e3;
    let chd = CHD_US.with(|c| c.replace(0)) as f64 / 1e3;
    let ihs = IHS_US.with(|c| c.replace(0)) as f64 / 1e3;
    let idt = IDT_US.with(|c| c.replace(0)) as f64 / 1e3;
    let en = EN_US.with(|c| c.replace(0)) as f64 / 1e3;
    let shk = SHK_US.with(|c| c.replace(0)) as f64 / 1e3;
    (out, entry, root, chd, ihs, idt, en, shk)
}

#[allow(clippy::too_many_arguments)]
pub fn resolve_ui_tree(
    node: &Node,
    frame_ctx: &FrameCtx,
    assets: &mut PreparedResourceCatalog,
    mutations: Option<&StyleMutations>,
    script_runtime: &mut dyn ScriptHost,
) -> Result<ElementNode> {
    let script_frame_ctx = ScriptFrameCtx::global(frame_ctx);
    resolve_ui_tree_with_script_cache(
        node,
        frame_ctx,
        &script_frame_ctx,
        assets,
        mutations,
        script_runtime,
        None,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn resolve_ui_tree_with_script_cache(
    node: &Node,
    frame_ctx: &FrameCtx,
    script_frame_ctx: &ScriptFrameCtx,
    assets: &mut PreparedResourceCatalog,
    mutations: Option<&StyleMutations>,
    script_runtime: &mut dyn ScriptHost,
    html_build: Option<std::sync::Arc<crate::parse::document::HtmlBuildCtx>>,
    reuse: Option<ResolveReuse<'_>>,
) -> Result<ElementNode> {
    let mut ids = ElementIdAllocator::default();
    let inherited_style = InheritedStyle::default();
    let mut mutation_stack = Vec::new();
    if let Some(mutations) = mutations.filter(|mutations| !mutations.is_empty()) {
        mutation_stack.push(mutations.clone());
    }
    timed(&ENTRY_US, || {
        if script_runtime.wants_target_registry()
            && !script_runtime.ensure_target_registry(node.identity_key())
        {
            let mut registry = ScriptTargetRegistry::default();
            #[cfg(feature = "profile")]
            let _collect_span = tracing::span!(
                target: "render.scene",
                tracing::Level::TRACE,
                "collect_script_targets"
            )
            .entered();
            collect_visual_script_targets(node, &mut registry);
            #[cfg(feature = "profile")]
            drop(_collect_span);
            script_runtime.cache_target_registry(node.identity_key(), registry.clone());
            script_runtime.set_target_registry(registry);
        }
        script_runtime.clear_text_sources();
    });
    let mut cx = ResolveContext {
        frame_ctx,
        script_frame_ctx,
        ids: &mut ids,
        inherited_style: &inherited_style,
        assets,

        script_runtime,
        mutation_stack: &mut mutation_stack,
        html_build,
        reuse,
    };
    // resolve_build includes script_run_frame (push_script_scope runs inside);
    // subtract script_run_frame for the pure tree-construction cost.
    #[cfg(feature = "profile")]
    let _build_span =
        tracing::span!(target: "render.scene", tracing::Level::TRACE, "resolve_build").entered();
    let mut root = timed(&RES_ROOT_US, || {
        resolve_node_optional(node, &mut cx)
    })?
    .unwrap_or_else(|| empty_root_div(&mut cx));
    #[cfg(feature = "profile")]
    drop(_build_span);
    #[cfg(feature = "profile")]
    let _fp_span =
        tracing::span!(target: "render.scene", tracing::Level::TRACE, "element_fingerprints")
            .entered();
    timed(&FPU_US, || compute_element_input_fingerprints(&mut root));
    #[cfg(feature = "profile")]
    drop(_fp_span);
    // 临时调试（OC_DBG_NODE=<id>）：dump 该 face 的 resolve 产物样式。
    if let Some(target) = std::env::var_os("OC_DBG_NODE") {
        fn dump_node(n: &ElementNode, target: &str, depth: usize) {
            if n.style.id == target {
                eprintln!(
                    "[dbg-node] id={} num={} depth={} transforms={:?} opacity={:?} pos={:?} positioned={} inset_t={:?} inset_l={:?} margin_t={:?} w={:?} h={:?} pt={:?} cl={:?}",
                    n.style.id,
                    n.id.0,
                    depth,
                    n.style.visual.transforms,
                    n.style.visual.opacity,
                    n.style.layout.position,
                    n.style.layout.positioned,
                    n.style.layout.inset_top,
                    n.style.layout.inset_left,
                    n.style.layout.margin_top,
                    n.style.layout.width,
                    n.style.layout.height,
                    n.style.layout.padding_top,
                    n.style.css_layout.as_ref().map(|l| (
                        &l.0.position,
                        &l.0.size,
                        &l.0.inset,
                        &l.0.margin
                    ))
                );
            }
            for c in n.children.iter() {
                dump_node(c, target, depth + 1);
            }
        }
        dump_node(&root, &target.to_string_lossy(), 0);
    }
    Ok(root)
}

fn resolve_node(node: &Node, cx: &mut ResolveContext<'_>) -> Result<ElementNode> {
    if !frame_timing_on() || crate::script::layout_probe::measuring() {
        return resolve_node_inner(node, cx);
    }
    let t0 = std::time::Instant::now();
    let kind = kind_idx(node.kind());
    KIND_STACK.with(|s| s.borrow_mut().push(kind));
    N_RES.with(|c| c.set(c.get() + 1));
    let out = resolve_node_inner(node, cx);
    KIND_STACK.with(|s| s.borrow_mut().pop());
    let dt = t0.elapsed().as_micros() as i64;
    kind_cell(kind).with(|c| c.set(c.get() + dt));
    if let Some(parent) = KIND_STACK.with(|s| s.borrow().last().copied()) {
        kind_cell(parent).with(|c| c.set(c.get() - dt));
    }
    out
}

fn resolve_node_inner(node: &Node, cx: &mut ResolveContext<'_>) -> Result<ElementNode> {
    // HTML 可见窗（docs/html-align/DESIGN.md）：`[start, start+duration)`
    // 半开窗外 = 整子树退出布局与绘制（空占位盒）。窗口盖住合成末尾的
    // 拥有「终止瞬间」（hyperframes 语义），末帧不隐藏。
    if clip_window_hides(node.style_ref(), cx.frame_ctx)
        || script_display_none(node.style_ref(), cx)
    {
        return Ok(hidden_clip_placeholder(cx));
    }
    if let Some(reused) = try_reuse_element(node, cx) {
        return Ok(reused);
    }
    if static_display_none(node.style_ref(), cx) {
        return Ok(hidden_clip_placeholder(cx));
    }
    match node.kind() {
        NodeKind::Video(video) => resolve_video(video, cx),
        NodeKind::Image(image) => resolve_image(image, cx),
        NodeKind::Lottie(lottie) => resolve_lottie(lottie, cx),
        NodeKind::Div(div) => resolve_div(div, cx),
        NodeKind::Canvas(canvas) => resolve_canvas(canvas, cx),
        NodeKind::Text(text) => resolve_text(text, cx),
        NodeKind::Path(path) => resolve_path(path, cx),
        NodeKind::Svg(svg) => resolve_svg(svg, cx),
        NodeKind::Timeline(timeline) => resolve_timeline(timeline, cx),
    }
}

/// 脚本写的 `display:none`（gsap `set(el, {display:"none"})`）：栈顶优先。
fn script_display_none(style: &NodeStyle, cx: &ResolveContext<'_>) -> bool {
    timed(&MUT_US, || {
        cx.mutation_stack
            .iter()
            .rev()
            .find_map(|m| m.mutations.get(&style.id).and_then(|n| n.display_none))
            .unwrap_or(false)
    })
}

/// 样式表里的静态 `display:none`：整棵子树退出布局与绘制。脚本显式
/// `display:block` 是内联样式，优先级高于样式表，不能一起隐藏。
fn static_display_none(style: &NodeStyle, cx: &ResolveContext<'_>) -> bool {
    if script_display_unlocked(style, cx) {
        return false;
    }
    style
        .css_layout
        .as_ref()
        .is_some_and(|css| css.0.display == taffy::prelude::Display::None)
}

/// 脚本显式解锁（gsap `set(el, {display:"block"})`）：浏览器里内联
/// `display:block` 覆盖样式表的 `display:none`；静态级联烤死的 taffy
/// `None` 须同步翻回，否则元素永远无盒（texture 的 domain-warp canvas
/// `set(display:block)` 后整段流体不可见）。store 只留布尔，恢复值按
/// 块处理（`display:flex`/`inline` 的显式恢复挂账）。
fn script_display_unlocked(style: &NodeStyle, cx: &ResolveContext<'_>) -> bool {
    timed(&MUT_US, || {
        cx.mutation_stack
            .iter()
            .rev()
            .find_map(|m| m.mutations.get(&style.id).and_then(|n| n.display_none))
            == Some(false)
    })
}

/// HTML 可见窗判定：`t = frame/fps`（合成全局秒）落在半开窗外即隐藏。
/// 窗终点在合成末尾 ± 半帧内视为「终止瞬间持有」，永不隐藏。
///
/// 同步布局探针的测量遍历不剪窗：hyperframes 运行时用 `visibility: hidden`
/// 藏窗外 clip，元素照常参与布局、有盒。窗外退出布局是绘制期的事，漏进
/// 几何查询会让 gsap 在窗外读不到声明变换折成的矩阵——它据此识别的
/// `xPercent`（`translate(-50%, -50%)` 居中）就此丢失，持久文档里再不恢复。
fn clip_window_hides(style: &NodeStyle, frame_ctx: &FrameCtx) -> bool {
    if !frame_timing_on() {
        return clip_window_hides_inner(style, frame_ctx);
    }
    timed(&MUT_US, || clip_window_hides_inner(style, frame_ctx))
}

fn clip_window_hides_inner(style: &NodeStyle, frame_ctx: &FrameCtx) -> bool {
    let Some(start) = style.clip_start else {
        return false;
    };
    if crate::script::layout_probe::measuring() {
        return false;
    }
    let fps = frame_ctx.fps.max(1) as f64;
    let t = frame_ctx.frame as f64 / fps;
    if t < start {
        return true;
    }
    let Some(duration) = style.clip_duration else {
        return false;
    };
    let end = start + duration;
    let total = crate::time::frames_to_duration_secs(frame_ctx.frames, frame_ctx.fps) as f64;
    if end >= total - 0.5 / fps {
        return false;
    }
    t >= end - 1e-9
}

/// 窗外占位盒：display:none 语义的最小 Div（不进布局流、无子树）。
fn hidden_clip_placeholder(cx: &mut ResolveContext<'_>) -> ElementNode {
    let style = NodeStyle {
        id: "__clip_hidden".to_string(),
        // 走 CSS 直通腿：legacy 腿的 Div 默认 100%×100% 流内盒，会把后续
        // 同级流内盒整体挤出父盒（overflow 裁掉 = 视频消失）。
        css_layout: Some(crate::style::CssLayout::ephemeral(taffy::prelude::Style {
            display: taffy::prelude::Display::None,
            ..Default::default()
        })),
        ..Default::default()
    };
    ElementNode {
        id: cx.ids.alloc(),
        kind: ElementKind::Div(ElementDiv),
        style: compute_style(
            &style,
            cx.inherited_style,
            script_display_unlocked(&style, cx),
        ),
        children: Arc::new(Vec::new()),
        draw_slot: ElementDrawSlot::default(),
        fingerprints: Default::default(),
    }
}

fn resolve_frame_state_as_children(
    frame_state: &FrameState,
    cx: &mut ResolveContext<'_>,
) -> Result<Vec<ElementNode>> {
    match frame_state {
        FrameState::Scene {
            scene,
            script_frame_ctx,
        } => {
            let child = resolve_with_script_frame_ctx(scene, script_frame_ctx, cx)?;
            Ok(vec![timeline_fill_wrapper(child, cx.ids.alloc())])
        }
        FrameState::Transition { from, to, .. } => {
            let (from_script_frame_ctx, to_script_frame_ctx) = match frame_state {
                FrameState::Transition {
                    from_script_frame_ctx,
                    to_script_frame_ctx,
                    ..
                } => (from_script_frame_ctx, to_script_frame_ctx),
                _ => unreachable!(),
            };
            let from_el = resolve_with_script_frame_ctx(from, from_script_frame_ctx, cx)?;
            let to_el = resolve_with_script_frame_ctx(to, to_script_frame_ctx, cx)?;
            Ok(vec![
                timeline_fill_wrapper(from_el, cx.ids.alloc()),
                timeline_fill_wrapper(to_el, cx.ids.alloc()),
            ])
        }
    }
}

fn resolve_timeline(timeline: &TimelineNode, cx: &mut ResolveContext<'_>) -> Result<ElementNode> {
    let pushed = push_script_scope_for_visible_subtree(timeline, timeline.style_ref(), cx)?;
    let result = (|| {
        let mut style = cln(timeline.style_ref());
        let vars = apply_style_layers(&mut style, cx.inherited_style, cx.mutation_stack);
        let mut computed = compute_style(
            &style,
            cx.inherited_style,
            script_display_unlocked(&style, cx),
        );
        let inherited_style = InheritedStyle::for_child(&computed).with_vars(vars);
        // A timeline's segments are placed on its OWN clock. A top-level
        // timeline starts at composition zero; one nested inside a scene starts
        // where that scene does, so the scenes it owns run their clocks from
        // their own segment starts — `ctx.current.time` stays the component's
        // own lifetime at any depth. The enclosing scene's clock is exactly
        // that origin, so read it off `script_frame_ctx` rather than threading
        // a separate value through the resolver.
        let origin = TimelineOrigin::of_scene(cx.script_frame_ctx);
        let frame_state = timed(&FS_US, || {
            frame_state_for_root_at(&Node::from(timeline.clone()), cx.frame_ctx, origin)
        });
        let transition = match &frame_state {
            FrameState::Transition { progress, kind, .. } => Some(ElementTimelineTransition {
                progress: *progress,
                kind: kind.clone(),
            }),
            FrameState::Scene { .. } => None,
        };
        let mut child_cx = ResolveContext {
            frame_ctx: cx.frame_ctx,
            script_frame_ctx: cx.script_frame_ctx,
            ids: &mut *cx.ids,
            inherited_style: &inherited_style,
            assets: &mut *cx.assets,

            script_runtime: &mut *cx.script_runtime,
            mutation_stack: &mut *cx.mutation_stack,
            html_build: cx.html_build.clone(),
            reuse: cx.reuse.as_mut().map(|r| r.reborrow()),
        };
        let children = resolve_frame_state_as_children(&frame_state, &mut child_cx)?;

        Ok(ElementNode {
            id: cx.ids.alloc(),
            kind: ElementKind::Timeline(ElementTimeline { transition }),
            style: computed,
            children: Arc::new(children),
            draw_slot: draw_slot_for(&style.id, cx.mutation_stack),
            fingerprints: Default::default(),
        })
    })();
    if pushed {
        cx.mutation_stack.pop();
    }
    result
}

fn resolve_with_script_frame_ctx(
    node: &Node,
    script_frame_ctx: &ScriptFrameCtx,
    cx: &mut ResolveContext<'_>,
) -> Result<ElementNode> {
    let mut child_cx = ResolveContext {
        frame_ctx: cx.frame_ctx,
        script_frame_ctx,
        ids: &mut *cx.ids,
        inherited_style: cx.inherited_style,
        assets: &mut *cx.assets,

        script_runtime: &mut *cx.script_runtime,
        mutation_stack: &mut *cx.mutation_stack,
        html_build: cx.html_build.clone(),
        reuse: cx.reuse.as_mut().map(|r| r.reborrow()),
    };
    resolve_node_optional(node, &mut child_cx)
        .map(|opt| opt.unwrap_or_else(|| empty_root_div(&mut child_cx)))
}

fn timeline_fill_wrapper(child: ElementNode, id: ElementId) -> ElementNode {
    let mut style = child.style.clone();
    style.id = format!("{}::__timeline_fill", style.id);
    style.layout.position = crate::parse::primitives::Position::Absolute;
    style.layout.inset_left = Some(LengthPercentageAuto::Length(0.0));
    style.layout.inset_top = Some(LengthPercentageAuto::Length(0.0));
    style.layout.inset_right = Some(LengthPercentageAuto::Length(0.0));
    style.layout.inset_bottom = Some(LengthPercentageAuto::Length(0.0));
    style.layout.width = None;
    style.layout.height = None;
    style.layout.width_percent = Some(1.0);
    style.layout.height_percent = Some(1.0);
    style.layout.margin_top = LengthPercentageAuto::Length(0.0);
    style.layout.margin_right = LengthPercentageAuto::Length(0.0);
    style.layout.margin_bottom = LengthPercentageAuto::Length(0.0);
    style.layout.margin_left = LengthPercentageAuto::Length(0.0);
    style.visual.background.clear();
    style.visual.border_width = None;
    style.visual.border_top_width = None;
    style.visual.border_right_width = None;
    style.visual.border_bottom_width = None;
    style.visual.border_left_width = None;
    style.visual.border_color = None;
    style.visual.border_top_color = None;
    style.visual.border_right_color = None;
    style.visual.border_bottom_color = None;
    style.visual.border_left_color = None;
    style.visual.border_style = None;
    style.visual.box_shadow.clear();
    style.visual.inset_shadow.clear();
    style.visual.drop_shadow.clear();
    style.visual.css_filter = Default::default();
    style.visual.backdrop_blur_sigma = None;
    style.visual.backdrop_filter = Default::default();
    style.visual.border_radius = crate::style::BorderRadius::default();
    style.visual.clip_contents = false;
    style.visual.clip_x_only = false;
    style.visual.clip_path = None;
    style.visual.transforms.clear();
    style.visual.opacity = 1.0;
    // 包装层只承载子场景，不是行内流容器（否则子场景被当原子盒做基线对齐）。
    style.layout.inline_flow = false;

    ElementNode {
        id,
        kind: ElementKind::Div(ElementDiv),
        style,
        children: Arc::new(vec![child]),
        draw_slot: ElementDrawSlot::default(),
        fingerprints: Default::default(),
    }
}

fn resolve_node_optional(node: &Node, cx: &mut ResolveContext<'_>) -> Result<Option<ElementNode>> {
    resolve_node(node, cx).map(Some)
}

fn try_reuse_element(node: &Node, cx: &ResolveContext<'_>) -> Option<ElementNode> {
    timed(&MUT_US, || try_reuse_element_inner(node, cx))
}

fn try_reuse_element_inner(node: &Node, cx: &ResolveContext<'_>) -> Option<ElementNode> {
    let reuse = cx.reuse.as_ref()?;
    let style = node.style_ref();
    if style.script_driver.is_some() {
        return None;
    }
    match node.kind() {
        NodeKind::Video(_) | NodeKind::Lottie(_) | NodeKind::Timeline(_) => return None,
        _ => {}
    }
    if reuse.dirty.contains(style.id.as_str()) {
        return None;
    }
    let list = reuse.prev_by_id.get(style.id.as_str())?;
    if list.len() != 1 {
        return None;
    }
    let prev = list[0];
    if prev.style.id != style.id {
        return None;
    }
    if !element_kind_matches(&prev.kind, node) {
        return None;
    }
    let out = prev.clone();
    Some(out)
}

fn element_kind_matches(prev: &ElementKind, node: &Node) -> bool {
    matches!(
        (prev, node.kind()),
        (ElementKind::Div(_), NodeKind::Div(_))
            | (ElementKind::Timeline(_), NodeKind::Timeline(_))
            | (ElementKind::Text(_), NodeKind::Text(_))
            | (ElementKind::Bitmap(_), NodeKind::Image(_))
            | (ElementKind::Bitmap(_), NodeKind::Video(_))
            | (ElementKind::Lottie(_), NodeKind::Lottie(_))
            | (ElementKind::Canvas(_), NodeKind::Canvas(_))
            | (ElementKind::SvgPath(_), NodeKind::Path(_))
            | (ElementKind::Svg(_), NodeKind::Svg(_))
            | (ElementKind::Div(_), NodeKind::Text(_))
    )
}

fn empty_root_div(cx: &mut ResolveContext<'_>) -> ElementNode {
    let style = NodeStyle {
        id: "__empty_root".to_string(),
        ..Default::default()
    };
    ElementNode {
        id: cx.ids.alloc(),
        kind: ElementKind::Div(ElementDiv),
        style: compute_style(
            &style,
            cx.inherited_style,
            script_display_unlocked(&style, cx),
        ),
        children: Arc::new(Vec::new()),
        draw_slot: ElementDrawSlot::default(),
        fingerprints: Default::default(),
    }
}

fn timing_for_script_frame_ctx(
    timing: VideoFrameTiming,
    script_frame_ctx: &ScriptFrameCtx,
) -> VideoFrameTiming {
    let scene_start_frame = script_frame_ctx
        .frame
        .saturating_sub(script_frame_ctx.current_frame);
    let scene_start_secs = frames_to_duration_secs(scene_start_frame, script_frame_ctx.fps);
    VideoFrameTiming {
        timeline_start_secs: timing.timeline_start_secs + scene_start_secs,
        ..timing
    }
}

fn resolve_div(div: &Div, cx: &mut ResolveContext<'_>) -> Result<ElementNode> {
    let pushed = push_script_scope_for_visible_subtree(div, div.style_ref(), cx)?;
    let result = (|| {
        let mut style = cln(div.style_ref());
        ensure!(
            !style.id.is_empty(),
            "node id is required for div nodes before rendering"
        );
        let vars = apply_style_layers(&mut style, cx.inherited_style, cx.mutation_stack);
        let mut computed = compute_style(
            &style,
            cx.inherited_style,
            script_display_unlocked(&style, cx),
        );
        let inherited_style = timed(&IHS_US, || {
            InheritedStyle::for_child(&computed).with_vars(vars)
        });
        let child_override = timed(&MUT_US, || {
            cx.mutation_stack
                .iter()
                .rev()
                .find_map(|m| m.child_overrides.get(&style.id))
                .cloned()
        });
        let mut children = Vec::new();
        if let (Some(ov), Some(build)) = (&child_override, cx.html_build.clone()) {
            let (rebuilt, inline_flow) =
                rebuild_children(&style.id, &ov, &build, &inherited_style, cx)?;
            children = rebuilt;
            if inline_flow {
                computed.layout.inline_flow = true;
            }
        } else {
            timed(&CHD_US, || {
                for child in div.children_ref().iter() {
                    let mut child_cx = ResolveContext {
                        frame_ctx: cx.frame_ctx,
                        script_frame_ctx: cx.script_frame_ctx,
                        ids: &mut *cx.ids,
                        inherited_style: &inherited_style,
                        assets: &mut *cx.assets,

                        script_runtime: &mut *cx.script_runtime,
                        mutation_stack: &mut *cx.mutation_stack,
                        html_build: cx.html_build.clone(),
                        reuse: cx.reuse.as_mut().map(|r| r.reborrow()),
                    };
                    if let Some(child) = resolve_node_optional(child, &mut child_cx)? {
                        children.push(child);
                    }
                }
                Ok::<(), anyhow::Error>(())
            })?;
        }

        // 渲染期 textContent 写入落在 `<id>:t`（html_std_api.js 的 setter）。种子里
        // 没有这个文本子节点时（提取期从未写过文本），按浏览器语义现场新建，
        // 继承本元素的文本样式；写入替换全部子节点——种子里声明的文本 run
        // （解析期合成的 P）不能留着与新文本叠印。child override 命中时
        // 跳过：上报列表由 JS 树序列化，textContent 已在序列化里合成 `:t`。
        let slot_id = timed(&IDT_US, || format!("{}:t", style.id));
        if timed(&IDT_US, || {
            child_override.is_none()
                && !div
                    .children_ref()
                    .iter()
                    .any(|child| child.style_ref().id == slot_id)
        }) && let Some(content) = text_content_from_stack(cx.mutation_stack, &slot_id)
        {
            children.clear();
            // 浏览器 textContent 语义：写入原文不裁空白——空 span 种子
            // （脚本打字机）降级成 div 后文本落这个槽，尾空格是它与行内
            // 兄弟（链接 span）的词间距（figma act9 的 "frame figma.com"）。
            let content = content.to_string();
            if !content.is_empty() {
                let slot_style = NodeStyle {
                    id: slot_id.clone(),
                    ..NodeStyle::default()
                };
                let slot_computed = compute_style(
                    &slot_style,
                    &inherited_style,
                    script_display_unlocked(&slot_style, cx),
                );
                let text_unit_overrides = script_split_overrides(cx, &slot_id, &content);
                children.push(ElementNode {
                    id: cx.ids.alloc(),
                    kind: ElementKind::Text(ElementText {
                        text: content,
                        text_style: slot_computed.text.clone(),
                        text_unit_overrides,
                    }),
                    style: slot_computed,
                    children: Arc::new(Vec::new()),
                    draw_slot: draw_slot_for(&slot_id, cx.mutation_stack),
                    fingerprints: Default::default(),
                });
            }
        }

        // 块容器里的行内级子盒（inline-block 等）：taffy 没有行内格式化，块
        // 布局会把它们拉成父宽。按浏览器语义改成 shrink-to-fit，水平位置由
        // 本元素的 text-align 决定（auto 边距）。
        timed(&SHK_US, || {
            if !computed.layout.inline_flow
                && computed
                    .css_layout
                    .as_ref()
                    .is_some_and(|css| css.0.display == taffy::prelude::Display::Block)
            {
                for child in &mut children {
                    shrink_inline_level_child(child, computed.text.text_align);
                }
            }
            // 行内流容器的子盒：taffy 按单行 flex row 排它们，布局端行内 pass
            // 再折行重排。子盒须保持 shrink-to-fit 尺寸——flex 收缩会把原子盒与
            // 文本 run 压窄、各自内部折行；原子盒宽度上限为容器内容宽。
            if computed.layout.inline_flow {
                for child in &mut children {
                    size_inline_flow_child(child);
                }
            }
        });

        Ok(timed(&EN_US, || ElementNode {
            id: cx.ids.alloc(),
            kind: ElementKind::Div(ElementDiv),
            style: computed,
            children: Arc::new(children),
            draw_slot: draw_slot_for(&style.id, cx.mutation_stack),
            fingerprints: Default::default(),
        }))
    })();
    if pushed {
        cx.mutation_stack.pop();
    }
    result
}

fn size_inline_flow_child(child: &mut ElementNode) {
    let is_text = matches!(child.kind, ElementKind::Text(_));
    let Some(css) = child.style.css_layout.as_mut() else {
        return;
    };
    let t = &mut css.0;
    if t.position == taffy::prelude::Position::Absolute {
        return;
    }
    t.flex_shrink = 0.0;
    if !is_text && t.size.width.is_auto() && t.max_size.width.is_auto() {
        t.max_size.width = taffy::prelude::LengthPercentageAuto::percent(1.0);
    }
}

fn shrink_inline_level_child(child: &mut ElementNode, align: crate::style::TextAlign) {
    use taffy::prelude::{Dimension, LengthPercentageAuto as TaffyLPA};
    if !child.style.layout.inline_level {
        return;
    }
    let Some(css) = child.style.css_layout.as_mut() else {
        return;
    };
    let t = &mut css.0;
    if t.position == taffy::prelude::Position::Absolute {
        return;
    }
    if t.size.width.is_auto() {
        t.size.width = Dimension::fit_content();
    }
    let zero = TaffyLPA::length(0.0);
    if t.margin.left == zero && t.margin.right == zero {
        match align {
            crate::style::TextAlign::Center => {
                t.margin.left = TaffyLPA::auto();
                t.margin.right = TaffyLPA::auto();
            }
            crate::style::TextAlign::Right => t.margin.left = TaffyLPA::auto(),
            crate::style::TextAlign::Left => {}
        }
    }
}

struct RebuildMemoEntry {
    ov: crate::script::mutations::ChildOverride,
    text_px: f32,
    vars: Option<crate::css::CssVars>,
    query_container: Option<(f32, f32)>,
    build: std::sync::Weak<crate::parse::document::HtmlBuildCtx>,
    built: Arc<Vec<Option<Node>>>,
    inline_flow: bool,
}

thread_local! {
    static REBUILD_MEMO: std::cell::RefCell<HashMap<String, RebuildMemoEntry>> =
        std::cell::RefCell::new(HashMap::new());
}

/// 运行期 appendChild 的宿主子树重建。上报的 children JSON（与 extract
/// 的 tree 同形的 DomElement）是这一帧宿主子树的全量；build_node 用留存
/// 的构建上下文（css/manifest/base_dir）与上报的宿主祖先链（CSS 后代
/// 选择器的匹配栈，如 `[data-composition-id] .user-row .bubble`），产物
/// 继续走 resolve_node——store 的样式突变按 face id 命中（gsap 对挂载
/// 前 face 的 set/tween 照常生效），继承从宿主计算样式下发。
fn rebuild_children(
    host_id: &str,
    ov: &crate::script::mutations::ChildOverride,
    build: &std::sync::Arc<crate::parse::document::HtmlBuildCtx>,
    inherited_style: &InheritedStyle,
    cx: &mut ResolveContext<'_>,
) -> Result<(Vec<ElementNode>, bool)> {
    if ov.children.is_empty() {
        return Ok((Vec::new(), false));
    }
    let text_px = inherited_style.text.text_px;
    let vars = inherited_style.vars.as_ref().map(|link| link.flatten());
    let query_container = inherited_style.query_container;
    let memo_hit = REBUILD_MEMO.with(|m| {
        m.borrow()
            .get(host_id)
            .filter(|e| {
                e.build
                    .upgrade()
                    .is_some_and(|stored| Arc::ptr_eq(&stored, build))
                    && e.ov == *ov
                    && e.text_px == text_px
                    && e.vars == vars
                    && e.query_container == query_container
            })
            .map(|e| (e.built.clone(), e.inline_flow))
    });
    let (built, inline_flow) = if let Some((built, inline_flow)) = memo_hit {
        (built, inline_flow)
    } else {
        let (built, inline_flow) =
            build_override_nodes(ov, build, text_px, &vars, query_container)?;
        let built = Arc::new(built);
        REBUILD_MEMO.with(|m| {
            let mut m = m.borrow_mut();
            if m.len() >= 32 {
                m.clear();
            }
            m.insert(
                host_id.to_string(),
                RebuildMemoEntry {
                    ov: ov.clone(),
                    text_px,
                    vars,
                    query_container,
                    build: std::sync::Arc::downgrade(build),
                    built: built.clone(),
                    inline_flow,
                },
            );
        });
        (built, inline_flow)
    };
    resolve_override_children(&built, inline_flow, inherited_style, cx)
}

fn resolve_override_children(
    built: &Arc<Vec<Option<Node>>>,
    inline_flow: bool,
    inherited_style: &InheritedStyle,
    cx: &mut ResolveContext<'_>,
) -> Result<(Vec<ElementNode>, bool)> {
    let mut children = Vec::with_capacity(built.len());
    for node in built.iter() {
        let Some(node) = node else { continue };
        let mut child_cx = ResolveContext {
            frame_ctx: cx.frame_ctx,
            script_frame_ctx: cx.script_frame_ctx,
            ids: &mut *cx.ids,
            inherited_style,
            assets: &mut *cx.assets,

            script_runtime: &mut *cx.script_runtime,
            mutation_stack: &mut *cx.mutation_stack,
            html_build: cx.html_build.clone(),
            reuse: cx.reuse.as_mut().map(|r| r.reborrow()),
        };
        if let Some(child) = resolve_node_optional(node, &mut child_cx)? {
            children.push(child);
        }
    }
    Ok((children, inline_flow))
}

fn build_override_nodes(
    ov: &crate::script::mutations::ChildOverride,
    build: &crate::parse::document::HtmlBuildCtx,
    text_px: f32,
    vars: &Option<crate::css::CssVars>,
    query_container: Option<(f32, f32)>,
) -> Result<(Vec<Option<Node>>, bool)> {
    let dom_elements: Vec<crate::parse::dom::DomElement> = ov
        .children
        .iter()
        .cloned()
        .map(serde_json::from_value)
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(|e| anyhow::anyhow!("html child override: decode: {e}"))?;
    let font_index = build.manifest.build_family_index();
    let empty_scripts: HashMap<String, Vec<crate::parse::document::DeclaredScript>> =
        HashMap::new();
    let mut dom_ctx = crate::parse::dom::DomContext {
        base_dir: build.base_dir.as_deref(),
        css: build.css.as_deref(),
        manifest: Some(&build.manifest),
        font_index: Some(&font_index),
        scripts_by_parent: &empty_scripts,
        element_ids: HashSet::new(),
        timeline_ids: HashSet::new(),
        // 上报链是近→远（宿主自身在最前），`DomContext.ancestors` 是远→近
        // （根在最底）——级联匹配把栈 `rev()` 后取 `[0]` 当父节点，顺序
        // 反了会让选择器认错父级：子工程 `[data-composition-id=…] .x`
        // 作用域规则整片落空（spacex 连接器 t≥2s 整场失样式）。链顶是
        // 文档根，与静态建树同口径按 html 前端记成 `body` 标签。
        ancestors: ov
            .chain
            .iter()
            .rev()
            .enumerate()
            .map(|(depth, c)| crate::parse::dom::CssNodeInfo {
                tag: if build.html_frontend && depth == 0 {
                    "body".to_string()
                } else {
                    c.tag.clone()
                },
                id: c.id.clone(),
                classes: c.class.clone(),
                attrs: c.attrs.clone(),
                is_element: true,
            })
            .collect(),
        prev_siblings: Vec::new(),
        sibling_infos: Vec::new(),
        self_slot: 0,
        child_count: 0,
        tag_aliases: Vec::new(),
        html_frontend: build.html_frontend,
        // 继承面：重建子树落在宿主的计算值之下（宿主自己的声明已在
        // 静态树里求过），只带头字号与自定义属性两张继承表——`.ic svg`
        // 的 `stroke:var(--menu-ink)`、`em` 基准都靠它们。
        font_px: vec![text_px],
        vars: vars.clone().into_iter().collect(),
        query_container: query_container.into_iter().collect(),
        content_box: Vec::new(),
        in_inline_flow: false,
        pseudo_rules: &build.pseudo_rules,
        has_rules: build
            .css
            .as_deref()
            .is_some_and(|engine| crate::css::sheet_has_has_rules(engine.sheet_arc().as_ref())),
        has_table: None,
    };
    // 行内流按重建后的子项重判：宿主在静态树里是空容器（`#xcaptext` 这类
    // 置词目标），种子阶段没有可读的子项，inline_flow 恒为 false——覆盖落地
    // 后文本 run 与行内元素必须同排，不能各占一行（VO 字幕被拆成三行）。
    let inline_flow = build.html_frontend
        && crate::parse::dom::establishes_inline_flow(&dom_elements, &mut dom_ctx);
    let mut nodes = Vec::with_capacity(dom_elements.len());
    for el in dom_elements {
        nodes.push(crate::parse::dom::build_node(el, &mut dom_ctx)?);
    }
    Ok((nodes, inline_flow))
}

fn resolve_text(text: &Text, cx: &mut ResolveContext<'_>) -> Result<ElementNode> {
    let pushed = push_script_scope_for_visible_subtree(text, text.style_ref(), cx)?;
    let result = (|| {
        let mut style = cln(text.style_ref());
        ensure!(
            !style.id.is_empty(),
            "node id is required for text nodes before rendering"
        );
        apply_style_layers(&mut style, cx.inherited_style, cx.mutation_stack);
        let computed = compute_style(
            &style,
            cx.inherited_style,
            script_display_unlocked(&style, cx),
        );

        // 脚本写入的文本按浏览器 textContent 语义原样保留：打字机语料
        // （figma act9 的 t1 尾空格）证明它是行内兄弟的词间距，裁掉会粘连。
        let content = match text_content_from_stack(cx.mutation_stack, &style.id) {
            Some(written) => written,
            None => text.content().to_string(),
        };

        let text_unit_overrides = script_split_overrides(cx, &style.id, &content);

        // flex/grid 容器上的自有文本（`<h2 class="…flex…">title</h2>`）：
        // 浏览器把文字包成匿名 item 参与主/交叉轴对齐；Text 叶子贴盒顶
        // 绘制，容器声明的 align/justify 全部失效（texture 语料的
        // `.shader-card-copy` 字被钉在卡顶）。包一层真容器让 taffy 原生
        // 对齐；元素身份（style.id/draw_slot/定位声明）留在壳上，与脚本
        // 目标及 textContent 槽（`<id>:t`）语义一致。
        let anonymous = computed.layout.is_flex || computed.layout.is_grid;
        let draw_slot = draw_slot_for(&style.id, cx.mutation_stack);
        if anonymous {
            let inner = ElementNode {
                id: cx.ids.alloc(),
                kind: ElementKind::Text(ElementText {
                    text: content,
                    text_style: computed.text.clone(),
                    text_unit_overrides,
                }),
                style: anonymous_text_item(&computed),
                children: Arc::new(Vec::new()),
                draw_slot: ElementDrawSlot::default(),
                fingerprints: Default::default(),
            };
            return Ok(ElementNode {
                id: cx.ids.alloc(),
                kind: ElementKind::Div(ElementDiv),
                style: computed,
                children: Arc::new(vec![inner]),
                draw_slot,
                fingerprints: Default::default(),
            });
        }

        Ok(ElementNode {
            id: cx.ids.alloc(),
            kind: ElementKind::Text(ElementText {
                text: content,
                text_style: computed.text.clone(),
                text_unit_overrides,
            }),
            style: computed,
            children: Arc::new(Vec::new()),
            draw_slot,
            fingerprints: Default::default(),
        })
    })();
    if pushed {
        cx.mutation_stack.pop();
    }
    result
}

/// flex/grid 容器上自有文本的匿名 item 样式：剥掉容器/定位/尺寸/边距/
/// 背景与元素盒视觉（背景边框阴影变换 opacity 都作用在壳上），文本排版
/// 样式（字体字号行高对齐、text-shadow）原样保留。
fn anonymous_text_item(computed: &ComputedStyle) -> ComputedStyle {
    let mut inner = cln(computed);
    inner.id = format!("{}:anon", computed.id);
    let layout = &mut inner.layout;
    layout.is_flex = false;
    layout.is_grid = false;
    layout.position = crate::style::Position::Relative;
    layout.positioned = false;
    layout.inset_left = None;
    layout.inset_top = None;
    layout.inset_right = None;
    layout.inset_bottom = None;
    layout.width = None;
    layout.width_percent = None;
    layout.height = None;
    layout.height_percent = None;
    layout.max_width = None;
    layout.min_width = None;
    layout.min_height = None;
    layout.auto_size = true;
    layout.margin_top = LengthPercentageAuto::Length(0.0);
    layout.margin_right = LengthPercentageAuto::Length(0.0);
    layout.margin_bottom = LengthPercentageAuto::Length(0.0);
    layout.margin_left = LengthPercentageAuto::Length(0.0);
    layout.inline_flow = false;
    layout.inline_level = false;
    layout.inline_atomic = false;
    layout.order = 0;
    layout.z_index = 0;
    layout.aspect_ratio = None;
    let visual = &mut inner.visual;
    visual.background.clear();
    visual.box_shadow.clear();
    visual.inset_shadow.clear();
    visual.drop_shadow.clear();
    visual.border_radius = crate::style::BorderRadius::default();
    visual.border_width = None;
    visual.border_top_width = None;
    visual.border_right_width = None;
    visual.border_bottom_width = None;
    visual.border_left_width = None;
    visual.border_color = None;
    visual.border_top_color = None;
    visual.border_right_color = None;
    visual.border_bottom_color = None;
    visual.border_left_color = None;
    visual.border_style = None;
    visual.clip_contents = false;
    visual.clip_x_only = false;
    visual.clip_path = None;
    visual.transforms.clear();
    visual.opacity = 1.0;
    visual.css_filter = Default::default();
    visual.backdrop_blur_sigma = None;
    visual.backdrop_filter = Default::default();
    if let Some(css) = inner.css_layout.as_mut() {
        let t = &mut css.0;
        t.display = taffy::prelude::Display::Block;
        t.position = taffy::prelude::Position::Relative;
        t.inset = taffy::prelude::Rect::auto();
        t.margin = taffy::prelude::Rect::zero();
        t.size = taffy::prelude::Size::auto();
        t.min_size = taffy::prelude::Size::auto();
        t.max_size = taffy::prelude::Size::auto();
        t.flex_basis = taffy::prelude::Dimension::auto();
        t.aspect_ratio = None;
    }
    inner
}

fn resolve_canvas(canvas: &Canvas, cx: &mut ResolveContext<'_>) -> Result<ElementNode> {
    let pushed = push_script_scope_for_visible_subtree(canvas, canvas.style_ref(), cx)?;
    let result = (|| {
        let mut style = cln(canvas.style_ref());
        ensure!(
            !style.id.is_empty(),
            "node id is required for canvas nodes before rendering"
        );
        let vars = apply_style_layers(&mut style, cx.inherited_style, cx.mutation_stack);
        let computed = compute_style(
            &style,
            cx.inherited_style,
            script_display_unlocked(&style, cx),
        );

        for asset in canvas.assets_ref() {
            let target = timed(&AST_US, || cx.assets.resolve_image(&asset.source))?;
            timed(&AST_US, || {
                cx.assets.alias(
                    AssetId::new(ResourceKind::Image, asset.asset_id.clone()),
                    &target,
                )
            })?;
        }

        let mut commands = canvas_commands_from_stack(cx.mutation_stack, &style.id);

        // Canvas draw-image ops carry the script-facing alias as their
        // `ImageRef::Static` asset_id. Resolve every alias to its canonical
        // `AssetId` here so `DrawOpFrame` / `FrameMediaPlan` never expose an
        // alias. Unknown references (neither a registered alias nor a known
        // canonical asset) are render errors.
        timed(&AST_US, || {
            canonicalize_canvas_image_refs(&mut commands, cx.assets)
        })?;

        let child_inherited_style = InheritedStyle::for_child(&computed).with_vars(vars);
        let children = resolve_hidden_children(canvas, cx, &child_inherited_style)?;

        // g-svg 渲染器的图表不产 DrawOp，产一棵 `<svg>` 子树：整块当作
        // 内联 SVG 渲染（usvg 管线，与 `<svg inline>` 同一条路），尺寸取
        // canvas 自己的盒子。
        let svg_markup = timed(&MUT_US, || {
            cx.mutation_stack
                .iter()
                .rev()
                .find_map(|m| m.svg_markup_for(&style.id))
                .map(str::to_string)
        });
        let kind = match svg_markup {
            Some(markup) => ElementKind::Svg(ElementSvg {
                src: std::path::PathBuf::new(),
                inline: Some(std::sync::Arc::from(markup)),
                width: None,
                height: None,
                preserve_aspect_ratio: None,
                intrinsic_size: None,
            }),
            None => ElementKind::Canvas(ElementCanvas {
                commands,
                bitmap: canvas.bitmap,
            }),
        };

        Ok(ElementNode {
            id: cx.ids.alloc(),
            kind,
            style: computed,
            children: Arc::new(children),
            // Canvas commands are carried by `ElementCanvas.commands` (the
            // node's DrawScript display item). `draw_slot_for` resolves the
            // exact same mutation-stack commands a second time, and the
            // renderer paints both the item (dispatch::render_display_item)
            // and the slot (dispatch: draw_slot branch), so filling the slot
            // here drew every canvas op twice per frame (alpha composed
            // twice: a_eff = 1-(1-a)^2). The slot is only a carrier for
            // non-canvas elements, which have no DrawScript item of their
            // own.
            draw_slot: ElementDrawSlot::default(),
            fingerprints: Default::default(),
        })
    })();
    if pushed {
        cx.mutation_stack.pop();
    }
    result
}

fn resolve_hidden_children(
    canvas: &Canvas,
    cx: &mut ResolveContext<'_>,
    inherited_style: &InheritedStyle,
) -> Result<Vec<ElementNode>> {
    let hidden = canvas.hidden_children_ref();
    if hidden.is_empty() {
        return Ok(Vec::new());
    }
    let mut children = Vec::with_capacity(hidden.len());
    for child in hidden {
        let mut child_cx = ResolveContext {
            frame_ctx: cx.frame_ctx,
            script_frame_ctx: cx.script_frame_ctx,
            ids: &mut *cx.ids,
            inherited_style,
            assets: &mut *cx.assets,

            script_runtime: &mut *cx.script_runtime,
            mutation_stack: &mut *cx.mutation_stack,
            html_build: cx.html_build.clone(),
            reuse: cx.reuse.as_mut().map(|r| r.reborrow()),
        };
        if let Some(child_node) = resolve_node_optional(child, &mut child_cx)? {
            children.push(child_node);
        }
    }
    Ok(children)
}

fn resolve_video(video: &Video, cx: &mut ResolveContext<'_>) -> Result<ElementNode> {
    let pushed = push_script_scope_for_visible_subtree(video, video.style_ref(), cx)?;
    let result = (|| {
        let mut style = cln(video.style_ref());
        ensure!(
            !style.id.is_empty(),
            "node id is required for video nodes before rendering"
        );
        let vars = apply_style_layers(&mut style, cx.inherited_style, cx.mutation_stack);
        let mut computed = compute_style(
            &style,
            cx.inherited_style,
            script_display_unlocked(&style, cx),
        );
        let inherited_style = InheritedStyle::for_child(&computed).with_vars(vars);

        let locator = match video.source() {
            VideoSource::Path(p) => format!("video:path:{p}"),
            VideoSource::Url(u) => asset_id_for_video_url(u).key,
        };

        let asset_id = timed(&AST_US, || {
            cx.assets.register_video_dimensions(&locator, 0, 0, None)
        });
        // Author-asserted YUV→RGB matrix (data-color-matrix): record it on the
        // asset so the frame media plan can route the host decoder's
        // conversion to the asset's real encoding.
        if let Some(matrix) = video.timing().color_matrix {
            cx.assets.set_video_color_matrix(&asset_id, matrix);
        }
        let info = timed(&AST_US, || {
            cx.assets.video_info(&asset_id).unwrap_or(VideoInfoMeta {
                width: 0,
                height: 0,
                duration_micros: None,
                color_matrix: None,
            })
        });
        let asset_id = timed(&AST_US, || {
            cx.assets.register_video_dimensions(
                &locator,
                info.width,
                info.height,
                info.duration_secs(),
            )
        });

        let mut children = Vec::new();
        for child in video.children_ref() {
            let mut child_cx = ResolveContext {
                frame_ctx: cx.frame_ctx,
                script_frame_ctx: cx.script_frame_ctx,
                ids: &mut *cx.ids,
                inherited_style: &inherited_style,
                assets: &mut *cx.assets,

                script_runtime: &mut *cx.script_runtime,
                mutation_stack: &mut *cx.mutation_stack,
                html_build: cx.html_build.clone(),
                reuse: cx.reuse.as_mut().map(|r| r.reborrow()),
                };
            if let Some(child) = resolve_node_optional(child, &mut child_cx)? {
                children.push(child);
            }
        }

        Ok(ElementNode {
            id: cx.ids.alloc(),
            kind: ElementKind::Bitmap(ElementBitmap {
                asset_id,
                width: info.width,
                height: info.height,
                attr_size: None,
                video_timing: Some(timing_for_script_frame_ctx(
                    video.timing(),
                    cx.script_frame_ctx,
                )),
            }),
            style: computed,
            children: Arc::new(children),
            draw_slot: draw_slot_for(&style.id, cx.mutation_stack),
            fingerprints: Default::default(),
        })
    })();
    if pushed {
        cx.mutation_stack.pop();
    }
    result
}

fn resolve_image(image: &Image, cx: &mut ResolveContext<'_>) -> Result<ElementNode> {
    let pushed = push_script_scope_for_visible_subtree(image, image.style_ref(), cx)?;
    let result = (|| {
        let mut style = cln(image.style_ref());
        ensure!(
            !style.id.is_empty(),
            "node id is required for image nodes before rendering"
        );
        apply_style_layers(&mut style, cx.inherited_style, cx.mutation_stack);
        let computed = compute_style(
            &style,
            cx.inherited_style,
            script_display_unlocked(&style, cx),
        );

        let asset_id = timed(&AST_US, || cx.assets.resolve_image(image.source()))?;
        let (width, height) = timed(&AST_US, || cx.assets.dimensions(&asset_id));

        Ok(ElementNode {
            id: cx.ids.alloc(),
            kind: ElementKind::Bitmap(ElementBitmap {
                asset_id,
                width,
                height,
                attr_size: image.attr_size_ref(),
                video_timing: None,
            }),
            style: computed,
            children: Arc::new(Vec::new()),
            draw_slot: draw_slot_for(&style.id, cx.mutation_stack),
            fingerprints: Default::default(),
        })
    })();
    if pushed {
        cx.mutation_stack.pop();
    }
    result
}

fn resolve_lottie(lottie: &Lottie, cx: &mut ResolveContext<'_>) -> Result<ElementNode> {
    let pushed = push_script_scope_for_visible_subtree(lottie, lottie.style_ref(), cx)?;
    let result = (|| {
        let mut style = cln(lottie.style_ref());
        ensure!(
            !style.id.is_empty(),
            "node id is required for lottie nodes before rendering"
        );
        apply_style_layers(&mut style, cx.inherited_style, cx.mutation_stack);
        let computed = compute_style(
            &style,
            cx.inherited_style,
            script_display_unlocked(&style, cx),
        );

        // Bundle identity is source-based: same locator → same bundle.
        let bundle_id = timed(&AST_US, || cx.assets.resolve_lottie(lottie.source()))?;
        let meta = timed(&AST_US, || {
            cx.assets
                .lottie_meta(&bundle_id)
                .unwrap_or(crate::lottie::LottieMeta {
                    width: 100,
                    height: 100,
                    fps: 30.0,
                    in_frame: 0.0,
                    out_frame: 30.0,
                    dependencies: vec![],
                })
        });

        Ok(ElementNode {
            id: cx.ids.alloc(),
            kind: ElementKind::Lottie(ElementLottie {
                bundle_id,
                width: meta.width,
                height: meta.height,
                fps: meta.fps,
                in_frame: meta.in_frame,
                out_frame: meta.out_frame,
                timing: timing_for_script_frame_ctx(lottie.timing(), cx.script_frame_ctx),
            }),
            style: computed,
            children: Arc::new(Vec::new()),
            draw_slot: draw_slot_for(&style.id, cx.mutation_stack),
            fingerprints: Default::default(),
        })
    })();
    if pushed {
        cx.mutation_stack.pop();
    }
    result
}

fn resolve_path(path: &Path, cx: &mut ResolveContext<'_>) -> Result<ElementNode> {
    let pushed = push_script_scope_for_visible_subtree(path, path.style_ref(), cx)?;
    let result = (|| {
        let mut style = cln(path.style_ref());
        ensure!(
            !style.id.is_empty(),
            "node id is required for path nodes before rendering"
        );
        ensure!(!path.data().is_empty(), "path data must not be empty");
        apply_style_layers(&mut style, cx.inherited_style, cx.mutation_stack);
        let computed = compute_style(
            &style,
            cx.inherited_style,
            script_display_unlocked(&style, cx),
        );

        let (path_data, view_box) = timed(&AST_US, || {
            Ok::<_, anyhow::Error>(if let Some(svg_path) = &computed.visual.svg_path {
                let pd = vec![svg_path.clone()];
                let vb = match path.view_box() {
                    Some(explicit) => explicit,
                    None => path_bounds::compute_view_box(&pd).unwrap_or_else(|_| {
                        path_bounds::compute_view_box(&[path.data().to_string()])
                            .unwrap_or(path_bounds::EMPTY_PATH_VIEW_BOX)
                    }),
                };
                (pd, vb)
            } else {
                let pd = vec![path.data().to_string()];
                let vb = match path.view_box() {
                    Some(explicit) => explicit,
                    None => path_bounds::compute_view_box(&pd)?,
                };
                (pd, vb)
            })
        })?;

        Ok(ElementNode {
            id: cx.ids.alloc(),
            kind: ElementKind::SvgPath(ElementSvgPath {
                path_data,
                view_box,
                intrinsic_size: None,
            }),
            style: computed,
            children: Arc::new(Vec::new()),
            draw_slot: draw_slot_for(&style.id, cx.mutation_stack),
            fingerprints: Default::default(),
        })
    })();
    if pushed {
        cx.mutation_stack.pop();
    }
    result
}

/// 内联 svg 派生结果的备忘录：resolve 每帧对同一 markup 重复做
/// inject/inherit 字符串重建与整串哈希。Arc<str> 不可变 → 指针相等即内容
/// 相等；entry 持有 markup 的 keepalive 防止地址复用造成陈旧命中。
struct SvgMemo {
    entries: HashMap<(usize, usize), SvgMemoEntry>,
}

struct SvgMemoEntry {
    #[allow(dead_code)] // keepalive: 防 markup 释放后地址复用假命中
    markup_keepalive: std::sync::Arc<str>,
    /// 参与派生的其余输入：inner_paint 现场指针（声明树静态）、paint_css
    /// 文本、继承色。任一变化即重算并覆盖 entry。
    ip_key: usize,
    injected: std::sync::Arc<str>,
    paint_css: Option<String>,
    color: crate::style::ColorToken,
    derived: std::sync::Arc<str>,
    size: Option<(f32, f32)>,
}

thread_local! {
    static SVG_MEMO: std::cell::RefCell<SvgMemo> =
        std::cell::RefCell::new(SvgMemo { entries: HashMap::new() });
}

fn svg_inline_derived(
    markup: &str,
    svg: &Svg,
    paint_css: Option<&str>,
    color: crate::style::ColorToken,
) -> (std::sync::Arc<str>, Option<(f32, f32)>) {
    let ip_key = svg
        .inner_paint
        .as_ref()
        .map(|ip| std::sync::Arc::as_ptr(ip) as usize)
        .unwrap_or(0);
    let key = (markup.as_ptr() as usize, markup.len());
    enum Hit {
        Exact(std::sync::Arc<str>, Option<(f32, f32)>),
        Injected(std::sync::Arc<str>),
        Miss,
    }
    let hit = SVG_MEMO.with(|m| {
        match m.borrow().entries.get(&key) {
            Some(e) if e.ip_key == ip_key => {
                if e.paint_css.as_deref() == paint_css && e.color == color {
                    Hit::Exact(e.derived.clone(), e.size)
                } else {
                    Hit::Injected(e.injected.clone())
                }
            }
            _ => Hit::Miss,
        }
    });
    let (injected, exact) = match hit {
        Hit::Exact(derived, size) => return (derived, size),
        Hit::Injected(injected) => (injected, true),
        Hit::Miss => (
            match svg.inner_paint.as_ref() {
                Some(ip) => std::sync::Arc::from(crate::parse::html::inject_markup_paint(
                    markup,
                    &ip.sheet,
                    &ip.host_ancestors,
                )),
                None => std::sync::Arc::from(markup),
            },
            false,
        ),
    };
    let derived =
        std::sync::Arc::from(inherit_svg_paint(&injected, paint_css, color));
    let size = crate::render::svg::load_tree_markup(&derived)
        .map(|t| crate::render::svg::tree_size(&t));
    if exact {
        SVG_MEMO.with(|m| {
            if let Some(e) = m.borrow_mut().entries.get_mut(&key) {
                e.paint_css = paint_css.map(str::to_owned);
                e.color = color;
                e.derived = derived.clone();
                e.size = size;
            }
        });
    } else {
        if SVG_MEMO.with(|m| m.borrow_mut().entries.len()) >= 256 {
            SVG_MEMO.with(|m| m.borrow_mut().entries.clear());
        }
        SVG_MEMO.with(|m| {
            m.borrow_mut().entries.insert(
                key,
                SvgMemoEntry {
                    markup_keepalive: std::sync::Arc::from(markup),
                    ip_key,
                    injected,
                    paint_css: paint_css.map(str::to_owned),
                    color,
                    derived: derived.clone(),
                    size,
                },
            );
        });
    }
    (derived, size)
}

fn resolve_svg(svg: &Svg, cx: &mut ResolveContext<'_>) -> Result<ElementNode> {
    let pushed = push_script_scope_for_visible_subtree(svg, svg.style_ref(), cx)?;
    let result = (|| {
        let mut style = cln(svg.style_ref());
        ensure!(
            !style.id.is_empty(),
            "node id is required for svg nodes before rendering"
        );
        apply_style_layers(&mut style, cx.inherited_style, cx.mutation_stack);
        let computed = compute_style(
            &style,
            cx.inherited_style,
            script_display_unlocked(&style, cx),
        );
        // 脚本改过内部元素属性的 html inline svg：本帧重序列化的 markup
        // 覆盖提取期快照（html_std_api.js svgWriteAttr → `svg_set_markup`）。
        let markup_override = timed(&MUT_US, || {
            cx.mutation_stack
                .iter()
                .rev()
                .find_map(|m| m.svg_markup_for(&style.id))
        });
        // memo 只接声明期 inline（buffer 解析后不可变）；script 覆盖路径的
        // markup 每帧可能重写进同一 String 容量（同址同长不同内容），必须
        // 真算。
        let (inline, intrinsic_size) = if markup_override.is_none()
            && let Some(markup) = svg.inline()
        {
            let (derived, size) = svg_inline_derived(
                markup,
                svg,
                style.svg_paint_css.as_deref(),
                computed.text.color,
            );
            (Some(derived), size)
        } else if let Some(markup) = markup_override.or(svg.inline()) {
            let injected = match svg.inner_paint.as_ref() {
                Some(ip) => {
                    crate::parse::html::inject_markup_paint(markup, &ip.sheet, &ip.host_ancestors)
                }
                None => markup.to_string(),
            };
            let derived = std::sync::Arc::from(inherit_svg_paint(
                &injected,
                style.svg_paint_css.as_deref(),
                computed.text.color,
            ));
            let size = timed(&AST_US, || {
                crate::render::svg::load_tree_markup(&derived)
                    .map(|t| crate::render::svg::tree_size(&t))
            });
            (Some(derived), size)
        } else {
            let size = timed(&AST_US, || {
                cx.assets
                    .svg(&crate::ir::asset_id::asset_id_for_svg(svg.src()))
                    .and_then(|doc| doc.tree())
                    .map(|t| crate::render::svg::tree_size(&t))
            });
            (None, size)
        };

        Ok(ElementNode {
            id: cx.ids.alloc(),
            kind: ElementKind::Svg(ElementSvg {
                src: svg.src().clone(),
                inline,
                width: svg.width(),
                height: svg.height(),
                preserve_aspect_ratio: svg.preserve_aspect_ratio().map(String::from),
                intrinsic_size,
            }),
            style: computed,
            children: Arc::new(Vec::new()),
            draw_slot: draw_slot_for(&style.id, cx.mutation_stack),
            fingerprints: Default::default(),
        })
    })();
    if pushed {
        cx.mutation_stack.pop();
    }
    result
}

/// 页面 CSS 落在内联 `<svg>` 元素上的绘制属性（fill/stroke 系）与 `color`
/// 注入根元素 style：markup 由 DOM 原样序列化、不带页面层叠，usvg 只按
/// svg 内部继承下发——`.row svg{fill:none;stroke:currentColor}` 这类图标规则
/// 不注入就画成黑色实心。已有 style 属性时追加在后（同属性后者胜出）。
fn inherit_svg_paint(
    markup: &str,
    paint_css: Option<&str>,
    color: crate::style::ColorToken,
) -> String {
    let mut decls = String::new();
    let root_tag_end = markup.find('>').unwrap_or(markup.len());
    // 根上自带 `color` 属性时尊重它，不用层叠色覆盖。
    let has_color_attr = markup[..root_tag_end].contains(" color=");
    let uses_current = !has_color_attr
        && (markup.contains("currentColor")
            || markup.contains("currentcolor")
            || paint_css.is_some_and(|css| css.to_ascii_lowercase().contains("currentcolor")));
    if uses_current {
        let (r, g, b, a) = color.rgba();
        decls.push_str(&format!("color:rgba({r},{g},{b},{});", a as f32 / 255.0));
    }
    if let Some(css) = paint_css {
        decls.push_str(css);
    }
    if decls.is_empty() {
        return markup.to_string();
    }
    let decls = decls.replace('"', "'");
    let Some(start) = markup.find("<svg") else {
        return markup.to_string();
    };
    // 根起始标签的结束位置：引号外的第一个 `>`。
    let mut quote: Option<u8> = None;
    let mut end = None;
    for (i, &b) in markup.as_bytes().iter().enumerate().skip(start + 4) {
        match quote {
            Some(q) if b == q => quote = None,
            Some(_) => {}
            None if b == b'"' || b == b'\'' => quote = Some(b),
            None if b == b'>' => {
                end = Some(i);
                break;
            }
            None => {}
        }
    }
    let Some(end) = end else {
        return markup.to_string();
    };
    let tag = &markup[start..end];
    // 已有 style 属性：值末尾追加。
    if let Some(attr) = [" style=\"", " style='", "\tstyle=\"", "\nstyle=\""]
        .iter()
        .find_map(|needle| tag.find(needle).map(|at| at + needle.len()))
    {
        let value_start = start + attr;
        let close = markup.as_bytes()[value_start - 1];
        if let Some(len) = markup[value_start..end].find(close as char) {
            let value_end = value_start + len;
            return format!("{};{}{}", &markup[..value_end], decls, &markup[value_end..]);
        }
    }
    let insert_at = if markup[..end].ends_with('/') {
        end - 1
    } else {
        end
    };
    format!(
        "{} style=\"{}\"{}",
        &markup[..insert_at],
        decls,
        &markup[insert_at..]
    )
}

fn push_script_scope(style: &NodeStyle, cx: &mut ResolveContext<'_>) -> Result<bool> {
    let Some(driver) = style.script_driver.as_deref() else {
        return Ok(false);
    };

    let ts = std::env::var_os("OC_FRAME_TIMING").is_some().then(std::time::Instant::now);
    let id = timed(&INST_US, || cx.script_runtime.install(&driver.source))?;
    #[cfg(feature = "profile")]
    let _run_frame_span =
        tracing::span!(target: "render.scene", tracing::Level::TRACE, "script_run_frame").entered();
    // 层形态直取：host 返回的 mutation 层直接进 mutation_stack，不再为
    // 每 scope 建一个 MutationStore 做逐字段重编码搬运（transport 时代
    // 残留；重编码层有损且每帧深拷贝 canvas DrawOp）。
    let layers = cx.script_runtime.run_frame(
        id,
        cx.script_frame_ctx,
        (!style.id.is_empty()).then_some(style.id.as_str()),
    )?;
    #[cfg(feature = "profile")]
    drop(_run_frame_span);
    if let Some(t) = ts {
        add_script_js(t.elapsed());
    }
    if layers.iter().all(crate::script::StyleMutations::is_empty) {
        return Ok(false);
    }

    cx.mutation_stack.extend(layers);
    Ok(true)
}

fn push_script_scope_for_visible_subtree<T>(
    node: &T,
    style: &NodeStyle,
    cx: &mut ResolveContext<'_>,
) -> Result<bool>
where
    T: Clone + Into<NodeKind>,
{
    if style.script_driver.is_none() {
        return Ok(false);
    }

    let seeded = timed(&CLN2_US, || Node::new(node.clone()));
    N_SEED.with(|c| c.set(c.get() + 1));
    timed(&SEED_US, || {
        seed_text_sources_for_visible_subtree(
            &seeded,
            cx.frame_ctx,
            cx.script_frame_ctx,
            cx.mutation_stack,
            cx.script_runtime,
        )
    });

    // Collect base style defaults from the subtree before running scripts,
    // so the animation engine can read current values for ctx.to / ctx.from.
    timed(&INIT_US, || seed_initial_style_defaults(&seeded, cx.script_runtime));

    // `getBoundingClientRect` is viewport-relative and scripts run before this
    // frame's layout pass: give them a synchronous-layout probe over the scope,
    // which measures the tree with the mutations written so far — the same
    // DOM state the browser lays out when a script reads geometry.
    if driver_wants_geometry(style) {
        let ts = std::env::var_os("OC_FRAME_TIMING").is_some().then(std::time::Instant::now);
        let out = crate::script::layout_probe::with_scope(
            &seeded,
            *cx.frame_ctx,
            *cx.script_frame_ctx,
            (*cx.assets).clone(),
            cx.html_build.clone(),
            cx.script_runtime.text_styles().clone(),
            || push_script_scope(style, cx),
        );
        if let Some(t) = ts {
            add_script_probe(t.elapsed());
        }
        out
    } else {
        push_script_scope(style, cx)
    }
}

fn driver_wants_geometry(style: &NodeStyle) -> bool {
    style
        .script_driver
        .as_deref()
        .is_some_and(|driver| crate::script::layout_probe::wants_geometry(&driver.source))
}

/// Traverse the node tree and push each node's resolved base style into the
/// script host via set_initial_style_from_node. All property extraction is
/// centralized inside MutationStore — this function just walks the tree.
fn seed_initial_style_defaults(node: &Node, script_runtime: &mut dyn ScriptHost) {
    let style = node.style_ref();
    if !style.id.is_empty() {
        script_runtime.set_initial_style_from_node(&style.id, style);
    }
    match node.kind() {
        NodeKind::Div(div) => {
            for child in div.children_ref() {
                seed_initial_style_defaults(child, script_runtime);
            }
        }
        _ => {}
    }
}

fn seed_text_sources_for_visible_subtree(
    node: &Node,
    frame_ctx: &FrameCtx,
    script_frame_ctx: &ScriptFrameCtx,
    mutation_stack: &[StyleMutations],
    script_runtime: &mut dyn ScriptHost,
) {
    match node.kind() {
        NodeKind::Div(div) => {
            for child in div.children_ref() {
                seed_text_sources_for_visible_subtree(
                    child,
                    frame_ctx,
                    script_frame_ctx,
                    mutation_stack,
                    script_runtime,
                );
            }
        }
        NodeKind::Text(text) => {
            let id = &text.style_ref().id;
            if id.is_empty() {
                return;
            }
            let content = text_content_from_stack(mutation_stack, id)
                .unwrap_or_else(|| text.content().to_string());
            script_runtime.register_text_source(
                id,
                crate::script::ScriptTextSource {
                    text: content,
                    kind: crate::script::ScriptTextSourceKind::TextNode,
                },
            );
        }
        NodeKind::Timeline(timeline) => {
            // Same origin rule as `resolve_timeline`: a nested timeline is
            // placed on the enclosing scene's clock, not the composition's.
            let origin = TimelineOrigin::of_scene(script_frame_ctx);
            let frame_state = timed(&FS_US, || {
                frame_state_for_root_at(&Node::from(timeline.clone()), frame_ctx, origin)
            });
            match frame_state {
                FrameState::Scene {
                    scene,
                    script_frame_ctx,
                } => seed_text_sources_for_visible_subtree(
                    &scene,
                    frame_ctx,
                    &script_frame_ctx,
                    mutation_stack,
                    script_runtime,
                ),
                FrameState::Transition {
                    from,
                    to,
                    from_script_frame_ctx,
                    to_script_frame_ctx,
                    ..
                } => {
                    seed_text_sources_for_visible_subtree(
                        &from,
                        frame_ctx,
                        &from_script_frame_ctx,
                        mutation_stack,
                        script_runtime,
                    );
                    seed_text_sources_for_visible_subtree(
                        &to,
                        frame_ctx,
                        &to_script_frame_ctx,
                        mutation_stack,
                        script_runtime,
                    );
                }
            }
        }
        NodeKind::Canvas(canvas) => {
            for child in canvas.hidden_children_ref() {
                seed_text_sources_for_visible_subtree(
                    child,
                    frame_ctx,
                    script_frame_ctx,
                    mutation_stack,
                    script_runtime,
                );
            }
        }
        NodeKind::Video(video) => {
            for child in video.children_ref() {
                seed_text_sources_for_visible_subtree(
                    child,
                    frame_ctx,
                    script_frame_ctx,
                    mutation_stack,
                    script_runtime,
                );
            }
        }
        NodeKind::Image(_) | NodeKind::Lottie(_) | NodeKind::Path(_) | NodeKind::Svg(_) => {}
    }
}

fn apply_mutation_stack(style: &mut NodeStyle, stack: &[StyleMutations]) {
    let id = style.id.clone();
    for mutations in stack {
        mutations.apply_to_node(style, &id);
    }
}

/// 样式的两层运行期改写：链上有脚本写入的自定义属性时先重放 var() 依赖
/// 声明（浏览器里变量是活的），再叠脚本直接写入的属性。返回子元素继承的
/// 变量链。
fn apply_style_layers(
    style: &mut NodeStyle,
    inherited: &InheritedStyle,
    stack: &[StyleMutations],
) -> Option<Arc<VarLink>> {
    DEPTH_SUM.with(|c| c.set(c.get() + stack.len() as u64));
    DEPTH_N.with(|c| c.set(c.get() + 1));
    timed(&MUT_US, || apply_style_layers_inner(style, inherited, stack))
}

fn apply_style_layers_inner(
    style: &mut NodeStyle,
    inherited: &InheritedStyle,
    stack: &[StyleMutations],
) -> Option<Arc<VarLink>> {
    let mut link = inherited.vars.clone();
    let deps = style.var_deps.clone();
    if let Some(deps) = deps.as_ref().filter(|deps| !deps.own.is_empty()) {
        link = Some(VarLink::push(link, deps.own.clone(), false));
    }
    let scripted = scripted_vars(stack, &style.id);
    if !scripted.is_empty() {
        link = Some(VarLink::push(link, Arc::new(scripted), true));
    }
    if let (Some(deps), Some(chain)) = (deps.as_ref(), link.as_ref())
        && chain.scripted
    {
        crate::css::replay_var_deps(style, deps, chain.as_ref());
    }
    apply_mutation_stack(style, stack);
    link
}

/// 脚本本帧写到元素上的自定义属性（`style.setProperty('--x', v)`）。
fn scripted_vars(stack: &[StyleMutations], id: &str) -> crate::css::CssVars {
    let mut vars = crate::css::CssVars::new();
    if id.is_empty() {
        return vars;
    }
    for mutations in stack {
        let Some(mutation) = mutations.get(id) else {
            continue;
        };
        for (name, value) in &mutation.custom_props {
            if let Some(tokens) = crate::css::parse_custom_value(name, value) {
                vars.insert(name.trim_start_matches("--").to_string(), tokens);
            }
        }
    }
    vars
}

/// Stack 里该 id 的 canvas 命令层（层序拼接语义与原逐层 extend 一致）。
/// 单层命中时零拷贝共享录制的命令缓冲，免去逐 op 深克隆。
fn canvas_commands_from_stack(
    stack: &[StyleMutations],
    id: &str,
) -> std::sync::Arc<Vec<crate::script::canvas_op::CanvasOp>> {
    let mut layers: Vec<std::sync::Arc<Vec<crate::script::canvas_op::CanvasOp>>> = stack
        .iter()
        .filter_map(|m| m.canvas_mutations.get(id))
        .filter(|m| !m.commands.is_empty())
        .map(|m| m.commands.clone())
        .collect();
    match layers.len() {
        0 => std::sync::Arc::default(),
        1 => {
            if frame_timing_on() {
                SLAB1.with(|c| c.set(c.get() + 1));
            }
            layers.pop().unwrap()
        }
        _ => {
            if frame_timing_on() {
                SLABN.with(|c| c.set(c.get() + 1));
            }
            let len = layers.iter().map(|l| l.len()).sum();
            let mut out = Vec::with_capacity(len);
            for layer in layers {
                out.extend(layer.iter().cloned());
            }
            std::sync::Arc::new(out)
        }
    }
}

/// Resolve `ImageRef::Static` alias references to canonical `AssetId`s in
/// place. Video-frame refs already carry canonical ids and are left untouched.
/// An alias that is neither registered nor a known canonical asset is an error.
///
/// 命令缓冲是 Arc 共享的录制层：先做只读预扫，确有改写/报错项才
/// `Arc::make_mut` 拷贝后改写——store 侧共享数据永不被就地改写。
fn canonicalize_canvas_image_refs(
    commands: &mut std::sync::Arc<Vec<crate::script::canvas_op::CanvasOp>>,
    assets: &PreparedResourceCatalog,
) -> Result<()> {
    fn rewrite_target(cmd: &mut crate::script::canvas_op::CanvasOp) -> Option<&mut ImageRef> {
        match cmd {
            crate::script::canvas_op::CanvasOp::Op(DrawOp::Image { image, .. })
            | crate::script::canvas_op::CanvasOp::Op(DrawOp::ImageRect { image, .. })
            | crate::script::canvas_op::CanvasOp::PutImage { image, .. } => Some(image),
            _ => None,
        }
    }
    let needs_rewrite = commands.iter().any(|cmd| match cmd {
        crate::script::canvas_op::CanvasOp::Op(DrawOp::Image { image, .. })
        | crate::script::canvas_op::CanvasOp::Op(DrawOp::ImageRect { image, .. })
        | crate::script::canvas_op::CanvasOp::PutImage { image, .. } => match image {
            ImageRef::Static { asset_id } => {
                let key = AssetId::new(ResourceKind::Image, asset_id.clone());
                assets.resolve_alias(&key).is_some() || !assets.is_known_asset(&key)
            }
            _ => false,
        },
        _ => false,
    });
    if !needs_rewrite {
        return Ok(());
    }
    for cmd in std::sync::Arc::make_mut(commands).iter_mut() {
        let Some(image_ref) = rewrite_target(cmd) else {
            continue;
        };
        if let ImageRef::Static { asset_id } = image_ref {
            let key = AssetId::new(ResourceKind::Image, asset_id.clone());
            if let Some(canonical) = assets.resolve_alias(&key) {
                *asset_id = canonical.key;
            } else if !assets.is_known_asset(&key) {
                anyhow::bail!(
                    "canvas draw-image references unknown asset `{asset_id}`; \
                     only declared canvas assets may be referenced"
                );
            }
        }
    }
    Ok(())
}

fn draw_slot_for(style_id: &str, stack: &[StyleMutations]) -> ElementDrawSlot {
    timed(&MUT_US, || ElementDrawSlot {
        commands: canvas_commands_from_stack(stack, style_id),
    })
}

fn text_content_from_stack(stack: &[StyleMutations], id: &str) -> Option<String> {
    timed(&MUT_US, || {
        stack
            .iter()
            .rev()
            .find_map(|m| m.text_content_for(id).map(str::to_string))
    })
}

/// 官方 SplitText 的拆分结果 → 渲染面的 per-unit 覆盖。
///
/// SplitText 建的是真节点树（char/word/line wrapper），gsap 把样式写在
/// wrapper 元素上。渲染面不认识节点树，只认识"整串文本 + 每个字素一条
/// 覆盖"，所以这里做最小等价换算：把每个动态叶子的字节区间映射回字素
/// 索引，沿祖先链合并 wrapper 上的样式变更。
///
/// 分组按字素切（`describe_grapheme_ranges`），与渲染面
/// `render_text_with_unit_overrides` 读 batch 的粒度一致。
fn script_split_overrides(
    cx: &mut ResolveContext<'_>,
    id: &str,
    content: &str,
) -> Option<TextUnitOverrideBatch> {
    timed(&MUT_US, || script_split_overrides_inner(cx, id, content))
}

fn script_split_overrides_inner(
    cx: &mut ResolveContext<'_>,
    id: &str,
    content: &str,
) -> Option<TextUnitOverrideBatch> {
    use crate::script::{TextUnitGranularity, TextUnitOverride};
    let leaves = cx.script_runtime.text_leaf_ranges(id);
    if leaves.is_empty() {
        return None;
    }
    let graphemes = crate::text::describe_grapheme_ranges(content);
    let index_of = |byte: usize| -> Option<usize> {
        graphemes
            .iter()
            .position(|range| range.start <= byte && byte < range.end)
    };

    let mut overrides: Vec<Option<TextUnitOverride>> = vec![None; graphemes.len()];
    for (chain, start, end) in leaves {
        let Some(first) = index_of(start) else {
            continue;
        };
        let last = index_of(end.saturating_sub(1)).unwrap_or(first);
        // 叶子本身通常没有样式（它是文本节点或空壳），真正被 tween 的是
        // wrapper。按叶子 → 最外层顺序合并，后者覆盖前者，与 DOM 上
        // 嵌套元素各自 transform 的叠加顺序一致（内层先应用）。
        for wrapper in chain.iter() {
            let Some(m) = cx
                .mutation_stack
                .iter()
                .rev()
                .find_map(|layer| layer.get(wrapper))
            else {
                continue;
            };
            for slot in overrides.iter_mut().take(last + 1).skip(first) {
                let target = slot.get_or_insert_with(TextUnitOverride::default);
                if let Some(v) = m.opacity {
                    target.opacity = Some(v);
                }
                if let Some(v) = m.read_transform_value("translateX") {
                    target.translate_x = Some(v);
                }
                if let Some(v) = m.read_transform_value("translateY") {
                    target.translate_y = Some(v);
                }
                if let Some(v) = m.read_transform_value("scale") {
                    target.scale = Some(v);
                }
                if let Some(v) = m.read_transform_value("rotation") {
                    target.rotation_deg = Some(v);
                }
                if let Some(color) = m.text_color {
                    target.color = Some(color);
                }
            }
        }
    }
    if overrides.iter().all(Option::is_none) {
        return None;
    }
    Some(TextUnitOverrideBatch {
        granularity: TextUnitGranularity::Grapheme,
        overrides: overrides
            .into_iter()
            .map(Option::unwrap_or_default)
            .collect(),
    })
}

fn compute_style(
    style: &NodeStyle,
    inherited_style: &InheritedStyle,
    display_unlock: bool,
) -> ComputedStyle {
    timed(&STY_US, || compute_style_inner(style, inherited_style, display_unlock))
}

fn compute_style_inner(
    style: &NodeStyle,
    inherited_style: &InheritedStyle,
    display_unlock: bool,
) -> ComputedStyle {
    N_STY.with(|c| c.set(c.get() + 1));
    let text = resolve_text_style(&inherited_style.text, style);
    ComputedStyle {
        container_type: style.container_type,
        query_container: style.query_container.or(inherited_style.query_container),
        layout: ComputedLayoutStyle {
            position: style.position.unwrap_or_default(),
            positioned: style.position.is_some(),
            inset_left: style.inset_left,
            inset_top: style.inset_top,
            inset_right: style.inset_right,
            inset_bottom: style.inset_bottom,
            width: style.width,
            width_percent: style.width_percent,
            height_percent: style.height_percent,
            height: style.height,
            max_width: style.max_width,
            min_height: style.min_height,
            min_width: style.min_width,
            padding_top: style.padding_top.unwrap_or(0.0),
            padding_right: style.padding_right.unwrap_or(0.0),
            padding_bottom: style.padding_bottom.unwrap_or(0.0),
            padding_left: style.padding_left.unwrap_or(0.0),
            margin_top: style
                .margin_top
                .unwrap_or(LengthPercentageAuto::Length(0.0)),
            margin_right: style
                .margin_right
                .unwrap_or(LengthPercentageAuto::Length(0.0)),
            margin_bottom: style
                .margin_bottom
                .unwrap_or(LengthPercentageAuto::Length(0.0)),
            margin_left: style
                .margin_left
                .unwrap_or(LengthPercentageAuto::Length(0.0)),
            is_flex: style.is_flex,
            is_grid: style.is_grid,
            inline_flow: style.inline_flow,
            inline_level: style.inline_level,
            inline_atomic: style.inline_atomic,
            vertical_align: style.vertical_align.unwrap_or_default(),
            grid_template_columns: style.grid_template_columns,
            grid_template_rows: style.grid_template_rows,
            grid_auto_flow: style.grid_auto_flow,
            grid_auto_rows: style.grid_auto_rows,
            col_start: style.col_start,
            col_end: style.col_end,
            row_start: style.row_start,
            row_end: style.row_end,
            auto_size: style.auto_size,
            flex_direction: style.flex_direction.unwrap_or_default(),
            justify_content: style.justify_content.unwrap_or_default(),
            align_items: style.align_items.unwrap_or_default(),
            flex_wrap: style.flex_wrap.unwrap_or_default(),
            align_content: style.align_content,
            align_self: style.align_self,
            justify_items: style.justify_items,
            justify_self: style.justify_self,
            gap: style.gap.unwrap_or(0.0),
            gap_x: style.gap_x,
            gap_y: style.gap_y,
            order: style.order.unwrap_or(0),
            aspect_ratio: style.aspect_ratio,
            flex_basis: style.flex_basis,
            flex_grow: style.flex_grow.unwrap_or(0.0),
            flex_shrink: style.flex_shrink,
            z_index: style.z_index.unwrap_or(0),
            truncate: style.truncate,
        },
        visual: ComputedVisualStyle {
            opacity: style.opacity.unwrap_or(1.0),
            hidden: match style.visibility {
                Some(crate::style::Visibility::Hidden) => true,
                Some(crate::style::Visibility::Visible) => false,
                Some(crate::style::Visibility::Inherit) | None => inherited_style.hidden,
            },
            blend_mode: style.blend_mode.unwrap_or_default(),
            background_blend_mode: style.background_blend_mode.unwrap_or_default(),
            isolate: style.isolate,
            background: resolve_background(style),
            background_clip: style.background_clip,
            fill: style
                .fill_color
                .map(|color| crate::style::BackgroundFill::Solid { color }),
            border_radius: style.border_radius.unwrap_or_default(),
            border_width: style.border_width,
            border_top_width: style.border_top_width,
            border_right_width: style.border_right_width,
            border_bottom_width: style.border_bottom_width,
            border_left_width: style.border_left_width,
            border_color: style.border_color,
            border_top_color: style.border_top_color,
            border_right_color: style.border_right_color,
            border_bottom_color: style.border_bottom_color,
            border_left_color: style.border_left_color,
            stroke_color: style.stroke_color,
            stroke_width: style.stroke_width,
            stroke_dasharray: style.stroke_dasharray,
            stroke_dashoffset: style.stroke_dashoffset,
            border_style: style.border_style,
            css_filter: style.css_filter.clone(),
            backdrop_blur_sigma: style.backdrop_blur_sigma,
            backdrop_filter: style.backdrop_filter.clone(),
            mask_image: style.mask_image.clone(),
            object_fit: style.object_fit.unwrap_or_default(),
            object_position: style.object_position,
            display_list_item: style.display_list_item,
            list_style_type: style
                .list_style_type
                .or(Some(inherited_style.list_style_type))
                .unwrap_or_default(),
            marker_color: style.marker_color,
            clip_contents: style.overflow_hidden,
            clip_x_only: style.overflow_hidden && style.overflow_y_visible,
            overflow_visible: style.overflow_visible,
            clip_path: style.clip_path,
            transforms: {
                let mut v = style.transforms_indep.clone();
                v.extend(style.transforms.iter().cloned());
                v
            },
            transform_origin: style.transform_origin.unwrap_or_default(),
            perspective: style.perspective,
            transform_style_preserve_3d: style.transform_style_preserve_3d.unwrap_or(false),
            backface_visibility_hidden: style.backface_visibility_hidden.unwrap_or(false),
            box_shadow: style
                .box_shadow
                .iter()
                .map(|shadow| shadow.with_color(style.box_shadow_color.unwrap_or(shadow.color)))
                .collect(),
            inset_shadow: style
                .inset_shadow
                .iter()
                .map(|shadow| shadow.with_color(style.inset_shadow_color.unwrap_or(shadow.color)))
                .collect(),
            drop_shadow: style
                .drop_shadow
                .iter()
                .map(|shadow| shadow.with_color(style.drop_shadow_color.unwrap_or(shadow.color)))
                .collect(),
            text_shadows: style.text_shadows.clone(),
            svg_path: style.svg_path.clone(),
        },
        text,
        id: style.id.clone(),
        css_layout: {
            let mut css = style.css_layout.clone();
            if display_unlock
                && let Some(c) = css.as_mut()
                && c.0.display == taffy::prelude::Display::None
            {
                c.0.display = taffy::prelude::Display::Block;
            }
            css
        },
    }
}

/// Resolve the background layer list for a node.
///
/// Priority: explicit arbitrary layers (`bg-[gradient]`) win; otherwise the
/// legacy `bg-gradient-*` / `bg-radial` shorthand builds a single layer; finally
/// `bg_color` is a flat solid fallback. Returns an empty `Vec` for no background.
///
/// CSS background 共存语义：`bg_color` 与任意渐变层可同时声明（如
/// `.tickbox` 的 `background-color:#010101` + 低 alpha `background-image`），
/// 此时 `bg_color` 作为 Solid 层沉到所有 image 层之下。层序同 CSS：第一层
/// 最靠近观察者，绘制端从末层画起，故底色排在末尾。
fn resolve_background(style: &NodeStyle) -> Vec<crate::style::BackgroundFill> {
    use crate::style::BackgroundFill;

    let mut layers = if !style.background_layers.is_empty() {
        let mut layers = style.background_layers.clone();
        if let Some(color) = style.bg_color {
            layers.push(BackgroundFill::Solid { color });
        }
        layers
    } else if let (Some(center), Some(from), Some(to)) = (
        style.bg_gradient_radial_center,
        style.bg_gradient_from,
        style.bg_gradient_to,
    ) {
        vec![BackgroundFill::radial_from_via_to(
            center,
            from,
            style.bg_gradient_via,
            to,
        )]
    } else if let (Some(direction), Some(from), Some(to)) = (
        style.bg_gradient_direction,
        style.bg_gradient_from,
        style.bg_gradient_to,
    ) {
        vec![BackgroundFill::linear_from_via_to(
            direction,
            from,
            style.bg_gradient_via,
            to,
        )]
    } else if let Some(color) = style.bg_color {
        vec![BackgroundFill::Solid { color }]
    } else {
        Vec::new()
    };

    // 文档画布传播色（HTML 根节点专用）：排在所有层之后（最远，最先画），
    // 作者背景——包括半透明纯色——正确地叠在画布底色之上。
    if let Some(color) = style.bg_canvas_color {
        layers.push(BackgroundFill::Solid { color });
    }

    layers
}

fn collect_visual_script_targets(node: &Node, registry: &mut ScriptTargetRegistry) {
    collect_visual_script_targets_at(node, registry, None, &Default::default());
}

/// `parent` is threaded through the walk so each node's facts record where it
/// sits in the tree — the DOM host turns that into `parentNode` / `children`.
/// `inherited` is the parent's computed text style: text properties inherit,
/// so an element that declares no `font-size` measures at its ancestor's.
fn collect_visual_script_targets_at(
    node: &Node,
    registry: &mut ScriptTargetRegistry,
    parent: Option<&str>,
    inherited: &crate::style::ComputedTextStyle,
) {
    let id = node.style_ref().id.as_str();
    let text_style = crate::style::resolve_text_style(inherited, node.style_ref());
    if !id.is_empty() {
        let id_s = id.to_string();
        registry.visual_ids.insert(id_s.clone());
        if matches!(node.kind(), NodeKind::Canvas(_)) {
            registry.canvas_ids.insert(id_s.clone());
        }
        let tag = node_tag_name(node).to_string();
        let parent_s = parent.unwrap_or("").to_string();
        let facts = crate::script::host::ScriptNodeFacts {
            tag: tag.clone(),
            parent: parent_s.clone(),
            path_data: match node.kind() {
                NodeKind::Path(path) => path.data().to_string(),
                _ => String::new(),
            },
        };
        registry.facts.insert(id_s.clone(), facts);
        // 文档序快照：脚本侧覆盖层据此组装默认子级视图（`<p>` 的文本
        // 物化为一个文本节点）。DFS 前序即文档序。
        let order = registry.declared_nodes.len();
        let text = match node.kind() {
            NodeKind::Text(text) => text.content().to_string(),
            _ => String::new(),
        };
        registry
            .declared_nodes
            .push(crate::script::tree::DeclaredNode {
                id: id_s.clone(),
                parent: parent_s,
                order,
                tag,
                text,
            });
        // 盒子查询要整形，整形要样式：声明树上的计算文本样式（声明值 +
        // 沿祖先继承）。脚本逐帧改写的祖先字号不在其中——那是 mutation 层。
        std::sync::Arc::make_mut(&mut registry.text_styles)
            .insert(id_s.clone(), text_style.clone());
        if matches!(node.kind(), NodeKind::Text(_)) {
            let Some(parent) = parent else {
                return;
            };
            let slot = format!("{parent}:t");
            if !id.ends_with(":t") {
                std::sync::Arc::make_mut(&mut registry.text_styles)
                    .insert(slot, text_style.clone());
            }
        }
    }
    let child_parent = (!id.is_empty()).then_some(id);
    let inherited = &text_style;
    match node.kind() {
        NodeKind::Div(div) => {
            for child in div.children_ref() {
                collect_visual_script_targets_at(child, registry, child_parent, inherited);
            }
        }
        NodeKind::Canvas(canvas) => {
            for child in canvas.hidden_children_ref() {
                collect_visual_script_targets_at(child, registry, child_parent, inherited);
            }
        }
        NodeKind::Video(video) => {
            for child in video.children_ref() {
                collect_visual_script_targets_at(child, registry, child_parent, inherited);
            }
        }
        NodeKind::Timeline(timeline) => {
            for segment in timeline.segments() {
                match segment {
                    crate::parse::time::TimelineSegment::Scene { scene, .. } => {
                        collect_visual_script_targets_at(scene, registry, child_parent, inherited);
                    }
                    crate::parse::time::TimelineSegment::Transition { from, to, .. } => {
                        collect_visual_script_targets_at(from, registry, child_parent, inherited);
                        collect_visual_script_targets_at(to, registry, child_parent, inherited);
                    }
                }
            }
        }
        NodeKind::Text(_)
        | NodeKind::Image(_)
        | NodeKind::Lottie(_)
        | NodeKind::Path(_)
        | NodeKind::Svg(_) => {}
    }
}

/// The DOM tag the host exposes for a node. SVG plugins branch on it
/// (`tagName.toLowerCase()`), so it has to be the HTML/SVG spelling the
/// author wrote, not the internal kind name.
fn node_tag_name(node: &Node) -> &str {
    match node.kind() {
        NodeKind::Div(_) => "div",
        NodeKind::Canvas(_) => "canvas",
        NodeKind::Text(text) => text.tag().as_str(),
        NodeKind::Image(_) => "image",
        NodeKind::Lottie(_) => "lottie",
        NodeKind::Path(_) => "path",
        NodeKind::Svg(_) => "svg",
        NodeKind::Video(_) => "video",
        NodeKind::Timeline(_) => "timeline",
    }
}
