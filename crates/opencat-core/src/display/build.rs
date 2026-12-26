use std::collections::HashMap;

use anyhow::{Result, anyhow};

use crate::{
    analyze::fingerprint::display_recorded_subtree_fingerprint,
    canvas::paint::ImageFilterSpec,
    display::{
        list::{
            BitmapDisplayItem, BitmapPaintStyle, DisplayClip, DisplayItem, DisplayRect,
            DisplayTransform, DrawScriptDisplayItem, LottieDisplayItem, RectDisplayItem,
            RectPaintStyle, SvgDisplayItem, SvgPathDisplayItem, SvgPathPaintStyle, TextDisplayItem,
            TimelineDisplayItem, TimelineTransitionDisplay,
        },
        tree::{DisplayNode, DisplayTree, HiddenChildDisplayNode},
    },
    frame_ctx::FrameCtx,
    geom::Mat4,
    layout::tree::{LayoutNode, LayoutTree},
    parse::transition::TransitionKind,
    resolve::{
        style::text_element_allows_wrap,
        tree::{ElementId, ElementKind, ElementNode},
    },
    style::{ClipPath, LengthPercentage},
};

pub struct DisplayBuildSession {
    root: Option<CachedDisplayNode>,
}

struct CachedDisplayNode {
    element_id: ElementId,
    paint_input_subtree: u64,
    apply_input_subtree: u64,
    layout_output_subtree: u64,
    node_count: usize,
    node: DisplayNode,
    children: Vec<CachedDisplayNode>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct DisplayBuildStats {
    pub structure_rebuilds: usize,
    pub subtree_full_hit_subtrees: usize,
    pub subtree_full_hit_nodes: usize,
    pub rebuilt_nodes: usize,
    pub apply_only_nodes: usize,
}

impl DisplayBuildSession {
    pub fn new() -> Self {
        Self { root: None }
    }

    pub fn build_with_cache(
        &mut self,
        element_root: &ElementNode,
        layout_tree: &LayoutTree,
        frame_ctx: &FrameCtx,
    ) -> Result<(DisplayTree, DisplayBuildStats)> {
        let mut stats = DisplayBuildStats::default();

        if element_root.children.len() != layout_tree.root.children.len() {
            return Err(anyhow!(
                "element/layout child count mismatch while building display tree"
            ));
        }

        let (node, cached) = update_or_build(
            element_root,
            &layout_tree.root,
            frame_ctx,
            self.root.take(),
            &mut stats,
            None,
        )?;
        self.root = Some(cached);
        Ok((DisplayTree { root: node }, stats))
    }
}

impl Default for DisplayBuildSession {
    fn default() -> Self {
        Self::new()
    }
}

fn cached_matches(cached: &CachedDisplayNode, element: &ElementNode, layout: &LayoutNode) -> bool {
    cached.element_id == element.id
        && cached.paint_input_subtree == element.fingerprints.paint_input_subtree
        && cached.layout_output_subtree == layout.output_fingerprint.subtree
        && cached.node_count == element.fingerprints.node_count
}

#[derive(Clone, Copy)]
struct ClipTextFill<'a> {
    layers: &'a [crate::style::BackgroundFill],
    rect: DisplayRect,
    blend_mode: &'a [crate::canvas::paint::BlendMode],
}

impl<'a> ClipTextFill<'a> {
    fn for_node(
        element: &'a ElementNode,
        layout: &LayoutNode,
        inherited: Option<Self>,
    ) -> Option<Self> {
        let visual = &element.style.visual;
        if visual.background_clip == crate::style::BackgroundClip::Text
            && !visual.background.is_empty()
            && !matches!(element.kind, ElementKind::Text(_))
        {
            return Some(Self {
                layers: &visual.background,
                rect: DisplayRect {
                    x: 0.0,
                    y: 0.0,
                    width: layout.rect.width,
                    height: layout.rect.height,
                },
                blend_mode: visual.background_blend_mode.as_slice(),
            });
        }
        inherited
    }

    fn for_child(self, child_layout: &LayoutNode) -> Self {
        Self {
            rect: DisplayRect {
                x: self.rect.x - child_layout.rect.x,
                y: self.rect.y - child_layout.rect.y,
                ..self.rect
            },
            ..self
        }
    }
}

fn refresh_paint_epochs(node: &mut DisplayNode, frame: u64) {
    match &mut node.item {
        DisplayItem::Bitmap(bitmap) => {
            if bitmap.video_timing.is_some() {
                bitmap.paint_epoch = frame;
            }
        }
        DisplayItem::Lottie(lottie) => {
            lottie.paint_epoch = frame;
        }
        _ => {}
    }
    for child in &mut node.children {
        refresh_paint_epochs(child, frame);
    }
    for hidden in &mut node.hidden_subtree {
        refresh_paint_epochs(&mut hidden.node, frame);
    }
    node.recorded_subtree_fingerprint = display_recorded_subtree_fingerprint(node);
}

