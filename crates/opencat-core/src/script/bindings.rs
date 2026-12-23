
#[macro_export]
macro_rules! for_each_binding {
    ($rec:ident $id:ident $store:ident $binding:ident) => {

        $binding! { node $rec $id write_style_value ($id: &str, property: String, value: serde_json::Value) {
            $rec . write_style_value($id, &property, value);
        }}


        $binding! { node $rec $id canvas_save ($id: &str) {
            $rec . record_draw_op($id, DrawOp::Save);
        }}
        $binding! { node $rec $id canvas_restore ($id: &str) {
            $rec . record_draw_op($id, DrawOp::Restore);
        }}
        $binding! { node $rec $id canvas_restore_to_count ($id: &str, count: i32) {
            $rec . record_draw_op($id, DrawOp::RestoreToCount { count: count.max(1) });
        }}
        $binding! { node $rec $id canvas_translate ($id: &str, x: f32, y: f32) {
            $rec . record_draw_op($id, DrawOp::Translate { x, y });
        }}
        $binding! { node $rec $id canvas_scale ($id: &str, x: f32, y: f32) {
            $rec . record_draw_op($id, DrawOp::Scale { x, y });
        }}
        $binding! { node $rec $id canvas_rotate ($id: &str, degrees: f32) {
            $rec . record_draw_op($id, DrawOp::Rotate { degrees, cx: 0.0, cy: 0.0 });
        }}
        $binding! { node $rec $id canvas_clip_rect ($id: &str, x: f32, y: f32, width: f32, height: f32, anti_alias: bool) {
            $rec . record_draw_op($id, DrawOp::BeginPath);
            $rec . record_draw_op($id, DrawOp::Path(PathOp::AddRect { x, y, width, height }));
            $rec . record_draw_op($id, DrawOp::ClipPath { anti_alias, fill_type: Default::default() });
        }}
        $binding! { node $rec $id canvas_draw_line ($id: &str, x0: f32, y0: f32, x1: f32, y1: f32) {
            $rec . record_draw_op($id, DrawOp::BeginPath);
            $rec . record_draw_op($id, DrawOp::Path(PathOp::MoveTo { x: x0, y: y0 }));
            $rec . record_draw_op($id, DrawOp::Path(PathOp::LineTo { x: x1, y: y1 }));
            $rec . record_draw_op($id, DrawOp::StrokePath);
        }}

        $binding! { node $rec $id canvas_fill_circle ($id: &str, cx: f32, cy: f32, radius: f32) {
            $rec . record_draw_op($id, DrawOp::BeginPath);
            $rec . record_draw_op($id, DrawOp::Path(PathOp::AddOval {
                x: cx - radius, y: cy - radius,
                width: radius * 2.0, height: radius * 2.0,
            }));
            $rec . record_draw_op($id, DrawOp::FillPath);
        }}
        $binding! { node $rec $id canvas_stroke_circle ($id: &str, cx: f32, cy: f32, radius: f32) {
            $rec . record_draw_op($id, DrawOp::BeginPath);
            $rec . record_draw_op($id, DrawOp::Path(PathOp::AddOval {
                x: cx - radius, y: cy - radius,
                width: radius * 2.0, height: radius * 2.0,
            }));
            $rec . record_draw_op($id, DrawOp::StrokePath);
        }}
        $binding! { node $rec $id canvas_fill_rrect ($id: &str, x: f32, y: f32, width: f32, height: f32, radius: f32) {
            $rec . record_draw_op($id, DrawOp::BeginPath);
            $rec . record_draw_op($id, DrawOp::Path(PathOp::AddRRect { x, y, width, height, radius }));
            $rec . record_draw_op($id, DrawOp::FillPath);
        }}
        $binding! { node $rec $id canvas_stroke_rrect ($id: &str, x: f32, y: f32, width: f32, height: f32, radius: f32) {
            $rec . record_draw_op($id, DrawOp::BeginPath);
            $rec . record_draw_op($id, DrawOp::Path(PathOp::AddRRect { x, y, width, height, radius }));
            $rec . record_draw_op($id, DrawOp::StrokePath);
        }}
        $binding! { node $rec $id canvas_begin_path ($id: &str) {
            $rec . record_draw_op($id, DrawOp::BeginPath);
        }}
        $binding! { node $rec $id canvas_move_to ($id: &str, x: f32, y: f32) {
            $rec . record_draw_op($id, DrawOp::Path(PathOp::MoveTo { x, y }));
        }}
        $binding! { node $rec $id canvas_line_to ($id: &str, x: f32, y: f32) {
            $rec . record_draw_op($id, DrawOp::Path(PathOp::LineTo { x, y }));
        }}
        $binding! { node $rec $id canvas_quad_to ($id: &str, cx: f32, cy: f32, x: f32, y: f32) {
            $rec . record_draw_op($id, DrawOp::Path(PathOp::QuadTo { cx, cy, x, y }));
        }}
        $binding! { node $rec $id canvas_cubic_to ($id: &str, c1x: f32, c1y: f32, c2x: f32, c2y: f32, x: f32, y: f32) {
            $rec . record_draw_op($id, DrawOp::Path(PathOp::CubicTo { c1x, c1y, c2x, c2y, x, y }));
        }}
        $binding! { node $rec $id canvas_close_path ($id: &str) {
            $rec . record_draw_op($id, DrawOp::Path(PathOp::Close));
        }}
        $binding! { node $rec $id canvas_path_flat ($id: &str, flat: Vec<f64>, dx: f64, dy: f64) {
            $crate::script::bindings::record_path_flat($rec, $id, &flat, dx, dy)
        }}
        $binding! { node $rec $id canvas_path_add_rect ($id: &str, x: f32, y: f32, width: f32, height: f32) {
            $rec . record_draw_op($id, DrawOp::Path(PathOp::AddRect { x, y, width, height }));
        }}
        $binding! { node $rec $id canvas_path_add_rrect ($id: &str, x: f32, y: f32, width: f32, height: f32, radius: f32) {
            $rec . record_draw_op($id, DrawOp::Path(PathOp::AddRRect { x, y, width, height, radius }));
        }}
        $binding! { node $rec $id canvas_path_add_oval ($id: &str, x: f32, y: f32, width: f32, height: f32) {
            $rec . record_draw_op($id, DrawOp::Path(PathOp::AddOval { x, y, width, height }));
        }}
        $binding! { node $rec $id canvas_path_add_arc ($id: &str, x: f32, y: f32, width: f32, height: f32, start_angle: f32, sweep_angle: f32) {
            $rec . record_draw_op($id, DrawOp::Path(PathOp::AddArc { x, y, width, height, start_angle, sweep_angle }));
        }}
        $binding! { node $rec $id canvas_fill_path ($id: &str) {
            $rec . record_draw_op($id, DrawOp::FillPath);
        }}
        $binding! { node $rec $id canvas_stroke_path ($id: &str) {
            $rec . record_draw_op($id, DrawOp::StrokePath);
        }}
        $binding! { node $rec $id canvas_stroke_arc ($id: &str, cx: f32, cy: f32, rx: f32, ry: f32, start_angle: f32, sweep_angle: f32) {
            $rec . record_draw_op($id, DrawOp::BeginPath);
            $rec . record_draw_op($id, DrawOp::Path(PathOp::AddArc {
                x: cx - rx, y: cy - ry,
                width: rx * 2.0, height: ry * 2.0,
                start_angle, sweep_angle,
            }));
            $rec . record_draw_op($id, DrawOp::StrokePath);
        }}
        $binding! { node $rec $id canvas_fill_oval ($id: &str, cx: f32, cy: f32, rx: f32, ry: f32) {
            $rec . record_draw_op($id, DrawOp::BeginPath);
            $rec . record_draw_op($id, DrawOp::Path(PathOp::AddOval {
                x: cx - rx, y: cy - ry,
                width: rx * 2.0, height: ry * 2.0,
            }));
            $rec . record_draw_op($id, DrawOp::FillPath);
        }}
        $binding! { node $rec $id canvas_fill_oval_rect ($id: &str, x: f32, y: f32, width: f32, height: f32) {
            $rec . record_draw_op($id, DrawOp::BeginPath);
            $rec . record_draw_op($id, DrawOp::Path(PathOp::AddOval { x, y, width, height }));
            $rec . record_draw_op($id, DrawOp::FillPath);
        }}
        $binding! { node $rec $id canvas_stroke_oval ($id: &str, cx: f32, cy: f32, rx: f32, ry: f32) {
            $rec . record_draw_op($id, DrawOp::BeginPath);
            $rec . record_draw_op($id, DrawOp::Path(PathOp::AddOval {
                x: cx - rx, y: cy - ry,
                width: rx * 2.0, height: ry * 2.0,
            }));
            $rec . record_draw_op($id, DrawOp::StrokePath);
        }}
        $binding! { node $rec $id svg_set_markup ($id: &str, markup: String) {
            $rec . record_canvas_svg($id, markup)
        }}
        $binding! { node $rec $id canvas_clip_path ($id: &str, anti_alias: bool) {
            $rec . record_draw_op($id, DrawOp::ClipPath { anti_alias, fill_type: Default::default() });
        }}
        $binding! { node $rec $id canvas_clip_rrect ($id: &str, x: f32, y: f32, width: f32, height: f32, radius: f32, anti_alias: bool) {
            $rec . record_draw_op($id, DrawOp::BeginPath);
            $rec . record_draw_op($id, DrawOp::Path(PathOp::AddRRect { x, y, width, height, radius }));
            $rec . record_draw_op($id, DrawOp::ClipPath { anti_alias, fill_type: Default::default() });
        }}
        $binding! { node $rec $id canvas_skew ($id: &str, sx: f32, sy: f32) {
            $rec . record_draw_op($id, DrawOp::Skew { sx, sy });
        }}
        $binding! { node $rec $id canvas_draw_image_simple ($id: &str, asset_id: String, x: f32, y: f32, alpha: f32, anti_alias: bool) {
            let _ = (alpha, anti_alias);
            $rec . record_draw_op($id, DrawOp::Image {
                image: ImageRef::Static { asset_id },
                x,
                y,
                paint: None,
            });
        }}
        $binding! { pure canvas_measure_paragraph (text: String, size: f32, family: String, weight: u32) -> serde_json::Value {
            let metrics = $crate::text::surface::surface_measure_text(&text, &family, weight as u32, size as f64, 0.0)?;
            Ok(serde_json::json!({
                "width": metrics.width as f32,
                "height": (metrics.font_ascent + metrics.font_descent) as f32,
                "ascent": metrics.font_ascent as f32,
                "descent": metrics.font_descent as f32,
            }))
        }}

        $binding! { pure canvas_glyph_paths (text: String, size: f32, family: String, weight: u32) -> serde_json::Value {
            let stack: Vec<String> = family
                .split(',')
                .map(|s| s.trim().trim_matches(|c| c == '"' || c == '\'').to_string())
                .filter(|s| !s.is_empty())
                .collect();
            let font_generic = stack.iter().rev().find_map(|name| match name.as_str() {
                "serif" => Some($crate::style::GenericFamily::Serif),
                "sans-serif" => Some($crate::style::GenericFamily::SansSerif),
                "monospace" => Some($crate::style::GenericFamily::Monospace),
                _ => None,
            });
            let style = $crate::style::ComputedTextStyle {
                text_px: size,
                font_stack: stack,
                font_generic,
                font_weight: $crate::style::FontWeight(weight as u16),
                ..Default::default()
            };
            let raster = $crate::text::rasterize_glyphs(
                &text,
                &style,
                f32::INFINITY,
                false,
                false,
                &$crate::text::script_font_db(),
            );
            let Some(line) = raster.lines.first() else {
                return Ok(serde_json::json!({ "glyphs": [], "positions": [], "width": 0.0, "ascent": size * 0.8, "descent": size * 0.2, "color": false }));
            };
            let mut has_color = false;
            let glyphs: Vec<serde_json::Value> = raster
                .glyphs
                .iter()
                .filter_map(|(key, data)| {
                    let $crate::text::GlyphData::Outline(commands, _upem) = data else {
                        has_color = true;
                        return None;
                    };
                    let ops: Vec<serde_json::Value> = commands
                        .iter()
                        .map(|cmd| match cmd {
                            cosmic_text::Command::MoveTo(p) => serde_json::json!([0, p.x, -p.y]),
                            cosmic_text::Command::LineTo(p) => serde_json::json!([1, p.x, -p.y]),
                            cosmic_text::Command::QuadTo(c, p) => {
                                serde_json::json!([2, c.x, -c.y, p.x, -p.y])
                            }
                            cosmic_text::Command::CurveTo(c1, c2, p) => serde_json::json!([
                                3, c1.x, -c1.y, c2.x, -c2.y, p.x, -p.y
                            ]),
                            cosmic_text::Command::Close => serde_json::json!([4]),
                        })
                        .collect();
                    Some(serde_json::json!({ "k": key, "ops": ops }))
                })
                .collect();
            let positions: Vec<serde_json::Value> = line
                .positions
                .iter()
                .map(|pos| {
                    serde_json::json!({ "k": pos.cache_key, "x": pos.x, "y": pos.y - line.y })
                })
                .collect();
            let (ascent, descent) = raster
                .metrics
                .map_or((size * 0.8, size * 0.2), |m| (m.ascent, m.descent));
            let (baseline_ascent, baseline_descent) = raster
                .metrics
                .map_or((ascent, descent), |m| (m.typo_ascent, m.typo_descent));
            Ok(serde_json::json!({
                "glyphs": glyphs,
                "positions": positions,
                "width": line.width,
                "ascent": ascent,
                "descent": descent,
                "baselineAscent": baseline_ascent,
                "baselineDescent": baseline_descent,
                "color": has_color,
            }))
        }}

        $binding! { cmd $store canvas_draw_image_encoded (node_id: String, data: Vec<u8>, x: f32, y: f32, alpha: f32, anti_alias: bool) -> bool {
            let _ = (alpha, anti_alias);
            if data.is_empty() {
                return Ok(false);
            }
            let (width, height, rgba) = $store.image_decode(&data)?;
            use std::hash::{Hash, Hasher};
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            data.hash(&mut hasher);
            let key = format!("g2-encoded:{}", hasher.finish());
            let image_id = $crate::ir::generated_image::GeneratedImageId::from_key(&key);
            $store.record_frame_generated_image(&node_id, image_id, x, y, width, height, std::sync::Arc::from(rgba));
            Ok(true)
        }}

        $binding! { pure oc_path_from_svg (svg: String) -> Option<Vec<f64>> {
            use tiny_skia_path::PathSegment;
            let trimmed = svg.trim_start();
            if !trimmed.starts_with('<') {
                let bez = match kurbo::BezPath::from_svg(&trimmed) {
                    Ok(bez) => bez,
                    Err(_) => return Err(anyhow::anyhow!("oc_path_from_svg: invalid path data")),
                };
                let mut flat: Vec<f64> = Vec::new();
                for el in bez.elements() {
                    match *el {
                        kurbo::PathEl::MoveTo(p) => {
                            flat.push(0.0);
                            flat.push(p.x);
                            flat.push(p.y);
                        }
                        kurbo::PathEl::LineTo(p) => {
                            flat.push(1.0);
                            flat.push(p.x);
                            flat.push(p.y);
                        }
                        kurbo::PathEl::QuadTo(c, p) => {
                            flat.push(2.0);
                            flat.push(c.x);
                            flat.push(c.y);
                            flat.push(p.x);
                            flat.push(p.y);
                        }
                        kurbo::PathEl::CurveTo(c1, c2, p) => {
                            flat.push(3.0);
                            flat.push(c1.x);
                            flat.push(c1.y);
                            flat.push(c2.x);
                            flat.push(c2.y);
                            flat.push(p.x);
                            flat.push(p.y);
                        }
                        kurbo::PathEl::ClosePath => flat.push(4.0),
                    }
                }
                return Ok(if flat.is_empty() { None } else { Some(flat) });
            }
            let Some(tree) = $crate::render::svg::load_tree_markup(&svg) else {
                return Ok(None);
            };
            let mut flat: Vec<f64> = Vec::new();
            for child in tree.root().children() {
                let usvg::Node::Path(path) = child else { continue };
                for seg in path.data().segments() {
                    match seg {
                        PathSegment::MoveTo(p) => {
                            flat.push(0.0);
                            flat.push(p.x as f64);
                            flat.push(p.y as f64);
                        }
                        PathSegment::LineTo(p) => {
                            flat.push(1.0);
                            flat.push(p.x as f64);
                            flat.push(p.y as f64);
                        }
                        PathSegment::QuadTo(c, p) => {
                            flat.push(2.0);
                            flat.push(c.x as f64);
                            flat.push(c.y as f64);
                            flat.push(p.x as f64);
                            flat.push(p.y as f64);
                        }
                        PathSegment::CubicTo(c1, c2, p) => {
                            flat.push(3.0);
                            flat.push(c1.x as f64);
                            flat.push(c1.y as f64);
                            flat.push(c2.x as f64);
                            flat.push(c2.y as f64);
                            flat.push(p.x as f64);
                            flat.push(p.y as f64);
                        }
                        PathSegment::Close => flat.push(4.0),
                    }
                }
                break; // 官方签名返回单条 path：取根级第一条
            }
            Ok(if flat.is_empty() { None } else { Some(flat) })
        }}

        $binding! { node $rec $id canvas_save_layer ($id: &str, alpha: f32, bounds: Option<Vec<f32>>) {
            let bounds = match bounds {
                Some(b) => Some($crate::script::helpers::parse_image_rect("saveLayer", &b)?),
                None => None,
            };
            let bounds_rect = bounds.map(|bds| Rect4 { x: bds[0], y: bds[1], width: bds[2], height: bds[3] });
            $rec . record_draw_op($id, DrawOp::SaveLayer {
                bounds: bounds_rect,
                paint: None,
                alpha: alpha.clamp(0.0, 1.0),
                backdrop: false,
            });
            Ok::<_, anyhow::Error>(())
        }}
        $binding! { node $rec $id canvas_set_fill_style ($id: &str, color: String) {
            let color = $crate::script::helpers::parse_color(&color, "setFillStyle")?;
            $rec . record_draw_op($id, DrawOp::SetFillStyle { color });
            Ok::<_, anyhow::Error>(())
        }}
        $binding! { node $rec $id canvas_set_stroke_style ($id: &str, color: String) {
            let color = $crate::script::helpers::parse_color(&color, "setStrokeStyle")?;
            $rec . record_draw_op($id, DrawOp::SetStrokeStyle { color });
            Ok::<_, anyhow::Error>(())
        }}
        $binding! { node $rec $id canvas_set_line_width ($id: &str, width: f32) {
            $rec . record_draw_op($id, DrawOp::SetLineWidth { width: width.max(0.0) });
        }}
        $binding! { node $rec $id canvas_set_line_cap ($id: &str, cap: String) {
            let cap = line_cap_from_name(&cap)
                .ok_or_else(|| $crate::script::helpers::script_error("setLineCap", format!("unsupported line cap `{cap}`")))?;
            $rec . record_draw_op($id, DrawOp::SetLineCap { cap });
            Ok::<_, anyhow::Error>(())
        }}
        $binding! { node $rec $id canvas_set_line_join ($id: &str, join: String) {
            let join = line_join_from_name(&join)
                .ok_or_else(|| $crate::script::helpers::script_error("setLineJoin", format!("unsupported line join `{join}`")))?;
            $rec . record_draw_op($id, DrawOp::SetLineJoin { join });
            Ok::<_, anyhow::Error>(())
        }}
        $binding! { node $rec $id canvas_set_line_dash ($id: &str, intervals: Vec<f32>, phase: f32) {
            if intervals.is_empty() {
                $rec . record_draw_op($id, DrawOp::ClearLineDash);
            } else {
                $rec . record_canvas_op($id, $crate::script::canvas_op::CanvasOp::SetLineDash { intervals, phase });
            }
        }}
        $binding! { node $rec $id canvas_clear_line_dash ($id: &str) {
            $rec . record_draw_op($id, DrawOp::ClearLineDash);
        }}
        $binding! { node $rec $id canvas_reset ($id: &str) {
            $rec . reset_canvas($id);
        }}
        $binding! { node $rec $id canvas_set_style_gradient (
            $id: &str, stroke: bool, x0: f32, y0: f32, x1: f32, y1: f32,
            offsets: Vec<f32>, colors: Vec<String>
        ) {
            let stops = $crate::script::bindings::encode_gradient_stops(&offsets, &colors)?;
            $rec . record_canvas_op($id, $crate::script::canvas_op::CanvasOp::SetStyleLinearGradient {
                stroke,
                start: [x0, y0],
                end: [x1, y1],
                stops,
            });
        }}
        $binding! { node $rec $id canvas_set_style_radial_gradient (
            $id: &str, stroke: bool, x0: f32, y0: f32, r0: f32, x1: f32, y1: f32, r1: f32,
            offsets: Vec<f32>, colors: Vec<String>
        ) {
            let stops = $crate::script::bindings::encode_gradient_stops(&offsets, &colors)?;
            $rec . record_canvas_op($id, $crate::script::canvas_op::CanvasOp::SetStyleRadialGradient {
                stroke,
                start: [x0, y0, r0],
                end: [x1, y1, r1],
                stops,
            });
        }}
        $binding! { node $rec $id canvas_set_global_alpha ($id: &str, alpha: f32) {
            $rec . record_draw_op($id, DrawOp::SetGlobalAlpha { alpha: alpha.clamp(0.0, 1.0) });
        }}
        $binding! { node $rec $id canvas_set_shadow ($id: &str, color: String, blur: f32, dx: f32, dy: f32) {
            let c = $crate::script::helpers::parse_color(&color, "shadowColor")?;
            $rec . record_canvas_op($id, $crate::script::canvas_op::CanvasOp::SetShadow { color: c, blur, dx, dy });
        }}
        $binding! { node $rec $id canvas_begin_shadow_layer ($id: &str) {
            $rec . record_canvas_op($id, $crate::script::canvas_op::CanvasOp::BeginShadowLayer);
        }}
        $binding! { node $rec $id canvas_set_anti_alias ($id: &str, enabled: bool) {
            $rec . record_draw_op($id, DrawOp::SetAntiAlias { enabled });
        }}
        $binding! { node $rec $id canvas_set_blend_mode ($id: &str, mode: u8) {
            let mode = $crate::ir::draw_encoding::decode_blend_mode(mode)
                .ok_or_else(|| $crate::script::helpers::script_error("globalCompositeOperation", format!("unsupported blend mode `{mode}`")))?;
            $rec . record_draw_op($id, DrawOp::SetBlendMode { mode });
            Ok::<_, anyhow::Error>(())
        }}
        $binding! { node $rec $id canvas_set_ctx_filter ($id: &str, sigma: f32) {
            $rec . record_canvas_op($id, $crate::script::canvas_op::CanvasOp::SetCtxFilter { sigma: sigma.max(0.0) });
        }}
        $binding! { node $rec $id canvas_clear ($id: &str, color: Option<String>) {
            let color = match color {
                Some(c) => {
                    let c = $crate::script::helpers::parse_color(&c, "clear")?;
                    Some(ColorF32 {
                        r: c.r as f32 / 255.0,
                        g: c.g as f32 / 255.0,
                        b: c.b as f32 / 255.0,
                        a: c.a as f32 / 255.0,
                    })
                }
                None => None,
            };
            $rec . record_draw_op($id, DrawOp::Clear {
                color: color.unwrap_or(ColorF32::TRANSPARENT),
            });
            Ok::<_, anyhow::Error>(())
        }}
        $binding! { node $rec $id canvas_draw_paint ($id: &str, color: String, anti_alias: bool) {
            let _color = $crate::script::helpers::parse_color(&color, "drawPaint")?;
            $rec . record_draw_op($id, DrawOp::Paint {
                paint: PaintId(u32::MAX),
            });
            Ok::<_, anyhow::Error>(())
        }}
        $binding! { node $rec $id canvas_fill_rect ($id: &str, x: f32, y: f32, width: f32, height: f32, color: String) {
            let color = $crate::script::helpers::parse_color(&color, "fillRect")?;
            $rec . record_draw_op($id, DrawOp::SetFillStyle { color });
            $rec . record_draw_op($id, DrawOp::BeginPath);
            $rec . record_draw_op($id, DrawOp::Path(PathOp::AddRect { x, y, width, height }));
            $rec . record_draw_op($id, DrawOp::FillPath);
            Ok::<_, anyhow::Error>(())
        }}
        $binding! { node $rec $id canvas_stroke_rect ($id: &str, x: f32, y: f32, width: f32, height: f32, color: String, stroke_width: f32) {
            let color = $crate::script::helpers::parse_color(&color, "strokeRect")?;
            $rec . record_draw_op($id, DrawOp::SetStrokeStyle { color });
            $rec . record_draw_op($id, DrawOp::SetLineWidth { width: stroke_width.max(0.0) });
            $rec . record_draw_op($id, DrawOp::BeginPath);
            $rec . record_draw_op($id, DrawOp::Path(PathOp::AddRect { x, y, width, height }));
            $rec . record_draw_op($id, DrawOp::StrokePath);
            Ok::<_, anyhow::Error>(())
        }}
        $binding! { node $rec $id canvas_draw_image ($id: &str, asset_id: String, values: Vec<f32>, fit: String, alpha: f32, anti_alias: bool) {
            let _object_fit = object_fit_from_name(&fit)
                .ok_or_else(|| $crate::script::helpers::script_error("drawImage", format!("unsupported objectFit `{fit}`")))?;
            let src_rect = if values.len() < 4 {
                Err($crate::script::helpers::script_error("drawImageRect", "expected destination rect as [x, y, width, height]".to_string()))
            } else {
                match values.len() {
                    4 => Ok(None),
                    8.. => Ok(Some($crate::script::helpers::parse_image_rect("drawImageRect", &values[4..8])?)),
                    _ => Err($crate::script::helpers::script_error("drawImageRect", "expected either 4 or 8 image rect values".to_string())),
                }
            }?;
            let img_ref = ImageRef::Static { asset_id };
            let dst = Rect4 { x: values[0], y: values[1], width: values[2], height: values[3] };
            let src = src_rect.map(|s| Rect4 { x: s[0], y: s[1], width: s[2], height: s[3] });
            $rec . record_draw_op($id, DrawOp::ImageRect {
                image: img_ref,
                src,
                dst,
                paint: None,
            });
            Ok::<_, anyhow::Error>(())
        }}
        $binding! { node $rec $id canvas_draw_image_bytes ($id: &str, bytes: Vec<u8>, values: Vec<f32>, alpha: f32, anti_alias: bool) {
            let _ = anti_alias;
            if values.len() < 4 {
                return Err($crate::script::helpers::script_error(
                    "drawImage",
                    "expected destination rect as [x, y, width, height]".to_string(),
                ));
            }
            let dst = Rect4 { x: values[0], y: values[1], width: values[2], height: values[3] };
            let src = match values.len() {
                8.. => Some(Rect4 { x: values[4], y: values[5], width: values[6], height: values[7] }),
                _ => None,
            };
            $rec . record_canvas_op($id, $crate::script::canvas_op::CanvasOp::Image {
                bytes,
                src,
                dst,
                alpha,
            });
            Ok::<_, anyhow::Error>(())
        }}
        $binding! { node $rec $id canvas_draw_arc ($id: &str, cx: f32, cy: f32, rx: f32, ry: f32, start_angle: f32, sweep_angle: f32) {
            $rec . record_draw_op($id, DrawOp::Arc {
                rect: Rect4 { x: cx - rx, y: cy - ry, width: rx * 2.0, height: ry * 2.0 },
                start: start_angle,
                sweep: sweep_angle,
                use_center: false,
                paint: PaintId(u32::MAX),
            });
            Ok::<_, anyhow::Error>(())
        }}
        $binding! { node $rec $id canvas_draw_arc_to_center ($id: &str, cx: f32, cy: f32, rx: f32, ry: f32, start_angle: f32, sweep_angle: f32) {
            $rec . record_draw_op($id, DrawOp::Arc {
                rect: Rect4 { x: cx - rx, y: cy - ry, width: rx * 2.0, height: ry * 2.0 },
                start: start_angle,
                sweep: sweep_angle,
                use_center: true,
                paint: PaintId(u32::MAX),
            });
            Ok::<_, anyhow::Error>(())
        }}
        $binding! { node $rec $id canvas_draw_points ($id: &str, mode: String, points: Vec<f32>) {
            let _ = (points, mode);
            Ok::<_, anyhow::Error>(())
        }}
        $binding! { node $rec $id canvas_fill_drrect ($id: &str, coords: Vec<f32>) {
            let (outer_x, outer_y, outer_width, outer_height, outer_radius,
                 inner_x, inner_y, inner_width, inner_height, inner_radius) =
                $crate::script::helpers::parse_drrect("fillDRRect", &coords)?;
            $rec . record_draw_op($id, DrawOp::DRRect {
                outer: DRRectSpec {
                    rect: Rect4 { x: outer_x, y: outer_y, width: outer_width, height: outer_height },
                    radii: Radii4::uniform(outer_radius),
                },
                inner: DRRectSpec {
                    rect: Rect4 { x: inner_x, y: inner_y, width: inner_width, height: inner_height },
                    radii: Radii4::uniform(inner_radius),
                },
                paint: PaintId(u32::MAX),
            });
            Ok::<_, anyhow::Error>(())
        }}
        $binding! { node $rec $id canvas_stroke_drrect ($id: &str, coords: Vec<f32>) {
            let (outer_x, outer_y, outer_width, outer_height, outer_radius,
                 inner_x, inner_y, inner_width, inner_height, inner_radius) =
                $crate::script::helpers::parse_drrect("strokeDRRect", &coords)?;
            $rec . record_draw_op($id, DrawOp::DRRect {
                outer: DRRectSpec {
                    rect: Rect4 { x: outer_x, y: outer_y, width: outer_width, height: outer_height },
                    radii: Radii4::uniform(outer_radius),
                },
                inner: DRRectSpec {
                    rect: Rect4 { x: inner_x, y: inner_y, width: inner_width, height: inner_height },
                    radii: Radii4::uniform(inner_radius),
                },
                paint: PaintId(u32::MAX - 1),
            });
            Ok::<_, anyhow::Error>(())
        }}
        $binding! { node $rec $id canvas_concat ($id: &str, values: Vec<f32>) {
            if values.len() < 9 {
                Err($crate::script::helpers::script_error("concat", "expected 9 matrix values".to_string()))
            } else {
                let matrix = [
                    values[0], values[1], values[2],
                    values[3], values[4], values[5],
                    values[6], values[7], values[8],
                ];
                $rec . record_draw_op($id, DrawOp::Concat { matrix });
                Ok::<_, anyhow::Error>(())
            }
        }}

        $binding! { node $rec $id canvas_draw_picture ($id: &str, owner_id: String, x: f32, y: f32) {
            $rec . record_draw_picture($id, &owner_id, x, y);
        }}

        $binding! { node $rec $id canvas_runtime_effect_draw ($id: &str, sksl: String, uniforms: Vec<f32>, children_json: String, dst_x: f32, dst_y: f32, dst_w: f32, dst_h: f32) {
            let specs = $crate::script::helpers::parse_script_children(&children_json)?;
            let child_refs: Vec<$crate::ir::draw_types::ScriptRuntimeEffectChild> =
                specs.iter().map(|c| c.to_script_child()).collect::<Result<_, _>>()?;
            let uniforms_bytes: Vec<u8> = uniforms
                .iter()
                .flat_map(|v| v.to_ne_bytes())
                .collect();
            $rec . record_canvas_runtime_effect(
                $id,
                sksl,
                uniforms_bytes,
                child_refs,
                $crate::ir::draw_op::Rect4 {
                    x: dst_x,
                    y: dst_y,
                    width: dst_w,
                    height: dst_h,
                },
            );
            Ok::<_, anyhow::Error>(())
        }}


        $binding! { cmd $store gl_stream_begin (target_id: String, width: u32, height: u32, backend: u8, attrs_bits: u8, x: f32, y: f32) -> () {
            $store . gl_stream_begin(&target_id, width, height, backend, attrs_bits, x, y);
            Ok(())
        }}

        $binding! { cmd $store gl_stream_emit (target_id: String, cmd: Vec<u8>) -> () {
            $store . gl_stream_emit(&target_id, cmd)
        }}

        $binding! { cmd $store gl_stream_intern (target_id: String, data: Vec<u8>) -> u32 {
            $store . gl_stream_intern(&target_id, data)
        }}

        $binding! { cmd $store gl_alloc_handle () -> u32 {
            Ok($store.gl_alloc_handle())
        }}

        $binding! { cmd $store gl_reset_handles () -> () {
            $store.gl_reset_handles();
            Ok(())
        }}

        $binding! { cmd $store persist_frame_state () -> () {
            $store.persist_frame_state();
            Ok(())
        }}

        $binding! { cmd $store html_set_children (host_id: String, chain: Vec<$crate::script::mutations::ChainNode>, children: Vec<serde_json::Value>) -> () {
            $store.record_child_override(
                &host_id,
                $crate::script::mutations::ChildOverride { chain, children },
            );
            Ok(())
        }}

        $binding! { qry $store glsl_reflect (vs: String, fs: String) -> serde_json::Value {
            $store.glsl_reflect(&vs, &fs)
        }}

        $binding! { cmd $store set_script_frame (frame: i32) -> bool {
            $store.set_frame_override(if frame < 0 { None } else { Some(frame as u32) });
            Ok(true)
        }}

        $binding! { cmd $store set_script_time_secs (secs: f64) -> bool {
            $store.set_time_override_secs(if secs < 0.0 { None } else { Some(secs) });
            Ok(true)
        }}

        $binding! { cmd $store dom_create_element (tag: String) -> String {
            let overlay = $store.tree_overlay_mut()
                .ok_or_else(|| anyhow::anyhow!("createElement: this recorder has no script tree"))?;
            Ok(overlay.create_element(&tag))
        }}
        $binding! { cmd $store dom_create_text_node (text: String) -> String {
            let overlay = $store.tree_overlay_mut()
                .ok_or_else(|| anyhow::anyhow!("createTextNode: this recorder has no script tree"))?;
            Ok(overlay.create_text_node(&text))
        }}
        $binding! { cmd $store dom_append_child (parent: String, child: String) -> bool {
            let overlay = $store.tree_overlay_mut()
                .ok_or_else(|| anyhow::anyhow!("appendChild: this recorder has no script tree"))?;
            Ok(overlay.append_child(&parent, &child))
        }}
        $binding! { cmd $store dom_insert_before (parent: String, child: String, reference: Option<String>) -> bool {
            let overlay = $store.tree_overlay_mut()
                .ok_or_else(|| anyhow::anyhow!("insertBefore: this recorder has no script tree"))?;
            Ok(overlay.insert_before(&parent, &child, reference.as_deref()))
        }}
        $binding! { cmd $store dom_remove_child (parent: String, child: String) -> bool {
            let overlay = $store.tree_overlay_mut()
                .ok_or_else(|| anyhow::anyhow!("removeChild: this recorder has no script tree"))?;
            Ok(overlay.remove_child(&parent, &child))
        }}
        $binding! { cmd $store dom_remove (id: String) -> bool {
            let overlay = $store.tree_overlay_mut()
                .ok_or_else(|| anyhow::anyhow!("remove: this recorder has no script tree"))?;
            Ok(overlay.remove(&id))
        }}
        $binding! { cmd $store dom_replace_child (parent: String, new_child: String, old_child: String) -> bool {
            let overlay = $store.tree_overlay_mut()
                .ok_or_else(|| anyhow::anyhow!("replaceChild: this recorder has no script tree"))?;
            Ok(overlay.replace_child(&parent, &new_child, &old_child))
        }}
        $binding! { cmd $store dom_replace_with (old_child: String, new_children: Vec<String>) -> bool {
            let overlay = $store.tree_overlay_mut()
                .ok_or_else(|| anyhow::anyhow!("replaceWith: this recorder has no script tree"))?;
            Ok(overlay.replace_with(&old_child, &new_children))
        }}
        $binding! { cmd $store dom_clone_node (id: String, deep: bool) -> Option<String> {
            let overlay = $store.tree_overlay_mut()
                .ok_or_else(|| anyhow::anyhow!("cloneNode: this recorder has no script tree"))?;
            Ok(overlay.clone_node(&id, deep))
        }}
        $binding! { cmd $store dom_set_text (id: String, text: String) -> bool {
            let overlay = $store.tree_overlay_mut()
                .ok_or_else(|| anyhow::anyhow!("textContent: this recorder has no script tree"))?;
            Ok(overlay.set_text(&id, &text))
        }}
        $binding! { cmd $store dom_normalize (id: String) -> bool {
            let overlay = $store.tree_overlay_mut()
                .ok_or_else(|| anyhow::anyhow!("normalize: this recorder has no script tree"))?;
            Ok(overlay.normalize(&id))
        }}

        $binding! { cmd $store dom_children (id: String) -> Vec<(String, u8)> {
            let overlay = $store.tree_overlay_mut()
                .ok_or_else(|| anyhow::anyhow!("childNodes: this recorder has no script tree"))?;
            Ok(overlay.children(&id))
        }}
        $binding! { cmd $store dom_text (id: String) -> String {
            let overlay = $store.tree_overlay_mut()
                .ok_or_else(|| anyhow::anyhow!("textContent: this recorder has no script tree"))?;
            Ok(overlay.text_of(&id))
        }}
        $binding! { cmd $store dom_siblings (id: String) -> Vec<Option<String>> {
            let overlay = $store.tree_overlay_mut()
                .ok_or_else(|| anyhow::anyhow!("siblings: this recorder has no script tree"))?;
            let (prev, next) = overlay.siblings(&id);
            Ok(vec![prev, next])
        }}
        $binding! { qry $store dom_parent (id: String) -> Option<String> {
            Ok($store.tree_overlay().and_then(|overlay| overlay.parent_of(&id)))
        }}
        $binding! { qry $store dom_node_type (id: String) -> u8 {
            Ok($store.tree_overlay()
                .map(|overlay| overlay.node_type_of(&id).dom_node_type())
                .unwrap_or(1))
        }}
        $binding! { qry $store dom_is_dynamic (id: String) -> bool {
            Ok($store.tree_overlay().is_some_and(|overlay| overlay.is_dynamic(&id)))
        }}
        $binding! { qry $store dom_tag (id: String) -> Option<String> {
            Ok($store.tree_overlay()
                .and_then(|overlay| overlay.tag_of(&id))
                .map(str::to_string))
        }}
        $binding! { qry $store dom_class_name (id: String) -> String {
            Ok($store.tree_overlay()
                .map(|overlay| overlay.class_name_of(&id))
                .unwrap_or_default())
        }}
        $binding! { cmd $store dom_set_class_name (id: String, class_name: String) -> bool {
            let overlay = $store.tree_overlay_mut()
                .ok_or_else(|| anyhow::anyhow!("className: this recorder has no script tree"))?;
            Ok(overlay.set_class_name(&id, &class_name))
        }}

        $binding! { qry $store dom_get_attribute (id: String, name: String) -> Option<String> {
            Ok($store.tree_overlay().and_then(|overlay| overlay.attribute_of(&id, &name)))
        }}
        $binding! { cmd $store dom_set_attribute (id: String, name: String, value: String) -> bool {
            let overlay = $store.tree_overlay_mut()
                .ok_or_else(|| anyhow::anyhow!("setAttribute: this recorder has no script tree"))?;
            Ok(overlay.set_attribute(&id, &name, &value))
        }}

        $binding! { cmd $store dom_text_range (id: String) -> Option<(u32, u32, String)> {
            let overlay = $store.tree_overlay_mut()
                .ok_or_else(|| anyhow::anyhow!("text range: this recorder has no script tree"))?;
            Ok(overlay
                .text_range_of(&id)
                .map(|(start, end, owner)| (start as u32, end as u32, owner)))
        }}

        $binding! { qry $store text_element_boxes (id: String, ranges: Vec<(u32, u32)>) -> Vec<serde_json::Value> {
            let mut text = $store
                .read_style_value(&id, "text")
                .and_then(|v| v.as_str().map(str::to_string))
                .or_else(|| $store.get_text_source(&id).map(|s| s.text.clone()))
                .unwrap_or_default();
            if text.is_empty() {
                let slot = format!("{id}:t");
                text = $store
                    .read_style_value(&slot, "text")
                    .and_then(|v| v.as_str().map(str::to_string))
                    .or_else(|| $store.get_text_source(&slot).map(|s| s.text.clone()))
                    .unwrap_or_default();
            }
            let style = $store.effective_text_style(&id);
            let read_f32 = |key: &str| -> f32 {
                $store.read_style_value(&id, key).and_then(|v| v.as_f64()).map(|v| v as f32).unwrap_or(0.0)
            };
            let origin = (read_f32("left"), read_f32("top"));
            let width = read_f32("width");
            let ranges: Vec<std::ops::Range<usize>> = if ranges.is_empty() {
                vec![0..text.len()]
            } else {
                ranges.into_iter()
                    .map(|(start, end)| (start as usize).min(text.len())..(end as usize).min(text.len()))
                    .collect()
            };
            let db = $crate::text::script_font_db();
            let boxes = $crate::text::script_text_boxes(
                &text, &style, origin, width, width > 0.0, &db, &ranges,
            );
            Ok(boxes.into_iter()
                .map(|b| serde_json::json!({
                    "left": b.left,
                    "top": b.top,
                    "width": b.width,
                    "height": b.height,
                }))
                .collect())
        }}

        $binding! { cmd $store register_measured_text (id: String, text_id: String, text: String) -> () {
            $store.register_text_source(
                &id,
                $crate::script::ScriptTextSource {
                    text: text.clone(),
                    kind: $crate::script::ScriptTextSourceKind::TextNode,
                },
            );
            $store.register_text_source(
                &text_id,
                $crate::script::ScriptTextSource {
                    text,
                    kind: $crate::script::ScriptTextSourceKind::TextNode,
                },
            );
            Ok(())
        }}

        $binding! { qry $store measure_text_px (id: String, text: String) -> f32 {
            let style = $store.effective_text_style(&id);
            let db = $crate::text::script_font_db();
            let boxes = $crate::text::script_text_boxes(
                &text,
                &style,
                (0.0, 0.0),
                f32::MAX,
                false,
                &db,
                &[0..text.len()],
            );
            Ok(boxes.first().map(|b| b.width).unwrap_or(0.0))
        }}

        $binding! { qry $store read_style_value (id: String, property: String) -> Option<serde_json::Value> {
            if property == "transform" {
                let (w, h) = $crate::script::layout_probe::box_for(&id, $store)
                    .map(|b| (b.width, b.height))
                    .unwrap_or_default();
                if let Some(css) = $store.computed_transform(&id, w, h) {
                    return Ok(Some(serde_json::Value::String(css)));
                }
            }
            Ok($store.read_style_value(&id, &property))
        }}

        $binding! { qry $store read_box (id: String) -> serde_json::Value {
            fn read_f32(store: &MutationStore, id: &str, key: &str) -> f32 {
                store.read_style_value(id, key).and_then(|v| v.as_f64()).map(|v| v as f32).unwrap_or(0.0)
            }
            Ok(serde_json::json!({
                "left": read_f32($store, &id, "left"),
                "top": read_f32($store, &id, "top"),
                "width": read_f32($store, &id, "width"),
                "height": read_f32($store, &id, "height"),
            }))
        }}

        $binding! { qry $store read_layout_box (id: String) -> serde_json::Value {
            Ok(match $crate::script::layout_probe::box_for(&id, $store) {
                Some(b) => serde_json::json!({
                    "left": b.x, "top": b.y, "width": b.width, "height": b.height,
                }),
                None => serde_json::Value::Null,
            })
        }}

        $binding! { cmd $store oc_invalidate_layout_probe () -> bool {
            $store.bump_layout_probe();
            Ok(true)
        }}

        $binding! { cmd $store image_probe (data: Vec<u8>) -> Vec<f32> {
            match $store.image_decode(&data) {
                Ok((width, height, _)) => Ok(vec![width as f32, height as f32]),
                Err(_) => Ok(Vec::new()),
            }
        }}
        $binding! { cmd $store image_decode_pixels (data: Vec<u8>) -> serde_json::Value {
            match $store.image_decode(&data) {
                Ok((width, height, rgba)) => Ok(serde_json::json!({
                    "width": width,
                    "height": height,
                    "rgba": rgba,
                })),
                Err(_) => Ok(serde_json::Value::Null),
            }
        }}
        $binding! { cmd $store video_frame_pixels (path: String, time_secs: f64) -> serde_json::Value {
            match $store.video_frame_decode(&path, time_secs) {
                Ok((rgba, width, height)) => Ok(serde_json::json!({
                    "width": width,
                    "height": height,
                    "rgba": rgba,
                })),
                Err(_) => Ok(serde_json::Value::Null),
            }
        }}

        $binding! { pure canvas_measure_text (text: String, font_size: f32, font_scale_x: f32, _font_skew_x: f32, _font_subpixel: bool, _font_edging: String) -> f32 {
            Ok(measure_script_text_width(&text, font_size, font_scale_x))
        }}
        $binding! { pure surface_create (id: String, width: f64, height: f64) -> bool {
            Ok($crate::text::surface::surface_create(&id, width as u32, height as u32).is_ok())
        }}
        $binding! { pure util_random_seeded (seed: f32) -> f32 {
            Ok(random_from_seed(seed))
        }}
        $binding! { pure util_min_area_rect (points: Vec<f64>) -> Vec<f64> {
            if points.len() < 2 {
                return Err(anyhow::anyhow!("util_min_area_rect: need >=1 point"));
            }
            let pts: Vec<[f64; 2]> = points
                .chunks_exact(2)
                .map(|c| [c[0], c[1]])
                .collect();
            let (angle, w, h) = $crate::geom::min_area_rect(&pts)
                .ok_or_else(|| anyhow::anyhow!("util_min_area_rect: empty"))?;
            Ok(vec![angle, w, h])
        }}
        $binding! { pure util_camera_basis (eye: Vec<f64>, target: Vec<f64>) -> Vec<f64> {
            if eye.len() != 3 || target.len() != 3 {
                return Err(anyhow::anyhow!("util_camera_basis: eye/target must be 3"));
            }
            let (f, r, u) = $crate::geom::camera_basis(
                [eye[0], eye[1], eye[2]], [target[0], target[1], target[2]]);
            Ok(vec![f[0], f[1], f[2], r[0], r[1], r[2], u[0], u[1], u[2]])
        }}
        $binding! { pure path_bbox (data: String) -> Vec<f32> {
            let [x, y, w, h] = $crate::resolve::path_bounds::compute_view_box(&[data])?;
            Ok(vec![x, y, w, h])
        }}
        $binding! { pure path_total_length (data: String) -> f32 {
            Ok($crate::script::animate::path_measure::PathMeasureEntry::from_svg(&data)
                .map(|entry| entry.total_length)
                .unwrap_or(0.0))
        }}
    };
}

