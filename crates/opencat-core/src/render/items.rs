use crate::canvas::Rect;
use crate::canvas::paint::{
    BlendMode, BlurStyle, FillSpec, MaskFilterSpec, PaintSpec, PaintStyle, PathEffectSpec,
    StrokeCap, StrokeJoin, StrokeSpec, TileMode,
};
use crate::display::list::{
    BitmapDisplayItem, DisplayRect, RectDisplayItem, SvgDisplayItem, SvgPathDisplayItem,
};
use crate::ir::asset_id::asset_id_for_image;
use crate::ir::draw_op::{ColorU8, DRRectSpec, DrawOp, LineCap, LineJoin, Radii4, Rect4};
use crate::ir::draw_types::ImageRef;
use crate::ir::draw_types::{EncodedPath, FillType, PaintId, PathOp};
use crate::media::VideoFrameRequest;
use crate::probe::catalog::{PreparedResourceCatalog, VideoInfoMeta};
use crate::render::builder::DrawOpBuilder;
use crate::style::{
    ArbitraryGradient, BackgroundFill, BackgroundImage, BackgroundImageSize, BorderRadius,
    BorderStyle, ColorToken, ObjectFit, ObjectPosition, RadialExtent, RadialShape,
};

use super::RenderError;
use super::ctx::RenderCtx;

use super::canvas_lower::svg_path_to_ops;
use super::gradient::{
    GradientBox, RadialParams, arbitrary_gradient_to_shader_spec, build_linear_gradient,
    build_radial_gradient, layer_tile_rect,
};
use super::shadow_filter::{draw_box_shadow, draw_inset_shadow, draw_item_drop_shadow};

#[cfg(feature = "profile")]
use tracing::{Level, event, span};


pub fn color_token_to_rgba(ct: &ColorToken) -> [f32; 4] {
    let (r, g, b, a) = ct.rgba();
    [
        r as f32 / 255.0,
        g as f32 / 255.0,
        b as f32 / 255.0,
        a as f32 / 255.0,
    ]
}

pub fn background_fill_to_paint_spec(
    fill: &BackgroundFill,
    rect: Rect,
    blend_mode: BlendMode,
) -> PaintSpec {
    PaintSpec {
        fill: background_fill_to_fill_spec(fill, rect),
        style: PaintStyle::Fill,
        stroke: None,
        anti_alias: true,
        blend_mode,
        image_filter: None,
        color_filter: None,
        mask_filter: None,
        path_effect: None,
    }
}

pub fn background_fill_to_fill_spec(fill: &BackgroundFill, rect: Rect) -> FillSpec {
    match fill {
        BackgroundFill::Solid { color } => FillSpec::Solid(color_token_to_rgba(color)),
        BackgroundFill::LinearGradient { direction, stops } => {
            let box_ = GradientBox::from_rect(&rect);
            let shader =
                build_linear_gradient(None, Some(*direction), stops, false, TileMode::Clamp, box_);
            FillSpec::Shader(shader)
        }
        BackgroundFill::RadialGradient { center, stops } => {
            let box_ = GradientBox::from_rect(&rect);
            let params = RadialParams {
                center: *center,
                shape: RadialShape::Circle,
                radii: None,
                extent: RadialExtent::FarthestCorner,
            };
            let shader = build_radial_gradient(box_, &params, stops, false);
            FillSpec::Shader(shader)
        }
        BackgroundFill::ArbitraryGradient { gradient } => {
            let shader = arbitrary_gradient_to_shader_spec(gradient, rect);
            FillSpec::Shader(shader)
        }
        BackgroundFill::Image { .. } => FillSpec::Solid([0.0; 4]),
    }
}

pub(crate) fn rect_to_rect4(r: Rect) -> Rect4 {
    Rect4 {
        x: r.x0 as f32,
        y: r.y0 as f32,
        width: r.width() as f32,
        height: r.height() as f32,
    }
}

pub(crate) fn radii_to_radii4(r: [(f32, f32); 4]) -> Radii4 {
    Radii4 {
        top_left: r[0].0,
        top_left_y: r[0].1,
        top_right: r[1].0,
        top_right_y: r[1].1,
        bottom_right: r[2].0,
        bottom_right_y: r[2].1,
        bottom_left: r[3].0,
        bottom_left_y: r[3].1,
    }
}

pub fn kurbo_rect(r: DisplayRect) -> Rect {
    Rect::new(
        r.x as f64,
        r.y as f64,
        (r.x + r.width) as f64,
        (r.y + r.height) as f64,
    )
}

fn kurbo_rect_xywh(x: f32, y: f32, width: f32, height: f32) -> Rect {
    Rect::new(x as f64, y as f64, (x + width) as f64, (y + height) as f64)
}

pub(crate) fn effective_corner_radius(rect: &Rect, radius: &BorderRadius) -> [(f32, f32); 4] {
    let w = rect.width() as f32;
    let h = rect.height() as f32;
    let pairs = radius.xys();
    if radius.is_circular() {
        let clamp = |r: f32| {
            if r <= 0.0 {
                0.0
            } else {
                r.min(w / 2.0).min(h / 2.0)
            }
        };
        return pairs.map(|(x, _)| (clamp(x), clamp(x)));
    }
    let mut f = 1.0f32;
    for (side, sum) in [
        (w, pairs[0].0 + pairs[1].0),
        (h, pairs[1].1 + pairs[2].1),
        (w, pairs[2].0 + pairs[3].0),
        (h, pairs[3].1 + pairs[0].1),
    ] {
        if sum > 0.0 {
            f = f.min(side / sum);
        }
    }
    pairs.map(|(x, y)| ((x * f).max(0.0), (y * f).max(0.0)))
}

pub(crate) fn spread_radius(radius: &BorderRadius, spread: f32) -> BorderRadius {
    BorderRadius {
        top_left: (radius.top_left + spread).max(0.0),
        top_right: (radius.top_right + spread).max(0.0),
        bottom_right: (radius.bottom_right + spread).max(0.0),
        bottom_left: (radius.bottom_left + spread).max(0.0),
        top_left_y: radius.top_left_y.map(|y| (y + spread).max(0.0)),
        top_right_y: radius.top_right_y.map(|y| (y + spread).max(0.0)),
        bottom_right_y: radius.bottom_right_y.map(|y| (y + spread).max(0.0)),
        bottom_left_y: radius.bottom_left_y.map(|y| (y + spread).max(0.0)),
    }
}

fn push_rrect_path(builder: &mut DrawOpBuilder, r: Rect4, radii: Radii4) {
    builder.push(DrawOp::BeginPath);
    push_rrect_path_ops(
        builder,
        r,
        [
            (radii.top_left, radii.top_left_y),
            (radii.top_right, radii.top_right_y),
            (radii.bottom_right, radii.bottom_right_y),
            (radii.bottom_left, radii.bottom_left_y),
        ],
    );
}

