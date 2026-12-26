mod inline;
pub mod tree;

#[cfg(feature = "profile")]
use tracing::Level;

use std::collections::HashMap;
use std::hash::{Hash, Hasher};

use anyhow::Result;
use taffy::{
    AvailableSpace, TaffyTree,
    prelude::{
        AlignContent as TaffyAlignContent, Dimension, FromFr,
        JustifyContent as TaffyJustifyContent, LengthPercentageAuto as TaffyLPA, Style, TaffyAuto,
        TaffyGridLine,
    },
    style::TrackSizingFunction,
    style_helpers::{flex, span},
};

use crate::{
    FrameCtx,
    layout::tree::{LayoutNode, LayoutOutputFingerprint, LayoutRect, LayoutTree, TextFragment},
    parse::primitives::{AlignItems, JustifyContent, Position},
    resolve::{
        style::text_element_allows_wrap,
        tree::{ElementKind, ElementNode},
    },
    style::{ComputedTextStyle, LengthPercentageAuto},
};

#[derive(Clone)]
struct TextMeasureContext {
    text: String,
    style: ComputedTextStyle,
    allow_wrap: bool,
    box_edges: Option<[f32; 4]>,
    flex_item: bool,
}

const FIX_CACHE_TTL: u64 = 30;

#[derive(Clone, Copy, Debug, Default)]
pub struct LayoutPassStats {
    pub structure_rebuild: bool,
    pub reused_nodes: usize,
    pub input_merkle_full_hit_subtrees: usize,
    pub input_merkle_full_hit_nodes: usize,
    pub layout_merkle_skipped_subtrees: usize,
    pub layout_merkle_skipped_nodes: usize,
    pub layout_dirty_nodes: usize,
    pub raster_dirty_nodes: usize,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum CachedNodeKind {
    Div,
    Timeline,
    Text,
    Bitmap,
    Canvas,
    SvgPath,
}

struct CachedLayoutNode {
    identity: u64,
    kind: CachedNodeKind,
    taffy_node: taffy::NodeId,
    structure_subtree_hash: u64,
    layout_input_subtree_hash: u64,
    paint_input_subtree_hash: u64,
    node_count: usize,
    layout_input_local_hash: u64,
    paint_input_local_hash: u64,
    flex_item: bool,
    children: Vec<CachedLayoutNode>,
}

pub struct LayoutSession {
    taffy: TaffyTree<TextMeasureContext>,
    root: Option<CachedLayoutNode>,
    cached_layout_tree: Option<LayoutTree>,
    last_layout_size: Option<(i32, i32)>,
    fix_cache: HashMap<taffy::NodeId, (Option<f32>, Option<f32>, u64)>,
}

impl LayoutSession {
    pub fn new() -> Self {
        Self {
            taffy: TaffyTree::new(),
            root: None,
            cached_layout_tree: None,
            last_layout_size: None,
            fix_cache: HashMap::new(),
        }
    }

    pub fn compute_layout_with_font_db(
        &mut self,
        root: &ElementNode,
        frame_ctx: &FrameCtx,
        font_db: &fontdb::Database,
    ) -> Result<(LayoutTree, LayoutPassStats)> {
        let mut stats = LayoutPassStats::default();
        let viewport_size = (frame_ctx.width, frame_ctx.height);

        #[cfg(feature = "profile")]
        let _update_span = tracing::span!(
            target: "render.scene",
            Level::TRACE,
            "layout_structure_update"
        )
        .entered();
        let root_id = if !crate::ablate::ablated(crate::ablate::Ablation::LayoutMerkle)
            && self
                .root
                .as_ref()
                .is_some_and(|cached| same_structure(cached, root, 0))
        {
            let cached = self.root.as_mut().expect("root checked above");
            update_cached_subtree(root, cached, 0, false, &mut self.taffy, &mut stats, false)?;
            cached.taffy_node
        } else {
            self.rebuild(root, &mut stats)?
        };
        #[cfg(feature = "profile")]
        drop(_update_span);

        let layout_must_recompute = crate::ablate::ablated(crate::ablate::Ablation::LayoutMerkle)
            || stats.structure_rebuild
            || stats.layout_dirty_nodes > 0
            || self.cached_layout_tree.is_none()
            || self.last_layout_size != Some(viewport_size);

        if layout_must_recompute {
            #[cfg(feature = "profile")]
            let _resolve_span = tracing::span!(
                target: "render.scene",
                Level::TRACE,
                "layout_resolve"
            )
            .entered();
            let viewport = LayoutRect {
                x: 0.0,
                y: 0.0,
                width: frame_ctx.width as f32,
                height: frame_ctx.height as f32,
            };
            let mut fixes = Vec::new();
            let _ml_cache = crate::text::ml_cache_begin();
            let layout_debug = crate::env::is("OC_LAYOUT_DEBUG", "1");
            let solve_started = layout_debug.then(std::time::Instant::now);
            for (node, (width, height, _seen)) in self.fix_cache.iter() {
                let Ok(style) = self.taffy.style(*node) else {
                    continue;
                };
                let mut style = style.clone();
                if let Some(width) = width {
                    style.size.width = Dimension::length(*width);
                }
                if let Some(height) = height {
                    style.size.height = Dimension::length(*height);
                }
                let _ = self.taffy.set_style(*node, style);
            }
            self.compute_taffy(root_id, frame_ctx, font_db)?;
            let mut tree_root = build_layout_tree_at(
                root,
                &self.taffy,
                root_id,
                font_db,
                (0.0, 0.0),
                (0.0, 0.0),
                viewport,
                None,
                &mut fixes,
            )?;
            let mut originals: Vec<(taffy::NodeId, Style)> = Vec::new();
            let mut fix_rounds = 0usize;
            let mut round_fix_counts: Vec<usize> = Vec::new();
            for _ in 0..4 {
                if fixes.is_empty() {
                    break;
                }
                fix_rounds += 1;
                round_fix_counts.push(fixes.len());
                for fix in fixes.drain(..) {
                    let mut style = self.taffy.style(fix.node)?.clone();
                    if !originals.iter().any(|(node, _)| *node == fix.node) {
                        originals.push((fix.node, style.clone()));
                    }
                    if let Some(width) = fix.width {
                        style.size.width = Dimension::length(width);
                    }
                    if let Some(height) = fix.height {
                        style.size.height = Dimension::length(height);
                    }
                    if crate::env::is("OC_LAYOUT_DEBUG", "2") {
                        let l = self.taffy.layout(fix.node).map(|l| l.size).ok();
                        eprintln!(
                            "[apply] node={:?} set=({:?},{:?}) style_h={:?} min_h={:?} aspect={:?} laid={:?}",
                            fix.node,
                            fix.width,
                            fix.height,
                            self.taffy.style(fix.node).map(|s| s.size.height),
                            self.taffy.style(fix.node).map(|s| s.min_size.height),
                            self.taffy.style(fix.node).map(|s| s.aspect_ratio),
                            l
                        );
                    }
                    self.taffy.set_style(fix.node, style)?;
                    if !fix.recompute {
                        self.fix_cache
                            .insert(fix.node, (fix.width, fix.height, frame_ctx.frame as u64));
                    }
                }
                self.compute_taffy(root_id, frame_ctx, font_db)?;
                tree_root = build_layout_tree_at(
                    root,
                    &self.taffy,
                    root_id,
                    font_db,
                    (0.0, 0.0),
                    (0.0, 0.0),
                    viewport,
                    None,
                    &mut fixes,
                )?;
            }
            for (node, style) in originals {
                self.taffy.set_style(node, style)?;
            }
            self.fix_cache.retain(|_, (_, _, seen)| {
                (frame_ctx.frame as u64).saturating_sub(*seen) <= FIX_CACHE_TTL
            });

            if layout_debug {
                eprintln!(
                    "[layout] frame {} rounds={} fixes={:?} solve_ms={} dirty={}",
                    frame_ctx.frame,
                    fix_rounds,
                    round_fix_counts,
                    solve_started.map(|t| t.elapsed().as_millis()).unwrap_or(0),
                    stats.layout_dirty_nodes
                );
            }

            let layout_tree = LayoutTree { root: tree_root };
            self.cached_layout_tree = Some(layout_tree.clone());
            self.last_layout_size = Some(viewport_size);
            return Ok((layout_tree, stats));
        }

        Ok((
            self.cached_layout_tree
                .as_ref()
                .expect("cached layout tree must exist when layout is clean")
                .clone(),
            stats,
        ))
    }

    fn compute_taffy(
        &mut self,
        root_id: taffy::NodeId,
        frame_ctx: &FrameCtx,
        font_db: &fontdb::Database,
    ) -> Result<()> {
        self.taffy.compute_layout_with_measure(
            root_id,
            taffy::geometry::Size {
                width: AvailableSpace::Definite(frame_ctx.width as f32),
                height: AvailableSpace::Definite(frame_ctx.height as f32),
            },
            |inputs: taffy::LayoutInput, _node_id, node_context, _style| {
                taffy::LayoutOutput::from_outer_size(measure_node(
                    inputs.known_dimensions,
                    inputs.available_space,
                    node_context,
                    font_db,
                ))
            },
        )?;
        Ok(())
    }

    pub fn compute_layout_with_provider(
        &mut self,
        element_root: &ElementNode,
        frame_ctx: &FrameCtx,
        fonts: &dyn crate::text::FontProvider,
    ) -> Result<(LayoutTree, LayoutPassStats)> {
        self.compute_layout_with_font_db(element_root, frame_ctx, fonts.font_db())
    }

