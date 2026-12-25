use cosmic_text::Command;

use crate::canvas::paint::{
    BlendMode, FillSpec, ImageFilterSpec, PaintSpec, PaintStyle, StrokeCap, StrokeJoin, StrokeSpec,
};
use crate::display::list::{DisplayRect, TextDisplayItem};
use crate::ir::GeneratedImageId;
use crate::ir::draw_op::{DrawOp, Rect4};
use crate::ir::draw_types::{EncodedPath, FillType, ImageRef, PathOp};
use crate::render::builder::DrawOpBuilder;
use crate::script::TextUnitOverride;
use crate::style::{BackgroundFill, TextStroke};
use crate::text::{
    GlyphData, apply_text_transform, compute_line_x_shift, describe_text_unit_ranges,
    ranges_overlap, rasterize_glyphs,
};

use super::drop_shadow_to_image_filter;
use super::{RenderCtx, RenderError, display_rect_to_rect4};

fn display_rect_to_kurbo(r: DisplayRect) -> crate::canvas::Rect {
    crate::canvas::Rect::new(
        r.x as f64,
        r.y as f64,
        (r.x + r.width) as f64,
        (r.y + r.height) as f64,
    )
}

fn background_tile_instances(
    tile: crate::canvas::Rect,
    bounds: DisplayRect,
    rep: [bool; 2],
    tw: f32,
    th: f32,
) -> Vec<crate::canvas::Rect> {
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
    if nx.saturating_mul(ny) > 4096 {
        return vec![tile];
    }
    let mut out: Vec<crate::canvas::Rect> = Vec::new();
    for row in 0..ny {
        for col in 0..nx {
            let ix = x0 + col as f32 * tw;
            let iy = y0 + row as f32 * th;
            out.push(crate::canvas::Rect::new(
                ix as f64,
                iy as f64,
                (ix + tw) as f64,
                (iy + th) as f64,
            ));
        }
    }
    if out.is_empty() {
        out.push(tile);
    }
    out
}

fn text_fill_tile_clip(
    layer: &BackgroundFill,
    tile: Option<crate::canvas::Rect>,
    bounds: DisplayRect,
) -> Option<(Vec<crate::canvas::Rect>, Vec<crate::canvas::Rect>)> {
    let rep = match layer {
        BackgroundFill::ArbitraryGradient {
            gradient: crate::style::ArbitraryGradient::LinearGradient { bg_repeat, .. },
        } => *bg_repeat,
        BackgroundFill::ArbitraryGradient {
            gradient: crate::style::ArbitraryGradient::RadialGradient { bg_repeat, .. },
        } => *bg_repeat,
        _ => None,
    }
    .unwrap_or([true, true]);
    let tile = tile?;
    if !(rep[0] || rep[1]) {
        return None;
    }
    let (tw, th) = (tile.width() as f32, tile.height() as f32);
    if tw <= 0.0 || th <= 0.0 {
        return None;
    }
    let instances = background_tile_instances(tile, bounds, rep, tw, th);
    if instances.len() == 1
        && instances[0].x0 == tile.x0
        && instances[0].y0 == tile.y0
    {
        return None;
    }
    let clips: Vec<crate::canvas::Rect> = instances
        .iter()
        .map(|inst| {
            let cx0 = inst.x0.max(bounds.x as f64);
            let cy0 = inst.y0.max(bounds.y as f64);
            let cx1 = inst.x1.min(bounds.x as f64 + bounds.width as f64);
            let cy1 = inst.y1.min(bounds.y as f64 + bounds.height as f64);
            crate::canvas::Rect::new(cx0, cy0, cx1.max(cx0), cy1.max(cy0))
        })
        .collect();
    Some((instances, clips))
}