pub fn record_path_flat(
    rec: &mut dyn crate::script::recorder::MutationRecorder,
    id: &str,
    flat: &[f64],
    dx: f64,
    dy: f64,
) -> anyhow::Result<()> {
    use crate::ir::{draw_op::DrawOp, draw_types::PathOp};
    let at = |k: usize, o: f64| (o + flat[k]) as f32;
    let mut i = 0usize;
    while i < flat.len() {
        let verb = flat[i] as i64;
        i += 1;
        let op = match verb {
            0 => PathOp::MoveTo {
                x: at(i, dx),
                y: at(i + 1, dy),
            },
            1 => PathOp::LineTo {
                x: at(i, dx),
                y: at(i + 1, dy),
            },
            2 => PathOp::QuadTo {
                cx: at(i, dx),
                cy: at(i + 1, dy),
                x: at(i + 2, dx),
                y: at(i + 3, dy),
            },
            3 => PathOp::CubicTo {
                c1x: at(i, dx),
                c1y: at(i + 1, dy),
                c2x: at(i + 2, dx),
                c2y: at(i + 3, dy),
                x: at(i + 4, dx),
                y: at(i + 5, dy),
            },
            4 => PathOp::Close,
            other => anyhow::bail!("unknown path verb {other}"),
        };
        i += [2, 2, 4, 6, 0][verb as usize];
        rec.record_draw_op(id, DrawOp::Path(op));
    }
    Ok(())
}

pub(crate) fn encode_gradient_stops(
    offsets: &[f32],
    colors: &[String],
) -> anyhow::Result<Vec<f32>> {
    if offsets.len() != colors.len() {
        anyhow::bail!("addColorStop: {} offsets vs {} colors", offsets.len(), colors.len());
    }
    let mut stops = Vec::with_capacity(offsets.len() * 5);
    for (i, off) in offsets.iter().enumerate() {
        let c = crate::script::helpers::parse_color(&colors[i], "addColorStop")?;
        stops.extend_from_slice(&[*off, c.r as f32, c.g as f32, c.b as f32, c.a as f32]);
    }
    Ok(stops)
}
