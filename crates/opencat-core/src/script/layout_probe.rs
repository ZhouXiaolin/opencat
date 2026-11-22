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
use crate::parse::node::Node;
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
    text_styles: std::collections::HashMap<String, crate::style::ComputedTextStyle>,
    cache: RefCell<Option<(u64, HashMap<String, AbsBox>)>>,
    resolved: RefCell<Option<ResolvedCache>>,
    parents: std::cell::OnceCell<HashMap<String, String>>,
}

struct ResolvedCache {
    mutations: StyleMutations,
    element: crate::resolve::tree::ElementNode,
}

const DIRTY_ALL: &str = "\u{0}probe_dirty_all";

fn diff_mutations(prev: &StyleMutations, next: &StyleMutations) -> Option<Vec<String>> {
    let mut keys = Vec::new();
    for (id, cur) in &next.mutations {
        if prev.mutations.get(id) != Some(cur) {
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

fn build_parents(node: &Node) -> HashMap<String, String> {
    fn walk(node: &Node, nearest: Option<&str>, map: &mut HashMap<String, String>) {
        let id = node.style_ref().id.as_str();
        if !id.is_empty() {
            if let Some(parent) = nearest {
                map.insert(id.to_string(), parent.to_string());
            }
            let own = Some(id);
            if let crate::parse::node::NodeKind::Div(div) = node.kind() {
                for child in div.children_ref() {
                    walk(child, own, map);
                }
            }
            return;
        }
        if let crate::parse::node::NodeKind::Div(div) = node.kind() {
            for child in div.children_ref() {
                walk(child, nearest, map);
            }
        }
    }
    let mut map = HashMap::new();
    walk(node, None, &mut map);
    map
}

fn build_dirty(
    parents: &HashMap<String, String>,
    keys: Vec<String>,
) -> std::collections::HashSet<String> {
    let mut set = std::collections::HashSet::new();
    for start in keys.iter().cloned() {
        let mut cur = start;
        loop {
            if !set.insert(cur.clone()) {
                break;
            }
            match parents.get(&cur) {
                Some(parent) => cur = parent.clone(),
                None => match cur
                    .strip_suffix(":t")
                    .or_else(|| cur.strip_suffix(":anon"))
                    .map(str::to_string)
                {
                    Some(base) if !base.is_empty() => {
                        if !set.insert(base.clone()) {
                            break;
                        }
                        match parents.get(&base) {
                            Some(parent) => cur = parent.clone(),
                            None => {
                                set.insert(DIRTY_ALL.to_string());
                                break;
                            }
                        }
                    }
                    _ => {
                        set.insert(DIRTY_ALL.to_string());
                        break;
                    }
                },
            }
        }
        if set.contains(DIRTY_ALL) {
            break;
        }
    }
    set
}

fn index_by_id<'a>(
    element: &'a crate::resolve::tree::ElementNode,
    map: &mut HashMap<String, Vec<&'a crate::resolve::tree::ElementNode>>,
    keys: &std::collections::HashSet<String>,
    dirty: &mut std::collections::HashSet<String>,
) {
    let id = element.style.id.as_str();
    if !id.is_empty() {
        map.entry(id.to_string()).or_default().push(element);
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
}

/// Give the scripts run inside `f` a synchronous-layout probe over `node`.
pub(crate) fn with_scope<R>(
    node: &Node,
    frame_ctx: FrameCtx,
    script_frame_ctx: ScriptFrameCtx,
    assets: PreparedResourceCatalog,
    html_build: Option<std::sync::Arc<crate::parse::document::HtmlBuildCtx>>,
    text_styles: std::collections::HashMap<String, crate::style::ComputedTextStyle>,
    f: impl FnOnce() -> R,
) -> R {
    if DEPTH.with(|depth| depth.get()) > 0 {
        return f();
    }
    let scope = ProbeScope {
        node: node.clone(),
        frame_ctx,
        script_frame_ctx,
        assets,
        html_build,
        text_styles,
        cache: RefCell::new(None),
        resolved: RefCell::new(None),
        parents: std::cell::OnceCell::new(),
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
        let boxes = measure(&scope, store.style_snapshot())?;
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
    const NEEDLES: [&str; 5] = [
        "getBoundingClientRect",
        "offsetWidth",
        "offsetHeight",
        "offsetLeft",
        "offsetTop",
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
    let reuse_on = std::env::var_os("OC_PROBE_REUSE")
        .map(|v| v != "0")
        .unwrap_or(true);
    let prev = scope.resolved.borrow_mut().take();
    let (element, snapshot) = match (reuse_on, prev) {
        (true, Some(cache)) => match diff_mutations(&cache.mutations, &mutations) {
            None => {
                let element = cache.element;
                (element, cache.mutations)
            }
            Some(keys) => {
                let keyset: std::collections::HashSet<String> =
                    keys.iter().cloned().collect();
                let parents = scope.parents.get_or_init(|| build_parents(&scope.node));
                let mut dirty = build_dirty(parents, keys);
                let snapshot = mutations.clone();
                let element = if dirty.contains(DIRTY_ALL) {
                    resolve_scope(scope, mutations, None)?
                } else {
                    let mut by_id: HashMap<
                        String,
                        Vec<&crate::resolve::tree::ElementNode>,
                    > = HashMap::new();
                    index_by_id(&cache.element, &mut by_id, &keyset, &mut dirty);
                    let reuse = crate::resolve::resolve::ResolveReuse {
                        prev_by_id: &by_id,
                        dirty: &mut dirty,
                    };
                    resolve_scope(scope, mutations, Some(reuse))?
                };
                (element, snapshot)
            }
        },
        _ => {
            let snapshot = mutations.clone();
            let element = resolve_scope(scope, mutations, None)?;
            (element, snapshot)
        }
    };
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
    *scope.resolved.borrow_mut() = Some(ResolvedCache {
        mutations: snapshot,
        element,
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