pub(crate) fn push_rrect_path_ops(
    builder: &mut DrawOpBuilder,
    r: Rect4,
    corners: [(f32, f32); 4],
) {
    let x = r.x;
    let y = r.y;
    let x1 = x + r.width;
    let y1 = y + r.height;
    let [(tlx, tly), (trx, try_), (brx, bry), (blx, bly)] = corners;

    builder.push(DrawOp::Path(PathOp::MoveTo { x: x + tlx, y }));
    builder.push(DrawOp::Path(PathOp::LineTo { x: x1 - trx, y }));
    if trx > 0.0 || try_ > 0.0 {
        builder.push(DrawOp::Path(PathOp::QuadTo {
            cx: x1,
            cy: y,
            x: x1,
            y: y + try_,
        }));
    }
    builder.push(DrawOp::Path(PathOp::LineTo { x: x1, y: y1 - bry }));
    if brx > 0.0 || bry > 0.0 {
        builder.push(DrawOp::Path(PathOp::QuadTo {
            cx: x1,
            cy: y1,
            x: x1 - brx,
            y: y1,
        }));
    }
    builder.push(DrawOp::Path(PathOp::LineTo { x: x + blx, y: y1 }));
    if blx > 0.0 || bly > 0.0 {
        builder.push(DrawOp::Path(PathOp::QuadTo {
            cx: x,
            cy: y1,
            x,
            y: y1 - bly,
        }));
    }
    builder.push(DrawOp::Path(PathOp::LineTo { x, y: y + tly }));
    if tlx > 0.0 || tly > 0.0 {
        builder.push(DrawOp::Path(PathOp::QuadTo {
            cx: x,
            cy: y,
            x: x + tlx,
            y,
        }));
    }
    builder.push(DrawOp::Path(PathOp::Close));
}

pub(crate) fn push_draw_rrect(
    builder: &mut DrawOpBuilder,
    rect: Rect,
    radii: [(f32, f32); 4],
    paint_id: PaintId,
) {
    builder.push(DrawOp::RRect {
        rect: rect_to_rect4(rect),
        radii: radii_to_radii4(radii),
        paint: paint_id,
    });
}

pub fn clip_bounds(builder: &mut DrawOpBuilder, bounds: DisplayRect, border_radius: &BorderRadius) {
    let rect = kurbo_rect(bounds);
    let radii = effective_corner_radius(&rect, border_radius);
    if radii.iter().any(|&(x, y)| x > 0.0 || y > 0.0) {
        push_rrect_path(builder, rect_to_rect4(rect), radii_to_radii4(radii));
        builder.push(DrawOp::ClipPath {
            anti_alias: true,
            fill_type: Default::default(),
        });
    } else {
        let r4 = rect_to_rect4(rect);
        builder.push(DrawOp::BeginPath);
        builder.push(DrawOp::Path(PathOp::AddRect {
            x: r4.x,
            y: r4.y,
            width: r4.width,
            height: r4.height,
        }));
        builder.push(DrawOp::ClipPath {
            anti_alias: true,
            fill_type: Default::default(),
        });
    }
}

fn apply_blur_effect(spec: &mut PaintSpec, blur_sigma: Option<f32>) {
    if let Some(sigma) = blur_sigma
        && sigma > 0.0
    {
        spec.mask_filter = Some(MaskFilterSpec::Blur {
            sigma,
            style: BlurStyle::Normal,
            respect_ctm: true,
        });
    }
}

fn build_stroke_paint(
    color: &[f32; 4],
    width: f32,
    border_style: &BorderStyle,
    blur_sigma: Option<f32>,
) -> PaintSpec {
    let mut p = PaintSpec {
        fill: FillSpec::Solid(*color),
        style: PaintStyle::Stroke,
        stroke: Some(StrokeSpec {
            width,
            cap: StrokeCap::Butt,
            ..StrokeSpec::default()
        }),
        anti_alias: true,
        blend_mode: BlendMode::SrcOver,
        image_filter: None,
        color_filter: None,
        mask_filter: None,
        path_effect: None,
    };
    apply_blur_effect(&mut p, blur_sigma);

    match border_style {
        BorderStyle::Solid => {}
        BorderStyle::Dashed => {
            let unit = width.max(1.0) * 2.0;
            p.path_effect = Some(PathEffectSpec::Dash {
                intervals: vec![unit, unit],
                phase: 0.0,
            });
        }
        BorderStyle::Dotted => {
            if let Some(ref mut s) = p.stroke {
                s.cap = StrokeCap::Round;
            }
            let gap = width.max(1.0) * 2.0;
            p.path_effect = Some(PathEffectSpec::Dash {
                intervals: vec![0.0, gap],
                phase: 0.0,
            });
        }
    }
    p
}

#[allow(clippy::too_many_arguments)]
pub fn draw_node_border(
    builder: &mut DrawOpBuilder,
    rect: &Rect,
    radius: &BorderRadius,
    border_width: Option<f32>,
    border_top_width: Option<f32>,
    border_right_width: Option<f32>,
    border_bottom_width: Option<f32>,
    border_left_width: Option<f32>,
    border_color: Option<ColorToken>,
    border_side_colors: [Option<ColorToken>; 4],
    border_style: Option<BorderStyle>,
    blur_sigma: Option<f32>,
) {
    let base = border_color.map(|c| color_token_to_rgba(&c));
    let sides = border_side_colors.map(|c| c.map(|c| color_token_to_rgba(&c)).or(base));
    let Some(seed) = sides[0].or(sides[1]).or(sides[2]).or(sides[3]) else {
        return;
    };
    let side_colors = sides.map(|c| c.unwrap_or(seed));
    if side_colors.iter().all(|c| c[3] <= 0.0) {
        return;
    }
    let uniform = border_width.unwrap_or(0.0);
    let top_w = border_top_width.unwrap_or(uniform);
    let right_w = border_right_width.unwrap_or(uniform);
    let bottom_w = border_bottom_width.unwrap_or(uniform);
    let left_w = border_left_width.unwrap_or(uniform);
    if top_w <= 0.0 && right_w <= 0.0 && bottom_w <= 0.0 && left_w <= 0.0 {
        return;
    }

    let stroke_style = border_style.unwrap_or_default();

    if side_colors == [side_colors[0]; 4] && matches!(stroke_style, BorderStyle::Solid) {
        draw_border_fill_ring(
            builder,
            rect,
            radius,
            top_w,
            right_w,
            bottom_w,
            left_w,
            &side_colors[0],
            blur_sigma,
        );
    } else {
        draw_per_side_borders(
            builder,
            rect,
            radius,
            top_w,
            right_w,
            bottom_w,
            left_w,
            &side_colors,
            &stroke_style,
            blur_sigma,
        );
    }
}