pub(crate) fn text_fill_specs(
    item: &TextDisplayItem,
    lines: &[crate::text::TextLine],
) -> Vec<(Option<crate::canvas::Rect>, Vec<FillSpec>)> {
    let Some(layers) = item.text_fill.as_ref() else {
        return vec![(
            None,
            vec![FillSpec::Solid(super::color_token_to_rgba(&item.style.color))],
        )];
    };
    let bg_box = text_background_box(item, lines);
    let rect = display_rect_to_kurbo(bg_box);
    let mut passes: Vec<(Option<crate::canvas::Rect>, Vec<FillSpec>)> = Vec::new();
    for layer in layers.iter().rev() {
        let tile = super::gradient::layer_tile_rect(layer, rect);
        let mut tiled = false;
        if let Some((instances, clips)) = text_fill_tile_clip(layer, tile, bg_box) {
            tiled = true;
            for (inst, clip) in instances.into_iter().zip(clips.into_iter()) {
                passes.push((
                    Some(clip),
                    vec![super::background_fill_to_fill_spec(layer, inst)],
                ));
            }
        }
        if !tiled {
            passes.push((
                None,
                vec![super::background_fill_to_fill_spec(
                    layer,
                    tile.unwrap_or(rect),
                )],
            ));
        }
    }
    let color = super::color_token_to_rgba(&item.style.color);
    if color[3] > 0.0 {
        passes.push((None, vec![FillSpec::Solid(color)]));
    }
    if passes.is_empty() {
        passes.push((None, vec![FillSpec::Solid([0.0; 4])]));
    }
    passes
}

fn text_background_box(item: &TextDisplayItem, lines: &[crate::text::TextLine]) -> DisplayRect {
    if let Some(rect) = item.text_fill_box {
        return rect;
    }
    let mut box_ = item.bounds;
    let mut min_x = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    for line in lines {
        let shift = compute_line_x_shift(line.width, item.bounds.width, item.style.text_align);
        let x0 = item.bounds.x + shift;
        min_x = min_x.min(x0);
        max_x = max_x.max(x0 + line.width);
        box_.y = box_.y.min(item.bounds.y + line.y - item.style.text_px);
        box_.height = box_.height.max(line.line_height);
    }
    if min_x.is_finite() && max_x > min_x {
        box_.x = min_x;
        box_.width = max_x - min_x;
    }
    box_
}

fn text_fill_is_shader(item: &TextDisplayItem) -> bool {
    item.text_fill.is_some()
}

fn map_glyph_command(cmd: &Command, s: f32, origin_x: f32, origin_y: f32) -> PathOp {
    let map = |p: (f32, f32)| (p.0 * s + origin_x, -p.1 * s + origin_y);
    match cmd {
        Command::MoveTo(p) => {
            let (x, y) = map((p.x, p.y));
            PathOp::MoveTo { x, y }
        }
        Command::LineTo(p) => {
            let (x, y) = map((p.x, p.y));
            PathOp::LineTo { x, y }
        }
        Command::QuadTo(c, p) => {
            let (cx, cy) = map((c.x, c.y));
            let (x, y) = map((p.x, p.y));
            PathOp::QuadTo { cx, cy, x, y }
        }
        Command::CurveTo(c1, c2, p) => {
            let (c1x, c1y) = map((c1.x, c1.y));
            let (c2x, c2y) = map((c2.x, c2.y));
            let (x, y) = map((p.x, p.y));
            PathOp::CubicTo {
                c1x, c1y, c2x, c2y, x, y,
            }
        }
        Command::Close => PathOp::Close,
    }
}

fn build_glyph_path_placed(
    commands: &[Command],
    scale: f32,
    draw_scale: f32,
    origin_x: f32,
    origin_y: f32,
) -> EncodedPath {
    let s = scale * draw_scale;
    let ops = commands
        .iter()
        .map(|cmd| map_glyph_command(cmd, s, origin_x, origin_y))
        .collect();
    EncodedPath {
        fill_type: FillType::Winding,
        ops,
    }
}

fn with_rect_clip(
    builder: &mut DrawOpBuilder,
    clip: Option<&crate::canvas::Rect>,
    draw: impl FnOnce(&mut DrawOpBuilder),
) {
    match clip {
        Some(r) => {
            let r4 = Rect4 {
                x: r.x0 as f32,
                y: r.y0 as f32,
                width: r.width() as f32,
                height: r.height() as f32,
            };
            builder.push(DrawOp::Save);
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
            draw(builder);
            builder.push(DrawOp::Restore);
        }
        None => draw(builder),
    }
}