fn stacking_context_breaks(style: &crate::resolve::style::ComputedStyle) -> bool {
    let layout = &style.layout;
    let visual = &style.visual;
    (layout.positioned && layout.z_index != 0)
        || visual.opacity < 1.0
        || !visual.transforms.is_empty()
        || visual.perspective.is_some()
        || !visual.css_filter.is_empty()
        || !visual.backdrop_filter.is_empty()
        || visual.backdrop_blur_sigma.is_some()
        || visual.isolate
        || visual.mask_image.is_some()
        || visual.clip_path.is_some()
        || visual.blend_mode != crate::canvas::paint::BlendMode::SrcOver
}

fn paints_own_box(element: &ElementNode) -> bool {
    if !matches!(element.kind, ElementKind::Div(_)) {
        return true;
    }
    let visual = &element.style.visual;
    visual.fill.is_some()
        || !visual.background.is_empty()
        || !visual.box_shadow.is_empty()
        || !visual.inset_shadow.is_empty()
        || visual.border_width.is_some()
        || visual.border_top_width.is_some()
        || visual.border_right_width.is_some()
        || visual.border_bottom_width.is_some()
        || visual.border_left_width.is_some()
}

fn ordering_z(element: &ElementNode) -> i32 {
    let own = element.style.layout.z_index;
    if stacking_context_breaks(&element.style) || paints_own_box(element) {
        return own;
    }
    let mut best = own;
    fn walk(element: &ElementNode, best: &mut i32) {
        for child in element.children.iter() {
            if stacking_context_breaks(&child.style) || paints_own_box(child) {
                *best = (*best).max(child.style.layout.z_index);
            } else {
                walk(child, best);
            }
        }
    }
    walk(element, &mut best);
    best
}

fn patch_cached_subtree_apply<'a>(
    mut cached: CachedDisplayNode,
    element: &'a ElementNode,
    layout: &LayoutNode,
    frame_ctx: &FrameCtx,
    clip_text: Option<ClipTextFill<'a>>,
) -> CachedDisplayNode {
    let own_clip_text = ClipTextFill::for_node(element, layout, clip_text);
    let mut child_map: HashMap<ElementId, CachedDisplayNode> = cached
        .children
        .into_iter()
        .map(|c| (c.element_id, c))
        .collect();

    let mut child_pairs: Vec<_> = element
        .children
        .iter()
        .zip(layout.children.iter())
        .collect();
    child_pairs.sort_by_key(|(child, _)| ordering_z(child));
    let mut built_children: Vec<DisplayNode> = Vec::with_capacity(child_pairs.len());
    let mut cached_children: Vec<CachedDisplayNode> = Vec::with_capacity(child_pairs.len());

    for (child_elem, child_layout) in child_pairs {
        let mut prev = child_map
            .remove(&child_elem.id)
            .expect("structure must match when cached_matches passed");
        if prev.apply_input_subtree == child_elem.fingerprints.apply_input_subtree {
            refresh_paint_epochs(&mut prev.node, frame_ctx.frame as u64);
            built_children.push(prev.node.clone());
            cached_children.push(prev);
        } else {
            let patched = patch_cached_subtree_apply(
                prev,
                child_elem,
                child_layout,
                frame_ctx,
                own_clip_text.map(|c| c.for_child(child_layout)),
            );
            built_children.push(patched.node.clone());
            cached_children.push(patched);
        }
    }

    let node = assemble_display_node(element, layout, frame_ctx, built_children, clip_text);

    cached.apply_input_subtree = element.fingerprints.apply_input_subtree;
    cached.node = node;
    cached.children = cached_children;
    cached
}