macro_rules! draw_style_border {
    ($builder:expr, $rect:expr, $style:expr) => {
        draw_node_border(
            $builder,
            $rect,
            &$style.border_radius,
            $style.border_width,
            $style.border_top_width,
            $style.border_right_width,
            $style.border_bottom_width,
            $style.border_left_width,
            $style.border_color,
            [
                $style.border_top_color,
                $style.border_right_color,
                $style.border_bottom_color,
                $style.border_left_color,
            ],
            $style.border_style,
            None,
        )
    };
}

#[allow(clippy::too_many_arguments)]
fn draw_border_fill_ring(
    builder: &mut DrawOpBuilder,
    outer_rect: &Rect,
    outer_radius: &BorderRadius,
    top_w: f32,
    right_w: f32,
    bottom_w: f32,
    left_w: f32,
    color: &[f32; 4],
    blur_sigma: Option<f32>,
) {
    let inner_left = (outer_rect.x0 as f32 + left_w.max(0.0)) as f64;
    let inner_top = (outer_rect.y0 as f32 + top_w.max(0.0)) as f64;
    let inner_right = (outer_rect.x1 as f32 - right_w.max(0.0)) as f64;
    let inner_bottom = (outer_rect.y1 as f32 - bottom_w.max(0.0)) as f64;

    let mut paint = PaintSpec::fill_aa(FillSpec::Solid(*color));
    apply_blur_effect(&mut paint, blur_sigma);

    let outer_rrect_r4 = rect_to_rect4(*outer_rect);
    let outer_radii = effective_corner_radius(outer_rect, outer_radius);
    let outer_rrect_radii = radii_to_radii4(outer_radii);

    if inner_right <= inner_left || inner_bottom <= inner_top {
        let paint_id = builder.intern_paint(paint);
        builder.push(DrawOp::RRect {
            rect: outer_rrect_r4,
            radii: outer_rrect_radii,
            paint: paint_id,
        });
        return;
    }

    let inner_rect = Rect::new(inner_left, inner_top, inner_right, inner_bottom);
    let inner_radius = BorderRadius {
        top_left: (outer_radius.top_left - top_w.max(left_w)).max(0.0),
        top_right: (outer_radius.top_right - top_w.max(right_w)).max(0.0),
        bottom_right: (outer_radius.bottom_right - bottom_w.max(right_w)).max(0.0),
        bottom_left: (outer_radius.bottom_left - bottom_w.max(left_w)).max(0.0),
        top_left_y: outer_radius
            .top_left_y
            .map(|y| (y - top_w.max(left_w)).max(0.0)),
        top_right_y: outer_radius
            .top_right_y
            .map(|y| (y - top_w.max(right_w)).max(0.0)),
        bottom_right_y: outer_radius
            .bottom_right_y
            .map(|y| (y - bottom_w.max(right_w)).max(0.0)),
        bottom_left_y: outer_radius
            .bottom_left_y
            .map(|y| (y - bottom_w.max(left_w)).max(0.0)),
    };
    let inner_radii = effective_corner_radius(&inner_rect, &inner_radius);

    let paint_id = builder.intern_paint(paint);
    builder.push(DrawOp::DRRect {
        outer: DRRectSpec {
            rect: outer_rrect_r4,
            radii: outer_rrect_radii,
        },
        inner: DRRectSpec {
            rect: rect_to_rect4(inner_rect),
            radii: radii_to_radii4(inner_radii),
        },
        paint: paint_id,
    });
}