    fn rebuild(
        &mut self,
        root: &ElementNode,
        stats: &mut LayoutPassStats,
    ) -> Result<taffy::NodeId> {
        self.taffy = TaffyTree::new();
        self.fix_cache.clear();
        let (root_id, cache_root) = build_taffy_subtree(&mut self.taffy, root, 0, false)?;
        stats.structure_rebuild = true;
        stats.layout_dirty_nodes = count_nodes(root);
        self.root = Some(cache_root);
        self.cached_layout_tree = None;
        Ok(root_id)
    }
}

impl Default for LayoutSession {
    fn default() -> Self {
        Self::new()
    }
}

fn measure_node(
    known_dimensions: taffy::geometry::Size<Option<f32>>,
    available_space: taffy::geometry::Size<AvailableSpace>,
    node_context: Option<&mut TextMeasureContext>,
    font_db: &fontdb::Database,
) -> taffy::geometry::Size<f32> {
    match node_context {
        Some(text) => {
            if text.flex_item && text.text.trim().is_empty() {
                return taffy::geometry::Size {
                    width: known_dimensions.width.unwrap_or(0.0),
                    height: known_dimensions.height.unwrap_or(0.0),
                };
            }
            let max_width = if text.allow_wrap {
                known_dimensions
                    .width
                    .or(match available_space.width {
                        AvailableSpace::Definite(width) => Some(width),
                        AvailableSpace::MinContent => {
                            Some(text_min_content_width(&text.text, &text.style, font_db))
                        }
                        AvailableSpace::MaxContent => None,
                    })
                    .unwrap_or(f32::INFINITY)
            } else {
                f32::INFINITY
            };
            let mut measured = crate::text::measure_text(
                &text.text,
                &text.style,
                max_width,
                text.allow_wrap,
                font_db,
            );
            if let Some([left, top, right, bottom]) = text.box_edges {
                measured.width += left + right;
                measured.height += top + bottom;
            }
            taffy::geometry::Size {
                width: known_dimensions.width.unwrap_or(measured.width),
                height: known_dimensions.height.unwrap_or(measured.height),
            }
        }
        None => taffy::geometry::Size {
            width: known_dimensions.width.unwrap_or(0.0),
            height: known_dimensions.height.unwrap_or(0.0),
        },
    }
}

fn text_min_content_width(
    text: &str,
    style: &crate::style::ComputedTextStyle,
    font_db: &fontdb::Database,
) -> f32 {
    text.split_whitespace()
        .map(|word| crate::text::measure_text(word, style, f32::INFINITY, false, font_db).width)
        .fold(0.0_f32, f32::max)
}

fn build_taffy_subtree(
    taffy: &mut TaffyTree<TextMeasureContext>,
    element: &ElementNode,
    sibling_index: usize,
    flex_item: bool,
) -> Result<(taffy::NodeId, CachedLayoutNode)> {
    let mut children = Vec::new();
    let mut child_ids = Vec::new();

    let child_flex_item = element.style.layout.is_flex || element.style.layout.is_grid;
    for (index, child) in ordered_children(element) {
        let (child_id, child_cache) = build_taffy_subtree(taffy, child, index, child_flex_item)?;
        child_ids.push(child_id);
        children.push(child_cache);
    }

    let style = taffy_style_for_element(element, flex_item);
    let id = match text_measure_context_for_element(element, flex_item) {
        Some(ctx) => taffy.new_leaf_with_context(style, ctx)?,
        None if child_ids.is_empty() => taffy.new_leaf(style)?,
        None => taffy.new_with_children(style, &child_ids)?,
    };

    Ok((
        id,
        CachedLayoutNode {
            identity: node_identity(element, sibling_index),
            kind: cached_node_kind(element),
            taffy_node: id,
            structure_subtree_hash: element.fingerprints.structure_subtree,
            layout_input_subtree_hash: element.fingerprints.layout_input_subtree,
            paint_input_subtree_hash: element.fingerprints.paint_input_subtree,
            node_count: element.fingerprints.node_count,
            layout_input_local_hash: element.fingerprints.layout_input_local,
            paint_input_local_hash: element.fingerprints.paint_input_local,
            flex_item,
            children,
        },
    ))
}

fn ordered_children(element: &ElementNode) -> Vec<(usize, &ElementNode)> {
    let mut children = element.children.iter().enumerate().collect::<Vec<_>>();
    if element.style.layout.is_flex || element.style.layout.is_grid {
        children.sort_by_key(|(index, child)| (child.style.layout.order, *index));
    }
    children
}

fn update_cached_subtree(
    element: &ElementNode,
    cached: &mut CachedLayoutNode,
    sibling_index: usize,
    flex_item: bool,
    taffy: &mut TaffyTree<TextMeasureContext>,
    stats: &mut LayoutPassStats,
    layout_skip_already_counted: bool,
) -> Result<()> {
    if cached.structure_subtree_hash == element.fingerprints.structure_subtree
        && cached.layout_input_subtree_hash == element.fingerprints.layout_input_subtree
        && cached.paint_input_subtree_hash == element.fingerprints.paint_input_subtree
        && cached.flex_item == flex_item
    {
        stats.reused_nodes += cached.node_count;
        stats.input_merkle_full_hit_subtrees += 1;
        stats.input_merkle_full_hit_nodes += cached.node_count;
        if !layout_skip_already_counted {
            stats.layout_merkle_skipped_subtrees += 1;
            stats.layout_merkle_skipped_nodes += cached.node_count;
        }
        return Ok(());
    }

    let layout_subtree_skipped = cached.layout_input_subtree_hash
        == element.fingerprints.layout_input_subtree
        && !layout_skip_already_counted;
    if layout_subtree_skipped {
        stats.layout_merkle_skipped_subtrees += 1;
        stats.layout_merkle_skipped_nodes += cached.node_count;
    }

    cached.identity = node_identity(element, sibling_index);

    let next_layout_hash = element.fingerprints.layout_input_local;
    let next_paint_hash = element.fingerprints.paint_input_local;

    if cached.layout_input_local_hash != next_layout_hash || cached.flex_item != flex_item {
        taffy.set_style(
            cached.taffy_node,
            taffy_style_for_element(element, flex_item),
        )?;
        taffy.set_node_context(
            cached.taffy_node,
            text_measure_context_for_element(element, flex_item),
        )?;
        cached.layout_input_local_hash = next_layout_hash;
        cached.paint_input_local_hash = next_paint_hash;
        stats.layout_dirty_nodes += 1;
    } else {
        let paint_changed = cached.paint_input_local_hash != next_paint_hash;
        cached.paint_input_local_hash = next_paint_hash;

        if paint_changed {
            stats.raster_dirty_nodes += 1;
        } else {
            stats.reused_nodes += 1;
        }
    }
    cached.flex_item = flex_item;

    let child_flex_item = element.style.layout.is_flex || element.style.layout.is_grid;
    for ((index, child), cached_child) in ordered_children(element)
        .into_iter()
        .zip(cached.children.iter_mut())
    {
        update_cached_subtree(
            child,
            cached_child,
            index,
            child_flex_item,
            taffy,
            stats,
            layout_skip_already_counted || layout_subtree_skipped,
        )?;
    }

    cached.structure_subtree_hash = element.fingerprints.structure_subtree;
    cached.layout_input_subtree_hash = element.fingerprints.layout_input_subtree;
    cached.paint_input_subtree_hash = element.fingerprints.paint_input_subtree;
    cached.node_count = element.fingerprints.node_count;

    Ok(())
}

fn same_structure(cached: &CachedLayoutNode, element: &ElementNode, sibling_index: usize) -> bool {
    if cached.identity != node_identity(element, sibling_index) {
        return false;
    }

    if cached.kind != cached_node_kind(element) {
        return false;
    }

    if cached.children.len() != element.children.len() {
        return false;
    }

    cached
        .children
        .iter()
        .zip(
            ordered_children(element)
                .into_iter()
                .map(|(_, child)| child),
        )
        .enumerate()
        .all(|(index, (cached_child, child))| same_structure(cached_child, child, index))
}

fn count_nodes(element: &ElementNode) -> usize {
    1 + element.children.iter().map(count_nodes).sum::<usize>()
}

fn cached_node_kind(element: &ElementNode) -> CachedNodeKind {
    match &element.kind {
        ElementKind::Div(_) => CachedNodeKind::Div,
        ElementKind::Timeline(_) => CachedNodeKind::Timeline,
        ElementKind::Text(_) => CachedNodeKind::Text,
        ElementKind::Bitmap(_) => CachedNodeKind::Bitmap,
        ElementKind::Lottie(_) => CachedNodeKind::Bitmap,
        ElementKind::Canvas(_) => CachedNodeKind::Canvas,
        ElementKind::SvgPath(_) => CachedNodeKind::SvgPath,
        ElementKind::Svg(_) => CachedNodeKind::Bitmap,
    }
}

fn node_identity(element: &ElementNode, sibling_index: usize) -> u64 {
    let mut hasher = ahash::AHasher::default();
    cached_node_kind(element).hash(&mut hasher);
    sibling_index.hash(&mut hasher);
    element.style.id.hash(&mut hasher);
    hasher.finish()
}

fn text_measure_context_for_element(
    element: &ElementNode,
    flex_item: bool,
) -> Option<TextMeasureContext> {
    match &element.kind {
        ElementKind::Text(text) => {
            let layout = &element.style.layout;
            let visual = &element.style.visual;
            let uniform = visual.border_width.unwrap_or(0.0);
            let box_edges = (layout.inline_atomic || flex_item).then_some([
                layout.padding_left + visual.border_left_width.unwrap_or(uniform),
                layout.padding_top + visual.border_top_width.unwrap_or(uniform),
                layout.padding_right + visual.border_right_width.unwrap_or(uniform),
                layout.padding_bottom + visual.border_bottom_width.unwrap_or(uniform),
            ]);
            Some(TextMeasureContext {
                text: text.text.clone(),
                style: text.text_style.clone(),
                allow_wrap: text_element_allows_wrap(element),
                box_edges,
                flex_item,
            })
        }
        _ => None,
    }
}

fn effective_position(element: &ElementNode) -> Position {
    if let Some(css) = element.style.css_layout.as_ref()
        && css.0.position == taffy::prelude::Position::Absolute
    {
        return Position::Absolute;
    }
    element.style.layout.position
}

fn css_definite_size(element: &ElementNode) -> (bool, bool) {
    element
        .style
        .css_layout
        .as_ref()
        .map_or((false, false), |css| {
            (!css.0.size.width.is_auto(), !css.0.size.height.is_auto())
        })
}

fn taffy_style_for_element(element: &ElementNode, flex_item: bool) -> Style {
    let layout = &element.style.layout;
    if let Some(css) = &element.style.css_layout {
        let mut style = css.0.clone();
        if matches!(element.kind, ElementKind::Text(_))
            && (layout.inline_atomic || flex_item)
        {
            style.padding = taffy::geometry::Rect::zero();
            style.border = taffy::geometry::Rect::zero();
        }
        if !layout.positioned {
            style.inset = taffy::geometry::Rect::zero();
        }
        if let ElementKind::Bitmap(bitmap) = &element.kind {
            let (iw, ih) = bitmap
                .attr_size
                .unwrap_or((bitmap.width as f32, bitmap.height as f32));
            if iw > 0.0 && ih > 0.0 {
                let w_auto = style.size.width.is_auto();
                let h_auto = style.size.height.is_auto();
                if w_auto && h_auto {
                    style.size.width = Dimension::length(iw);
                    style.size.height = Dimension::length(ih);
                } else if w_auto != h_auto {
                    style.aspect_ratio = Some(iw / ih);
                }
            }
        }
        if let ElementKind::Svg(svg) = &element.kind {
            let w_auto = style.size.width.is_auto();
            let h_auto = style.size.height.is_auto();
            if svg.width.is_none() && svg.height.is_none() {
                if let Some((iw, ih)) = svg.intrinsic_size
                    && iw > 0.0
                    && ih > 0.0
                {
                    style.aspect_ratio = Some(iw / ih);
                    if w_auto {
                        style.size.width = if h_auto {
                            Dimension::percent(1.0)
                        } else {
                            Dimension::auto()
                        };
                    }
                    if h_auto {
                        style.size.height = Dimension::auto();
                    }
                }
            } else {
                let fallback_w = svg
                    .width
                    .map(Dimension::length)
                    .or_else(|| svg.intrinsic_size.map(|(w, _)| Dimension::length(w)));
                let fallback_h = svg
                    .height
                    .map(Dimension::length)
                    .or_else(|| svg.intrinsic_size.map(|(_, h)| Dimension::length(h)));
                if w_auto
                    && let Some(w) = fallback_w
                {
                    style.size.width = w;
                }
                if h_auto
                    && let Some(h) = fallback_h
                {
                    style.size.height = h;
                }
            }
        }
        if layout.inline_flow {
            style.display = taffy::prelude::Display::Flex;
            style.flex_direction = taffy::prelude::FlexDirection::Row;
            style.flex_wrap = taffy::prelude::FlexWrap::NoWrap;
            style.align_items = taffy::prelude::AlignItems::START;
        }
        return style;
    }
    match &element.kind {
        ElementKind::Div(_) | ElementKind::Timeline(_) | ElementKind::Canvas(_) => Style {
            display: if layout.is_grid {
                taffy::prelude::Display::Grid
            } else if layout.is_flex {
                taffy::prelude::Display::Flex
            } else {
                taffy::prelude::Display::Block
            },
            grid_template_columns: layout.grid_template_columns.map_or_else(Vec::new, |cols| {
                (0..cols)
                    .map(|_| taffy::style::GridTemplateComponent::Single(flex(1.0_f32)))
                    .collect()
            }),
            grid_template_rows: layout.grid_template_rows.map_or_else(Vec::new, |rows| {
                (0..rows)
                    .map(|_| taffy::style::GridTemplateComponent::Single(flex(1.0_f32)))
                    .collect()
            }),
            grid_auto_flow: layout.grid_auto_flow.map_or_else(
                taffy::style::GridAutoFlow::default,
                |flow| match flow {
                    crate::style::GridAutoFlow::Row => taffy::style::GridAutoFlow::Row,
                    crate::style::GridAutoFlow::Column => taffy::style::GridAutoFlow::Column,
                    crate::style::GridAutoFlow::RowDense => taffy::style::GridAutoFlow::RowDense,
                    crate::style::GridAutoFlow::ColumnDense => {
                        taffy::style::GridAutoFlow::ColumnDense
                    }
                },
            ),
            grid_auto_rows: layout.grid_auto_rows.map_or_else(Vec::new, |auto_rows| {
                use taffy::style::MaxTrackSizingFunction;
                vec![match auto_rows {
                    crate::style::GridAutoRows::Auto => {
                        taffy::geometry::MinMax {
                            min: taffy::style::MinTrackSizingFunction::AUTO,
                            max: MaxTrackSizingFunction::AUTO,
                        }
                    }
                    crate::style::GridAutoRows::Min => taffy::geometry::MinMax {
                        min: taffy::style::MinTrackSizingFunction::AUTO,
                        max: MaxTrackSizingFunction::min_content(),
                    },
                    crate::style::GridAutoRows::Max => taffy::geometry::MinMax {
                        min: taffy::style::MinTrackSizingFunction::AUTO,
                        max: MaxTrackSizingFunction::max_content(),
                    },
                    crate::style::GridAutoRows::Fr => TrackSizingFunction::from_fr(1.0_f32),
                }]
            }),
            justify_items: layout
                .justify_items
                .map_or(taffy::prelude::AlignItems::NORMAL, map_align_items_to_justify_items),
            grid_column: resolve_grid_axis_placement(layout.col_start, layout.col_end),
            grid_row: resolve_grid_axis_placement(layout.row_start, layout.row_end),
            max_size: taffy::geometry::Size {
                width: layout
                    .max_width
                    .map(TaffyLPA::length)
                    .unwrap_or_else(TaffyLPA::auto),
                height: TaffyLPA::auto(),
            },
            min_size: taffy::geometry::Size {
                width: TaffyLPA::auto(),
                height: resolve_min_dimension(layout.min_height),
            },
            size: match layout.position {
                Position::Absolute => taffy::geometry::Size {
                    width: resolve_dimension(layout.width, layout.width_percent, Dimension::auto()),
                    height: resolve_dimension(
                        layout.height,
                        layout.height_percent,
                        Dimension::auto(),
                    ),
                },
                Position::Relative => taffy::geometry::Size {
                    width: resolve_dimension(
                        layout.width,
                        layout.width_percent,
                        if layout.auto_size {
                            Dimension::auto()
                        } else {
                            Dimension::percent(1.0)
                        },
                    ),
                    height: resolve_dimension(
                        layout.height,
                        layout.height_percent,
                        if layout.auto_size {
                            Dimension::auto()
                        } else {
                            Dimension::percent(1.0)
                        },
                    ),
                },
            },
            padding: taffy::geometry::Rect {
                left: taffy::style::LengthPercentage::length(layout.padding_left),
                top: taffy::style::LengthPercentage::length(layout.padding_top),
                right: taffy::style::LengthPercentage::length(layout.padding_right),
                bottom: taffy::style::LengthPercentage::length(layout.padding_bottom),
            },
            flex_direction: map_flex_direction(Some(layout.flex_direction)),
            justify_content: map_justify(layout.justify_content),
            align_items: map_align(layout.align_items),
            gap: taffy::geometry::Size {
                width: taffy::style::LengthPercentage::length(layout.gap_x.unwrap_or(layout.gap)),
                height: taffy::style::LengthPercentage::length(layout.gap_y.unwrap_or(layout.gap)),
            },
            flex_wrap: map_flex_wrap(layout.flex_wrap),
            align_content: layout
                .align_content
                .map_or(TaffyAlignContent::NORMAL, map_align_content),
            ..base_style(element)
        },
        ElementKind::Text(_) => Style {
            size: taffy::geometry::Size {
                width: resolve_dimension(layout.width, layout.width_percent, Dimension::auto()),
                height: resolve_dimension(layout.height, layout.height_percent, Dimension::auto()),
            },
            ..base_style(element)
        },
        ElementKind::Bitmap(bitmap) => {
            let (default_w, default_h) = bitmap
                .attr_size
                .unwrap_or((bitmap.width as f32, bitmap.height as f32));
            Style {
                size: taffy::geometry::Size {
                    width: resolve_dimension(
                        layout.width,
                        layout.width_percent,
                        Dimension::length(default_w),
                    ),
                    height: resolve_dimension(
                        layout.height,
                        layout.height_percent,
                        Dimension::length(default_h),
                    ),
                },
                ..base_style(element)
            }
        }
        ElementKind::Lottie(lottie) => Style {
            size: taffy::geometry::Size {
                width: resolve_dimension(
                    layout.width,
                    layout.width_percent,
                    Dimension::length(lottie.width as f32),
                ),
                height: resolve_dimension(
                    layout.height,
                    layout.height_percent,
                    Dimension::length(lottie.height as f32),
                ),
            },
            ..base_style(element)
        },
        ElementKind::SvgPath(svg) => {
            let default_size = svg
                .intrinsic_size
                .map(|(w, h)| (Dimension::length(w), Dimension::length(h)))
                .unwrap_or((Dimension::auto(), Dimension::auto()));
            Style {
                size: taffy::geometry::Size {
                    width: resolve_dimension(layout.width, layout.width_percent, default_size.0),
                    height: resolve_dimension(layout.height, layout.height_percent, default_size.1),
                },
                ..base_style(element)
            }
        }
        ElementKind::Svg(svg) => {
            let default_size = svg
                .intrinsic_size
                .map(|(w, h)| (Dimension::length(w), Dimension::length(h)))
                .or_else(|| {
                    svg.width
                        .zip(svg.height)
                        .map(|(w, h)| (Dimension::length(w), Dimension::length(h)))
                })
                .unwrap_or((Dimension::auto(), Dimension::auto()));
            Style {
                size: taffy::geometry::Size {
                    width: resolve_dimension(layout.width, layout.width_percent, default_size.0),
                    height: resolve_dimension(layout.height, layout.height_percent, default_size.1),
                },
                ..base_style(element)
            }
        }
    }
}

fn resolve_grid_placement(placement: crate::style::GridPlacement) -> taffy::style::GridPlacement {
    match placement {
        crate::style::GridPlacement::Auto => taffy::style::GridPlacement::Auto,
        crate::style::GridPlacement::Line(index) => {
            taffy::style::GridPlacement::from_line_index(index)
        }
        crate::style::GridPlacement::Span(span_count) => span(span_count),
    }
}

fn resolve_grid_axis_placement(
    start: Option<crate::style::GridPlacement>,
    end: Option<crate::style::GridPlacement>,
) -> taffy::geometry::Line<taffy::style::GridPlacement> {
    match (start, end) {
        (None, None) => taffy::geometry::Line::default(),
        (Some(start), None) => taffy::geometry::Line {
            start: resolve_grid_placement(start),
            end: span(1),
        },
        (None, Some(end)) => taffy::geometry::Line {
            start: span(1),
            end: resolve_grid_placement(end),
        },
        (Some(start), Some(end)) => taffy::geometry::Line {
            start: resolve_grid_placement(start),
            end: resolve_grid_placement(end),
        },
    }
}

fn resolve_abs_axis(
    start: taffy::style::LengthPercentageAuto,
    end: taffy::style::LengthPercentageAuto,
    cb_start: f32,
    cb_len: f32,
    size: f32,
    static_pos: f32,
    (margin_start, margin_end): (f32, f32),
) -> Option<f32> {
    use taffy::style::ExpandedLengthPercentageAuto as E;
    let resolve = |v: taffy::style::LengthPercentageAuto, base: f32| match v.expand() {
        E::Length(px) => Some(px),
        E::Percent(p) => Some(p * base),
        E::Auto => None,
    };
    if let Some(px) = resolve(start, cb_len) {
        return Some(cb_start + px + margin_start);
    }
    if let Some(px) = resolve(end, cb_len) {
        return Some(cb_start + cb_len - px - size - margin_end);
    }
    Some(static_pos + margin_start)
}

#[derive(Clone, Copy)]
struct AbsCtx {
    origin: (f32, f32),
    cb: LayoutRect,
}

struct AbsSizeFix {
    node: taffy::NodeId,
    width: Option<f32>,
    height: Option<f32>,
    recompute: bool,
}

fn abs_border_box_len(
    start: taffy::style::LengthPercentageAuto,
    end: taffy::style::LengthPercentageAuto,
    size: Dimension,
    cb_len: f32,
    (margin_start, margin_end): (f32, f32),
    pb: f32,
    content_box: bool,
) -> Option<f32> {
    use taffy::style::{ExpandedDimension as D, ExpandedLengthPercentageAuto as E};
    let resolve = |v: taffy::style::LengthPercentageAuto| match v.expand() {
        E::Length(px) => Some(px),
        E::Percent(p) => Some(p * cb_len),
        _ => None,
    };
    match size.expand() {
        D::Auto => {
            Some((cb_len - resolve(start)? - resolve(end)? - margin_start - margin_end).max(0.0))
        }
        D::Percent(p) => Some(p * cb_len + if content_box { pb } else { 0.0 }),
        _ => None,
    }
}

fn subtree_has_inline_flow(element: &ElementNode) -> bool {
    element.style.layout.inline_flow
        || element
            .children
            .iter()
            .any(|child| subtree_has_inline_flow(child))
}

fn abs_grid_content_height(
    element: &ElementNode,
    width: f32,
    current_height: f32,
    font_db: &fontdb::Database,
) -> Option<f32> {
    if effective_position(element) != Position::Absolute {
        return None;
    }
    let css = element.style.css_layout.as_ref()?;
    let s = &css.0;
    if s.display != taffy::prelude::Display::Grid && s.display != taffy::prelude::Display::Flex {
        return None;
    }
    if !s.size.height.is_auto() {
        return None;
    }
    let top_auto = s.inset.top.is_auto();
    let bottom_auto = s.inset.bottom.is_auto();
    if top_auto == bottom_auto {
        return None;
    }
    if subtree_has_inline_flow(element) {
        return None;
    }
    let mut tmp = TaffyTree::new();
    let (root_id, _) = build_taffy_subtree(&mut tmp, element, 0, false).ok()?;
    let mut style = tmp.style(root_id).ok()?.clone();
    style.position = taffy::prelude::Position::Relative;
    style.inset = taffy::geometry::Rect::zero();
    style.size.width = taffy::prelude::Dimension::length(width);
    style.size.height = taffy::prelude::Dimension::auto();
    tmp.set_style(root_id, style).ok()?;
    tmp.compute_layout_with_measure(
        root_id,
        taffy::geometry::Size {
            width: AvailableSpace::Definite(width),
            height: AvailableSpace::MaxContent,
        },
        |inputs: taffy::LayoutInput, _node_id, node_context, _style| {
            taffy::LayoutOutput::from_outer_size(measure_node(
                inputs.known_dimensions,
                inputs.available_space,
                node_context,
                font_db,
            ))
        },
    )
    .ok()?;
    let l = tmp.layout(root_id).ok()?;
    let h = l.size.height;
    if (h - current_height).abs() > 0.5 {
        Some(h)
    } else {
        None
    }
}

fn flex_content_width_fix(
    element: &ElementNode,
    taffy: &TaffyTree<TextMeasureContext>,
    node_id: taffy::NodeId,
) -> Option<f32> {
    if element.style.layout.inline_flow {
        return None;
    }
    let style = taffy.style(node_id).ok()?;
    if style.display != taffy::prelude::Display::Flex {
        return None;
    }
    if !matches!(
        style.flex_direction,
        taffy::prelude::FlexDirection::Row | taffy::prelude::FlexDirection::RowReverse
    ) {
        return None;
    }
    if style.flex_wrap != taffy::prelude::FlexWrap::NoWrap {
        return None;
    }
    if style.position != taffy::prelude::Position::Absolute {
        return None;
    }
    if !style.size.width.is_auto() {
        return None;
    }
    if !style.inset.left.is_auto() && !style.inset.right.is_auto() {
        return None;
    }
    if style.overflow.x != taffy::style::Overflow::Visible
        || style.overflow.y != taffy::style::Overflow::Visible
    {
        return None;
    }
    let gap = match style.gap.width.expand() {
        taffy::style::ExpandedLengthPercentage::Length(px) => px,
        _ => return None,
    };
    let unrounded = taffy.unrounded_layout(node_id);
    let inset = unrounded.border.left
        + unrounded.border.right
        + unrounded.padding.left
        + unrounded.padding.right;
    let mut outer_sum = 0.0;
    let mut count = 0usize;
    for child in taffy.children(node_id).ok()?.iter() {
        let child_style = taffy.style(*child).ok()?;
        if child_style.display == taffy::prelude::Display::None
            || child_style.position == taffy::prelude::Position::Absolute
        {
            continue;
        }
        if child_style.flex_grow > 0.0 {
            return None;
        }
        let child_layout = taffy.unrounded_layout(*child);
        outer_sum += child_layout.size.width + child_layout.margin.left + child_layout.margin.right;
        count += 1;
    }
    if count == 0 {
        return None;
    }
    let correct = inset + outer_sum + gap * count.saturating_sub(1) as f32;
    (unrounded.size.width - correct > 0.5).then_some(correct)
}

fn layout_unit(v: f32) -> f32 {
    (v * 64.0).round() / 64.0
}

fn layout_unit_rect(r: taffy::geometry::Rect<f32>) -> taffy::geometry::Rect<f32> {
    taffy::geometry::Rect {
        left: layout_unit(r.left),
        top: layout_unit(r.top),
        right: layout_unit(r.right),
        bottom: layout_unit(r.bottom),
    }
}

fn quantized_layout(l: &taffy::Layout) -> taffy::Layout {
    taffy::Layout {
        location: taffy::geometry::Point {
            x: layout_unit(l.location.x),
            y: layout_unit(l.location.y),
        },
        size: taffy::geometry::Size {
            width: layout_unit(l.size.width),
            height: layout_unit(l.size.height),
        },
        border: layout_unit_rect(l.border),
        padding: layout_unit_rect(l.padding),
        margin: layout_unit_rect(l.margin),
        ..Default::default()
    }
}

#[allow(clippy::too_many_arguments)]
fn build_layout_tree_at(
    element: &ElementNode,
    taffy: &TaffyTree<TextMeasureContext>,
    node_id: taffy::NodeId,
    font_db: &fontdb::Database,
    origin: (f32, f32),
    origin_unrounded: (f32, f32),
    containing_block: LayoutRect,
    parent_content_w: Option<f32>,
    fixes: &mut Vec<AbsSizeFix>,
) -> Result<LayoutNode> {
    let unrounded = taffy.unrounded_layout(node_id);
    let layout = quantized_layout(unrounded);
    let mut children = Vec::new();
    let taffy_children = taffy.children(node_id)?;

    let abs_x = origin_unrounded.0 + unrounded.location.x;
    let abs_y = origin_unrounded.1 + unrounded.location.y;
    let is_media = matches!(element.kind, ElementKind::Bitmap(_));
    let mut rect = if is_media && element.style.visual.css_filter.is_empty() {
        LayoutRect {
            x: layout_unit(abs_x) - origin.0,
            y: layout_unit(abs_y) - origin.1,
            width: layout_unit(unrounded.size.width),
            height: layout_unit(unrounded.size.height),
        }
    } else {
        let rounded = taffy.layout(node_id)?;
        LayoutRect {
            x: rounded.location.x,
            y: rounded.location.y,
            width: rounded.size.width,
            height: layout.size.height,
        }
    };

    if let Some(h) = abs_grid_content_height(element, rect.width, rect.height, font_db) {
        fixes.push(AbsSizeFix {
            node: node_id,
            width: None,
            height: Some(h),
            recompute: false,
        });
    }

    let positioned =
        element.style.layout.positioned || effective_position(element) != Position::Relative;
    let padding_box = LayoutRect {
        x: origin.0 + rect.x + layout.border.left + layout.padding.left,
        y: origin.1 + rect.y + layout.border.top + layout.padding.top,
        width: (rect.width
            - layout.border.left
            - layout.border.right
            - layout.padding.left
            - layout.padding.right)
            .max(0.0),
        height: (rect.height
            - layout.border.top
            - layout.border.bottom
            - layout.padding.top
            - layout.padding.bottom)
            .max(0.0),
    };
    let child_ctx = AbsCtx {
        origin: (origin.0 + rect.x, origin.1 + rect.y),
        cb: if positioned {
            padding_box
        } else {
            containing_block
        },
    };

    let mut inline_margins: Vec<taffy::geometry::Rect<f32>> = Vec::new();
    for ((_, element_child), taffy_child) in
        ordered_children(element).into_iter().zip(taffy_children)
    {
        let margin = taffy.layout(taffy_child)?.margin;
        inline_margins.push(margin);
        let mut child = build_layout_tree_at(
            element_child,
            taffy,
            taffy_child,
            font_db,
            child_ctx.origin,
            (abs_x, abs_y),
            child_ctx.cb,
            Some(padding_box.width),
            fixes,
        )?;
        if !positioned
            && effective_position(element_child) == Position::Absolute
            && let Some(css) = element_child.style.css_layout.as_ref()
        {
            let child_layout = taffy.layout(taffy_child)?;
            let content_box = css.0.box_sizing == taffy::style::BoxSizing::ContentBox;
            let pb_x = child_layout.padding.left
                + child_layout.padding.right
                + child_layout.border.left
                + child_layout.border.right;
            let pb_y = child_layout.padding.top
                + child_layout.padding.bottom
                + child_layout.border.top
                + child_layout.border.bottom;
            let want = |bb: Option<f32>, current: f32, pb: f32| {
                bb.filter(|bb| (bb - current).abs() > 0.5)
                    .map(|bb| if content_box { (bb - pb).max(0.0) } else { bb })
            };
            let width = want(
                abs_border_box_len(
                    css.0.inset.left,
                    css.0.inset.right,
                    css.0.size.width,
                    child_ctx.cb.width,
                    (margin.left, margin.right),
                    pb_x,
                    content_box,
                ),
                child.rect.width,
                pb_x,
            );
            let height = want(
                abs_border_box_len(
                    css.0.inset.top,
                    css.0.inset.bottom,
                    css.0.size.height,
                    child_ctx.cb.height,
                    (margin.top, margin.bottom),
                    pb_y,
                    content_box,
                ),
                child.rect.height,
                pb_y,
            );
            if width.is_some() || height.is_some() {
                if crate::env::is("OC_LAYOUT_DEBUG", "2") {
                    eprintln!(
                        "[fix] abs-static id={} width={:?} height={:?} cur={:?}",
                        element_child.style.id,
                        width,
                        height,
                        (child.rect.width, child.rect.height)
                    );
                }
                fixes.push(AbsSizeFix {
                    node: taffy_child,
                    width,
                    height,
                    recompute: false,
                });
            }
            if let Some(x) = resolve_abs_axis(
                css.0.inset.left,
                css.0.inset.right,
                child_ctx.cb.x,
                child_ctx.cb.width,
                child.rect.width,
                child_ctx.origin.0 + layout.border.left + layout.padding.left,
                (margin.left, margin.right),
            ) {
                child.rect.x = x - child_ctx.origin.0;
            }
            if let Some(y) = resolve_abs_axis(
                css.0.inset.top,
                css.0.inset.bottom,
                child_ctx.cb.y,
                child_ctx.cb.height,
                child.rect.height,
                child_ctx.origin.1 + layout.border.top + layout.padding.top,
                (margin.top, margin.bottom),
            ) {
                child.rect.y = y - child_ctx.origin.1;
            }
        }
        let child_calc = &element_child.style.layout;
        if child_calc.calc_width_px.is_some() || child_calc.calc_height_px.is_some() {
            if let Ok(child_style) = taffy.style(taffy_child)
                && child_style.display != taffy::prelude::Display::None
            {
                let w_pending = child_calc.calc_width_px.is_some()
                    && matches!(
                        child_style.size.width.expand(),
                        taffy::style::ExpandedDimension::Percent(_)
                    );
                let h_pending = child_calc.calc_height_px.is_some()
                    && matches!(
                        child_style.size.height.expand(),
                        taffy::style::ExpandedDimension::Percent(_)
                    );
                if w_pending || h_pending {
                    let cu = taffy.unrounded_layout(taffy_child);
                    let content_box = element_child.style.css_layout.as_ref().map_or(
                        true,
                        |css| css.0.box_sizing == taffy::style::BoxSizing::ContentBox,
                    );
                    let to_style = |bb: f32, pb: f32| {
                        if content_box {
                            (bb - pb).max(0.0)
                        } else {
                            bb
                        }
                    };
                    let pb_x =
                        cu.padding.left + cu.padding.right + cu.border.left + cu.border.right;
                    let pb_y =
                        cu.padding.top + cu.padding.bottom + cu.border.top + cu.border.bottom;
                    let width = match w_pending {
                        true => child_calc.calc_width_px.map(|d| to_style(cu.size.width, pb_x) + d),
                        false => None,
                    };
                    let height = match h_pending {
                        true => {
                            child_calc.calc_height_px.map(|d| to_style(cu.size.height, pb_y) + d)
                        }
                        false => None,
                    };
                    fixes.push(AbsSizeFix {
                        node: taffy_child,
                        width,
                        height,
                        recompute: true,
                    });
                }
            }
        }
        if element.style.layout.is_flex
            && effective_position(element_child) != Position::Absolute
            && matches!(element_child.kind, ElementKind::Text(_))
            && has_text_box_edges(element_child)
            && taffy
                .style(taffy_child)
                .is_ok_and(|s| {
                    s.size.width.is_auto()
                        && s.size.height.is_auto()
                        && s.flex_grow == 0.0
                })
        {
            fixes.push(AbsSizeFix {
                node: taffy_child,
                width: Some(child.rect.width),
                height: Some(child.rect.height),
                recompute: false,
            });
        }
        children.push(child);
    }

    if let Some(width) = flex_content_width_fix(element, taffy, node_id) {
        fixes.push(AbsSizeFix {
            node: node_id,
            width: Some(width),
            height: None,
            recompute: true,
        });
    }

    let mut node_baseline = None;
    if element.style.layout.inline_flow && !children.is_empty() {
        node_baseline = inline_formatting_pass(
            element,
            &layout,
            unrounded_content_width(taffy.unrounded_layout(node_id)),
            node_id,
            &mut rect,
            &mut children,
            &inline_margins,
            font_db,
            fixes,
            containing_block,
            parent_content_w,
            child_ctx.origin,
            (abs_x, abs_y),
        );
    }

    let wrap_width = matches!(element.kind, ElementKind::Text(_))
        .then(|| taffy.unrounded_layout(node_id).size.width);
    let output_fingerprint = layout_output_fingerprint(rect, &children, None, wrap_width);

    Ok(LayoutNode {
        id: element.style.id.clone(),
        rect,
        output_fingerprint,
        children,
        inline_fragments: None,
        baseline: node_baseline,
        wrap_width,
    })
}

fn unrounded_content_width(layout: &taffy::Layout) -> f32 {
    (layout.size.width
        - layout.border.left
        - layout.border.right
        - layout.padding.left
        - layout.padding.right)
        .max(0.0)
}

#[allow(clippy::too_many_arguments)]
fn inline_formatting_pass(
    element: &ElementNode,
    layout: &taffy::Layout,
    content_w: f32,
    node_id: taffy::NodeId,
    rect: &mut LayoutRect,
    children: &mut [LayoutNode],
    margins: &[taffy::geometry::Rect<f32>],
    font_db: &fontdb::Database,
    fixes: &mut Vec<AbsSizeFix>,
    containing_block: LayoutRect,
    parent_content_w: Option<f32>,
    origin: (f32, f32),
    origin_unrounded: (f32, f32),
) -> Option<f32> {
    use inline::{InlineItem, Placement};

    let left = layout.border.left + layout.padding.left;
    let top = layout.border.top + layout.padding.top;
    let right = layout.padding.right + layout.border.right;
    let bottom = layout.padding.bottom + layout.border.bottom;
    let ordered: Vec<&ElementNode> = ordered_children(element)
        .into_iter()
        .map(|(_, child)| child)
        .collect();

    let runs_disabled = effective_position(element) == Position::Absolute;
    let child_inline_runs: Vec<Option<Vec<(String, &ComputedTextStyle)>>> = ordered
        .iter()
        .map(|child_el| {
            if matches!(child_el.kind, ElementKind::Text(_)) {
                None
            } else if runs_disabled {
                transparent_inline_text(child_el).map(|text| vec![(text, &child_el.style.text)])
            } else {
                let mut runs = Vec::new();
                if transparent_inline_runs(child_el, &mut runs).is_some() && !runs.is_empty() {
                    Some(runs)
                } else {
                    None
                }
            }
        })
        .collect();
    let mut items: Vec<InlineItem<'_>> = Vec::with_capacity(children.len());
    let mut item_child: Vec<usize> = Vec::with_capacity(children.len());
    for (index, ((child, child_el), margin)) in
        children.iter().zip(&ordered).zip(margins).enumerate()
    {
        if effective_position(child_el) == Position::Absolute {
            items.push(InlineItem::Skip);
            item_child.push(index);
            continue;
        }
        if child_el
            .style
            .css_layout
            .as_ref()
            .is_some_and(|css| css.0.display == taffy::prelude::Display::None)
        {
            items.push(InlineItem::Skip);
            item_child.push(index);
            continue;
        }
        if (element.style.layout.is_flex || element.style.layout.is_grid)
            && matches!(&child_el.kind, ElementKind::Text(t) if t.text.trim().is_empty())
        {
            items.push(InlineItem::Skip);
            item_child.push(index);
            continue;
        }
        if let Some(runs) = &child_inline_runs[index] {
            for (text, style) in runs {
                items.push(InlineItem::Text {
                    text,
                    style,
                    nowrap: style.no_wrap,
                });
                item_child.push(index);
            }
            continue;
        }
        match &child_el.kind {
            ElementKind::Text(text)
                if !child_el.style.layout.inline_atomic && !has_inline_box_edges(child_el) =>
            {
                items.push(InlineItem::Text {
                    text: &text.text,
                    style: &text.text_style,
                    nowrap: text.text_style.no_wrap,
                });
            }
            _ => {
                let baseline =
                    atomic_baseline(child_el, child, font_db).unwrap_or(child.rect.height);
                let (pad_l, pad_r) = inline_text_box_pad(child_el);
                items.push(InlineItem::Atomic {
                    width: margin.left + child.rect.width + pad_l + pad_r + margin.right,
                    height: margin.top + child.rect.height + margin.bottom,
                    baseline: margin.top + baseline,
                    align: child_el.style.layout.vertical_align,
                });
            }
        }
        item_child.push(index);
    }
    if items.iter().all(|item| matches!(item, InlineItem::Skip)) {
        return None;
    }

    let text = &element.style.text;
    let nowrap_container = text.no_wrap || element.style.layout.truncate;
    let mut wrap_width = if nowrap_container {
        f32::INFINITY
    } else {
        content_w
    };
    let mut align_width = content_w;

    let css = element.style.css_layout.as_ref();
    let content_box =
        css.is_some_and(|css| css.0.box_sizing == taffy::style::BoxSizing::ContentBox);
    let mut width_fix = None;
    let element_runs = child_inline_runs.iter().any(Option::is_some);
    if !nowrap_container
        && (element_runs || element.style.layout.inline_flow)
        && effective_position(element) != Position::Absolute
        && element.style.layout.width.is_none()
        && element.style.layout.width_percent.is_none()
        && element
            .style
            .css_layout
            .as_ref()
            .is_none_or(|css| !matches!(css.0.max_size.width.expand(), taffy::style::ExpandedLengthPercentageAuto::Percent(_)))
    {
        let inline_atomic_el =
            element.style.layout.inline_level || element.style.layout.inline_atomic;
        let avail = if inline_atomic_el {
            Some(containing_block.width - layout.margin.left - layout.margin.right)
        } else {
            parent_content_w.map(|pw| pw - layout.margin.left - layout.margin.right)
        };
        let stretched = !inline_atomic_el && parent_content_w.is_some_and(|pw| {
            (rect.width + layout.margin.left + layout.margin.right - pw).abs() <= 0.5
        });
        if let Some(avail) = avail.filter(|_| !stretched) {
            let w = inline::max_line_width(&items, font_db);
            let mut cap = (avail - left - right).max(0.0);
            if let Some(max_px) = element.style.layout.max_width.or_else(|| {
                element.style.css_layout.as_ref().and_then(|css| match css.0.max_size.width.expand() {
                    taffy::style::ExpandedLengthPercentageAuto::Length(px) => Some(px),
                    _ => None,
                })
            }) {
                cap = cap
                    .min((max_px - if content_box { 0.0 } else { left + right }).max(0.0));
            }
            let used = w.min(cap);
            let fits = w <= cap;
            if fits && (element.style.layout.inline_flow || element_runs) {
                wrap_width = f32::INFINITY;
                align_width = used;
            }
            let shrink_allowed =
                element.style.layout.inline_flow || used > content_w + 0.5;
            if shrink_allowed && (used - content_w).abs() > 0.5 {
                if !fits {
                    wrap_width = used;
                    align_width = used;
                }
                width_fix = Some(if content_box {
                    used.max(0.0)
                } else {
                    (used + left + right).max(0.0)
                });
            }
        }
    }
    if !nowrap_container
        && effective_position(element) == Position::Absolute
        && !css_definite_size(element).0
        && css.is_some_and(|css| {
            !css.0.inset.left.is_auto() && css.0.inset.right.is_auto() && css.0.size.width.is_auto()
        })
    {
        let left_px = match css.expect("checked above").0.inset.left.expand() {
            taffy::style::ExpandedLengthPercentageAuto::Length(px) => Some(px),
            taffy::style::ExpandedLengthPercentageAuto::Percent(p) => {
                Some(p * containing_block.width)
            }
            _ => None,
        };
        if let Some(left_px) = left_px {
            let avail =
                (containing_block.width - left_px - layout.margin.left - layout.margin.right)
                    .max(0.0);
            let mut min_c = 0.0f32;
            let mut max_c = 0.0f32;
            for (item, &child_index) in items.iter().zip(&item_child) {
                let child_el = ordered[child_index];
                if effective_position(child_el) == Position::Absolute {
                    continue;
                }
                match item {
                    InlineItem::Atomic { width, .. } => {
                        min_c = min_c.max(*width);
                        max_c += *width;
                    }
                    InlineItem::Text {
                        text,
                        style,
                        nowrap,
                    } => {
                        let w = crate::text::measure_line_at(
                            text.as_ptr() as usize,
                            0,
                            text.len(),
                            text,
                            style,
                            font_db,
                        )
                        .width;
                        if *nowrap {
                            min_c = min_c.max(w);
                        } else {
                            min_c = min_c.max(text_min_content_width(text, style, font_db));
                        }
                        max_c += w;
                    }
                    InlineItem::Skip => {}
                }
            }
            let used = min_c.max(avail).min(max_c);
            if (used - content_w).abs() > 0.5 {
                wrap_width = used;
                align_width = used;
                width_fix = Some(if content_box {
                    used.max(0.0)
                } else {
                    (used + left + right).max(0.0)
                });
            }
        }
    }

    let atomic_pad_h: f32 = ordered
        .iter()
        .map(|child_el| {
            let (pad_l, pad_r) = inline_text_box_pad(child_el);
            pad_l + pad_r
        })
        .sum();
    if atomic_pad_h > 0.5 && width_fix.is_none() {
        let element_layout = &element.style.layout;
        let used = used_inline_width(&items, &ordered, &item_child, font_db);
        if element_layout.width.is_none()
            && element_layout.width_percent.is_none()
            && element_layout.max_width.is_none()
            && !css_definite_size(element).0
            && (content_w - (used - atomic_pad_h)).abs() <= 0.5
            && (used - content_w).abs() > 0.5
        {
            align_width = used;
            width_fix = Some(if content_box {
                used.max(0.0)
            } else {
                (used + left + right).max(0.0)
            });
        }
    }

    if crate::env::is("OC_LAYOUT_DEBUG", "3") {
        let desc: Vec<String> = items
            .iter()
            .zip(&ordered)
            .map(|(item, el)| match item {
                inline::InlineItem::Text { text, nowrap, .. } => {
                    format!("T(nowrap={nowrap})[{:?}..]", &text[..text.len().min(24)])
                }
                inline::InlineItem::Atomic { width, height, .. } => {
                    format!("A({width}x{height}) id={}", el.style.id)
                }
                _ => "S".into(),
            })
            .collect();
        eprintln!(
            "[ifc] id={} el_nowrap={} wrap_w={wrap_width} content_w={content_w} items=[{}]",
            element.style.id,
            text.no_wrap,
            desc.join(" | ")
        );
    }
    let ifc = inline::layout_inline(
        &items,
        wrap_width,
        align_width,
        text,
        text.text_align,
        font_db,
    );
    let mut merged_inline_child: Vec<bool> = vec![false; children.len()];
    for (placement_index, placement) in ifc.placements.iter().enumerate() {
        let child_index = item_child[placement_index];
        let child = &mut children[child_index];
        let margin = &margins[child_index];
        let child_el = ordered[child_index];
        match placement {
            Placement::Atomic { x, y } => {
                child.rect.x = left + x + margin.left;
                child.rect.y = top + y + margin.top;
                let (pad_l, pad_r) = inline_text_box_pad(child_el);
                child.rect.width += pad_l + pad_r;
                if matches!(child_el.kind, ElementKind::Bitmap(_))
                    && child_el.style.visual.css_filter.is_empty()
                {
                    child.rect.x = layout_unit(origin_unrounded.0 + child.rect.x) - origin.0;
                    child.rect.y = layout_unit(origin_unrounded.1 + child.rect.y) - origin.1;
                }
            }
            Placement::Text(frags) if !frags.is_empty() => {
                let x0 = frags.iter().map(|f| f.x).fold(f32::INFINITY, f32::min);
                let y0 = frags.iter().map(|f| f.y).fold(f32::INFINITY, f32::min);
                let x1 = frags
                    .iter()
                    .map(|f| f.x + f.width)
                    .fold(f32::NEG_INFINITY, f32::max);
                let y1 = frags
                    .iter()
                    .map(|f| f.y + f.height)
                    .fold(f32::NEG_INFINITY, f32::max);
                let last = frags.last().expect("non-empty fragments");
                if merged_inline_child[child_index] {
                    let ox = child.rect.x - left;
                    let oy = child.rect.y - top;
                    let right = (left + x1).max(child.rect.x + child.rect.width);
                    let bottom = (top + y1).max(child.rect.y + child.rect.height);
                    child.rect.x = (left + x0).min(child.rect.x);
                    child.rect.y = (top + y0).min(child.rect.y);
                    child.rect.width = right - child.rect.x;
                    child.rect.height = bottom - child.rect.y;
                    if let Some(existing) = child.inline_fragments.clone() {
                        let mut all: Vec<TextFragment> = existing.to_vec();
                        for f in frags {
                            all.push(TextFragment {
                                start: f.range.start,
                                end: f.range.end,
                                rect: LayoutRect {
                                    x: f.x - ox,
                                    y: f.y - oy,
                                    width: f.width,
                                    height: f.height,
                                },
                            });
                        }
                        child.inline_fragments = Some(std::sync::Arc::from(all));
                    }
                } else {
                    merged_inline_child[child_index] = true;
                    child.rect = LayoutRect {
                        x: left + x0,
                        y: top + y0,
                        width: x1 - x0,
                        height: y1 - y0,
                    };
                    child.inline_fragments = Some(
                        frags
                            .iter()
                            .map(|f| TextFragment {
                                start: f.range.start,
                                end: f.range.end,
                                rect: LayoutRect {
                                    x: f.x - x0,
                                    y: f.y - y0,
                                    width: f.width,
                                    height: f.height,
                                },
                            })
                            .collect(),
                    );
                }
                child.baseline = Some(last.y - y0 + last.baseline);
            }
            _ => continue,
        }
        child.output_fingerprint = layout_output_fingerprint(
            child.rect,
            &child.children,
            child.inline_fragments.as_deref(),
            child.wrap_width,
        );
    }

    for (child_index, child_el) in ordered.iter().enumerate() {
        if !matches!(child_el.kind, ElementKind::Div(_)) || child_el.children.len() != 1 {
            continue;
        }
        if !matches!(&child_el.children[0].kind, ElementKind::Text(_)) {
            continue;
        }
        let Some(frags) = children[child_index].inline_fragments.clone() else {
            continue;
        };
        children[child_index].children[0].inline_fragments = Some(frags.clone());
        children[child_index].children[0].output_fingerprint = layout_output_fingerprint(
            children[child_index].children[0].rect,
            &children[child_index].children[0].children,
            Some(frags.as_ref()),
            children[child_index].children[0].wrap_width,
        );
    }

    let layout_style = &element.style.layout;
    let (_, css_height) = css_definite_size(element);
    let inset_stretched = effective_position(element) == Position::Absolute
        && css.is_some_and(|css| !css.0.inset.top.is_auto() && !css.0.inset.bottom.is_auto());
    if !inset_stretched
        && layout_style.height.is_none()
        && layout_style.height_percent.is_none()
        && !css_height
    {
        let height = top + ifc.height + bottom;
        let height_diff = (height - rect.height).abs();
        if height_diff > 0.5 || width_fix.is_some() {
            if height_diff > 0.5 {
                rect.height = height;
            }
            let size = if content_box {
                (height - top - bottom).max(0.0)
            } else {
                height
            };
            if crate::env::is("OC_LAYOUT_DEBUG", "2") {
                eprintln!(
                    "[fix] inline-height id={} width={width_fix:?} h_bb={height} rect_h={} d={height_diff} size={size} padb=({top},{bottom})",
                    element.style.id, rect.height,
                );
            }
            fixes.push(AbsSizeFix {
                node: node_id,
                width: width_fix,
                height: Some(size),
                recompute: false,
            });
        }
    } else if let Some(width) = width_fix {
        if crate::env::is("OC_LAYOUT_DEBUG", "2") {
            eprintln!("[fix] inline-width id={} width={width:?}", element.style.id);
        }
        fixes.push(AbsSizeFix {
            node: node_id,
            width: Some(width),
            height: None,
            recompute: false,
        });
    }
    Some(top + ifc.last_baseline)
}

fn used_inline_width(
    items: &[inline::InlineItem<'_>],
    ordered: &[&ElementNode],
    item_child: &[usize],
    font_db: &fontdb::Database,
) -> f32 {
    let mut used = 0.0;
    for (item, &child_index) in items.iter().zip(item_child) {
        let child_el = ordered[child_index];
        if effective_position(child_el) == Position::Absolute {
            continue;
        }
        match item {
            inline::InlineItem::Atomic { width, .. } => used += *width,
            inline::InlineItem::Text { text, style, .. } => {
                used += crate::text::measure_line_at(
                    text.as_ptr() as usize,
                    0,
                    text.len(),
                    text,
                    style,
                    font_db,
                )
                .width;
            }
            inline::InlineItem::Skip => {}
        }
    }
    used
}

fn inline_text_box_pad(element: &ElementNode) -> (f32, f32) {
    match &element.kind {
        ElementKind::Text(_)
            if !element.style.layout.inline_atomic && has_inline_box_edges(element) =>
        {
            (element.style.layout.padding_left, element.style.layout.padding_right)
        }
        _ => (0.0, 0.0),
    }
}

fn has_text_box_edges(element: &ElementNode) -> bool {
    let zero = taffy::style::LengthPercentage::length(0.0);
    element.style.css_layout.as_ref().is_some_and(|css| {
        css.0.padding.left != zero
            || css.0.padding.right != zero
            || css.0.padding.top != zero
            || css.0.padding.bottom != zero
            || css.0.border.left != zero
            || css.0.border.right != zero
            || css.0.border.top != zero
            || css.0.border.bottom != zero
    })
}

fn transparent_inline_text(element: &ElementNode) -> Option<String> {
    if !element.style.layout.inline_level
        || element.style.layout.inline_atomic
        || has_inline_box_edges(element)
    {
        return None;
    }
    let mut out = String::new();
    let baseline = &element.style.text;
    collect_transparent_inline_text(element, baseline, &mut out)?;
    (!out.is_empty()).then_some(out)
}

fn inline_text_style_key(style: &ComputedTextStyle) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    style.font_family.hash(&mut hasher);
    style.font_stack.hash(&mut hasher);
    style.font_weight.hash(&mut hasher);
    style.font_style.hash(&mut hasher);
    style.letter_spacing.to_bits().hash(&mut hasher);
    style.text_transform.hash(&mut hasher);
    style.text_px.to_bits().hash(&mut hasher);
    style.color.hash(&mut hasher);
    hasher.finish()
}

fn collect_transparent_inline_text(
    element: &ElementNode,
    baseline: &ComputedTextStyle,
    out: &mut String,
) -> Option<()> {
    let baseline_key = inline_text_style_key(baseline);
    for child in element.children.iter() {
        if effective_position(child) == Position::Absolute {
            continue;
        }
        match &child.kind {
            ElementKind::Text(text) => {
                if inline_text_style_key(&text.text_style) != baseline_key {
                    return None;
                }
                out.push_str(&text.text);
            }
            _ => {
                if child.style.layout.inline_level
                    && !child.style.layout.inline_atomic
                    && !has_inline_box_edges(child)
                {
                    collect_transparent_inline_text(child, baseline, out)?;
                } else {
                    return None;
                }
            }
        }
    }
    Some(())
}

fn transparent_inline_runs<'a>(
    element: &'a ElementNode,
    out: &mut Vec<(String, &'a ComputedTextStyle)>,
) -> Option<()> {
    if !element.style.layout.inline_level
        || element.style.layout.inline_atomic
        || has_inline_box_edges(element)
    {
        return None;
    }
    for child in element.children.iter() {
        if effective_position(child) == Position::Absolute {
            continue;
        }
        match &child.kind {
            ElementKind::Text(text) => out.push((text.text.clone(), &text.text_style)),
            _ => {
                if child.style.layout.inline_level
                    && !child.style.layout.inline_atomic
                    && !has_inline_box_edges(child)
                {
                    transparent_inline_runs(child, out)?;
                } else {
                    return None;
                }
            }
        }
    }
    Some(())
}

fn has_inline_box_edges(element: &ElementNode) -> bool {
    let zero = taffy::style::LengthPercentage::length(0.0);
    let zero_auto = taffy::style::LengthPercentageAuto::length(0.0);
    element.style.css_layout.as_ref().is_some_and(|css| {
        css.0.padding.left != zero
            || css.0.padding.right != zero
            || css.0.border.left != zero
            || css.0.border.right != zero
            || css.0.margin.left != zero_auto
            || css.0.margin.right != zero_auto
    })
}

fn atomic_baseline(
    element: &ElementNode,
    node: &LayoutNode,
    font_db: &fontdb::Database,
) -> Option<f32> {
    if element.style.visual.clip_contents {
        return None;
    }
    if let Some(baseline) = node.baseline {
        return Some(baseline);
    }
    match &element.kind {
        ElementKind::Text(text) => {
            let m = crate::text::measure_line_at(
                text.text.as_ptr() as usize,
                0,
                text.text.len(),
                &text.text,
                &text.text_style,
                font_db,
            );
            let lines = (node.rect.height / m.line_height).floor().max(1.0);
            Some((lines - 1.0) * m.line_height + m.baseline)
        }
        ElementKind::Div(_) => {
            let flex = element
                .style
                .css_layout
                .as_ref()
                .is_some_and(|css| css.0.display == taffy::prelude::Display::Flex);
            let in_flow: Vec<(&ElementNode, &LayoutNode)> = ordered_children(element)
                .into_iter()
                .map(|(_, child)| child)
                .zip(&node.children)
                .filter(|(child, _)| effective_position(child) != Position::Absolute)
                .collect();
            let pick = |&(child, child_node): &(&ElementNode, &LayoutNode)| {
                atomic_baseline(child, child_node, font_db).map(|b| child_node.rect.y + b)
            };
            if flex {
                in_flow.iter().find_map(pick)
            } else {
                in_flow.iter().rev().find_map(pick)
            }
        }
        _ => None,
    }
}

fn layout_output_fingerprint(
    rect: LayoutRect,
    children: &[LayoutNode],
    fragments: Option<&[TextFragment]>,
    wrap_width: Option<f32>,
) -> LayoutOutputFingerprint {
    let mut record_size_hasher = ahash::AHasher::default();
    F32Bits(rect.width).hash(&mut record_size_hasher);
    F32Bits(rect.height).hash(&mut record_size_hasher);
    let record_size = record_size_hasher.finish();

    let mut local_hasher = ahash::AHasher::default();
    F32Bits(rect.x).hash(&mut local_hasher);
    F32Bits(rect.y).hash(&mut local_hasher);
    F32Bits(rect.width).hash(&mut local_hasher);
    F32Bits(rect.height).hash(&mut local_hasher);
    if let Some(fragments) = fragments {
        for f in fragments {
            f.start.hash(&mut local_hasher);
            f.end.hash(&mut local_hasher);
            F32Bits(f.rect.x).hash(&mut local_hasher);
            F32Bits(f.rect.y).hash(&mut local_hasher);
            F32Bits(f.rect.width).hash(&mut local_hasher);
            F32Bits(f.rect.height).hash(&mut local_hasher);
        }
    }
    wrap_width.map(F32Bits).hash(&mut local_hasher);
    let local = local_hasher.finish();

    let mut subtree_hasher = ahash::AHasher::default();
    local.hash(&mut subtree_hasher);
    children.len().hash(&mut subtree_hasher);
    for child in children {
        child.output_fingerprint.subtree.hash(&mut subtree_hasher);
    }

    LayoutOutputFingerprint {
        local,
        subtree: subtree_hasher.finish(),
        record_size,
    }
}

#[derive(Clone, Copy)]
struct F32Bits(f32);

impl Hash for F32Bits {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.to_bits().hash(state);
    }
}