fn update_or_build<'a>(
    element: &'a ElementNode,
    layout: &LayoutNode,
    frame_ctx: &FrameCtx,
    cached: Option<CachedDisplayNode>,
    stats: &mut DisplayBuildStats,
    clip_text: Option<ClipTextFill<'a>>,
) -> Result<(DisplayNode, CachedDisplayNode)> {
    if let Some(entry) = cached.as_ref().filter(|_| clip_text.is_none())
        && !crate::ablate::ablated(crate::ablate::Ablation::DisplayMerkle)
        && cached_matches(entry, element, layout)
    {
        if entry.apply_input_subtree == element.fingerprints.apply_input_subtree {
            stats.subtree_full_hit_subtrees += 1;
            stats.subtree_full_hit_nodes += entry.node_count;
            let mut cached = cached.expect("just checked Some");
            let mut node = cached.node.clone();
            refresh_paint_epochs(&mut node, frame_ctx.frame as u64);
            cached.node = node;
            return Ok((cached.node.clone(), cached));
        }

        stats.apply_only_nodes += entry.node_count;
        let entry = cached.expect("just checked Some");
        let patched = patch_cached_subtree_apply(
            entry,
            element,
            layout,
            frame_ctx,
            None,
        );
        return Ok((patched.node.clone(), patched));
    }

    if element.children.len() != layout.children.len() {
        return Err(anyhow!(
            "element/layout child count mismatch while building display tree"
        ));
    }

    let mut cached_children_by_id: std::collections::HashMap<ElementId, CachedDisplayNode> = cached
        .map(|c| {
            if c.element_id != element.id {
                stats.structure_rebuilds += 1;
            }
            c.children
                .into_iter()
                .map(|child| (child.element_id, child))
                .collect()
        })
        .unwrap_or_default();

    let mut child_pairs: Vec<_> = element
        .children
        .iter()
        .zip(layout.children.iter())
        .collect();
    child_pairs.sort_by_key(|(child, _)| ordering_z(child));

    let mut built_children: Vec<DisplayNode> = Vec::with_capacity(child_pairs.len());
    let mut cached_children_next: Vec<CachedDisplayNode> = Vec::with_capacity(child_pairs.len());

    let own_clip_text = ClipTextFill::for_node(element, layout, clip_text);
    for (child_element, child_layout) in child_pairs {
        let prev = cached_children_by_id.remove(&child_element.id);
        let (child_node, child_cached) = update_or_build(
            child_element,
            child_layout,
            frame_ctx,
            prev,
            stats,
            own_clip_text.map(|c| c.for_child(child_layout)),
        )?;
        built_children.push(child_node);
        cached_children_next.push(child_cached);
    }

    let mut node = assemble_display_node(element, layout, frame_ctx, built_children, clip_text);
    stats.rebuilt_nodes += 1;

    let parent_blockifies = element.style.layout.is_flex || element.style.layout.is_grid;
    if !parent_blockifies {
        let mut ordinal_by_id: std::collections::HashMap<u64, u32> = Default::default();
        let mut ordinal = 0u32;
        for child_element in element.children.iter() {
            if marker_worthy(child_element) {
                ordinal += 1;
                ordinal_by_id.insert(child_element.id.0, ordinal);
            }
        }
        for child_node in node.children.iter_mut() {
            let Some(&ord) = ordinal_by_id.get(&child_node.element_id.0) else {
                continue;
            };
            let Some(child_element) = element
                .children
                .iter()
                .find(|c| c.id == child_node.element_id)
            else {
                continue;
            };
            append_list_marker(child_element, child_node, ord);
        }
    }

    let cached_entry = CachedDisplayNode {
        element_id: element.id,
        paint_input_subtree: element.fingerprints.paint_input_subtree,
        apply_input_subtree: element.fingerprints.apply_input_subtree,
        layout_output_subtree: layout.output_fingerprint.subtree,
        node_count: element.fingerprints.node_count,
        node: node.clone(),
        children: cached_children_next,
    };
    Ok((node, cached_entry))
}

pub(crate) fn local_m4(
    transforms: &[crate::style::Transform],
    origin: crate::style::TransformOrigin,
    bounds: DisplayRect,
) -> Option<Mat4> {
    use crate::style::Transform;

    let has_3d = transforms.iter().any(|t| {
        matches!(
            t,
            Transform::TranslateZ { .. }
                | Transform::RotateXDeg { .. }
                | Transform::RotateYDeg { .. }
                | Transform::Rotate3 { .. }
        ) || matches!(t, Transform::Matrix3d { values } if Mat4(*values).is_3d())
    });
    if !has_3d {
        return None;
    }
    Some(local_m4_always(transforms, origin, bounds))
}

pub(crate) fn local_m4_always(
    transforms: &[crate::style::Transform],
    origin: crate::style::TransformOrigin,
    bounds: DisplayRect,
) -> Mat4 {
    use crate::style::Transform;

    let mut m = Mat4::IDENTITY;
    let (ox, oy) = origin.point(bounds.width, bounds.height);
    let pivot = Mat4::translate(ox, oy, 0.0);
    let unpivot = Mat4::translate(-ox, -oy, 0.0);
    for t in transforms {
        m = m.mul(&match *t {
            Transform::TranslateX { value } => Mat4::translate(value, 0.0, 0.0),
            Transform::TranslateY { value } => Mat4::translate(0.0, value, 0.0),
            Transform::Translate { x, y } => Mat4::translate(x, y, 0.0),
            Transform::TranslateZ { value } => Mat4::translate(0.0, 0.0, value),
            Transform::Scale { value } => Mat4::scale(value, value),
            Transform::ScaleX { value } => Mat4::scale(value, 1.0),
            Transform::ScaleY { value } => Mat4::scale(1.0, value),
            Transform::RotateDeg { value } => Mat4::rotate_z_deg(value),
            Transform::RotateXDeg { value } => Mat4::rotate_x_deg(value),
            Transform::RotateYDeg { value } => Mat4::rotate_y_deg(value),
            Transform::SkewXDeg { value } => Mat4::skew(value, 0.0),
            Transform::SkewYDeg { value } => Mat4::skew(0.0, value),
            Transform::SkewDeg { x, y } => Mat4::skew(x, y),
            Transform::TranslateXPercent { .. } | Transform::TranslateYPercent { .. } => {
                Mat4::IDENTITY
            }
            Transform::Rotate3 {
                rotation_x,
                rotation_y,
                perspective,
            } => Mat4::rotate3(rotation_x, rotation_y, perspective),
            Transform::Matrix3d { values } => Mat4(values),
        });
    }
    pivot.mul(&m).mul(&unpivot)
}