#[allow(clippy::too_many_arguments)]
fn draw_per_side_borders(
    builder: &mut DrawOpBuilder,
    rect: &Rect,
    radius: &BorderRadius,
    top_w: f32,
    right_w: f32,
    bottom_w: f32,
    left_w: f32,
    colors: &[[f32; 4]; 4],
    border_style: &BorderStyle,
    blur_sigma: Option<f32>,
) {
    let left = rect.x0 as f32;
    let top = rect.y0 as f32;
    let right = rect.x1 as f32;
    let bottom = rect.y1 as f32;
    let radii = effective_corner_radius(rect, radius);
    let [(tlx, tly), (trx, try_), (brx, bry), (blx, bly)] = radii;

    if top_w > 0.0 && colors[0][3] > 0.0 {
        let y = top + top_w / 2.0;
        let x0 = if top_w == left_w && tlx > 0.0 {
            left + tlx
        } else if left_w > 0.0 && top_w == left_w {
            left + left_w
        } else {
            left
        };
        let x1 = if top_w == right_w && trx > 0.0 {
            right - trx
        } else if right_w > 0.0 && top_w == right_w {
            right - right_w
        } else {
            right
        };
        if x1 > x0 {
            let paint = build_stroke_paint(&colors[0], top_w, border_style, blur_sigma);
            let paint_id = builder.intern_paint(paint);
            builder.push(DrawOp::Line {
                x0,
                y0: y,
                x1,
                y1: y,
                paint: paint_id,
            });
        }
    }

    if right_w > 0.0 && colors[1][3] > 0.0 {
        let x = right - right_w / 2.0;
        let y0 = if right_w == top_w && try_ > 0.0 {
            top + try_
        } else if top_w > 0.0 && right_w == top_w {
            top + top_w
        } else {
            top
        };
        let y1 = if right_w == bottom_w && bry > 0.0 {
            bottom - bry
        } else if bottom_w > 0.0 && right_w == bottom_w {
            bottom - bottom_w
        } else {
            bottom
        };
        if y1 > y0 {
            let paint = build_stroke_paint(&colors[1], right_w, border_style, blur_sigma);
            let paint_id = builder.intern_paint(paint);
            builder.push(DrawOp::Line {
                x0: x,
                y0,
                x1: x,
                y1,
                paint: paint_id,
            });
        }
    }

    if bottom_w > 0.0 && colors[2][3] > 0.0 {
        let y = bottom - bottom_w / 2.0;
        let x0 = if bottom_w == left_w && blx > 0.0 {
            left + blx
        } else if left_w > 0.0 && bottom_w == left_w {
            left + left_w
        } else {
            left
        };
        let x1 = if bottom_w == right_w && brx > 0.0 {
            right - brx
        } else if right_w > 0.0 && bottom_w == right_w {
            right - right_w
        } else {
            right
        };
        if x1 > x0 {
            let paint = build_stroke_paint(&colors[2], bottom_w, border_style, blur_sigma);
            let paint_id = builder.intern_paint(paint);
            builder.push(DrawOp::Line {
                x0,
                y0: y,
                x1,
                y1: y,
                paint: paint_id,
            });
        }
    }

    if left_w > 0.0 && colors[3][3] > 0.0 {
        let x = left + left_w / 2.0;
        let y0 = if left_w == top_w && tly > 0.0 {
            top + tly
        } else if top_w > 0.0 && left_w == top_w {
            top + top_w
        } else {
            top
        };
        let y1 = if left_w == bottom_w && bly > 0.0 {
            bottom - bly
        } else if bottom_w > 0.0 && left_w == bottom_w {
            bottom - bottom_w
        } else {
            bottom
        };
        if y1 > y0 {
            let paint = build_stroke_paint(&colors[3], left_w, border_style, blur_sigma);
            let paint_id = builder.intern_paint(paint);
            builder.push(DrawOp::Line {
                x0: x,
                y0,
                x1: x,
                y1,
                paint: paint_id,
            });
        }
    }

    let draw_corner_arc = |builder: &mut DrawOpBuilder,
                           cx: f32,
                           cy: f32,
                           rx: f32,
                           ry: f32,
                           width: f32,
                           start_deg: f32,
                           sweep_deg: f32,
                           color: &[f32; 4]| {
        let arc_rx = (rx - width / 2.0).max(0.0);
        let arc_ry = (ry - width / 2.0).max(0.0);
        if arc_rx <= 0.0 || arc_ry <= 0.0 {
            return;
        }
        let oval = kurbo_rect_xywh(cx - arc_rx, cy - arc_ry, 2.0 * arc_rx, 2.0 * arc_ry);
        let paint = build_stroke_paint(color, width, border_style, blur_sigma);
        let paint_id = builder.intern_paint(paint);
        builder.push(DrawOp::Arc {
            rect: rect_to_rect4(oval),
            start: start_deg,
            sweep: sweep_deg,
            use_center: false,
            paint: paint_id,
        });
    };

    let draw_corner = |builder: &mut DrawOpBuilder,
                       cx: f32,
                       cy: f32,
                       rx: f32,
                       ry: f32,
                       width: f32,
                       start_deg: f32,
                       first: usize,
                       second: usize| {
        let (a, b) = (colors[first], colors[second]);
        if a == b {
            draw_corner_arc(builder, cx, cy, rx, ry, width, start_deg, 90.0, &a);
        } else {
            if a[3] > 0.0 {
                draw_corner_arc(builder, cx, cy, rx, ry, width, start_deg, 45.0, &a);
            }
            if b[3] > 0.0 {
                draw_corner_arc(builder, cx, cy, rx, ry, width, start_deg + 45.0, 45.0, &b);
            }
        }
    };

    if (tlx > 0.0 || tly > 0.0) && top_w > 0.0 && top_w == left_w {
        draw_corner(builder, left + tlx, top + tly, tlx, tly, top_w, 180.0, 3, 0);
    }
    if (trx > 0.0 || try_ > 0.0) && top_w > 0.0 && top_w == right_w {
        draw_corner(builder, right - trx, top + try_, trx, try_, top_w, 270.0, 0, 1);
    }
    if (brx > 0.0 || bry > 0.0) && bottom_w > 0.0 && bottom_w == right_w {
        draw_corner(
            builder,
            right - brx,
            bottom - bry,
            brx,
            bry,
            bottom_w,
            0.0,
            1,
            2,
        );
    }
    if (blx > 0.0 || bly > 0.0) && bottom_w > 0.0 && bottom_w == left_w {
        draw_corner(
            builder,
            left + blx,
            bottom - bly,
            blx,
            bly,
            bottom_w,
            90.0,
            2,
            3,
        );
    }
}

pub(crate) fn paint_background_box(
    builder: &mut DrawOpBuilder,
    catalog: &PreparedResourceCatalog,
    bounds: DisplayRect,
    background: &[BackgroundFill],
    border_radius: &BorderRadius,
    blend_modes: &[BlendMode],
) {
    if background.is_empty() {
        return;
    }
    let rect = kurbo_rect(bounds);
    let radii = effective_corner_radius(&rect, border_radius);
    let has_radius = radii.iter().any(|&(x, y)| x > 0.0 || y > 0.0);
    for (idx, background) in background.iter().enumerate().rev() {
        let blend_mode = if blend_modes.is_empty() {
            BlendMode::SrcOver
        } else {
            blend_modes[idx % blend_modes.len()]
        };
        if let BackgroundFill::Image { image } = background {
            draw_background_image(builder, catalog, image, bounds, border_radius, blend_mode);
            continue;
        }
        let tile = layer_tile_rect(background, rect);
        if let Some(tile) = tile {
            let rep = match background {
                BackgroundFill::ArbitraryGradient {
                    gradient: ArbitraryGradient::LinearGradient { bg_repeat, .. },
                } => bg_repeat.unwrap_or([true, true]),
                BackgroundFill::ArbitraryGradient {
                    gradient: ArbitraryGradient::RadialGradient { bg_repeat, .. },
                } => bg_repeat.unwrap_or([true, true]),
                _ => [true, true],
            };
            let (tw, th) = (tile.width() as f32, tile.height() as f32);
            if (rep[0] || rep[1]) && tw > 0.0 && th > 0.0 {
                let span = |anchor: f32, step: f32, start: f32, extent: f32, repeat: bool| {
                    if !repeat {
                        return (anchor, 1usize);
                    }
                    let first = anchor - ((anchor - start) / step).ceil() * step;
                    let count = ((start + extent - first) / step).ceil().max(1.0) as usize;
                    (first, count)
                };
                let (x0, nx) = span(tile.x0 as f32, tw, bounds.x, bounds.width, rep[0]);
                let (y0, ny) = span(tile.y0 as f32, th, bounds.y, bounds.height, rep[1]);
                if nx.saturating_mul(ny) <= MAX_BACKGROUND_TILES {
                    builder.push(DrawOp::Save);
                    clip_bounds(builder, bounds, border_radius);
                    for row in 0..ny {
                        for col in 0..nx {
                            let t = kurbo_rect_xywh(
                                x0 + col as f32 * tw,
                                y0 + row as f32 * th,
                                tw,
                                th,
                            );
                            let paint_spec = background_fill_to_paint_spec(background, t, blend_mode);
                            let paint_id = builder.intern_paint(paint_spec);
                            builder.push(DrawOp::Rect {
                                rect: rect_to_rect4(t),
                                paint: paint_id,
                            });
                        }
                    }
                    builder.push(DrawOp::Restore);
                    continue;
                }
            }
        }
        let tile = tile.unwrap_or(rect);
        let paint_spec = background_fill_to_paint_spec(background, tile, blend_mode);
        let paint_id = builder.intern_paint(paint_spec);
        if has_radius && tile == rect {
            push_draw_rrect(builder, tile, radii, paint_id);
        } else {
            builder.push(DrawOp::Rect {
                rect: rect_to_rect4(tile),
                paint: paint_id,
            });
        }
    }
}