fn base_border(element: &ElementNode) -> taffy::geometry::Rect<taffy::style::LengthPercentage> {
    let visual = &element.style.visual;
    let uniform_border = visual.border_width.unwrap_or(0.0);
    let border_top = visual.border_top_width.unwrap_or(uniform_border);
    let border_right = visual.border_right_width.unwrap_or(uniform_border);
    let border_bottom = visual.border_bottom_width.unwrap_or(uniform_border);
    let border_left = visual.border_left_width.unwrap_or(uniform_border);
    taffy::geometry::Rect {
        left: taffy::style::LengthPercentage::length(border_left),
        top: taffy::style::LengthPercentage::length(border_top),
        right: taffy::style::LengthPercentage::length(border_right),
        bottom: taffy::style::LengthPercentage::length(border_bottom),
    }
}

fn base_style(element: &ElementNode) -> Style {
    let layout = &element.style.layout;
    let border = base_border(element);
    let inset = if layout.positioned {
        taffy::geometry::Rect {
            left: resolve_length_percentage_auto(layout.inset_left),
            top: resolve_length_percentage_auto(layout.inset_top),
            right: resolve_length_percentage_auto(layout.inset_right),
            bottom: resolve_length_percentage_auto(layout.inset_bottom),
        }
    } else {
        taffy::geometry::Rect::zero()
    };
    let mut style = Style {
        position: map_position(layout.position),
        inset,
        margin: taffy::geometry::Rect {
            left: resolve_length_percentage_auto(Some(layout.margin_left)),
            top: resolve_length_percentage_auto(Some(layout.margin_top)),
            right: resolve_length_percentage_auto(Some(layout.margin_right)),
            bottom: resolve_length_percentage_auto(Some(layout.margin_bottom)),
        },
        flex_basis: layout
            .flex_basis
            .map(resolve_dimension_value)
            .unwrap_or(Dimension::auto()),
        min_size: taffy::geometry::Size {
            width: resolve_min_dimension(layout.min_width),
            height: resolve_min_dimension(layout.min_height),
        },
        flex_grow: layout.flex_grow,
        align_self: layout.align_self.map(map_align),
        justify_self: layout.justify_self.map(map_align_items_to_justify_self),
        aspect_ratio: layout.aspect_ratio,
        border,
        box_sizing: taffy::style::BoxSizing::ContentBox,
        ..Default::default()
    };
    if let Some(flex_shrink) = layout.flex_shrink {
        style.flex_shrink = flex_shrink;
    }
    style
}