fn glyph_stroke_paint(stroke: &TextStroke) -> PaintSpec {
    PaintSpec {
        fill: FillSpec::Solid(super::color_token_to_rgba(&stroke.color)),
        style: PaintStyle::Stroke,
        stroke: Some(StrokeSpec {
            width: stroke.width,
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
    }
}

pub fn render_text(ctx: &mut RenderCtx, item: &TextDisplayItem) -> Result<(), RenderError> {
    if let Some(layers) = item.text_fill.as_ref()
        && layers
            .iter()
            .any(|layer| matches!(layer, BackgroundFill::Image { .. }))
    {
        return render_clipped_background_text(ctx, item, layers);
    }
    let raster = rasterize_glyphs(
        &item.text,
        &item.style,
        item.wrap_width,
        item.allow_wrap,
        item.truncate,
        ctx.font_db,
    );

    let stroke_paint = item.style.text_stroke;
    let faux_extra = crate::text::faux_bold_stroke_extra(ctx.font_db, &item.style);
    let paint_passes = {
        let builder = &mut ctx.builder;
        text_fill_specs(item, &raster.lines)
            .into_iter()
            .map(|(clip, fills)| {
                (
                    clip,
                    fills
                        .iter()
                        .map(|fill| builder.intern_paint(PaintSpec::fill_aa(fill.clone())))
                        .collect::<Vec<_>>(),
                )
            })
            .collect::<Vec<_>>()
    };
    let first_paint = || paint_passes.first().and_then(|(_, p)| p.first()).copied();

    let builder = &mut ctx.builder;

    let content_w = (item.bounds.width - item.pad_left - item.pad_right).max(0.0);
    let pad_y = if item.inline_bg { 0.0 } else { item.pad_top };

    if item.style.underline
        && let Some(m) = raster.metrics
        && m.stroke_size > 0.0
        && let Some(paint_id) = first_paint()
    {
        for line in &raster.lines {
            let line_x_shift =
                compute_line_x_shift(line.width, content_w, item.style.text_align);
            builder.push(DrawOp::Rect {
                rect: Rect4 {
                    x: item.bounds.x + item.pad_left + line_x_shift,
                    y: item.bounds.y + pad_y + line.y - m.underline_offset,
                    width: line.width,
                    height: m.stroke_size,
                },
                paint: paint_id,
            });
        }
    }

    for line in &raster.lines {
        let line_x_shift = compute_line_x_shift(line.width, content_w, item.style.text_align);
        for pos in &line.positions {
            let glyph_data = match raster.glyphs.get(&pos.cache_key) {
                Some(data) => data,
                None => continue,
            };
            let abs_x = item.bounds.x + item.pad_left + line_x_shift + pos.x;
            let abs_y = item.bounds.y + pad_y + pos.y;

            match glyph_data {
                GlyphData::Outline(commands, upem) => {
                    let draw_scale = item.style.text_px / *upem;
                    let unscale = *upem / item.style.text_px;
                    let stroke_paint_id = stroke_paint.as_ref().map(|stroke| {
                        let mut spec = glyph_stroke_paint(stroke);
                        if let Some(ref mut st) = spec.stroke
                            && !text_fill_is_shader(item)
                        {
                            st.width += faux_extra;
                            st.width *= unscale;
                        }
                        builder.intern_paint(spec)
                    });
                    if text_fill_is_shader(item) {
                        let encoded =
                            build_glyph_path_placed(commands, unscale, draw_scale, abs_x, abs_y);
                        let path_id = builder.intern_path(encoded);
                        for (clip, paints) in paint_passes.iter() {
                            with_rect_clip(builder, clip.as_ref(), |b| {
                                for &paint in paints {
                                    b.push(DrawOp::DrawPath {
                                        path: path_id,
                                        paint,
                                    });
                                }
                            });
                        }
                        if let Some(sp) = stroke_paint_id {
                            builder.push(DrawOp::DrawPath {
                                path: path_id,
                                paint: sp,
                            });
                        }
                        continue;
                    }
                    let encoded = build_glyph_path_placed(commands, unscale, 1.0, 0.0, 0.0);
                    let path_id = builder.intern_path(encoded);
                    builder.push(DrawOp::Save);
                    builder.push(DrawOp::Translate { x: abs_x, y: abs_y });
                    if (draw_scale - 1.0).abs() > f32::EPSILON {
                        builder.push(DrawOp::Scale {
                            x: draw_scale,
                            y: draw_scale,
                        });
                    }
                    for (clip, paints) in paint_passes.iter() {
                        with_rect_clip(builder, clip.as_ref(), |b| {
                            for &paint in paints {
                                b.push(DrawOp::DrawPath {
                                    path: path_id,
                                    paint,
                                });
                            }
                        });
                    }
                    if let Some(sp) = stroke_paint_id {
                        builder.push(DrawOp::DrawPath {
                            path: path_id,
                            paint: sp,
                        });
                    }
                    builder.push(DrawOp::Restore);
                }
                GlyphData::ColorImage {
                    rgba,
                    width,
                    height,
                    placement_left,
                    placement_top,
                } => {
                    let id = GeneratedImageId(pos.cache_key);
                    ctx.generated_images
                        .insert(id, *width, *height, std::sync::Arc::from(rgba.as_slice()))
                        .map_err(|e| RenderError::Platform(e.to_string()))?;
                    let ix = abs_x + *placement_left as f32;
                    let iy = abs_y - *placement_top as f32;
                    builder.push(DrawOp::Image {
                        image: ImageRef::Generated { id },
                        x: ix,
                        y: iy,
                        paint: first_paint(),
                    });
                }
            }
        }
    }
    Ok(())
}

fn render_clipped_background_text(
    ctx: &mut RenderCtx,
    item: &TextDisplayItem,
    layers: &[BackgroundFill],
) -> Result<(), RenderError> {
    let raster = rasterize_glyphs(
        &item.text,
        &item.style,
        item.wrap_width,
        item.allow_wrap,
        item.truncate,
        ctx.font_db,
    );
    let bg_box = clipped_text_ink_box(item, &raster);
    ctx.builder.push(DrawOp::Save);
    let _ = emit_glyph_clip(ctx, item, &raster);
    super::paint_background_box(
        ctx.builder,
        ctx.catalog,
        bg_box,
        layers,
        &item.background_border_radius,
        item.background_blend_mode,
    );
    ctx.builder.push(DrawOp::Restore);
    Ok(())
}

fn clipped_text_ink_box(
    item: &TextDisplayItem,
    raster: &crate::text::TextRasterization,
) -> DisplayRect {
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for line in &raster.lines {
        let line_x_shift =
            compute_line_x_shift(line.width, item.bounds.width, item.style.text_align);
        for pos in &line.positions {
            let Some(GlyphData::Outline(commands, upem)) = raster.glyphs.get(&pos.cache_key) else {
                continue;
            };
            let draw_scale = item.style.text_px / *upem;
            let unscale = *upem / item.style.text_px;
            let (bx, by, bw, bh) = outline_bounds(commands, unscale);
            let gx = item.bounds.x + line_x_shift + pos.x + bx * draw_scale;
            let gy = item.bounds.y + pos.y + by * draw_scale;
            if bw <= 0.0 || bh <= 0.0 {
                continue;
            }
            min_x = min_x.min(gx);
            min_y = min_y.min(gy);
            max_x = max_x.max(gx + bw * draw_scale);
            max_y = max_y.max(gy + bh * draw_scale);
        }
    }
    if min_x.is_finite() && max_x > min_x && max_y > min_y {
        DisplayRect {
            x: min_x,
            y: min_y,
            width: max_x - min_x,
            height: max_y - min_y,
        }
    } else {
        text_background_box(item, &raster.lines)
    }
}

fn emit_glyph_clip(
    ctx: &mut RenderCtx,
    item: &TextDisplayItem,
    raster: &crate::text::TextRasterization,
) -> Result<(), RenderError> {
    ctx.builder.push(DrawOp::BeginPath);
    for line in &raster.lines {
        let line_x_shift =
            compute_line_x_shift(line.width, item.bounds.width, item.style.text_align);
        for pos in &line.positions {
            let Some(glyph_data) = raster.glyphs.get(&pos.cache_key) else {
                continue;
            };
            let abs_x = item.bounds.x + line_x_shift + pos.x;
            let abs_y = item.bounds.y + pos.y;
            let builder = &mut ctx.builder;
            let GlyphData::Outline(commands, upem) = glyph_data else {
                continue;
            };
            let draw_scale = item.style.text_px / *upem;
            let s = (*upem / item.style.text_px) * draw_scale;
            for command in commands {
                builder.push(DrawOp::Path(map_glyph_command(command, s, abs_x, abs_y)));
            }
        }
    }
    ctx.builder.push(DrawOp::ClipPath {
        anti_alias: true,
        fill_type: FillType::Winding,
    });
    Ok(())
}

fn render_text_with_unit_overrides(
    ctx: &mut RenderCtx,
    item: &TextDisplayItem,
) -> Result<(), RenderError> {
    let batch = item.text_unit_overrides.as_ref().unwrap();
    let rendered = apply_text_transform(&item.text, item.style.text_transform);
    let raster = rasterize_glyphs(
        &item.text,
        &item.style,
        item.wrap_width,
        item.allow_wrap,
        false,
        ctx.font_db,
    );

    let base_rgba = super::color_token_to_rgba(&item.style.color);
    let text_align = item.style.text_align;
    let units = describe_text_unit_ranges(&rendered, batch.granularity);

    for (index, unit_range) in units.into_iter().enumerate() {
        let ov = batch
            .overrides
            .get(index)
            .cloned()
            .unwrap_or_else(TextUnitOverride::default);
        let opacity = ov.opacity.unwrap_or(1.0).clamp(0.0, 1.0);
        if opacity <= 0.0 {
            continue;
        }

        let unit_rgba = ov
            .color
            .as_ref()
            .map(super::color_token_to_rgba)
            .unwrap_or(base_rgba);
        let unit_paint = PaintSpec::fill_aa(FillSpec::Solid(unit_rgba));

        let mut min_x: f32 = f32::INFINITY;
        let mut min_y: f32 = f32::INFINITY;
        let mut max_x: f32 = f32::NEG_INFINITY;
        let mut max_y: f32 = f32::NEG_INFINITY;

        struct GlyphEntry {
            encoded: Option<EncodedPath>,
            cache_key: u64,
            abs_x: f32,
            abs_y: f32,
            scale: f32,
            ix: f32,
            iy: f32,
        }

        let mut entries: Vec<GlyphEntry> = Vec::new();

        for line in &raster.lines {
            let line_x_shift = compute_line_x_shift(line.width, item.bounds.width, text_align);
            for pos in &line.positions {
                if !ranges_overlap(pos.byte_range.clone(), unit_range.clone()) {
                    continue;
                }
                let glyph_data = match raster.glyphs.get(&pos.cache_key) {
                    Some(d) => d,
                    None => continue,
                };
                let abs_x = item.bounds.x + line_x_shift + pos.x;
                let abs_y = item.bounds.y + pos.y;

                match glyph_data {
                    GlyphData::Outline(commands, upem) => {
                        let draw_scale = item.style.text_px / *upem;
                        let unscale = *upem / item.style.text_px;
                        let encoded = build_glyph_path_placed(commands, unscale, 1.0, 0.0, 0.0);
                        let (bx, by, bw, bh) = outline_bounds(commands, unscale);
                        let gx = abs_x + bx * draw_scale;
                        let gy = abs_y + by * draw_scale;
                        if bw > 0.0 && bh > 0.0 {
                            min_x = min_x.min(gx);
                            min_y = min_y.min(gy);
                            max_x = max_x.max(gx + bw * draw_scale);
                            max_y = max_y.max(gy + bh * draw_scale);
                        }
                        entries.push(GlyphEntry {
                            encoded: Some(encoded),
                            cache_key: pos.cache_key,
                            abs_x,
                            abs_y,
                            scale: draw_scale,
                            ix: 0.0,
                            iy: 0.0,
                        });
                    }
                    GlyphData::ColorImage {
                        rgba,
                        width: im_w,
                        height: im_h,
                        placement_left,
                        placement_top,
                    } => {
                        let id = GeneratedImageId(pos.cache_key);
                        ctx.generated_images
                            .insert(id, *im_w, *im_h, std::sync::Arc::from(rgba.as_slice()))
                            .map_err(|e| RenderError::Platform(e.to_string()))?;
                        let ix = abs_x + *placement_left as f32;
                        let iy = abs_y - *placement_top as f32;
                        let iw = *im_w as f32;
                        let ih = *im_h as f32;
                        min_x = min_x.min(ix);
                        min_y = min_y.min(iy);
                        max_x = max_x.max(ix + iw);
                        max_y = max_y.max(iy + ih);

                        entries.push(GlyphEntry {
                            encoded: None,
                            cache_key: pos.cache_key,
                            abs_x,
                            abs_y,
                            scale: 1.0,
                            ix,
                            iy,
                        });
                    }
                }
            }
        }

        if entries.is_empty() || min_x.is_infinite() || min_y.is_infinite() {
            continue;
        }

        let translate_x = ov.translate_x.unwrap_or(0.0);
        let translate_y = ov.translate_y.unwrap_or(0.0);
        let scale = ov.scale.unwrap_or(1.0);
        let rotation_deg = ov.rotation_deg.unwrap_or(0.0);
        let pivot_x = (min_x + max_x) * 0.5;
        let pivot_y = (min_y + max_y) * 0.5;

        let builder = &mut ctx.builder;
        let unit_paint_id = builder.intern_paint(unit_paint);

        builder.push(DrawOp::Save);
        builder.push(DrawOp::Translate {
            x: pivot_x + translate_x,
            y: pivot_y + translate_y,
        });
        if rotation_deg != 0.0 {
            builder.push(DrawOp::Rotate {
                degrees: rotation_deg,
                cx: 0.0,
                cy: 0.0,
            });
        }
        if (scale - 1.0).abs() > f32::EPSILON {
            builder.push(DrawOp::Scale { x: scale, y: scale });
        }
        builder.push(DrawOp::Translate {
            x: -pivot_x,
            y: -pivot_y,
        });

        if opacity < 1.0 {
            let alpha_paint = PaintSpec::fill_aa(FillSpec::Solid([1.0, 1.0, 1.0, opacity]));
            let alpha_id = builder.intern_paint(alpha_paint);
            let bw = (max_x - min_x).ceil().max(1.0);
            let bh = (max_y - min_y).ceil().max(1.0);
            builder.push(DrawOp::SaveLayer {
                bounds: Some(Rect4 {
                    x: min_x,
                    y: min_y,
                    width: bw,
                    height: bh,
                }),
                paint: Some(alpha_id),
                alpha: 1.0,
                backdrop: false,
            });
        }

        for entry in &entries {
            if let Some(ref encoded) = entry.encoded {
                let path_id = builder.intern_path(encoded.clone());
                builder.push(DrawOp::Save);
                builder.push(DrawOp::Translate {
                    x: entry.abs_x,
                    y: entry.abs_y,
                });
                if (entry.scale - 1.0).abs() > f32::EPSILON {
                    builder.push(DrawOp::Scale {
                        x: entry.scale,
                        y: entry.scale,
                    });
                }
                builder.push(DrawOp::DrawPath {
                    path: path_id,
                    paint: unit_paint_id,
                });
                builder.push(DrawOp::Restore);
            } else {
                let id = GeneratedImageId(entry.cache_key);
                builder.push(DrawOp::Image {
                    image: ImageRef::Generated { id },
                    x: entry.ix,
                    y: entry.iy,
                    paint: Some(unit_paint_id),
                });
            }
        }

        if opacity < 1.0 {
            builder.push(DrawOp::Restore);
        }
        builder.push(DrawOp::Restore);
    }

    Ok(())
}

fn outline_bounds(commands: &[Command], scale: f32) -> (f32, f32, f32, f32) {
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    let mut track = |x: f32, y: f32| {
        min_x = min_x.min(x);
        min_y = min_y.min(y);
        max_x = max_x.max(x);
        max_y = max_y.max(y);
    };
    for cmd in commands {
        match cmd {
            Command::MoveTo(p) | Command::LineTo(p) => track(p.x * scale, -p.y * scale),
            Command::QuadTo(c, p) => {
                track(c.x * scale, -c.y * scale);
                track(p.x * scale, -p.y * scale);
            }
            Command::CurveTo(c1, c2, p) => {
                track(c1.x * scale, -c1.y * scale);
                track(c2.x * scale, -c2.y * scale);
                track(p.x * scale, -p.y * scale);
            }
            Command::Close => {}
        }
    }
    if min_x.is_infinite() {
        return (0.0, 0.0, 0.0, 0.0);
    }
    (min_x, min_y, max_x - min_x, max_y - min_y)
}

fn inline_background_box(item: &TextDisplayItem, raster: &crate::text::TextRasterization) -> DisplayRect {
    let (a, d) = raster
        .metrics
        .map_or((0.0, 0.0), |m| (m.ascent, m.descent));
    let mut top = f32::INFINITY;
    let mut bottom = f32::NEG_INFINITY;
    for line in &raster.lines {
        let baseline = item.bounds.y + line.y;
        top = top.min(baseline - a - item.pad_top);
        bottom = bottom.max(baseline + d + item.pad_bottom);
    }
    if top >= bottom || top.is_nan() || bottom.is_nan() {
        return item.bounds;
    }
    DisplayRect {
        x: item.bounds.x,
        y: top,
        width: item.bounds.width + item.pad_left + item.pad_right,
        height: bottom - top,
    }
}

pub fn render_text_with_shadows(
    ctx: &mut RenderCtx,
    item: &TextDisplayItem,
) -> Result<(), RenderError> {
    if item.text_fill.is_none() {
        let bg_box = if item.inline_bg && (!item.background.is_empty() || item.border_ring.is_some())
        {
            let raster = rasterize_glyphs(
                &item.text,
                &item.style,
                item.wrap_width,
                item.allow_wrap,
                item.truncate,
                ctx.font_db,
            );
            inline_background_box(item, &raster)
        } else {
            item.bounds
        };
        super::paint_background_box(
            ctx.builder,
            ctx.catalog,
            bg_box,
            &item.background,
            &item.background_border_radius,
            item.background_blend_mode,
        );
        if let Some(ring) = &item.border_ring {
            let outer = if item.inline_bg {
                bg_box.outset(ring.widths[3], ring.widths[0], ring.widths[1], ring.widths[2])
            } else {
                bg_box
            };
            super::items::draw_node_border(
                ctx.builder,
                &super::items::kurbo_rect(outer),
                &ring.radius,
                None,
                Some(ring.widths[0]),
                Some(ring.widths[1]),
                Some(ring.widths[2]),
                Some(ring.widths[3]),
                None,
                ring.colors,
                ring.style,
                None,
            );
        }
    }
    for shadow in &item.drop_shadow {
        let (left, top, right, bottom) = shadow.outsets();
        let shadow_bounds = item.bounds.outset(left, top, right, bottom);
        let (image_filter, _color) = drop_shadow_to_image_filter(shadow);
        let paint_id = ctx
            .builder
            .intern_paint(super::filter_layer_paint(image_filter));
        ctx.builder.push(DrawOp::SaveLayer {
            bounds: Some(display_rect_to_rect4(shadow_bounds)),
            paint: Some(paint_id),
            alpha: 1.0,
            backdrop: false,
        });
        render_text_body(ctx, item)?;
        ctx.builder.push(DrawOp::Restore);
    }

    for shadow in &item.text_shadows {
        if shadow.blur_sigma.abs() <= f32::EPSILON {
            let mut shadow_item = item.clone();
            shadow_item.bounds = item.bounds.translate(shadow.offset_x, shadow.offset_y);
            shadow_item.style.color = shadow.color;
            shadow_item.style.text_stroke = None;
            shadow_item.drop_shadow.clear();
            shadow_item.text_shadows.clear();
            if let Some(batch) = &mut shadow_item.text_unit_overrides {
                for unit in &mut batch.overrides {
                    unit.color = Some(shadow.color);
                }
            }
            render_text_body(ctx, &shadow_item)?;
        }
    }

    let blurred: Vec<&crate::style::TextShadow> = item
        .text_shadows
        .iter()
        .filter(|s| s.blur_sigma > f32::EPSILON)
        .collect();
    if !blurred.is_empty() {
        let suffix = suffix_max_outsets(&blurred);
        render_blurred_shadow_chain(ctx, item, &blurred, &suffix, 0)?;
    } else {
        render_text_body(ctx, item)?;
    }
    Ok(())
}

fn suffix_max_outsets(shadows: &[&crate::style::TextShadow]) -> Vec<(f32, f32, f32, f32)> {
    let mut suffix: Vec<(f32, f32, f32, f32)> = Vec::with_capacity(shadows.len());
    let mut acc: Option<(f32, f32, f32, f32)> = None;
    for shadow in shadows.iter().rev() {
        let (l, t, r, b) = shadow.outsets();
        acc = Some(match acc {
            Some((al, at, ar, ab)) => (al.max(l), at.max(t), ar.max(r), ab.max(b)),
            None => (l, t, r, b),
        });
        suffix.push(acc.unwrap());
    }
    suffix.reverse();
    suffix
}

fn render_blurred_shadow_chain(
    ctx: &mut RenderCtx,
    item: &TextDisplayItem,
    blurred: &[&crate::style::TextShadow],
    suffix_max: &[(f32, f32, f32, f32)],
    level: usize,
) -> Result<(), RenderError> {
    let shadow = blurred[level];
    let (left, top, right, bottom) = suffix_max[level];
    let shadow_bounds = item.bounds.outset(left, top, right, bottom);
    let image_filter = ImageFilterSpec::DropShadow {
        dx: shadow.offset_x,
        dy: shadow.offset_y,
        sigma_x: shadow.blur_sigma,
        sigma_y: shadow.blur_sigma,
        color: super::color_token_to_rgba(&shadow.color),
        keep_content: true,
    };
    let paint_id = ctx
        .builder
        .intern_paint(super::filter_layer_paint(image_filter));
    ctx.builder.push(DrawOp::SaveLayer {
        bounds: Some(display_rect_to_rect4(shadow_bounds)),
        paint: Some(paint_id),
        alpha: 1.0,
        backdrop: false,
    });
    let result = if level + 1 < blurred.len() {
        render_blurred_shadow_chain(ctx, item, blurred, suffix_max, level + 1)
    } else {
        render_text_body(ctx, item)
    };
    ctx.builder.push(DrawOp::Restore);
    result
}

fn render_text_body(ctx: &mut RenderCtx, item: &TextDisplayItem) -> Result<(), RenderError> {
    if let Some(fragments) = &item.fragments
        && item.text_unit_overrides.is_none()
    {
        for fragment in fragments.iter() {
            let Some(text) = item.text.get(fragment.start..fragment.end) else {
                continue;
            };
            let mut piece = item.clone();
            piece.fragments = None;
            piece.text = text.to_string();
            piece.bounds = DisplayRect {
                x: item.bounds.x + fragment.rect.x,
                y: item.bounds.y + fragment.rect.y,
                width: fragment.rect.width,
                height: fragment.rect.height,
            };
            piece.allow_wrap = false;
            piece.truncate = false;
            piece.style.text_align = crate::style::TextAlign::Left;
            render_text(ctx, &piece)?;
        }
        return Ok(());
    }
    if item.text_unit_overrides.is_some() {
        render_text_with_unit_overrides(ctx, item)
    } else {
        render_text(ctx, item)
    }
}