const MAX_BACKGROUND_TILES: usize = 4096;

pub(crate) fn background_image_tiles(
    image: &BackgroundImage,
    bounds: DisplayRect,
    catalog: &PreparedResourceCatalog,
) -> Option<(String, Vec<Rect4>)> {
    let asset_id = asset_id_for_image(&image.source())?;
    let (iw, ih) = catalog.dimensions(&asset_id);
    let (bw, bh) = (bounds.width, bounds.height);
    if iw == 0 || ih == 0 || bw <= 0.0 || bh <= 0.0 {
        return None;
    }
    let (iw, ih) = (iw as f32, ih as f32);
    let (w, h) = match image.size {
        BackgroundImageSize::Auto => (iw, ih),
        BackgroundImageSize::Cover => {
            let s = (bw / iw).max(bh / ih);
            (iw * s, ih * s)
        }
        BackgroundImageSize::Contain => {
            let s = (bw / iw).min(bh / ih);
            (iw * s, ih * s)
        }
        BackgroundImageSize::Explicit { width, height } => {
            let side = |[frac, px]: [f32; 2], extent: f32| extent * frac + px;
            match (width, height) {
                (Some(w), Some(h)) => (side(w, bw), side(h, bh)),
                (Some(w), None) => {
                    let w = side(w, bw);
                    (w, w * ih / iw)
                }
                (None, Some(h)) => {
                    let h = side(h, bh);
                    (h * iw / ih, h)
                }
                (None, None) => (iw, ih),
            }
        }
    };
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let [pos_x, pos_y] = image.position;
    let anchor_x = bounds.x + (bw - w) * pos_x[0] + pos_x[1];
    let anchor_y = bounds.y + (bh - h) * pos_y[0] + pos_y[1];
    let span = |anchor: f32, tile: f32, start: f32, extent: f32, repeat: bool| {
        if !repeat {
            return (anchor, 1usize);
        }
        let first = anchor - ((anchor - start) / tile).ceil() * tile;
        let count = ((start + extent - first) / tile).ceil().max(1.0) as usize;
        (first, count)
    };
    let (x0, nx) = span(anchor_x, w, bounds.x, bw, image.repeat[0]);
    let (y0, ny) = span(anchor_y, h, bounds.y, bh, image.repeat[1]);
    if nx.saturating_mul(ny) > MAX_BACKGROUND_TILES {
        return None;
    }
    let tiles = (0..ny)
        .flat_map(|row| {
            (0..nx).map(move |col| Rect4 {
                x: x0 + col as f32 * w,
                y: y0 + row as f32 * h,
                width: w,
                height: h,
            })
        })
        .collect();
    Some((asset_id.key.clone(), tiles))
}

fn draw_background_image(
    builder: &mut DrawOpBuilder,
    catalog: &PreparedResourceCatalog,
    image: &BackgroundImage,
    bounds: DisplayRect,
    border_radius: &BorderRadius,
    blend_mode: BlendMode,
) {
    let Some((asset_key, tiles)) = background_image_tiles(image, bounds, catalog) else {
        return;
    };

    let paint = (blend_mode != BlendMode::SrcOver).then(|| {
        builder.intern_paint(PaintSpec {
            fill: FillSpec::Solid([0.0, 0.0, 0.0, 1.0]),
            anti_alias: true,
            blend_mode,
            ..Default::default()
        })
    });
    builder.push(DrawOp::Save);
    clip_bounds(builder, bounds, border_radius);
    for dst in tiles {
        builder.push(DrawOp::ImageRect {
            image: ImageRef::Static {
                asset_id: asset_key.clone(),
            },
            src: None,
            dst,
            paint,
        });
    }
    builder.push(DrawOp::Restore);
}

pub fn render_rect(ctx: &mut RenderCtx, item: &RectDisplayItem) -> Result<(), RenderError> {
    let style = &item.paint;
    let has_any_border = style.border_width.is_some()
        || style.border_top_width.is_some()
        || style.border_right_width.is_some()
        || style.border_bottom_width.is_some()
        || style.border_left_width.is_some();
    if style.background.is_empty() && !has_any_border && style.inset_shadow.is_empty() {
        return Ok(());
    }

    let bounds = item.bounds;
    let rect = kurbo_rect(bounds);
    let catalog = ctx.catalog;

    let builder = &mut ctx.builder;
    builder.push(DrawOp::Save);
    clip_bounds(builder, bounds, &style.border_radius);


    paint_background_box(
        builder,
        catalog,
        bounds,
        &style.background,
        &style.border_radius,
        &style.background_blend_mode,
    );

    for shadow in &style.inset_shadow {
        draw_inset_shadow(builder, bounds, &style.border_radius, shadow);
    }

    draw_style_border!(builder, &rect, style);

    builder.push(DrawOp::Restore);
    Ok(())
}

pub fn render_rect_with_shadows(
    ctx: &mut RenderCtx,
    item: &RectDisplayItem,
) -> Result<(), RenderError> {
    let style = &item.paint;
    let bounds = item.bounds;

    for shadow in &style.box_shadow {
        draw_box_shadow(ctx.builder, bounds, &style.border_radius, shadow);
    }

    for shadow in &style.drop_shadow {
        draw_item_drop_shadow(ctx, bounds, shadow, |ctx2| render_rect(ctx2, item))?;
    }
    render_rect(ctx, item)?;

    Ok(())
}


pub(crate) const SENTINEL_FILL: u32 = u32::MAX;
pub(crate) const SENTINEL_STROKE: u32 = u32::MAX - 1;