fn resolve_min_dimension(value: Option<LengthPercentageAuto>) -> TaffyLPA {
    match value.unwrap_or(LengthPercentageAuto::Auto) {
        LengthPercentageAuto::Auto => TaffyLPA::auto(),
        LengthPercentageAuto::Length(px) => TaffyLPA::length(px),
        LengthPercentageAuto::Percent(pct) => {
            let resolved = if pct < 0.0 { 1.0 } else { pct };
            TaffyLPA::percent(resolved)
        }
    }
}

fn resolve_length_percentage_auto(
    value: Option<LengthPercentageAuto>,
) -> taffy::style::LengthPercentageAuto {
    match value.unwrap_or(LengthPercentageAuto::Auto) {
        LengthPercentageAuto::Auto => taffy::style::LengthPercentageAuto::auto(),
        LengthPercentageAuto::Length(length) => taffy::style::LengthPercentageAuto::length(length),
        LengthPercentageAuto::Percent(percent) => {
            taffy::style::LengthPercentageAuto::percent(percent)
        }
    }
}

fn resolve_dimension_value(value: LengthPercentageAuto) -> Dimension {
    match value {
        LengthPercentageAuto::Auto => Dimension::auto(),
        LengthPercentageAuto::Length(length) => Dimension::length(length),
        LengthPercentageAuto::Percent(percent) => Dimension::percent(percent),
    }
}