pub(crate) fn rotation_m4(
    transforms: &[crate::style::Transform],
    origin: crate::style::TransformOrigin,
    bounds: DisplayRect,
) -> Option<Mat4> {
    use crate::style::Transform;

    let has_rotation = transforms.iter().any(|t| {
        matches!(
            t,
            Transform::RotateXDeg { .. } | Transform::RotateYDeg { .. } | Transform::Rotate3 { .. }
        )
    });
    if !has_rotation {
        return None;
    }
    let mut m = Mat4::IDENTITY;
    let (ox, oy) = origin.point(bounds.width, bounds.height);
    let pivot = Mat4::translate(ox, oy, 0.0);
    let unpivot = Mat4::translate(-ox, -oy, 0.0);
    for t in transforms {
        m = m.mul(&match *t {
            Transform::RotateXDeg { value } => Mat4::rotate_x_deg(value),
            Transform::RotateYDeg { value } => Mat4::rotate_y_deg(value),
            Transform::Rotate3 {
                rotation_x,
                rotation_y,
                perspective,
            } => Mat4::rotate3(rotation_x, rotation_y, perspective),
            _ => Mat4::IDENTITY,
        });
    }
    Some(pivot.mul(&m).mul(&unpivot))
}

fn assemble_display_node(
    element: &ElementNode,
    layout: &LayoutNode,
    frame_ctx: &FrameCtx,
    built_children: Vec<DisplayNode>,
    clip_text: Option<ClipTextFill<'_>>,
) -> DisplayNode {
    let bounds = DisplayRect {
        x: 0.0,
        y: 0.0,
        width: layout.rect.width,
        height: layout.rect.height,
    };

    let visual = &element.style.visual;
    let uniform_border = visual.border_width.unwrap_or(0.0);
    let border_top_w = visual.border_top_width.unwrap_or(uniform_border);
    let border_right_w = visual.border_right_width.unwrap_or(uniform_border);
    let border_bottom_w = visual.border_bottom_width.unwrap_or(uniform_border);
    let border_left_w = visual.border_left_width.unwrap_or(uniform_border);

    let clip = if visual.clip_contents {
        let mut inner_bounds = DisplayRect {
            x: bounds.x + border_left_w,
            y: bounds.y + border_top_w,
            width: (bounds.width - border_left_w - border_right_w).max(0.0),
            height: (bounds.height - border_top_w - border_bottom_w).max(0.0),
        };
        let outer_radius = visual.border_radius;
        let mut inner_radius = crate::style::BorderRadius {
            top_left: (outer_radius.top_left - border_top_w.max(border_left_w)).max(0.0),
            top_right: (outer_radius.top_right - border_top_w.max(border_right_w)).max(0.0),
            bottom_right: (outer_radius.bottom_right - border_bottom_w.max(border_right_w))
                .max(0.0),
            bottom_left: (outer_radius.bottom_left - border_bottom_w.max(border_left_w)).max(0.0),
            top_left_y: outer_radius
                .top_left_y
                .map(|y| (y - border_top_w.max(border_left_w)).max(0.0)),
            top_right_y: outer_radius
                .top_right_y
                .map(|y| (y - border_top_w.max(border_right_w)).max(0.0)),
            bottom_right_y: outer_radius
                .bottom_right_y
                .map(|y| (y - border_bottom_w.max(border_right_w)).max(0.0)),
            bottom_left_y: outer_radius
                .bottom_left_y
                .map(|y| (y - border_bottom_w.max(border_left_w)).max(0.0)),
        };
        if visual.clip_x_only {
            const UNBOUNDED: f32 = 1.0e6;
            inner_bounds.y = -UNBOUNDED;
            inner_bounds.height = 2.0 * UNBOUNDED;
            inner_radius = crate::style::BorderRadius::default();
        }
        Some(DisplayClip {
            bounds: inner_bounds,
            border_radius: inner_radius,
        })
    } else {
        None
    };
    let paint_clip = visual
        .clip_path
        .map(|clip_path| display_clip_for_clip_path(clip_path, bounds))
        .or_else(|| match element.kind {
            ElementKind::Text(_) => clip.clone(),
            _ => None,
        });

    let (children, hidden_subtree) = if matches!(&element.kind, ElementKind::Canvas(_)) {
        let owner_id = element.style.id.clone();
        let hidden_subtree = built_children
            .into_iter()
            .map(|node| HiddenChildDisplayNode {
                node,
                owner_id: owner_id.clone(),
            })
            .collect::<Vec<_>>();
        (Vec::new(), hidden_subtree)
    } else {
        (built_children, Vec::new())
    };

    let hidden_is_empty = hidden_subtree.is_empty();
    let item = if visual.hidden {
        DisplayItem::Rect(RectDisplayItem {
            bounds,
            paint: RectPaintStyle::default(),
        })
    } else {
        display_item_for_node(
            element,
            bounds,
            frame_ctx,
            if hidden_is_empty {
                Vec::new()
            } else {
                hidden_subtree.clone()
            },
            clip_text,
            layout.inline_fragments.clone(),
            layout.wrap_width,
        )
    };

    let draw_slot = if element.draw_slot.commands.is_empty() || visual.hidden {
        None
    } else {
        Some(DrawScriptDisplayItem {
            bounds,
            commands: element.draw_slot.commands.clone(),
            bitmap_scale: None,
            drop_shadow: Vec::new(),
            hidden_subtree: if hidden_is_empty {
                Vec::new()
            } else {
                hidden_subtree.clone()
            },
        })
    };

    let mut node = DisplayNode {
        input_fingerprints: element.fingerprints,
        layout_output_fingerprint: layout.output_fingerprint,
        recorded_subtree_fingerprint: Default::default(),
        layer_bounds: bounds,
        paint_fingerprint: None,
        snapshot_fingerprint: None,
        transform: {
            let transforms = resolve_percent_transforms(&element.style.visual.transforms, bounds);
            DisplayTransform {
                translation_x: layout.rect.x,
                translation_y: layout.rect.y,
                bounds,
                transforms: transforms.clone(),
                origin: element.style.visual.transform_origin,
                local_m4: local_m4(&transforms, element.style.visual.transform_origin, bounds),
                rotation_m4: rotation_m4(
                    &transforms,
                    element.style.visual.transform_origin,
                    bounds,
                ),
                perspective: element.style.visual.perspective,
                perspective_origin: element.style.visual.perspective_origin,
                preserve_3d: element.style.visual.transform_style_preserve_3d,
                backface_hidden: element.style.visual.backface_visibility_hidden,
            }
        },
        element_id: element.id,
        opacity: element.style.visual.opacity,
        blend_mode: element.style.visual.blend_mode,
        isolate: element.style.visual.isolate,
        subtree_has_blend: false,
        css_filter_image: crate::render::css_filter_image_filter(&element.style.visual.css_filter),
        backdrop_blur_sigma: element
            .style
            .visual
            .backdrop_blur_sigma
            .filter(|_| !visual.hidden),
        backdrop_filter_image: if visual.hidden {
            None
        } else {
            crate::render::css_filter_image_filter(&element.style.visual.backdrop_filter)
        },
        backdrop_root: element.style.visual.backdrop_root,
        mask_image: element
            .style
            .visual
            .mask_image
            .as_ref()
            .map(|mask| mask.fill.clone()),
        paint_clip,
        clip,
        item,
        children,
        draw_slot,
        hidden_subtree,
    };
    node.recorded_subtree_fingerprint = display_recorded_subtree_fingerprint(&node);
    node.layer_bounds = compute_layer_bounds(&node);
    node.subtree_has_blend = subtree_has_blend(&node);
    node
}