pub(crate) struct LocalPaintState {
    pub(crate) fill_color: ColorU8,
    pub(crate) stroke_color: ColorU8,
    pub(crate) line_width: f32,
    pub(crate) line_cap: LineCap,
    pub(crate) line_join: LineJoin,
    pub(crate) line_dash: Option<Vec<f32>>,
    pub(crate) line_dash_phase: f32,
    pub(crate) global_alpha: f32,
    pub(crate) anti_alias: bool,
    pub(crate) blend_mode: BlendMode,
    pub(crate) filter_sigma: f32,
    pub(crate) shadow: Option<CanvasShadow>,
    pub(crate) ctm: kurbo::Affine,
    pub(crate) ctm_stack: Vec<kurbo::Affine>,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct CanvasShadow {
    pub(crate) color: ColorU8,
    pub(crate) blur: f32,
    pub(crate) dx: f32,
    pub(crate) dy: f32,
}

impl Default for LocalPaintState {
    fn default() -> Self {
        Self {
            fill_color: ColorU8 {
                r: 0,
                g: 0,
                b: 0,
                a: 255,
            },
            stroke_color: ColorU8 {
                r: 0,
                g: 0,
                b: 0,
                a: 255,
            },
            line_width: 1.0,
            line_cap: LineCap::Butt,
            line_join: LineJoin::Miter,
            line_dash: None,
            line_dash_phase: 0.0,
            global_alpha: 1.0,
            blend_mode: BlendMode::SrcOver,
            filter_sigma: 0.0,
            shadow: None,
            anti_alias: true,
            ctm: kurbo::Affine::IDENTITY,
            ctm_stack: Vec::new(),
        }
    }
}

impl LocalPaintState {
    pub(crate) fn fill_paint_spec(&self) -> PaintSpec {
        let mut rgba = self.fill_color;
        rgba.a = ((rgba.a as f32 * self.global_alpha).clamp(0.0, 255.0)) as u8;
        PaintSpec {
            fill: FillSpec::Solid([
                rgba.r as f32 / 255.0,
                rgba.g as f32 / 255.0,
                rgba.b as f32 / 255.0,
                rgba.a as f32 / 255.0,
            ]),
            style: PaintStyle::Fill,
            stroke: None,
            anti_alias: self.anti_alias,
            blend_mode: self.blend_mode,
            image_filter: None,
            color_filter: None,
            mask_filter: None,
            path_effect: None,
        }
    }