fn resolve_dimension(value: Option<f32>, percent: Option<f32>, fallback: Dimension) -> Dimension {
    if let Some(pct) = percent {
        Dimension::percent(pct)
    } else {
        value.map(Dimension::length).unwrap_or(fallback)
    }
}

fn map_flex_direction(value: Option<crate::style::FlexDirection>) -> taffy::prelude::FlexDirection {
    match value {
        None | Some(crate::style::FlexDirection::Row) => taffy::prelude::FlexDirection::Row,
        Some(crate::style::FlexDirection::Col) => taffy::prelude::FlexDirection::Column,
        Some(crate::style::FlexDirection::RowReverse) => taffy::prelude::FlexDirection::RowReverse,
        Some(crate::style::FlexDirection::ColReverse) => {
            taffy::prelude::FlexDirection::ColumnReverse
        }
    }
}

fn map_flex_wrap(value: crate::style::FlexWrap) -> taffy::prelude::FlexWrap {
    match value {
        crate::style::FlexWrap::NoWrap => taffy::prelude::FlexWrap::NoWrap,
        crate::style::FlexWrap::Wrap => taffy::prelude::FlexWrap::Wrap,
        crate::style::FlexWrap::WrapReverse => taffy::prelude::FlexWrap::WrapReverse,
    }
}

