//! Absolute element geometry for the script engine.
//!
//! `getBoundingClientRect` must report a viewport-relative rect (CSSOM View
//! §7.2.1). The style store only knows declared `left`/`top`, and an inline
//! text element declares neither — its position comes from flex layout. So the
//! answer has to be produced by a layout pass, and scripts run *before* the
//! frame's layout pass exists.
//!
//! This module breaks that cycle with a synchronous layout, as a browser does:
//! the first geometry read of a scope resolves+lays out the scope's own subtree
//! with the mutations the script has written so far this frame, and a later
//! text write invalidates it. `getTitleOffset` writes "HTML" into an empty span
//! and then measures it; the typing callbacks read `offsetWidth` right after
//! each letter. The pass must not re-run the scope's scripts: it uses
//! [`PrecomputedScriptHost`], which only replays the store snapshot.
//!
//! The probe is a scoped thread-local (the same shape as
//! [`crate::text::scope_font_db`]) because the JS binding can only reach a
//! `&MutationStore`, and the store cannot own the resolver state.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use crate::frame_ctx::{FrameCtx, ScriptFrameCtx};
use crate::parse::node::{Node, NodeKind};
use crate::probe::PreparedResourceCatalog;
use crate::script::StyleMutations;
use crate::script::precomputed_host::PrecomputedScriptHost;
use crate::script::recorder::MutationStore;

