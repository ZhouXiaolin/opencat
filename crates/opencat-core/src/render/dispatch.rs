#[cfg(feature = "profile")]
use tracing::{Level, event, span};

use crate::analyze::compositor::OrderedSceneOp;
use crate::canvas::paint::{BlendMode, FillSpec, ImageFilterSpec, PaintSpec, PaintStyle};
use crate::canvas::Rect;
use crate::display::list::{DisplayItem, DisplayRect, DisplayTransform, RectDisplayItem};
use crate::display::tree::DisplayNode;
use crate::geom::Mat4;
use crate::ir::draw_op::{DrawOp, Rect4};
use crate::ir::draw_types::{DrawOpRange, ImageRef, PaintId, PathOp};
use crate::media::VideoFrameRequest;
use crate::parse::transition::{SlideDirection, TransitionKind, WipeDirection};
use crate::probe::catalog::PreparedResourceCatalog;
use crate::render::builder::DrawOpBuilder;
use crate::style::{BorderRadius, Transform};

use super::items::{effective_corner_radius, push_rrect_path_ops};
use super::{RenderCtx, RenderError, display_rect_to_rect4};


pub fn render_display_item(ctx: &mut RenderCtx, item: &DisplayItem) -> Result<(), RenderError> {
    render_display_item_direct(ctx, item)
}

fn render_display_item_direct(ctx: &mut RenderCtx, item: &DisplayItem) -> Result<(), RenderError> {
    match item {
        DisplayItem::Rect(rect) => {
            #[cfg(feature = "profile")]
            let _span = span!(target: "render.backend", Level::TRACE, "draw_item_rect").entered();
            #[cfg(feature = "profile")]
            event!(target: "render.draw", Level::TRACE, kind = "draw", name = "rect", result = "count", amount = 1_u64);
            super::render_rect_with_shadows(ctx, rect)
        }
        DisplayItem::Timeline(timeline) => {
            #[cfg(feature = "profile")]
            let _span =
                span!(target: "render.backend", Level::TRACE, "draw_item_timeline").entered();
            super::render_timeline(ctx, timeline)
        }
        DisplayItem::Text(text) => {
            #[cfg(feature = "profile")]
            let _span = span!(target: "render.backend", Level::TRACE, "draw_item_text").entered();
            #[cfg(feature = "profile")]
            event!(target: "render.draw", Level::TRACE, kind = "draw", name = "text", result = "count", amount = 1_u64);
            super::text::render_text_with_shadows(ctx, text)
        }
        DisplayItem::Bitmap(bitmap) => {
            #[cfg(feature = "profile")]
            let _span = span!(target: "render.backend", Level::TRACE, "draw_item_bitmap").entered();
            super::render_bitmap_with_shadows(ctx, bitmap)
        }
        DisplayItem::Lottie(lottie) => {
            #[cfg(feature = "profile")]
            let _span = span!(target: "render.backend", Level::TRACE, "draw_item_lottie").entered();
            super::render_lottie_with_shadows(ctx, lottie)
        }
        DisplayItem::DrawScript(script) => {
            #[cfg(feature = "profile")]
            let _span = span!(target: "render.backend", Level::TRACE, "draw_item_script").entered();
            #[cfg(feature = "profile")]
            event!(target: "render.draw", Level::TRACE, kind = "draw", name = "script", result = "count", amount = 1_u64);
            super::render_draw_script(ctx, script)
        }
        DisplayItem::SvgPath(svg) => {
            #[cfg(feature = "profile")]
            let _span = span!(target: "render.backend", Level::TRACE, "draw_item_svg").entered();
            super::render_svg_path(ctx, svg)
        }
        DisplayItem::Svg(item) => {
            #[cfg(feature = "profile")]
            let _span =
                span!(target: "render.backend", Level::TRACE, "draw_item_svg_file").entered();
            super::render_svg(ctx, item)
        }
    }
}


pub(crate) enum MaskDraw {
    Solid { paint: PaintId, rect: Rect4 },
    Tiles { paint: PaintId, asset_id: String, tiles: Vec<Rect4> },
}