    pub(crate) fn stroke_paint_spec(&self) -> PaintSpec {
        let mut rgba = self.stroke_color;
        rgba.a = ((rgba.a as f32 * self.global_alpha).clamp(0.0, 255.0)) as u8;
        let mut spec = PaintSpec {
            fill: FillSpec::Solid([
                rgba.r as f32 / 255.0,
                rgba.g as f32 / 255.0,
                rgba.b as f32 / 255.0,
                rgba.a as f32 / 255.0,
            ]),
            style: PaintStyle::Stroke,
            stroke: Some(StrokeSpec {
                width: self.line_width.max(0.0),
                cap: stroke_cap_to_canvas(self.line_cap),
                join: stroke_join_to_canvas(self.line_join),
                miter_limit: 4.0,
            }),
            anti_alias: self.anti_alias,
            blend_mode: self.blend_mode,
            image_filter: None,
            color_filter: None,
            mask_filter: None,
            path_effect: None,
        };
        if let Some(ref intervals) = self.line_dash {
            spec.path_effect = Some(crate::canvas::paint::PathEffectSpec::Dash {
                intervals: intervals.clone(),
                phase: self.line_dash_phase,
            });
        }
        spec
    }
}

fn stroke_cap_to_canvas(cap: LineCap) -> StrokeCap {
    match cap {
        LineCap::Butt => StrokeCap::Butt,
        LineCap::Round => StrokeCap::Round,
        LineCap::Square => StrokeCap::Square,
    }
}

fn stroke_join_to_canvas(join: LineJoin) -> crate::canvas::StrokeJoin {
    match join {
        LineJoin::Miter => crate::canvas::StrokeJoin::Miter,
        LineJoin::Round => crate::canvas::StrokeJoin::Round,
        LineJoin::Bevel => crate::canvas::StrokeJoin::Bevel,
    }
}

pub(crate) fn rect4_xywh(x: f32, y: f32, w: f32, h: f32) -> Rect4 {
    Rect4 {
        x,
        y,
        width: w,
        height: h,
    }
}

pub fn render_svg(ctx: &mut RenderCtx, item: &SvgDisplayItem) -> Result<(), RenderError> {
    let (tree, root_markup) = match &item.inline {
        Some(markup) => (crate::render::svg::load_tree_markup(markup), markup.clone()),
        None => {
            let doc = ctx
                .catalog
                .svg(&crate::ir::asset_id::asset_id_for_svg(&item.src))
                .cloned();
            let tree = doc.as_ref().and_then(|doc| doc.tree());
            let markup = doc.map_or_else(
                || std::sync::Arc::from(String::new()),
                |doc| doc.markup().into(),
            );
            (tree, markup)
        }
    };
    let Some(tree) = tree else {
        return Err(RenderError::MissingResource(match &item.inline {
            Some(_) => "inline svg markup is invalid".to_string(),
            None => format!("svg file not found or invalid: {}", item.src.display()),
        }));
    };
    let b = kurbo_rect(item.bounds);
    crate::render::svg::emit_svg(
        ctx.builder,
        &tree,
        Rect4 {
            x: b.x0 as f32,
            y: b.y0 as f32,
            width: b.width() as f32,
            height: b.height() as f32,
        },
        item.clip_overflow,
        &root_markup,
    );
    Ok(())
}

pub fn render_svg_path(ctx: &mut RenderCtx, item: &SvgPathDisplayItem) -> Result<(), RenderError> {
    let dst = kurbo_rect(item.bounds);

    let scale_x = dst.width() / item.view_box[2] as f64;
    let scale_y = dst.height() / item.view_box[3] as f64;
    let scale = scale_x.min(scale_y);
    if scale <= 0.0 {
        return Ok(());
    }

    let fill_paint = item.paint.fill.as_ref().map(|fill| {
        let mut spec = background_fill_to_paint_spec(fill, dst, BlendMode::SrcOver);
        spec.style = PaintStyle::Fill;
        spec
    });

    let stroke_paint = item.paint.stroke_width.and_then(|width| {
        if width <= 0.0 {
            return None;
        }
        let stroke_color = item.paint.stroke_color?;
        let mut spec = PaintSpec {
            fill: FillSpec::Solid(color_token_to_rgba(&stroke_color)),
            style: PaintStyle::Stroke,
            stroke: Some(StrokeSpec {
                width,
                cap: StrokeCap::Round,
                join: StrokeJoin::Round,
                miter_limit: 4.0,
            }),
            anti_alias: true,
            blend_mode: BlendMode::SrcOver,
            image_filter: None,
            color_filter: None,
            mask_filter: None,
            path_effect: None,
        };
        if let Some(dash) = item.paint.stroke_dasharray
            && dash.gap > 0.0
        {
            let offset = item.paint.stroke_dashoffset.unwrap_or(0.0);
            spec.path_effect = Some(PathEffectSpec::Dash {
                intervals: vec![dash.dash.max(0.0), dash.gap],
                phase: offset,
            });
        }
        Some(spec)
    });

    let builder = &mut ctx.builder;

    builder.push(DrawOp::Save);

    let scale_f32 = scale as f32;
    let draw_w = item.view_box[2] * scale_f32;
    let draw_h = item.view_box[3] * scale_f32;
    let offset_x = (dst.width() as f32 - draw_w) / 2.0;
    let offset_y = (dst.height() as f32 - draw_h) / 2.0;
    builder.push(DrawOp::Translate {
        x: dst.x0 as f32 + offset_x,
        y: dst.y0 as f32 + offset_y,
    });
    builder.push(DrawOp::Scale {
        x: scale_f32,
        y: scale_f32,
    });
    builder.push(DrawOp::Translate {
        x: -item.view_box[0],
        y: -item.view_box[1],
    });

    for path_data in &item.path_data {
        if let Some(ops) = svg_path_to_ops(path_data) {
            let encoded = EncodedPath {
                fill_type: FillType::Winding,
                ops,
            };
            let path_id = builder.intern_path(encoded);

            if let Some(ref spec) = fill_paint {
                let paint_id = builder.intern_paint(spec.clone());
                builder.push(DrawOp::DrawPath {
                    path: path_id,
                    paint: paint_id,
                });
            }
            if let Some(ref spec) = stroke_paint {
                let paint_id = builder.intern_paint(spec.clone());
                builder.push(DrawOp::DrawPath {
                    path: path_id,
                    paint: paint_id,
                });
            }
        }
    }

    builder.push(DrawOp::Restore);
    Ok(())
}


pub(crate) fn fitted_rect(src_width: f32, src_height: f32, dst: &Rect, cover: bool) -> Rect {
    let iw = src_width as f64;
    let ih = src_height as f64;
    if iw <= 0.0 || ih <= 0.0 {
        return *dst;
    }
    let src_aspect = iw / ih;
    let dst_aspect = dst.width() / dst.height();

    let scale = if cover {
        if src_aspect > dst_aspect {
            dst.height() / ih
        } else {
            dst.width() / iw
        }
    } else if src_aspect > dst_aspect {
        dst.width() / iw
    } else {
        dst.height() / ih
    };

    let width = iw * scale;
    let height = ih * scale;
    let x = dst.x0 + (dst.width() - width) / 2.0;
    let y = dst.y0 + (dst.height() - height) / 2.0;
    Rect::new(x, y, x + width, y + height)
}

pub(crate) fn cover_src_rect(src_width: f32, src_height: f32, dst: &Rect) -> Rect {
    let fitted = fitted_rect(src_width, src_height, dst, true);
    let scale = fitted.width() / src_width as f64;
    let visible_width = dst.width() / scale;
    let visible_height = dst.height() / scale;
    let x = (src_width as f64 - visible_width) / 2.0;
    let y = (src_height as f64 - visible_height) / 2.0;
    Rect::new(x, y, x + visible_width, y + visible_height)
}

fn natural_object_rect(src_width: f32, src_height: f32, dst: &Rect) -> Rect {
    let cw = src_width as f64;
    let ch = src_height as f64;
    let x = dst.x0 + (dst.width() - cw) / 2.0;
    let y = dst.y0 + (dst.height() - ch) / 2.0;
    Rect::new(x, y, x + cw, y + ch)
}

fn object_axis_offset(part: [f32; 2], dst_len: f64, concrete: f64) -> f64 {
    (dst_len - concrete) * part[0] as f64 + part[1] as f64
}

fn aligned_object_rect(
    cw: f64,
    ch: f64,
    pos: &[[f32; 2]; 2],
    dst: &Rect,
    src_width: f64,
    src_height: f64,
) -> Option<(Rect, Rect)> {
    if cw <= 0.0 || ch <= 0.0 {
        return None;
    }
    let off_x = object_axis_offset(pos[0], dst.width(), cw);
    let off_y = object_axis_offset(pos[1], dst.height(), ch);
    let vx0 = off_x.max(0.0);
    let vx1 = (off_x + cw).min(dst.width());
    let vy0 = off_y.max(0.0);
    let vy1 = (off_y + ch).min(dst.height());
    if vx1 <= vx0 || vy1 <= vy0 {
        return None;
    }
    let sx0 = (vx0 - off_x) / cw * src_width;
    let sx1 = (vx1 - off_x) / cw * src_width;
    let sy0 = (vy0 - off_y) / ch * src_height;
    let sy1 = (vy1 - off_y) / ch * src_height;
    let draw = Rect::new(dst.x0 + vx0, dst.y0 + vy0, dst.x0 + vx1, dst.y0 + vy1);
    Some((Rect::new(sx0, sy0, sx1, sy1), draw))
}

fn draw_bitmap_image(
    builder: &mut DrawOpBuilder,
    image_ref: ImageRef,
    item: &BitmapDisplayItem,
    dst: &Rect,
    src_width: f32,
    src_height: f32,
) {
    let iw = src_width as f64;
    let ih = src_height as f64;
    match item.object_fit {
        ObjectFit::Fill => {
            builder.push(DrawOp::ImageRect {
                image: image_ref.clone(),
                src: None,
                dst: rect_to_rect4(*dst),
                paint: None,
            });
        }
        ObjectFit::Contain => {
            let fitted = fitted_rect(src_width, src_height, dst, false);
            match item.object_position {
                None => {
                    builder.push(DrawOp::ImageRect {
                        image: image_ref.clone(),
                        src: None,
                        dst: rect_to_rect4(fitted),
                        paint: None,
                    });
                }
                Some(pos) => {
                    if let Some((src, draw)) = aligned_object_rect(
                        fitted.width(),
                        fitted.height(),
                        &pos.0,
                        dst,
                        iw,
                        ih,
                    ) {
                        builder.push(DrawOp::ImageRect {
                            image: image_ref.clone(),
                            src: Some(rect_to_rect4(src)),
                            dst: rect_to_rect4(draw),
                            paint: None,
                        });
                    }
                }
            }
        }
        ObjectFit::Cover => match item.object_position {
            None => {
                let src = cover_src_rect(src_width, src_height, dst);
                builder.push(DrawOp::ImageRect {
                    image: image_ref,
                    src: Some(rect_to_rect4(src)),
                    dst: rect_to_rect4(*dst),
                    paint: None,
                });
            }
            Some(pos) => {
                let fitted = fitted_rect(src_width, src_height, dst, true);
                if let Some((src, draw)) =
                    aligned_object_rect(fitted.width(), fitted.height(), &pos.0, dst, iw, ih)
                {
                    builder.push(DrawOp::ImageRect {
                        image: image_ref,
                        src: Some(rect_to_rect4(src)),
                        dst: rect_to_rect4(draw),
                        paint: None,
                    });
                }
            }
        },
        ObjectFit::None => {
            let pos = item
                .object_position
                .unwrap_or(ObjectPosition([[0.5, 0.0], [0.5, 0.0]]));
            if let Some((src, draw)) = aligned_object_rect(iw, ih, &pos.0, dst, iw, ih) {
                builder.push(DrawOp::ImageRect {
                    image: image_ref,
                    src: Some(rect_to_rect4(src)),
                    dst: rect_to_rect4(draw),
                    paint: None,
                });
            }
        }
        ObjectFit::ScaleDown => {
            let fitted = fitted_rect(src_width, src_height, dst, false);
            let use_natural = fitted.width() >= iw && fitted.height() >= ih;
            let (cw, ch) = if use_natural {
                (iw, ih)
            } else {
                (fitted.width(), fitted.height())
            };
            let pos = item
                .object_position
                .unwrap_or(ObjectPosition([[0.5, 0.0], [0.5, 0.0]]));
            if let Some((src, draw)) = aligned_object_rect(cw, ch, &pos.0, dst, iw, ih) {
                builder.push(DrawOp::ImageRect {
                    image: image_ref,
                    src: Some(rect_to_rect4(src)),
                    dst: rect_to_rect4(draw),
                    paint: None,
                });
            }
        }
    }
}

pub fn render_bitmap(ctx: &mut RenderCtx, item: &BitmapDisplayItem) -> Result<(), RenderError> {
    #[cfg(feature = "profile")]
    event!(
        target: "render.draw",
        Level::TRACE,
        kind = "draw",
        name = "bitmap",
        result = "count",
        amount = 1_u64
    );

    let style = &item.paint;
    let dst = kurbo_rect(item.bounds);

    let asset_id = item.asset_id.key.clone();
    let image_ref = if let Some(timing) = item.video_timing {
        let info = ctx
            .catalog
            .video_info(&item.asset_id)
            .unwrap_or(VideoInfoMeta {
                width: item.width,
                height: item.height,
                duration_micros: None,
                color_matrix: None,
            });
        let request = VideoFrameRequest {
            composition_time_secs: ctx.frame_ctx.frame as f64 / ctx.frame_ctx.fps.max(1) as f64,
            timing,
        };
        if !request.is_visible() {
            return Ok(());
        }
        let time_micros = request.resolve_time_micros(&info).0;
        ImageRef::VideoFrame {
            asset_id,
            time_micros,
        }
    } else {
        ImageRef::Static { asset_id }
    };

    let src_width = item.width as f32;
    let src_height = item.height as f32;

    let builder = &mut ctx.builder;
    builder.push(DrawOp::Save);
    clip_bounds(builder, item.bounds, &style.border_radius);

    if !style.background.is_empty() {
        for bg in style.background.iter().rev() {
            let paint = background_fill_to_paint_spec(bg, dst, BlendMode::SrcOver);
            let paint_id = builder.intern_paint(paint);
            builder.push(DrawOp::Rect {
                rect: rect_to_rect4(dst),
                paint: paint_id,
            });
        }
    }

    draw_bitmap_image(builder, image_ref, item, &dst, src_width, src_height);

    for shadow in &style.inset_shadow {
        draw_inset_shadow(builder, item.bounds, &style.border_radius, shadow);
    }

    draw_style_border!(builder, &dst, style);

    builder.push(DrawOp::Restore);
    Ok(())
}

pub fn render_lottie(
    ctx: &mut RenderCtx,
    item: &crate::display::list::LottieDisplayItem,
) -> Result<(), RenderError> {
    let style = &item.paint;
    let dst = kurbo_rect(item.bounds);

    let meta = crate::lottie::LottieMeta {
        width: item.width,
        height: item.height,
        fps: item.fps,
        in_frame: item.in_frame,
        out_frame: item.out_frame,
        dependencies: vec![],
    };
    let request = crate::media::VideoFrameRequest {
        composition_time_secs: ctx.frame_ctx.frame as f64 / ctx.frame_ctx.fps.max(1) as f64,
        timing: item.timing,
    };
    let Some(local_frame) = crate::lottie::resolve_lottie_frame(&request, &meta) else {
        return Ok(());
    };

    let src_width = item.width as f32;
    let src_height = item.height as f32;

    let builder = &mut ctx.builder;
    builder.push(DrawOp::Save);
    clip_bounds(builder, item.bounds, &style.border_radius);

    if !style.background.is_empty() {
        for bg in style.background.iter().rev() {
            let paint = background_fill_to_paint_spec(bg, dst, BlendMode::SrcOver);
            let paint_id = builder.intern_paint(paint);
            builder.push(DrawOp::Rect {
                rect: rect_to_rect4(dst),
                paint: paint_id,
            });
        }
    }

    let lottie_dst = match item.object_fit {
        ObjectFit::Fill | ObjectFit::Cover => dst,
        ObjectFit::Contain => fitted_rect(src_width, src_height, &dst, false),
        ObjectFit::None => natural_object_rect(src_width, src_height, &dst),
        ObjectFit::ScaleDown => {
            let fitted = fitted_rect(src_width, src_height, &dst, false);
            if fitted.width() >= src_width as f64 && fitted.height() >= src_height as f64 {
                natural_object_rect(src_width, src_height, &dst)
            } else {
                fitted
            }
        }
    };

    builder.push(DrawOp::LottieRect {
        bundle_id: item.bundle_id.key.clone(),
        frame: local_frame,
        dst: rect_to_rect4(lottie_dst),
    });

    for shadow in &style.inset_shadow {
        draw_inset_shadow(builder, item.bounds, &style.border_radius, shadow);
    }

    draw_style_border!(builder, &lottie_dst, style);

    builder.push(DrawOp::Restore);
    Ok(())
}

pub fn render_lottie_with_shadows(
    ctx: &mut RenderCtx,
    item: &crate::display::list::LottieDisplayItem,
) -> Result<(), RenderError> {
    let style = &item.paint;
    let bounds = item.bounds;

    for shadow in &style.box_shadow {
        draw_box_shadow(ctx.builder, bounds, &style.border_radius, shadow);
    }

    for shadow in &style.drop_shadow {
        draw_item_drop_shadow(ctx, bounds, shadow, |ctx2| render_lottie(ctx2, item))?;
    }
    render_lottie(ctx, item)?;
    Ok(())
}

pub fn render_bitmap_with_shadows(
    ctx: &mut RenderCtx,
    item: &BitmapDisplayItem,
) -> Result<(), RenderError> {
    let style = &item.paint;
    let bounds = item.bounds;

    for shadow in &style.box_shadow {
        draw_box_shadow(ctx.builder, bounds, &style.border_radius, shadow);
    }

    for shadow in &style.drop_shadow {
        draw_item_drop_shadow(ctx, bounds, shadow, |ctx2| render_bitmap(ctx2, item))?;
    }
    render_bitmap(ctx, item)?;

    Ok(())
}