/// Viewport-space rect of an element, as CSSOM View reports it.
///
/// Padding-relative units (`em`, `%`) would need the padding box, which the
/// layout tree does not expose; they read `0` here.
#[derive(Clone, Debug)]
pub struct AbsBox {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

struct CrossEntry {
    shape_sig: u64,
    frame: u32,
    varying: bool,
    mutations: StyleMutations,
    element: crate::resolve::tree::ElementNode,
    parents: std::sync::Arc<HashMap<String, String>>,
    html_build: Option<std::sync::Weak<crate::parse::document::HtmlBuildCtx>>,
}

/// Inputs of one scope's synchronous layout, plus the boxes of the last pass
/// keyed by the store's text-write count.
struct ProbeScope {
    node: Node,
    frame_ctx: FrameCtx,
    script_frame_ctx: ScriptFrameCtx,
    assets: PreparedResourceCatalog,
    /// 构建上下文快照（resolve 侧 child override 重建子树用）。探针测量
    /// 要看到挂载后的结构，否则 appendChild 后量出的宿主高度缺子树。
    html_build: Option<std::sync::Arc<crate::parse::document::HtmlBuildCtx>>,
    text_styles: std::sync::Arc<std::collections::HashMap<String, crate::style::ComputedTextStyle>>,
    /// 本 scope 源子树的全部元素 id（`:t`/`:anon` 槽不算）。mutation diff
    /// 的 key 不在其中时，它对本 scope 的 resolve 是无害噪声，忽略之。
    source_ids: std::collections::HashSet<String>,
    clip_flips: Vec<u32>,
    cache: RefCell<Option<(u64, HashMap<String, AbsBox>)>>,
    layout_fp_cache: RefCell<HashMap<(u64, u64), HashMap<String, AbsBox>>>,
    scope_key: (String, usize),
    shape_sig: u64,
    varying: bool,
}

fn diff_mutations(prev: &StyleMutations, next: &StyleMutations) -> Option<Vec<String>> {
    let mut keys = Vec::new();
    for (id, cur) in &next.mutations {
        let changed = match prev.mutations.get(id) {
            None => true,
            Some(p) => !std::sync::Arc::ptr_eq(p, cur) && p != cur,
        };
        if changed {
            keys.push(id.clone());
        }
    }
    for id in prev.mutations.keys() {
        if !next.mutations.contains_key(id) {
            keys.push(id.clone());
        }
    }
    for (id, cur) in &next.canvas_mutations {
        if prev.canvas_mutations.get(id) != Some(cur) {
            keys.push(id.clone());
        }
    }
    for id in prev.canvas_mutations.keys() {
        if !next.canvas_mutations.contains_key(id) {
            keys.push(id.clone());
        }
    }
    for (id, cur) in &next.child_overrides {
        if prev.child_overrides.get(id) != Some(cur) {
            keys.push(id.clone());
        }
    }
    for id in prev.child_overrides.keys() {
        if !next.child_overrides.contains_key(id) {
            keys.push(id.clone());
        }
    }
    if keys.is_empty() { None } else { Some(keys) }
}

fn delta_paint_only(prev: &StyleMutations, next: &StyleMutations, key: &str) -> bool {
    if prev.child_overrides.get(key) != next.child_overrides.get(key) {
        return false;
    }
    if prev.canvas_mutations.get(key) != next.canvas_mutations.get(key) {
        return false;
    }
    let p = prev.mutations.get(key).cloned().unwrap_or_default();
    let n = next.mutations.get(key).cloned().unwrap_or_default();
    p.position == n.position
        && p.inset_left == n.inset_left
        && p.inset_top == n.inset_top
        && p.inset_right == n.inset_right
        && p.inset_bottom == n.inset_bottom
        && p.inset_left_pct == n.inset_left_pct
        && p.inset_top_pct == n.inset_top_pct
        && p.inset_right_pct == n.inset_right_pct
        && p.inset_bottom_pct == n.inset_bottom_pct
        && p.width == n.width
        && p.height == n.height
        && p.width_pct == n.width_pct
        && p.height_pct == n.height_pct
        && p.width_auto == n.width_auto
        && p.padding == n.padding
        && p.padding_left == n.padding_left
        && p.padding_top == n.padding_top
        && p.padding_right == n.padding_right
        && p.padding_bottom == n.padding_bottom
        && p.margin == n.margin
        && p.margin_left == n.margin_left
        && p.margin_top == n.margin_top
        && p.margin_right == n.margin_right
        && p.margin_bottom == n.margin_bottom
        && p.flex_direction == n.flex_direction
        && p.justify_content == n.justify_content
        && p.align_items == n.align_items
        && p.gap == n.gap
        && p.flex_grow == n.flex_grow
        && p.display_none == n.display_none
        && p.z_index == n.z_index
        && p.border_width == n.border_width
        && p.border_top_width == n.border_top_width
        && p.border_right_width == n.border_right_width
        && p.border_bottom_width == n.border_bottom_width
        && p.border_left_width == n.border_left_width
        && p.border_style == n.border_style
        && p.text_px == n.text_px
        && p.font_family == n.font_family
        && p.font_stack == n.font_stack
        && p.font_weight == n.font_weight
        && p.letter_spacing == n.letter_spacing
        && p.text_align == n.text_align
        && p.line_height == n.line_height
        && p.white_space_nowrap == n.white_space_nowrap
        && p.text_content == n.text_content
        && p.svg_path == n.svg_path
        && p.custom_props == n.custom_props
}

fn build_element_parents(root: &crate::resolve::tree::ElementNode) -> HashMap<String, String> {
    fn walk(
        node: &crate::resolve::tree::ElementNode,
        nearest: Option<&str>,
        map: &mut HashMap<String, String>,
    ) {
        let id = node.style.id.as_str();
        let own = if id.is_empty() {
            nearest
        } else {
            if let Some(parent) = nearest {
                map.insert(id.to_string(), parent.to_string());
            }
            Some(id)
        };
        for child in node.children.iter() {
            walk(child, own, map);
        }
    }
    let mut map = HashMap::new();
    walk(root, None, &mut map);
    map
}

/// 收集源子树的元素 id（`:t`/`:anon` 合成槽不是源 id，不收）。
fn collect_source_ids(
    node: &Node,
    out: &mut std::collections::HashSet<String>,
    flips: &mut Vec<u32>,
    fps: f64,
    total: f64,
) {
    let style = node.style_ref();
    let id = style.id.as_str();
    if !id.is_empty() {
        out.insert(id.to_string());
    }
    if let Some(start) = style.clip_start {
        collect_clip_flips(start, style.clip_duration, fps, total, flips);
    }
    match node.kind() {
        NodeKind::Div(div) => {
            for child in div.children_ref() {
                collect_source_ids(child, out, flips, fps, total);
            }
        }
        NodeKind::Canvas(canvas) => {
            for child in canvas.hidden_children_ref() {
                collect_source_ids(child, out, flips, fps, total);
            }
        }
        NodeKind::Video(video) => {
            for child in video.children_ref() {
                collect_source_ids(child, out, flips, fps, total);
            }
        }
        NodeKind::Timeline(timeline) => {
            for segment in timeline.segments() {
                match segment {
                    crate::parse::time::TimelineSegment::Scene { scene, .. } => {
                        collect_source_ids(scene, out, flips, fps, total);
                    }
                    crate::parse::time::TimelineSegment::Transition { from, to, .. } => {
                        collect_source_ids(from, out, flips, fps, total);
                        collect_source_ids(to, out, flips, fps, total);
                    }
                }
            }
        }
        _ => {}
    }
}

fn collect_clip_flips(
    start: f64,
    duration: Option<f64>,
    fps: f64,
    total: f64,
    flips: &mut Vec<u32>,
) {
    if start > 0.0 {
        let x = start * fps;
        flips.push(x.floor() as u32);
        flips.push(x.ceil() as u32);
    }
    let Some(duration) = duration else {
        return;
    };
    let end = start + duration;
    if end >= total - 0.5 / fps {
        return;
    }
    let x = (end - 1e-9) * fps;
    flips.push(x.floor() as u32);
    flips.push(x.ceil() as u32);
}

fn clip_flip_in_span(flips: &[u32], entry_frame: u32, frame: u32) -> bool {
    flips.iter().any(|&b| b > entry_frame && b <= frame)
}

/// diff key 的复用分类：可靠上溯 / 跨 scope 噪声 / 无法上溯须整树重解。
fn key_reuse_class(
    key: &str,
    parents: &HashMap<String, String>,
    root_id: &str,
    source_ids: &std::collections::HashSet<String>,
) -> KeyReuse {
    let base = key
        .strip_suffix(":t")
        .or_else(|| key.strip_suffix(":anon"))
        .unwrap_or(key);
    if base.is_empty() {
        return KeyReuse::Fallback;
    }
    let resolved = |id: &str| !id.is_empty() && (parents.contains_key(id) || id == root_id);
    if resolved(key) || resolved(base) {
        return KeyReuse::Trace;
    }
    // 已解出树里没有：只有源子树拥有的 id 才真正无法上溯（脏集祖先链
    // 断掉）；不在源子树的 key 是 store 里其他 scope 的写入，对本 scope
    // 的 resolve 不命中任何节点，忽略。
    if source_ids.contains(key) || source_ids.contains(base) {
        KeyReuse::Fallback
    } else {
        KeyReuse::ForeignNoise
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum KeyReuse {
    Trace,
    ForeignNoise,
    Fallback,
}

fn html_build_same_source(
    stored: &Option<std::sync::Weak<crate::parse::document::HtmlBuildCtx>>,
    current: Option<&std::sync::Arc<crate::parse::document::HtmlBuildCtx>>,
) -> bool {
    match (stored.as_ref().and_then(std::sync::Weak::upgrade), current) {
        (Some(stored), Some(current)) => std::sync::Arc::ptr_eq(&stored, current),
        (None, None) => true,
        _ => false,
    }
}

fn build_dirty(
    parents: &HashMap<String, String>,
    keys: Vec<String>,
) -> std::collections::HashSet<String> {
    let mut set = std::collections::HashSet::new();
    for start in keys {
        let mut cur = start;
        loop {
            if !set.insert(cur.clone()) {
                break;
            }
            match parents.get(&cur) {
                Some(parent) => cur = parent.clone(),
                None => {
                    let base = cur
                        .strip_suffix(":t")
                        .or_else(|| cur.strip_suffix(":anon"))
                        .map(str::to_string);
                    match base {
                        Some(base) if !base.is_empty() && set.insert(base.clone()) => {
                            match parents.get(&base) {
                                Some(parent) => cur = parent.clone(),
                                None => break,
                            }
                        }
                        _ => break,
                    }
                }
            }
        }
    }
    set
}

fn index_by_id<'a>(
    element: &'a crate::resolve::tree::ElementNode,
    map: &mut HashMap<&'a str, Vec<&'a crate::resolve::tree::ElementNode>>,
    keys: &std::collections::HashSet<String>,
    dirty: &mut std::collections::HashSet<String>,
) {
    let id = element.style.id.as_str();
    if !id.is_empty() {
        map.entry(id).or_default().push(element);
    }
    if keys.contains(id) {
        subtree_ids(element, dirty);
    }
    for child in element.children.iter() {
        index_by_id(child, map, keys, dirty);
    }
}

fn subtree_ids(
    element: &crate::resolve::tree::ElementNode,
    out: &mut std::collections::HashSet<String>,
) {
    if !element.style.id.is_empty() {
        out.insert(element.style.id.clone());
    }
    for child in element.children.iter() {
        subtree_ids(child, out);
    }
}

fn source_kind_tag(kind: &NodeKind) -> u8 {
    match kind {
        NodeKind::Div(_) => 0,
        NodeKind::Canvas(_) => 1,
        NodeKind::Text(_) => 2,
        NodeKind::Image(_) => 3,
        NodeKind::Lottie(_) => 4,
        NodeKind::Path(_) => 5,
        NodeKind::Svg(_) => 6,
        NodeKind::Video(_) => 7,
        NodeKind::Timeline(_) => 8,
    }
}

fn shape_signature(node: &Node, hasher: &mut ahash::AHasher) {
    use std::hash::Hash;
    let style = node.style_ref();
    style.id.hash(hasher);
    source_kind_tag(node.kind()).hash(hasher);
    style.clip_start.map(f64::to_bits).hash(hasher);
    style.clip_duration.map(f64::to_bits).hash(hasher);
    match node.kind() {
        NodeKind::Div(div) => {
            for child in div.children_ref() {
                shape_signature(child, hasher);
            }
        }
        NodeKind::Canvas(canvas) => {
            for child in canvas.hidden_children_ref() {
                shape_signature(child, hasher);
            }
        }
        NodeKind::Video(video) => {
            for child in video.children_ref() {
                shape_signature(child, hasher);
            }
        }
        NodeKind::Timeline(timeline) => {
            for segment in timeline.segments() {
                match segment {
                    crate::parse::time::TimelineSegment::Scene { scene, .. } => {
                        shape_signature(scene, hasher);
                    }
                    crate::parse::time::TimelineSegment::Transition { from, to, .. } => {
                        shape_signature(from, hasher);
                        shape_signature(to, hasher);
                    }
                }
            }
        }
        _ => {}
    }
}

fn subtree_frame_varying(node: &Node) -> bool {
    match node.kind() {
        NodeKind::Video(_) | NodeKind::Lottie(_) | NodeKind::Timeline(_) => true,
        NodeKind::Div(div) => div.children_ref().iter().any(subtree_frame_varying),
        NodeKind::Canvas(canvas) => canvas
            .hidden_children_ref()
            .iter()
            .any(subtree_frame_varying),
        _ => false,
    }
}

thread_local! {
    static LIVE: RefCell<Vec<Rc<ProbeScope>>> = const { RefCell::new(Vec::new()) };
    /// A measuring pass re-enters the resolver; only the outermost scope may
    /// measure, nested ones run without a probe.
    static DEPTH: Cell<u32> = const { Cell::new(0) };
    /// Layout session shared by every measuring pass (across scopes and
    /// frames). Typing loops write one letter and read `offsetWidth` per
    /// iteration (claude-paper's chat-response: ~100 passes per frame); with a
    /// fresh session each pass rebuilt the taffy tree and re-shaped every text
    /// node. Reused, only the written text node and its ancestors are dirty.
    static SESSION: RefCell<crate::layout::LayoutSession> =
        RefCell::new(crate::layout::LayoutSession::new());
    static CROSS: RefCell<HashMap<(String, usize), CrossEntry>> =
        RefCell::new(HashMap::new());
}

/// Give the scripts run inside `f` a synchronous-layout probe over `node`.
pub(crate) fn with_scope<R>(
    node: &Node,
    frame_ctx: FrameCtx,
    script_frame_ctx: ScriptFrameCtx,
    assets: PreparedResourceCatalog,
    html_build: Option<std::sync::Arc<crate::parse::document::HtmlBuildCtx>>,
    text_styles: std::sync::Arc<std::collections::HashMap<String, crate::style::ComputedTextStyle>>,
    f: impl FnOnce() -> R,
) -> R {
    if DEPTH.with(|depth| depth.get()) > 0 {
        return f();
    }
    let style = node.style_ref();
    let html_key = html_build
        .as_ref()
        .map(|build| std::sync::Arc::as_ptr(build) as usize)
        .unwrap_or(0);
    let scope_key = if style.id.is_empty() {
        let source = style
            .script_driver
            .as_ref()
            .map(|driver| crate::script::driver_id_from_source(&driver.source))
            .map(|id| id.0.to_string())
            .unwrap_or_default();
        (source, html_key)
    } else {
        (style.id.clone(), html_key)
    };
    let shape_sig = {
        use std::hash::Hasher;
        let mut hasher = ahash::AHasher::default();
        shape_signature(node, &mut hasher);
        hasher.finish()
    };
    let (source_ids, clip_flips) = {
        let mut ids = std::collections::HashSet::new();
        let mut flips = Vec::new();
        let fps = frame_ctx.fps.max(1) as f64;
        let total =
            crate::time::frames_to_duration_secs(frame_ctx.frames, frame_ctx.fps) as f64;
        collect_source_ids(node, &mut ids, &mut flips, fps, total);
        (ids, flips)
    };
    let scope = ProbeScope {
        node: node.clone(),
        frame_ctx,
        script_frame_ctx,
        assets,
        html_build,
        text_styles,
        source_ids,
        clip_flips,
        cache: RefCell::new(None),
        layout_fp_cache: RefCell::new(HashMap::new()),
        scope_key,
        shape_sig,
        varying: subtree_frame_varying(node),
    };
    LIVE.with(|live| live.borrow_mut().push(Rc::new(scope)));
    let out = f();
    LIVE.with(|live| {
        live.borrow_mut().pop();
    });
    out
}

/// 当前是否处在同步布局的测量遍历内（resolver 重入，见 [`DEPTH`]）。
/// 几何查询按 CSSOM 事实作答：测量里不应用 html 可见窗剪枝（浏览器里
/// `visibility: hidden` 的元素仍有布局盒），见 `clip_window_hides`。
pub(crate) fn measuring() -> bool {
    DEPTH.with(|depth| depth.get()) > 0
}

/// Box of `id` in the current scope, laid out with the store's current state.
pub(crate) fn box_for(id: &str, store: &MutationStore) -> Option<AbsBox> {
    let scope = LIVE.with(|live| live.borrow().last().cloned())?;
    let key = store.text_writes();
    let fresh = scope
        .cache
        .borrow()
        .as_ref()
        .is_some_and(|(cached, _)| *cached == key);
    if !fresh {
        let ts = crate::env::flag("OC_FRAME_TIMING").then(std::time::Instant::now);
        let snap = store.style_snapshot();
        let boxes = measure(&scope, snap)?;
        if let Some(t) = ts {
            crate::resolve::resolve::add_script_meas(t.elapsed());
        }
        *scope.cache.borrow_mut() = Some((key, boxes));
    }
    let out = scope
        .cache
        .borrow()
        .as_ref()
        .and_then(|(_, boxes)| boxes.get(id).cloned());
    out
}

/// Does this source ever ask for geometry? Under-reporting only makes the
/// platform API return a declared-style box; the scan exists so compositions
/// that never measure pay no second layout pass.
pub(crate) fn wants_geometry(source: &str) -> bool {
    const NEEDLES: [&str; 11] = [
        "getBoundingClientRect",
        "offsetWidth",
        "offsetHeight",
        "offsetLeft",
        "offsetTop",
        "clientWidth",
        "clientHeight",
        "scrollWidth",
        "scrollHeight",
        "ResizeObserver",
        "IntersectionObserver",
    ];
    NEEDLES.iter().any(|needle| source.contains(needle))
}

/// Walk the subtree and record the absolute rect of every style id.
///
/// `LayoutNode::rect` is parent-relative; CSSOM View is viewport-relative, so
/// the accumulation is the whole point of this walk.
fn collect(
    node: &crate::layout::tree::LayoutNode,
    origin: (f32, f32),
    out: &mut HashMap<String, AbsBox>,
) {
    let x = origin.0 + node.rect.x;
    let y = origin.1 + node.rect.y;
    if !node.id.is_empty() {
        out.insert(
            node.id.clone(),
            AbsBox {
                x,
                y,
                width: node.rect.width,
                height: node.rect.height,
            },
        );
    }
    for child in &node.children {
        collect(child, (x, y), out);
    }
}

/// Resolve the scope's subtree with `mutations` replayed and lay it out.
fn measure(scope: &ProbeScope, mutations: StyleMutations) -> Option<HashMap<String, AbsBox>> {
    let reuse_on = !crate::env::is("OC_PROBE_REUSE", "0");
    let frame = scope.frame_ctx.frame;
    let entry = CROSS.with(|cross| cross.borrow_mut().remove(&scope.scope_key));
    let guards_ok = reuse_on
        && entry.as_ref().is_some_and(|e: &CrossEntry| {
            e.shape_sig == scope.shape_sig
                && (e.frame == frame
                    || (frame >= e.frame
                        && !e.varying
                        && !clip_flip_in_span(&scope.clip_flips, e.frame, frame)))
                && html_build_same_source(&e.html_build, scope.html_build.as_ref())
        });
    let diff = if guards_ok {
        diff_mutations(
            &entry.as_ref().expect("guards_ok implies entry").mutations,
            &mutations,
        )
    } else {
        None
    };
    if guards_ok && scope.cache.borrow().as_ref().is_some() {
        let e = entry.as_ref().expect("guards_ok implies entry");
        let paint_only = match &diff {
            None => true,
            Some(keys) => keys.iter().all(|key| {
                match key_reuse_class(
                    key,
                    &e.parents,
                    e.element.style.id.as_str(),
                    &scope.source_ids,
                ) {
                    KeyReuse::Fallback => false,
                    KeyReuse::ForeignNoise => true,
                    KeyReuse::Trace => delta_paint_only(&e.mutations, &mutations, key),
                }
            }),
        };
        if paint_only {
            let cached = scope
                .cache
                .borrow_mut()
                .take()
                .expect("cache presence checked above")
                .1;
            CROSS.with(|cross| {
                cross
                    .borrow_mut()
                    .insert(scope.scope_key.clone(), entry.unwrap())
            });
            return Some(cached);
        }
    }
    let rebuilt = if !guards_ok {
        let snapshot = mutations.clone();
        let element = resolve_scope(scope, mutations, None)?;
        let parents = std::sync::Arc::new(build_element_parents(&element));
        Some((element, snapshot, parents))
    } else {
        let e = entry.unwrap();
        match diff {
            None => Some((e.element, e.mutations, e.parents)),
            Some(keys) => {
                let mut fallback = false;
                for key in &keys {
                    if key_reuse_class(
                        key,
                        &e.parents,
                        e.element.style.id.as_str(),
                        &scope.source_ids,
                    ) == KeyReuse::Fallback
                    {
                        fallback = true;
                        break;
                    }
                }
                if fallback {
                    let snapshot = mutations.clone();
                    let element = resolve_scope(scope, mutations, None)?;
                    let parents = std::sync::Arc::new(build_element_parents(&element));
                    Some((element, snapshot, parents))
                } else {
                    let keyset: std::collections::HashSet<String> =
                        keys.iter().cloned().collect();
                    let mut dirty = build_dirty(&e.parents, keys);
                    let snapshot = mutations.clone();
                    let mut by_id: HashMap<&str, Vec<&crate::resolve::tree::ElementNode>> =
                        HashMap::new();
                    index_by_id(&e.element, &mut by_id, &keyset, &mut dirty);
                    let prev_structure = e.element.fingerprints.structure_subtree;
                    let element = resolve_scope(
                        scope,
                        mutations,
                        Some(crate::resolve::resolve::ResolveReuse {
                            prev_by_id: &by_id,
                            dirty: &mut dirty,
                        }),
                    )?;
                    let parents = if element.fingerprints.structure_subtree == prev_structure {
                        e.parents.clone()
                    } else {
                        std::sync::Arc::new(build_element_parents(&element))
                    };
                    Some((element, snapshot, parents))
                }
            }
        }
    };
    let (element, snapshot, parents) = rebuilt?;
    let fp_key = (
        element.fingerprints.structure_subtree,
        element.fingerprints.layout_input_subtree,
    );
    let out = if let Some(cached) = scope.layout_fp_cache.borrow().get(&fp_key).cloned() {
        cached
    } else {
        let fonts = crate::text::script_font_db();
        let provider = crate::text::DefaultFontProvider::from_arc(fonts);
        let (tree, _) = SESSION
            .with(|session| {
                session
                    .borrow_mut()
                    .compute_layout_with_provider(&element, &scope.frame_ctx, &provider)
            })
            .ok()?;
        let mut out = HashMap::default();
        collect(&tree.root, (0.0, 0.0), &mut out);
        scope.layout_fp_cache.borrow_mut().insert(fp_key, out.clone());
        out
    };
    CROSS.with(|cross| {
        cross.borrow_mut().insert(
            scope.scope_key.clone(),
            CrossEntry {
                shape_sig: scope.shape_sig,
                frame,
                varying: scope.varying,
                mutations: snapshot,
                element,
                parents,
                html_build: scope.html_build.as_ref().map(std::sync::Arc::downgrade),
            },
        );
    });
    Some(out)
}

fn resolve_scope(
    scope: &ProbeScope,
    mutations: StyleMutations,
    reuse: Option<crate::resolve::resolve::ResolveReuse<'_>>,
) -> Option<crate::resolve::tree::ElementNode> {
    let fonts = crate::text::script_font_db();
    let mut host = PrecomputedScriptHost::from_single(mutations);
    host.set_text_styles(scope.text_styles.clone());
    let mut assets = scope.assets.clone();
    DEPTH.with(|depth| depth.set(depth.get() + 1));
    let resolved = crate::text::scope_font_db(&fonts, || {
        crate::resolve::resolve::resolve_ui_tree_with_script_cache(
            &scope.node,
            &scope.frame_ctx,
            &scope.script_frame_ctx,
            &mut assets,
            None,
            &mut host,
            scope.html_build.clone(),
            reuse,
        )
    });
    DEPTH.with(|depth| depth.set(depth.get() - 1));
    resolved.ok()
}