fn subtree_has_blend(node: &DisplayNode) -> bool {
    node.blend_mode != crate::canvas::paint::BlendMode::SrcOver
        || node.children.iter().any(|c| c.subtree_has_blend)
        || node
            .hidden_subtree
            .iter()
            .any(|h| subtree_has_blend(&h.node))
        || node.draw_slot.as_ref().is_some_and(|s| {
            s.hidden_subtree.iter().any(|h| subtree_has_blend(&h.node))
        })
}

fn compute_layer_bounds(node: &DisplayNode) -> DisplayRect {
    let mut bounds = node.item.visual_bounds();
    for child in &node.children {
        let child_bounds = child
            .layer_bounds
            .translate(child.transform.translation_x, child.transform.translation_y);
        bounds = bounds.union(child_bounds);
    }
    let mut filter_stack: Vec<&ImageFilterSpec> = node.css_filter_image.as_ref().into_iter().collect();
    while let Some(filter) = filter_stack.pop() {
        match filter {
            ImageFilterSpec::DropShadow {
                dx, dy, sigma_x, ..
            } => {
                let extent = sigma_x * 3.0;
                let left = (extent - dx).max(0.0);
                let top = (extent - dy).max(0.0);
                let right = (extent + dx).max(0.0);
                let bottom = (extent + dy).max(0.0);
                bounds = bounds.outset(left, top, right, bottom);
            }
            ImageFilterSpec::Compose(outer, inner) => {
                filter_stack.push(outer);
                filter_stack.push(inner);
            }
            _ => {}
        }
    }
    bounds
}

pub(crate) fn resolve_percent_transforms(
    transforms: &[crate::style::Transform],
    bounds: DisplayRect,
) -> Vec<crate::style::Transform> {
    use crate::style::Transform;
    let has_percent = transforms.iter().any(|t| {
        matches!(
            t,
            Transform::TranslateXPercent { .. } | Transform::TranslateYPercent { .. }
        )
    });
    if !has_percent {
        return transforms.to_vec();
    }
    transforms
        .iter()
        .map(|t| match *t {
            Transform::TranslateXPercent { value } => Transform::TranslateX {
                value: value / 100.0 * bounds.width,
            },
            Transform::TranslateYPercent { value } => Transform::TranslateY {
                value: value / 100.0 * bounds.height,
            },
            t => t,
        })
        .collect()
}