pub(crate) struct BackdropLayerState {
    pub(crate) uses_layer: bool,
    pub(crate) has_backdrop_clip: bool,
    pub(crate) has_content_layer: bool,
    pub(crate) mask: Option<MaskDraw>,
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn save_composite_layer(
    builder: &mut DrawOpBuilder,
    catalog: &PreparedResourceCatalog,
    opacity: f32,
    blend_mode: BlendMode,
    css_filter_image: Option<&ImageFilterSpec>,
    backdrop_filter_image: Option<&ImageFilterSpec>,
    backdrop_blur: Option<f32>,
    mask_image: Option<&crate::style::BackgroundFill>,
    bounds: Option<DisplayRect>,
    backdrop_bounds: DisplayRect,
    backdrop_radius: BorderRadius,
    isolate_subtree: bool,
    subtree_blend: bool,
) -> BackdropLayerState {
    let backdrop_sigma = backdrop_blur.filter(|sigma| *sigma > 0.0);
    let uses_backdrop_filter = backdrop_filter_image.is_some();
    let uses_css_filter = css_filter_image.is_some();
    let mask = mask_image.and_then(|fill| {
        let mask_bounds = DisplayRect {
            x: 0.0,
            y: 0.0,
            ..backdrop_bounds
        };
        match fill {
            crate::style::BackgroundFill::Image { image } => {
                let (asset_id, tiles) =
                    super::items::background_image_tiles(image, mask_bounds, catalog)?;
                let paint = PaintSpec {
                    fill: FillSpec::Solid([0.0, 0.0, 0.0, 1.0]),
                    style: PaintStyle::Fill,
                    stroke: None,
                    anti_alias: true,
                    blend_mode: BlendMode::DstIn,
                    image_filter: None,
                    color_filter: None,
                    mask_filter: None,
                    path_effect: None,
                };
                Some(MaskDraw::Tiles {
                    paint: builder.intern_paint(paint),
                    asset_id,
                    tiles,
                })
            }
            _ => {
                let mut paint = super::items::background_fill_to_paint_spec(
                    fill,
                    super::items::kurbo_rect(mask_bounds),
                    BlendMode::DstIn,
                );
                match &mut paint.fill {
                    FillSpec::Solid(color) => *color = [0.0, 0.0, 0.0, color[3]],
                    FillSpec::Shader(shader) => clear_shader_colors(shader),
                }
                Some(MaskDraw::Solid {
                    paint: builder.intern_paint(paint),
                    rect: display_rect_to_rect4(mask_bounds),
                })
            }
        }
    });
    let uses_mask = mask.is_some();
    let uses_blend = blend_mode != BlendMode::SrcOver;
    let uses_layer = opacity < 1.0
        || uses_blend
        || backdrop_sigma.is_some()
        || uses_backdrop_filter
        || uses_css_filter
        || uses_mask
        || (isolate_subtree && subtree_blend);
    let mut has_backdrop_clip = false;
    let mut has_content_layer = false;
    if uses_layer {
        #[cfg(feature = "profile")]
        event!(
            target: "render.layer",
            Level::TRACE,
            kind = "layer",
            name = "save_layer",
            result = "count",
            amount = 1_u64
        );
        let bounds_rect4 = display_rect_to_rect4(bounds.unwrap_or(backdrop_bounds));
        let layer_bounds = bounds.map(display_rect_to_rect4);
        if backdrop_sigma.is_some() || uses_backdrop_filter {
            let blur_filter = backdrop_sigma.map(|sigma| ImageFilterSpec::Blur {
                sigma_x: sigma,
                sigma_y: sigma,
                crop_rect: None,
                decal: false,
            });
            let color_filter_chain = backdrop_filter_image.cloned();
            let image_filter = match (blur_filter, color_filter_chain) {
                (Some(blur), Some(chain)) => {
                    ImageFilterSpec::Compose(Box::new(chain), Box::new(blur))
                }
                (Some(blur), None) => blur,
                (None, Some(chain)) => chain,
                (None, None) => unreachable!("backdrop layer without any backdrop filter"),
            };
            let paint = PaintSpec {
                fill: FillSpec::Solid([1.0, 1.0, 1.0, opacity]),
                style: PaintStyle::Fill,
                stroke: None,
                anti_alias: true,
                blend_mode,
                image_filter: Some(image_filter),
                color_filter: None,
                mask_filter: None,
                path_effect: None,
            };
            let paint_id = builder.intern_paint(paint);
            builder.push(DrawOp::Save);
            builder.push(DrawOp::BeginPath);
            builder.push(DrawOp::Path(PathOp::AddRect {
                x: bounds_rect4.x,
                y: bounds_rect4.y,
                width: bounds_rect4.width,
                height: bounds_rect4.height,
            }));
            builder.push(DrawOp::ClipPath {
                anti_alias: false,
                fill_type: Default::default(),
            });
            has_backdrop_clip = true;
            if let Some(image_filter) = css_filter_image.cloned() {
                let mut paint = PaintSpec::fill_aa(FillSpec::Solid([1.0, 1.0, 1.0, 1.0]));
                paint.image_filter = Some(image_filter);
                let css_paint_id = builder.intern_paint(paint);
                builder.push(DrawOp::SaveLayer {
                    bounds: layer_bounds,
                    paint: Some(css_paint_id),
                    alpha: opacity,
                    backdrop: false,
                });
                has_content_layer = true;
            }
            let backdrop_rect4 = display_rect_to_rect4(backdrop_bounds);
            builder.push(DrawOp::SaveBackdropLayer {
                bounds: Some(backdrop_rect4),
                radius: [
                    backdrop_radius.top_left,
                    backdrop_radius.top_right,
                    backdrop_radius.bottom_right,
                    backdrop_radius.bottom_left,
                ],
                paint: Some(paint_id),
            });
        } else if let Some(image_filter) = css_filter_image.cloned() {
            let mut paint = PaintSpec::fill_aa(FillSpec::Solid([1.0, 1.0, 1.0, 1.0]));
            paint.blend_mode = blend_mode;
            paint.image_filter = Some(image_filter);
            let paint_id = builder.intern_paint(paint);
            builder.push(DrawOp::SaveLayer {
                bounds: layer_bounds,
                paint: Some(paint_id),
                alpha: opacity,
                backdrop: false,
            });
        } else if uses_blend {
            let mut paint = PaintSpec::fill_aa(FillSpec::Solid([1.0, 1.0, 1.0, 1.0]));
            paint.blend_mode = blend_mode;
            let paint_id = builder.intern_paint(paint);
            builder.push(DrawOp::SaveLayer {
                bounds: layer_bounds,
                paint: Some(paint_id),
                alpha: opacity,
                backdrop: false,
            });
        } else {
            builder.push(DrawOp::SaveLayer {
                bounds: layer_bounds,
                paint: None,
                alpha: opacity,
                backdrop: false,
            });
        }
    }
    BackdropLayerState {
        uses_layer,
        has_backdrop_clip,
        has_content_layer,
        mask,
    }
}

pub(crate) fn restore_backdrop_blur_layer(builder: &mut DrawOpBuilder, state: &BackdropLayerState) {
    if state.uses_layer {
        if state.has_content_layer {
            builder.push(DrawOp::Restore);
        }
        builder.push(DrawOp::Restore);
        if state.has_backdrop_clip {
            builder.push(DrawOp::Restore);
        }
    }
}

fn clear_shader_colors(shader: &mut crate::canvas::paint::ShaderSpec) {
    use crate::canvas::paint::ShaderSpec;
    let colors = match shader {
        ShaderSpec::LinearGradient { colors, .. }
        | ShaderSpec::RadialGradient { colors, .. }
        | ShaderSpec::SweepGradient { colors, .. } => colors,
        _ => return,
    };
    for color in colors.iter_mut() {
        *color = [0.0, 0.0, 0.0, color[3]];
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum LayerBoundsPolicy {
    MainTree,
    HiddenSubtree,
}

#[derive(Clone, Debug)]
pub(crate) struct NodeCompositeParams<'a> {
    transform: &'a DisplayTransform,
    opacity: f32,
    blend_mode: BlendMode,
    css_filter_image: Option<&'a ImageFilterSpec>,
    backdrop_filter_image: Option<&'a ImageFilterSpec>,
    backdrop_blur_sigma: Option<f32>,
    mask_image: Option<&'a crate::style::BackgroundFill>,
    backdrop_radius: BorderRadius,
    layer_bounds: Option<DisplayRect>,
    backdrop_bounds: DisplayRect,
    isolate_subtree: bool,
    subtree_blend: bool,
    backdrop_root: bool,
}

impl<'a> NodeCompositeParams<'a> {
    pub(crate) fn from_node(node: &'a DisplayNode, bounds: LayerBoundsPolicy) -> Self {
        let backdrop_radius = match &node.item {
            DisplayItem::Rect(rect) => rect.paint.border_radius,
            _ => BorderRadius::default(),
        };
        let layer_bounds = match bounds {
            LayerBoundsPolicy::MainTree => {
                if is_3d(&node.transform) {
                    None
                } else {
                    Some(node.layer_bounds)
                }
            }
            LayerBoundsPolicy::HiddenSubtree => Some(node.item.visual_bounds()),
        };
        Self {
            transform: &node.transform,
            opacity: node.opacity,
            blend_mode: node.blend_mode,
            css_filter_image: node.css_filter_image.as_ref(),
            backdrop_filter_image: node.backdrop_filter_image.as_ref(),
            backdrop_blur_sigma: node.backdrop_blur_sigma,
            mask_image: node.mask_image.as_ref(),
            backdrop_radius,
            layer_bounds,
            backdrop_bounds: node.transform.bounds,
            isolate_subtree: node.isolate,
            subtree_blend: node.subtree_has_blend,
            backdrop_root: node.backdrop_root,
        }
    }
}

pub(crate) struct NodeCompositeFrame {
    layer_state: BackdropLayerState,
    mask: Option<MaskDraw>,
    backdrop_root: bool,
}

pub(crate) fn begin_node_composite(
    builder: &mut DrawOpBuilder,
    catalog: &PreparedResourceCatalog,
    params: &NodeCompositeParams<'_>,
) -> NodeCompositeFrame {
    builder.push(DrawOp::Save);
    apply_transform(builder, params.transform);
    let mut layer_state = save_composite_layer(
        builder,
        catalog,
        params.opacity,
        params.blend_mode,
        params.css_filter_image,
        params.backdrop_filter_image,
        params.backdrop_blur_sigma,
        params.mask_image,
        params.layer_bounds,
        params.backdrop_bounds,
        params.backdrop_radius,
        params.isolate_subtree && params.subtree_blend,
        params.subtree_blend,
    );
    let mask = layer_state.mask.take();
    if mask.is_some() {
        let mask_layer_rect = display_rect_to_rect4(DisplayRect {
            x: 0.0,
            y: 0.0,
            ..params.backdrop_bounds
        });
        builder.push(DrawOp::SaveLayer {
            bounds: Some(mask_layer_rect),
            paint: None,
            alpha: 1.0,
            backdrop: false,
        });
    }
    if params.backdrop_root {
        builder.push(DrawOp::BackdropRootStart);
    }
    NodeCompositeFrame {
        layer_state,
        mask,
        backdrop_root: params.backdrop_root,
    }
}

pub(crate) fn finish_node_composite(builder: &mut DrawOpBuilder, frame: &NodeCompositeFrame) {
    if frame.backdrop_root {
        builder.push(DrawOp::BackdropRootEnd);
    }
    if frame.mask.is_some() {
        builder.push(DrawOp::Restore);
    }
    if let Some(mask) = &frame.mask {
        match mask {
            MaskDraw::Solid { paint, rect } => {
                builder.push(DrawOp::Rect {
                    rect: *rect,
                    paint: *paint,
                });
            }
            MaskDraw::Tiles {
                paint,
                asset_id,
                tiles,
            } => {
                for dst in tiles {
                    builder.push(DrawOp::ImageRect {
                        image: ImageRef::Static {
                            asset_id: asset_id.clone(),
                        },
                        src: None,
                        dst: *dst,
                        paint: Some(*paint),
                    });
                }
            }
        }
    }
    restore_backdrop_blur_layer(builder, &frame.layer_state);
    builder.push(DrawOp::Restore);
}

fn is_3d(transform: &DisplayTransform) -> bool {
    transform.local_m4.is_some() || transform.perspective.is_some() || transform.preserve_3d
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Space3 {
    abs: Mat4,
    abs_h: Option<[f32; 9]>,
}

impl Space3 {
    pub(crate) fn root() -> Self {
        Self {
            abs: Mat4::IDENTITY,
            abs_h: None,
        }
    }

    fn compose(&self, local: Mat4) -> Self {
        let abs = self.abs.mul(&local);
        let h = abs.to_homography3();
        let is_identity = h == Mat4::IDENTITY.to_homography3();
        Self {
            abs,
            abs_h: if is_identity { None } else { Some(h) },
        }
    }
}

fn node_abs(space: Space3, transform: &DisplayTransform) -> Option<Space3> {
    let local = transform.local_m4?;
    Some(
        space
            .compose(Mat4::translate(
                transform.translation_x,
                transform.translation_y,
                0.0,
            ))
            .compose(local),
    )
}

fn is_backfacing(space: Space3, transform: &DisplayTransform) -> bool {
    if !transform.backface_hidden {
        return false;
    }
    let normal = match transform.rotation_m4 {
        Some(rotation) => space.abs.mul(&rotation),
        None => space.abs,
    };
    normal.0[10] <= 0.0
}

fn enter_node_space(ctx: &mut RenderCtx, transform: &DisplayTransform) -> Space3 {
    let parent = ctx.space3;
    let local = crate::display::build::local_m4_always(
        &transform.transforms,
        transform.origin,
        transform.bounds,
    );
    let node = parent
        .compose(Mat4::translate(
            transform.translation_x,
            transform.translation_y,
            0.0,
        ))
        .compose(local);
    if node.abs == parent.abs {
        return parent;
    }
    ctx.builder.push(DrawOp::SetMatrix44 { m: node.abs.0 });
    ctx.space3 = node;
    node
}

fn child_space(node: Space3, transform: &DisplayTransform) -> Space3 {
    let mut space = match transform.perspective {
        Some(distance) if distance > 0.0 => {
            let (ox, oy) = transform
                .perspective_origin
                .point(transform.bounds.width, transform.bounds.height);
            let persp = Mat4::translate(ox, oy, 0.0)
                .mul(&Mat4::perspective(distance))
                .mul(&Mat4::translate(-ox, -oy, 0.0));
            node.compose(persp)
        }
        _ => node,
    };
    if !transform.preserve_3d {
        space.abs = space.abs.flatten_depth();
    }
    space
}

pub fn render_display_tree(ctx: &mut RenderCtx) -> Result<(), RenderError> {
    ctx.space3 = Space3::root();
    render_scene_op(ctx, &ctx.ordered_scene.root)
}

fn item_visible_at_frame(ctx: &RenderCtx, item: &DisplayItem) -> bool {
    let DisplayItem::Bitmap(bitmap) = item else {
        return true;
    };
    let Some(timing) = bitmap.video_timing else {
        return true;
    };

    VideoFrameRequest {
        composition_time_secs: ctx.frame_ctx.frame as f64 / ctx.frame_ctx.fps.max(1) as f64,
        timing,
    }
    .is_visible()
}

fn render_scene_op(ctx: &mut RenderCtx, op: &OrderedSceneOp) -> Result<(), RenderError> {
    match op {
        OrderedSceneOp::ReusedSubtree { node } => render_reused_subtree(ctx, node),
        OrderedSceneOp::LiveSubtree { node, children } => render_live_subtree(ctx, node, children),
    }
}

fn render_children(ctx: &mut RenderCtx, children: &[OrderedSceneOp]) -> Result<(), RenderError> {
    if ctx.space3.abs_h.is_none() {
        for child in children {
            render_scene_op(ctx, child)?;
        }
        return Ok(());
    }
    let mut ordered: Vec<(f32, &OrderedSceneOp)> = children
        .iter()
        .map(|child| {
            let transform = &child.node().transform;
            let depth = match transform.local_m4 {
                Some(_) => {
                    let m = node_abs(ctx.space3, transform)
                        .map(|space| space.abs)
                        .unwrap_or(ctx.space3.abs);
                    let (ox, oy) = transform
                        .origin
                        .point(transform.bounds.width, transform.bounds.height);
                    m.z_at(ox, oy)
                }
                None => ctx
                    .space3
                    .abs
                    .z_at(transform.translation_x, transform.translation_y),
            };
            (depth, child)
        })
        .collect();
    ordered.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (_, child) in ordered {
        render_scene_op(ctx, child)?;
    }
    Ok(())
}

fn render_reused_subtree(ctx: &mut RenderCtx, node: &DisplayNode) -> Result<(), RenderError> {
    if node.opacity <= 0.0 {
        return Ok(());
    }
    if !item_visible_at_frame(ctx, &node.item) {
        return Ok(());
    }
    if is_backfacing(ctx.space3, &node.transform) {
        return Ok(());
    }

    let apply_plan = NodeCompositeParams::from_node(node, LayerBoundsPolicy::MainTree);
    let parent_space = ctx.space3;
    let apply_frame = begin_node_composite(ctx.builder, ctx.catalog, &apply_plan);
    let node_space = enter_node_space(ctx, apply_plan.transform);
    ctx.space3 = child_space(node_space, apply_plan.transform);

    let has_paint_clip = node.paint_clip.is_some();
    let has_clip = node.clip.is_some();

    if let Some(clip) = &node.paint_clip {
        ctx.builder.push(DrawOp::Save);
        let clip_rect4 = display_rect_to_rect4(clip.bounds);
        clip_bounds_with_radius(ctx.builder, clip_rect4, &clip.border_radius);
    }
    render_display_item(ctx, &node.item)?;
    if let Some(clip) = &node.clip {
        ctx.builder.push(DrawOp::Save);
        let clip_rect4 = display_rect_to_rect4(clip.bounds);
        clip_bounds_with_radius(ctx.builder, clip_rect4, &clip.border_radius);
    }

    let children: Vec<OrderedSceneOp> =
        node.children.iter().map(crate::analyze::compositor::build_scene_op).collect();
    render_children(ctx, &children)?;
    if has_clip {
        ctx.builder.push(DrawOp::Restore);
    }
    if has_paint_clip {
        ctx.builder.push(DrawOp::Restore);
    }

    ctx.space3 = parent_space;
    finish_node_composite(ctx.builder, &apply_frame);
    Ok(())
}

fn render_live_subtree(
    ctx: &mut RenderCtx,
    node: &DisplayNode,
    children: &[OrderedSceneOp],
) -> Result<(), RenderError> {
    if node.opacity <= 0.0 {
        return Ok(());
    }
    if !item_visible_at_frame(ctx, &node.item) {
        return Ok(());
    }
    if is_backfacing(ctx.space3, &node.transform) {
        return Ok(());
    }

    let apply_plan = NodeCompositeParams::from_node(node, LayerBoundsPolicy::MainTree);
    let parent_space = ctx.space3;
    let apply_frame = begin_node_composite(ctx.builder, ctx.catalog, &apply_plan);
    let node_space = enter_node_space(ctx, apply_plan.transform);
    ctx.space3 = child_space(node_space, apply_plan.transform);

    if let DisplayItem::Timeline(timeline) = &node.item
        && let Some(ref transition) = timeline.transition
        && children.len() == 2
    {
        let rect_item = RectDisplayItem {
            bounds: timeline.bounds,
            paint: timeline.paint.clone(),
        };
        super::render_rect_with_shadows(ctx, &rect_item)?;

        if let Some(clip) = &node.clip {
            ctx.builder.push(DrawOp::Save);
            let clip_bounds_rect4 = display_rect_to_rect4(clip.bounds);
            clip_bounds_with_radius(ctx.builder, clip_bounds_rect4, &clip.border_radius);
        }

        let from_marker = ctx.builder.begin_range();
        render_scene_op(ctx, &children[0])?;
        let from_range = ctx.builder.end_range(from_marker);

        let to_marker = ctx.builder.begin_range();
        render_scene_op(ctx, &children[1])?;
        let to_range = ctx.builder.end_range(to_marker);

        #[cfg(feature = "profile")]
        let _trans_span = span!(
            target: "render.transition",
            Level::TRACE,
            "draw_transition",
            transition_kind = transition_kind_str(&transition.kind),
        )
        .entered();

        let p = transition.progress.clamp(0.0, 1.0);
        render_transition_composite(
            ctx,
            from_range,
            to_range,
            p,
            &transition.kind,
            timeline.bounds,
        );

        if node.clip.is_some() {
            ctx.builder.push(DrawOp::Restore);
        }
        ctx.space3 = parent_space;
        finish_node_composite(ctx.builder, &apply_frame);
        return Ok(());
    }

    #[cfg(feature = "profile")]
    let _item_span = span!(target: "render.backend", Level::TRACE, "draw_item").entered();
    if let Some(clip) = &node.paint_clip {
        ctx.builder.push(DrawOp::Save);
        let clip_bounds_rect4 = display_rect_to_rect4(clip.bounds);
        clip_bounds_with_radius(ctx.builder, clip_bounds_rect4, &clip.border_radius);
    }
    render_display_item(ctx, &node.item)?;

    if let Some(clip) = &node.clip {
        ctx.builder.push(DrawOp::Save);
        let clip_bounds_rect4 = display_rect_to_rect4(clip.bounds);
        clip_bounds_with_radius(ctx.builder, clip_bounds_rect4, &clip.border_radius);
    }

    if let Some(ref slot) = node.draw_slot
        && !slot.commands.is_empty()
    {
        super::render_draw_script(ctx, slot)?;
    }

    render_children(ctx, children)?;

    if node.clip.is_some() {
        ctx.builder.push(DrawOp::Restore);
    }
    if node.paint_clip.is_some() {
        ctx.builder.push(DrawOp::Restore);
    }
    ctx.space3 = parent_space;
    finish_node_composite(ctx.builder, &apply_frame);
    Ok(())
}

fn render_transition_composite(
    ctx: &mut RenderCtx,
    from_range: DrawOpRange,
    to_range: DrawOpRange,
    progress: f32,
    kind: &TransitionKind,
    bounds: DisplayRect,
) {
    ctx.builder.push(DrawOp::ReplayRange { range: from_range });

    match kind {
        TransitionKind::Fade => {
            let bounds_rect4 = display_rect_to_rect4(bounds);
            ctx.builder.push(DrawOp::SaveLayer {
                bounds: Some(bounds_rect4),
                paint: None,
                alpha: progress,
                backdrop: false,
            });
            ctx.builder.push(DrawOp::ReplayRange { range: to_range });
            ctx.builder.push(DrawOp::Restore);
        }
        TransitionKind::Slide(dir) => {
            let (dx, dy) = match dir {
                SlideDirection::FromLeft => (-(1.0 - progress) * bounds.width, 0.0),
                SlideDirection::FromRight => ((1.0 - progress) * bounds.width, 0.0),
                SlideDirection::FromTop => (0.0, -(1.0 - progress) * bounds.height),
                SlideDirection::FromBottom => (0.0, (1.0 - progress) * bounds.height),
            };
            ctx.builder.push(DrawOp::Save);
            ctx.builder.push(DrawOp::Translate { x: dx, y: dy });
            ctx.builder.push(DrawOp::ReplayRange { range: to_range });
            ctx.builder.push(DrawOp::Restore);
        }
        TransitionKind::Wipe(dir) => {
            let clip = match dir {
                WipeDirection::FromLeft => Rect4 {
                    x: bounds.x,
                    y: bounds.y,
                    width: bounds.width * progress,
                    height: bounds.height,
                },
                WipeDirection::FromRight => Rect4 {
                    x: bounds.x + bounds.width * (1.0 - progress),
                    y: bounds.y,
                    width: bounds.width * progress,
                    height: bounds.height,
                },
                WipeDirection::FromTop => Rect4 {
                    x: bounds.x,
                    y: bounds.y,
                    width: bounds.width,
                    height: bounds.height * progress,
                },
                WipeDirection::FromBottom => Rect4 {
                    x: bounds.x,
                    y: bounds.y + bounds.height * (1.0 - progress),
                    width: bounds.width,
                    height: bounds.height * progress,
                },
                WipeDirection::FromTopLeft => Rect4 {
                    x: bounds.x,
                    y: bounds.y,
                    width: bounds.width * progress,
                    height: bounds.height * progress,
                },
                WipeDirection::FromTopRight => Rect4 {
                    x: bounds.x + bounds.width * (1.0 - progress),
                    y: bounds.y,
                    width: bounds.width * progress,
                    height: bounds.height * progress,
                },
                WipeDirection::FromBottomLeft => Rect4 {
                    x: bounds.x,
                    y: bounds.y + bounds.height * (1.0 - progress),
                    width: bounds.width * progress,
                    height: bounds.height * progress,
                },
                WipeDirection::FromBottomRight => Rect4 {
                    x: bounds.x + bounds.width * (1.0 - progress),
                    y: bounds.y + bounds.height * (1.0 - progress),
                    width: bounds.width * progress,
                    height: bounds.height * progress,
                },
            };
            ctx.builder.push(DrawOp::Save);
            ctx.builder.push(DrawOp::BeginPath);
            ctx.builder.push(DrawOp::Path(PathOp::AddRect {
                x: clip.x,
                y: clip.y,
                width: clip.width,
                height: clip.height,
            }));
            ctx.builder.push(DrawOp::ClipPath {
                anti_alias: false,
                fill_type: Default::default(),
            });
            ctx.builder.push(DrawOp::ReplayRange { range: to_range });
            ctx.builder.push(DrawOp::Restore);
        }
        TransitionKind::Iris => {
            let cx = bounds.x + bounds.width / 2.0;
            let cy = bounds.y + bounds.height / 2.0;
            let scale = progress.max(0.001);
            ctx.builder.push(DrawOp::Save);
            ctx.builder.push(DrawOp::Translate { x: cx, y: cy });
            ctx.builder.push(DrawOp::Scale { x: scale, y: scale });
            ctx.builder.push(DrawOp::Translate { x: -cx, y: -cy });
            ctx.builder.push(DrawOp::ReplayRange { range: to_range });
            ctx.builder.push(DrawOp::Restore);
        }
        TransitionKind::LightLeak(params) => {
            super::render_light_leak_transition(
                ctx, from_range, to_range, progress, params, bounds,
            );
        }
        TransitionKind::Gl(effect) => {
            super::render_gl_transition(ctx, from_range, to_range, progress, effect, bounds);
        }
        TransitionKind::ClockWipe => {
            let bounds_rect4 = display_rect_to_rect4(bounds);
            ctx.builder.push(DrawOp::SaveLayer {
                bounds: Some(bounds_rect4),
                paint: None,
                alpha: progress,
                backdrop: false,
            });
            ctx.builder.push(DrawOp::ReplayRange { range: to_range });
            ctx.builder.push(DrawOp::Restore);
        }
        TransitionKind::Cut => {
            ctx.builder.push(DrawOp::ReplayRange { range: to_range });
        }
    }
}

pub(crate) fn clip_bounds_with_radius(
    builder: &mut DrawOpBuilder,
    rect: Rect4,
    radius: &BorderRadius,
) {
    let r64 = Rect::new(
        rect.x as f64,
        rect.y as f64,
        (rect.x + rect.width) as f64,
        (rect.y + rect.height) as f64,
    );
    let corners = effective_corner_radius(&r64, radius);
    let has_radius = corners.iter().any(|&(x, y)| x > 0.0 || y > 0.0);

    builder.push(DrawOp::BeginPath);
    if has_radius {
        push_rrect_path_ops(builder, rect, corners);
    } else {
        builder.push(DrawOp::Path(PathOp::AddRect {
            x: rect.x,
            y: rect.y,
            width: rect.width,
            height: rect.height,
        }));
    }
    builder.push(DrawOp::ClipPath {
        anti_alias: true,
        fill_type: Default::default(),
    });
}

#[cfg(feature = "profile")]
fn transition_kind_str(kind: &TransitionKind) -> &'static str {
    match kind {
        TransitionKind::Slide(_) => "slide",
        TransitionKind::LightLeak(_) => "light_leak",
        TransitionKind::Gl(_) => "gltransition",
        _ => "other",
    }
}

pub(crate) fn apply_transform(builder: &mut DrawOpBuilder, transform: &DisplayTransform) {
    builder.push(DrawOp::Translate {
        x: transform.translation_x,
        y: transform.translation_y,
    });
    if transform.transforms.is_empty() {
        return;
    }
    if transform.local_m4.is_some() {
        return;
    }
    let (center_x, center_y) = transform
        .origin
        .point(transform.bounds.width, transform.bounds.height);

    for t in transform.transforms.iter() {
        match *t {
            Transform::TranslateX { value } => builder.push(DrawOp::Translate { x: value, y: 0.0 }),
            Transform::TranslateY { value } => builder.push(DrawOp::Translate { x: 0.0, y: value }),
            Transform::Translate { x, y } => builder.push(DrawOp::Translate { x, y }),
            Transform::Scale { value } => {
                builder.push(DrawOp::Translate {
                    x: center_x,
                    y: center_y,
                });
                builder.push(DrawOp::Scale { x: value, y: value });
                builder.push(DrawOp::Translate {
                    x: -center_x,
                    y: -center_y,
                });
            }
            Transform::ScaleX { value } => {
                builder.push(DrawOp::Translate {
                    x: center_x,
                    y: center_y,
                });
                builder.push(DrawOp::Scale { x: value, y: 1.0 });
                builder.push(DrawOp::Translate {
                    x: -center_x,
                    y: -center_y,
                });
            }
            Transform::ScaleY { value } => {
                builder.push(DrawOp::Translate {
                    x: center_x,
                    y: center_y,
                });
                builder.push(DrawOp::Scale { x: 1.0, y: value });
                builder.push(DrawOp::Translate {
                    x: -center_x,
                    y: -center_y,
                });
            }
            Transform::RotateDeg { value: deg } => builder.push(DrawOp::Rotate {
                degrees: deg,
                cx: center_x,
                cy: center_y,
            }),
            Transform::SkewXDeg { value: deg } => {
                builder.push(DrawOp::Translate {
                    x: center_x,
                    y: center_y,
                });
                builder.push(DrawOp::Skew {
                    sx: deg.to_radians().tan(),
                    sy: 0.0,
                });
                builder.push(DrawOp::Translate {
                    x: -center_x,
                    y: -center_y,
                });
            }
            Transform::SkewYDeg { value: deg } => {
                builder.push(DrawOp::Translate {
                    x: center_x,
                    y: center_y,
                });
                builder.push(DrawOp::Skew {
                    sx: 0.0,
                    sy: deg.to_radians().tan(),
                });
                builder.push(DrawOp::Translate {
                    x: -center_x,
                    y: -center_y,
                });
            }
            Transform::SkewDeg { x: x_deg, y: y_deg } => {
                builder.push(DrawOp::Translate {
                    x: center_x,
                    y: center_y,
                });
                builder.push(DrawOp::Skew {
                    sx: x_deg.to_radians().tan(),
                    sy: y_deg.to_radians().tan(),
                });
                builder.push(DrawOp::Translate {
                    x: -center_x,
                    y: -center_y,
                });
            }
            Transform::RotateXDeg { value: deg } => {
                builder.push(DrawOp::Translate {
                    x: center_x,
                    y: center_y,
                });
                builder.push(DrawOp::Concat {
                    matrix: crate::geom::Mat4::rotate_x_deg(deg).to_homography3(),
                });
                builder.push(DrawOp::Translate {
                    x: -center_x,
                    y: -center_y,
                });
            }
            Transform::RotateYDeg { value: deg } => {
                builder.push(DrawOp::Translate {
                    x: center_x,
                    y: center_y,
                });
                builder.push(DrawOp::Concat {
                    matrix: crate::geom::Mat4::rotate_y_deg(deg).to_homography3(),
                });
                builder.push(DrawOp::Translate {
                    x: -center_x,
                    y: -center_y,
                });
            }
            Transform::TranslateZ { .. } => {}
            Transform::TranslateXPercent { .. } | Transform::TranslateYPercent { .. } => {}
            Transform::Matrix3d { values } => {
                builder.push(DrawOp::Translate {
                    x: center_x,
                    y: center_y,
                });
                builder.push(DrawOp::Concat {
                    matrix: crate::geom::Mat4(values).to_homography3(),
                });
                builder.push(DrawOp::Translate {
                    x: -center_x,
                    y: -center_y,
                });
            }
            Transform::Rotate3 {
                rotation_x,
                rotation_y,
                perspective,
            } => {
                builder.push(DrawOp::Translate {
                    x: center_x,
                    y: center_y,
                });
                builder.push(DrawOp::Concat {
                    matrix: crate::geom::Mat4::rotate3(rotation_x, rotation_y, perspective)
                        .to_homography3(),
                });
                builder.push(DrawOp::Translate {
                    x: -center_x,
                    y: -center_y,
                });
            }
        }
    }
}