fn map_position(value: Position) -> taffy::style::Position {
    match value {
        Position::Relative => taffy::style::Position::Relative,
        Position::Absolute => taffy::style::Position::Absolute,
    }
}

fn map_justify(value: JustifyContent) -> TaffyJustifyContent {
    match value {
        JustifyContent::Start => TaffyJustifyContent::FLEX_START,
        JustifyContent::Center => TaffyJustifyContent::CENTER,
        JustifyContent::End => TaffyJustifyContent::FLEX_END,
        JustifyContent::Between => TaffyJustifyContent::SPACE_BETWEEN,
        JustifyContent::Around => TaffyJustifyContent::SPACE_AROUND,
        JustifyContent::Evenly => TaffyJustifyContent::SPACE_EVENLY,
        JustifyContent::Stretch => TaffyJustifyContent::STRETCH,
    }
}

fn map_align(value: AlignItems) -> taffy::prelude::AlignItems {
    match value {
        AlignItems::Start => taffy::prelude::AlignItems::FLEX_START,
        AlignItems::Center => taffy::prelude::AlignItems::CENTER,
        AlignItems::End => taffy::prelude::AlignItems::FLEX_END,
        AlignItems::Baseline => taffy::prelude::AlignItems::BASELINE,
        AlignItems::Stretch => taffy::prelude::AlignItems::STRETCH,
    }
}

fn map_align_items_to_justify_items(value: AlignItems) -> taffy::prelude::AlignItems {
    map_align(value)
}

fn map_align_items_to_justify_self(value: AlignItems) -> taffy::prelude::AlignItems {
    map_align(value)
}

fn map_align_content(value: JustifyContent) -> TaffyAlignContent {
    match value {
        JustifyContent::Start => TaffyAlignContent::FLEX_START,
        JustifyContent::Center => TaffyAlignContent::CENTER,
        JustifyContent::End => TaffyAlignContent::FLEX_END,
        JustifyContent::Between => TaffyAlignContent::SPACE_BETWEEN,
        JustifyContent::Around => TaffyAlignContent::SPACE_AROUND,
        JustifyContent::Evenly => TaffyAlignContent::SPACE_EVENLY,
        JustifyContent::Stretch => TaffyAlignContent::STRETCH,
    }
}