fn display_clip_for_clip_path(clip_path: ClipPath, bounds: DisplayRect) -> DisplayClip {
    match clip_path {
        ClipPath::Inset(inset) => {
            let left = resolve_clip_length(inset.left, bounds.width);
            let top = resolve_clip_length(inset.top, bounds.height);
            let right = resolve_clip_length(inset.right, bounds.width);
            let bottom = resolve_clip_length(inset.bottom, bounds.height);
            DisplayClip {
                bounds: DisplayRect {
                    x: bounds.x + left,
                    y: bounds.y + top,
                    width: (bounds.width - left - right).max(0.0),
                    height: (bounds.height - top - bottom).max(0.0),
                },
                border_radius: Default::default(),
            }
        }
    }
}

fn resolve_clip_length(value: LengthPercentage, axis: f32) -> f32 {
    match value {
        LengthPercentage::Length(value) => value,
        LengthPercentage::Percent(value) => value * axis,
    }
}

fn canvas_bitmap_scale(
    canvas: &crate::resolve::tree::ElementCanvas,
    bounds: DisplayRect,
) -> Option<(f32, f32)> {
    canvas.bitmap.and_then(|(bw, bh)| {
        let (sx, sy) = (bounds.width / bw, bounds.height / bh);
        (bw > 0.0 && bh > 0.0 && ((sx - 1.0).abs() > 1e-6 || (sy - 1.0).abs() > 1e-6))
            .then_some((sx, sy))
    })
}

fn marker_worthy(element: &ElementNode) -> bool {
    element.style.visual.display_list_item
        && element.style.visual.list_style_type != crate::style::ListStyleType::None
}

fn first_text_box(node: &DisplayNode, ax: f32, ay: f32) -> Option<(f32, f32, f32, f32)> {
    if let DisplayItem::Text(t) = &node.item {
        return Some((
            ax + t.bounds.x,
            ay + t.bounds.y,
            t.bounds.width,
            t.bounds.height,
        ));
    }
    for child in &node.children {
        if let Some(b) = first_text_box(
            child,
            ax + child.transform.translation_x,
            ay + child.transform.translation_y,
        ) {
            return Some(b);
        }
    }
    None
}

fn append_list_marker(element: &ElementNode, node: &mut DisplayNode, ordinal: u32) {
    let list_type = element.style.visual.list_style_type;
    if list_type == crate::style::ListStyleType::None {
        return;
    }
    let Some((line_x, line_y, _, line_h)) = first_text_box(node, 0.0, 0.0) else {
        return;
    };
    let font_px = element.style.text.text_px.max(1.0);
    let color = element
        .style
        .visual
        .marker_color
        .unwrap_or(element.style.text.color);
    let gap = 0.5 * font_px;
    let d = 0.35 * font_px;
    let (mx, my, w, h, item) = match list_type {
        crate::style::ListStyleType::Disc => {
            let cx = line_x - gap;
            let cy = line_y + line_h * 0.5;
            (
                cx - d * 0.5,
                cy - d * 0.5,
                d,
                d,
                DisplayItem::Rect(RectDisplayItem {
                    bounds: DisplayRect {
                        x: 0.0,
                        y: 0.0,
                        width: d,
                        height: d,
                    },
                    paint: RectPaintStyle {
                        background: vec![crate::style::BackgroundFill::Solid { color }],
                        border_radius: crate::style::BorderRadius::uniform(d * 0.5),
                        ..RectPaintStyle::default()
                    },
                }),
            )
        }
        crate::style::ListStyleType::Decimal => {
            let right = line_x - gap;
            let bw = 2.5 * font_px;
            let mut style = element.style.text.clone();
            style.color = color;
            style.text_align = crate::style::TextAlign::Right;
            (right - bw, line_y, bw, line_h,
                DisplayItem::Text(TextDisplayItem {
                    bounds: DisplayRect {
                        x: 0.0,
                        y: 0.0,
                        width: bw,
                        height: line_h,
                    },
                    text: format!("{ordinal}."),
                    style,
                    text_fill: None,
                    text_fill_box: None,
                    background: Vec::new(),
                    background_border_radius: Default::default(),
                    background_blend_mode: Vec::new(),
                    allow_wrap: false,
                    truncate: false,
                    wrap_width: bw,
                    fragments: None,
                    drop_shadow: Vec::new(),
                    text_shadows: Vec::new(),
                    text_unit_overrides: None,
                    visual_expand_x: 0.0,
                    visual_expand_y: 0.0,
                    pad_left: 0.0,
                    pad_top: 0.0,
                    pad_right: 0.0,
                    pad_bottom: 0.0,
                    inline_bg: false,
                    border_ring: None,
                }),
            )
        }
        crate::style::ListStyleType::None => return,
    };
    let marker = DisplayNode {
        element_id: node.element_id,
        input_fingerprints: node.input_fingerprints,
        layout_output_fingerprint: node.layout_output_fingerprint,
        recorded_subtree_fingerprint: Default::default(),
        layer_bounds: DisplayRect {
            x: 0.0,
            y: 0.0,
            width: w,
            height: h,
        },
        paint_fingerprint: None,
        snapshot_fingerprint: None,
        transform: DisplayTransform {
            translation_x: mx,
            translation_y: my,
            bounds: DisplayRect {
                x: 0.0,
                y: 0.0,
                width: w,
                height: h,
            },
            transforms: Vec::new(),
            origin: Default::default(),
            local_m4: None,
            perspective: None,
            perspective_origin: Default::default(),
            preserve_3d: false,
            backface_hidden: false,
            rotation_m4: None,
        },
        opacity: 1.0,
        blend_mode: crate::canvas::paint::BlendMode::SrcOver,
        isolate: false,
        subtree_has_blend: false,
        css_filter_image: None,
        backdrop_blur_sigma: None,
        backdrop_filter_image: None,
        backdrop_root: false,
        mask_image: None,
        paint_clip: None,
        clip: None,
        item,
        children: Vec::new(),
        draw_slot: None,
        hidden_subtree: Vec::new(),
    };
    node.children.push(marker);
    node.layer_bounds = compute_layer_bounds(node);
}

fn rect_paint_style(
    element: &ElementNode,
    background: Vec<crate::style::BackgroundFill>,
) -> RectPaintStyle {
    RectPaintStyle {
        background,
        blend_mode: crate::canvas::paint::BlendMode::SrcOver,
        background_blend_mode: element.style.visual.background_blend_mode.clone(),
        border_radius: element.style.visual.border_radius,
        border_width: element.style.visual.border_width,
        border_top_width: element.style.visual.border_top_width,
        border_right_width: element.style.visual.border_right_width,
        border_bottom_width: element.style.visual.border_bottom_width,
        border_left_width: element.style.visual.border_left_width,
        border_color: element.style.visual.border_color,
        border_top_color: element.style.visual.border_top_color,
        border_right_color: element.style.visual.border_right_color,
        border_bottom_color: element.style.visual.border_bottom_color,
        border_left_color: element.style.visual.border_left_color,
        border_style: element.style.visual.border_style,
        box_shadow: element.style.visual.box_shadow.clone(),
        inset_shadow: element.style.visual.inset_shadow.clone(),
        drop_shadow: element.style.visual.drop_shadow.clone(),
    }
}

fn bitmap_paint_style(element: &ElementNode) -> BitmapPaintStyle {
    BitmapPaintStyle {
        background: element.style.visual.background.clone(),
        border_radius: element.style.visual.border_radius,
        border_width: element.style.visual.border_width,
        border_top_width: element.style.visual.border_top_width,
        border_right_width: element.style.visual.border_right_width,
        border_bottom_width: element.style.visual.border_bottom_width,
        border_left_width: element.style.visual.border_left_width,
        border_color: element.style.visual.border_color,
        border_top_color: element.style.visual.border_top_color,
        border_right_color: element.style.visual.border_right_color,
        border_bottom_color: element.style.visual.border_bottom_color,
        border_left_color: element.style.visual.border_left_color,
        border_style: element.style.visual.border_style,
        box_shadow: element.style.visual.box_shadow.clone(),
        inset_shadow: element.style.visual.inset_shadow.clone(),
        drop_shadow: element.style.visual.drop_shadow.clone(),
    }
}

fn display_item_for_node(
    element: &ElementNode,
    bounds: DisplayRect,
    frame_ctx: &FrameCtx,
    hidden_subtree: Vec<HiddenChildDisplayNode>,
    clip_text: Option<ClipTextFill<'_>>,
    fragments: Option<std::sync::Arc<[crate::layout::tree::TextFragment]>>,
    wrap_width: Option<f32>,
) -> DisplayItem {
    match &element.kind {
        ElementKind::Div(_) => DisplayItem::Rect(RectDisplayItem {
            bounds,
            paint: rect_paint_style(
                element,
                match element.style.visual.background_clip {
                    crate::style::BackgroundClip::Text => Vec::new(),
                    _ => element.style.visual.background.clone(),
                },
            ),
        }),
        ElementKind::Timeline(timeline) => DisplayItem::Timeline(TimelineDisplayItem {
            bounds,
            paint: rect_paint_style(element, element.style.visual.background.clone()),
            transition: timeline.transition.as_ref().map(|transition| {
                let mut kind = transition.kind.clone();
                if let TransitionKind::Gl(ref mut gl) = kind {
                    gl.fill_sksl();
                }
                TimelineTransitionDisplay {
                    progress: transition.progress,
                    kind,
                }
            }),
        }),
        ElementKind::Text(text) => {
            let (visual_expand_x, visual_expand_y) = conservative_text_visual_expansion(
                text.text_unit_overrides.as_ref(),
                text.text_style.text_px,
            );
            let mut background_blend_mode = element.style.visual.background_blend_mode.clone();
            let (text_fill, text_fill_box) = match element.style.visual.background_clip {
                crate::style::BackgroundClip::Text
                    if !element.style.visual.background.is_empty() =>
                {
                    (Some(element.style.visual.background.clone()), None)
                }
                _ => match clip_text {
                    Some(fill) => {
                        background_blend_mode = fill.blend_mode.to_vec();
                        (Some(fill.layers.to_vec()), Some(fill.rect))
                    }
                    None => (None, None),
                },
            };
            let node_background = match element.style.visual.background_clip {
                crate::style::BackgroundClip::Text => Vec::new(),
                _ => element.style.visual.background.clone(),
            };
            DisplayItem::Text(TextDisplayItem {
                bounds,
                text: text.text.clone(),
                style: text.text_style.clone(),
                text_fill,
                text_fill_box,
                background: node_background,
                background_border_radius: element.style.visual.border_radius,
                background_blend_mode,
                allow_wrap: text_element_allows_wrap(element),
                truncate: element.style.layout.truncate,
                wrap_width: wrap_width.unwrap_or(bounds.width),
                fragments,
                drop_shadow: element.style.visual.drop_shadow.clone(),
                text_shadows: element.style.visual.text_shadows.clone(),
                text_unit_overrides: text.text_unit_overrides.clone(),
                visual_expand_x,
                visual_expand_y,
                pad_left: element.style.layout.padding_left,
                pad_top: element.style.layout.padding_top,
                pad_right: element.style.layout.padding_right,
                pad_bottom: element.style.layout.padding_bottom,
                inline_bg: element.style.layout.inline_level
                    && !element.style.layout.inline_atomic,
                border_ring: text_border_ring(element),
            })
        }
        ElementKind::Bitmap(bitmap) => DisplayItem::Bitmap(BitmapDisplayItem {
            bounds,
            asset_id: bitmap.asset_id.clone(),
            width: bitmap.width,
            height: bitmap.height,
            video_timing: bitmap.video_timing,
            paint_epoch: bitmap.video_timing.map_or(0, |_| frame_ctx.frame as u64),
            object_fit: element.style.visual.object_fit,
            object_position: element.style.visual.object_position,
            paint: bitmap_paint_style(element),
        }),
        ElementKind::Lottie(lottie) => DisplayItem::Lottie(LottieDisplayItem {
            bounds,
            bundle_id: lottie.bundle_id.clone(),
            width: lottie.width,
            height: lottie.height,
            fps: lottie.fps,
            in_frame: lottie.in_frame,
            out_frame: lottie.out_frame,
            timing: lottie.timing,
            paint_epoch: frame_ctx.frame as u64,
            object_fit: element.style.visual.object_fit,
            paint: bitmap_paint_style(element),
        }),
        ElementKind::Canvas(canvas) => DisplayItem::DrawScript(DrawScriptDisplayItem {
            bounds,
            commands: canvas.commands.clone(),
            bitmap_scale: canvas_bitmap_scale(canvas, bounds),
            drop_shadow: element.style.visual.drop_shadow.clone(),
            hidden_subtree,
        }),
        ElementKind::SvgPath(svg) => DisplayItem::SvgPath(SvgPathDisplayItem {
            bounds,
            path_data: svg.path_data.clone(),
            paint: SvgPathPaintStyle {
                fill: element.style.visual.fill.clone(),
                stroke_width: element.style.visual.stroke_width,
                stroke_color: element.style.visual.stroke_color,
                drop_shadow: element.style.visual.drop_shadow.clone(),
                stroke_dasharray: element.style.visual.stroke_dasharray,
                stroke_dashoffset: element.style.visual.stroke_dashoffset,
            },
            view_box: svg.view_box,
        }),
        ElementKind::Svg(svg) => DisplayItem::Svg(SvgDisplayItem {
            bounds,
            src: svg.src.clone(),
            inline: svg.inline.clone(),
            preserve_aspect_ratio: svg.preserve_aspect_ratio.clone(),
            clip_overflow: !element.style.visual.overflow_visible,
        }),
    }
}

fn text_border_ring(element: &ElementNode) -> Option<crate::display::list::TextBorderRing> {
    let visual = &element.style.visual;
    let uniform = visual.border_width.unwrap_or(0.0);
    let widths = [
        visual.border_top_width.unwrap_or(uniform),
        visual.border_right_width.unwrap_or(uniform),
        visual.border_bottom_width.unwrap_or(uniform),
        visual.border_left_width.unwrap_or(uniform),
    ];
    if widths.iter().all(|w| *w <= 0.0) {
        return None;
    }
    Some(crate::display::list::TextBorderRing {
        widths,
        colors: [
            visual.border_top_color,
            visual.border_right_color,
            visual.border_bottom_color,
            visual.border_left_color,
        ],
        style: visual.border_style,
        radius: visual.border_radius.clone(),
    })
}

fn conservative_text_visual_expansion(
    batch: Option<&crate::script::TextUnitOverrideBatch>,
    text_px: f32,
) -> (f32, f32) {
    let Some(batch) = batch else {
        return (0.0, 0.0);
    };
    let mut max_x = 0.0_f32;
    let mut max_y = 0.0_f32;
    let base = text_px.max(1.0);
    for unit in &batch.overrides {
        max_x = max_x.max(unit.translate_x.unwrap_or(0.0).abs());
        max_y = max_y.max(unit.translate_y.unwrap_or(0.0).abs());
        let scale = unit.scale.unwrap_or(1.0);
        if scale > 1.0 {
            max_x = max_x.max((scale - 1.0) * base);
            max_y = max_y.max((scale - 1.0) * base);
        }
        if unit.rotation_deg.unwrap_or(0.0) != 0.0 {
            max_x = max_x.max(base * 0.5);
            max_y = max_y.max(base * 0.5);
        }
    }
    (max_x.ceil(), max_y.ceil())
}
