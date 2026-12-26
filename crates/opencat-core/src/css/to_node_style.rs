use lightningcss::properties::background::{Background, BackgroundClip, BackgroundSize};
use lightningcss::properties::border::{Border, BorderSideWidth, LineStyle};
use lightningcss::properties::border_radius::BorderRadius as CssBorderRadius;
use lightningcss::properties::box_shadow::BoxShadow as CssBoxShadow;
use lightningcss::properties::custom::{
    CustomProperty, CustomPropertyName, Function, Token, TokenList, TokenOrValue, Variable,
};
use lightningcss::properties::display::{Display, DisplayInside, DisplayKeyword, DisplayOutside};
use lightningcss::properties::effects::{BlendMode as CssBlendMode, Filter, FilterList};
use lightningcss::properties::font::{
    AbsoluteFontWeight, FontFamily as CssFontFamily, FontSize, FontStyle as CssFontStyle,
    FontWeight as CssFontWeight, GenericFontFamily, LineHeight as CssLineHeight,
};
use lightningcss::properties::overflow::{OverflowKeyword, TextOverflow};
use lightningcss::properties::position::Position as CssPosition;
use lightningcss::properties::svg::SVGPaint;
use lightningcss::properties::text::{
    OverflowWrap, Spacing, TextAlign as CssTextAlign, TextDecorationLine, TextTransformCase,
    WhiteSpace, WordBreak as CssWordBreak,
};
use lightningcss::properties::transform::{
    BackfaceVisibility, Transform as CssTransform, TransformList,
};
use lightningcss::properties::{Property, PropertyId};
use lightningcss::stylesheet::PrinterOptions;
use lightningcss::traits::ToCss;
use lightningcss::values::color::CssColor;
use lightningcss::values::gradient::{Gradient, GradientItem, LineDirection};
use lightningcss::values::image::Image;
use lightningcss::values::length::{Length, LengthPercentage, LengthPercentageOrAuto, LengthValue};
use lightningcss::values::percentage::NumberOrPercentage;
use lightningcss::values::position::{
    HorizontalPositionKeyword, Position as CssPositionValue, PositionComponent,
    VerticalPositionKeyword,
};

use crate::canvas::paint::BlendMode;
use crate::style::{
    ArbitraryGradient, BackgroundFill, BorderRadius, BoxShadow as CatBoxShadow, ColorToken,
    CssFilter, CssFilterKind, CssFilterOp, GenericFamily, GradientDirection, GradientStop,
    InsetShadow, ObjectPosition, StopUnit, TextAlign, TextShadow as CatTextShadow, TextTransform,
    Transform as CatTransform, TransformOrigin, WordBreakMode,
};

use super::EvalContext;
use super::VarSource;
use super::eval::{css_color_to_f32, dimension_to_px, length_to_px, serialize_tokens};

fn warn_unsupported(pid: PropertyId, why: &str) {
    let name = pid
        .to_css_string(PrinterOptions::default())
        .unwrap_or_else(|_| "<prop>".into());
    super::warn_dedup(format!("css: {name} 暂不支持（{why}），已跳过"));
}

fn is_taffy_only_property(pid: &PropertyId) -> bool {
    matches!(
        pid.to_css_string(PrinterOptions::default()).ok().as_deref(),
        Some(
            "box-sizing" | "justify-items" | "grid-column-start" | "grid-column-end"
                | "grid-row-start" | "grid-row-end" | "pointer-events" | "content"
        )
    )
}

fn is_silent_skip_property(pid: &PropertyId) -> bool {
    let Ok(name) = pid.to_css_string(PrinterOptions::default()) else {
        return false;
    };
    let base = name
        .trim_start_matches('-')
        .trim_start_matches("webkit-")
        .to_ascii_lowercase();
    base.starts_with("animation")
        || matches!(
            base.as_str(),
            "cursor"
                | "box-decoration-break"
                | "perspective-origin"
                | "outline"
                | "outline-offset"
                | "mask-composite"
                | "text-underline-offset"
                | "text-decoration-thickness"
        )
}

pub(crate) fn color_token(color: &CssColor) -> Option<ColorToken> {
    let [r, g, b, a] = css_color_to_f32(color)?;
    let ch = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    Some(ColorToken::Custom(ch(r), ch(g), ch(b), ch(a)))
}

enum LenPercent {
    Px(f32),
    Pct(f32),
}

fn lp_to_len_percent(lp: &LengthPercentage, ctx: &EvalContext) -> Option<LenPercent> {
    Some(match lp {
        LengthPercentage::Dimension(unit) => match unit {
            LengthValue::Px(v) => LenPercent::Px(*v),
            LengthValue::Rem(v) => LenPercent::Px(v * ctx.rem_base),
            LengthValue::Em(v) => LenPercent::Px(v * ctx.em_base),
            LengthValue::Ch(v) => LenPercent::Px(v * 0.6 * ctx.em_base),
            LengthValue::Vw(v) => LenPercent::Px(v * ctx.viewport.0 / 100.0),
            LengthValue::Vh(v) => LenPercent::Px(v * ctx.viewport.1 / 100.0),
            LengthValue::Lvw(v) | LengthValue::Svw(v) | LengthValue::Dvw(v) => {
                LenPercent::Px(v * ctx.viewport.0 / 100.0)
            }
            LengthValue::Lvh(v) | LengthValue::Svh(v) | LengthValue::Dvh(v) => {
                LenPercent::Px(v * ctx.viewport.1 / 100.0)
            }
            LengthValue::Lvmin(v) | LengthValue::Svmin(v) | LengthValue::Dvmin(v) => {
                LenPercent::Px(v * ctx.viewport.0.min(ctx.viewport.1) / 100.0)
            }
            LengthValue::Lvmax(v) | LengthValue::Svmax(v) | LengthValue::Dvmax(v) => {
                LenPercent::Px(v * ctx.viewport.0.max(ctx.viewport.1) / 100.0)
            }
            LengthValue::Cqw(v) => LenPercent::Px(v * ctx.query_size().0 / 100.0),
            LengthValue::Cqh(v) => LenPercent::Px(v * ctx.query_size().1 / 100.0),
            _ => return None,
        },
        LengthPercentage::Percentage(p) => LenPercent::Pct(p.0),
        LengthPercentage::Calc(calc) => return calc_len_percent(calc, ctx),
    })
}

fn calc_len_percent(
    calc: &lightningcss::values::calc::Calc<LengthPercentage>,
    ctx: &EvalContext,
) -> Option<LenPercent> {
    let one = |c: &lightningcss::values::calc::Calc<LengthPercentage>| calc_len_percent(c, ctx);
    match calc {
        lightningcss::values::calc::Calc::Value(v) => lp_to_len_percent(v, ctx),
        lightningcss::values::calc::Calc::Number(n) => Some(LenPercent::Px(*n)),
        lightningcss::values::calc::Calc::Sum(a, b) => match (one(a)?, one(b)?) {
            (LenPercent::Px(x), LenPercent::Px(y)) => Some(LenPercent::Px(x + y)),
            (LenPercent::Pct(x), LenPercent::Pct(y)) => Some(LenPercent::Pct(x + y)),
            _ => None,
        },
        lightningcss::values::calc::Calc::Product(k, v) => match one(v)? {
            LenPercent::Px(x) => Some(LenPercent::Px(x * k)),
            LenPercent::Pct(x) => Some(LenPercent::Pct(x * k)),
        },
        lightningcss::values::calc::Calc::Function(f) => calc_len_percent_inner(f, ctx),
    }
}

fn calc_len_percent_inner(
    f: &lightningcss::values::calc::MathFunction<LengthPercentage>,
    ctx: &EvalContext,
) -> Option<LenPercent> {
    use lightningcss::values::calc::MathFunction;
    let px = |c: &lightningcss::values::calc::Calc<LengthPercentage>| -> Option<f32> {
        match calc_len_percent(c, ctx)? {
            LenPercent::Px(v) => Some(v),
            LenPercent::Pct(_) => None,
        }
    };
    match f {
        MathFunction::Calc(inner) => calc_len_percent(inner, ctx),
        MathFunction::Min(args) => args.iter().map(px).collect::<Option<Vec<_>>>().map(|v| LenPercent::Px(v.into_iter().fold(f32::INFINITY, f32::min))),
        MathFunction::Max(args) => args.iter().map(px).collect::<Option<Vec<_>>>().map(|v| LenPercent::Px(v.into_iter().fold(f32::NEG_INFINITY, f32::max))),
        MathFunction::Clamp(min, val, max) => {
            let (mn, v, mx) = (px(min)?, px(val)?, px(max)?);
            Some(LenPercent::Px(v.clamp(mn, mx)))
        }
        _ => None,
    }
}

fn lp_to_px(lp: &LengthPercentage, ctx: &EvalContext) -> Option<f32> {
    match lp_to_len_percent(lp, ctx)? {
        LenPercent::Px(px) => Some(px),
        LenPercent::Pct(_) => None,
    }
}

fn len_to_px(len: &Length, ctx: &EvalContext) -> f32 {
    match len {
        Length::Value(v) => length_value_to_px(v, ctx),
        Length::Calc(_) => 0.0,
    }
}

fn number_or_percentage(n: &NumberOrPercentage) -> f32 {
    match n {
        NumberOrPercentage::Number(v) => *v,
        NumberOrPercentage::Percentage(p) => p.0,
    }
}

pub fn apply_property(
    style: &mut crate::style::NodeStyle,
    prop: &Property<'static>,
    ctx: &EvalContext,
) {
    if matches!(
        prop.property_id(),
        PropertyId::Fill
            | PropertyId::FillRule
            | PropertyId::FillOpacity
            | PropertyId::Stroke
            | PropertyId::StrokeOpacity
            | PropertyId::StrokeWidth
            | PropertyId::StrokeLinecap
            | PropertyId::StrokeLinejoin
            | PropertyId::StrokeMiterlimit
            | PropertyId::StrokeDasharray
            | PropertyId::StrokeDashoffset
    ) && let Ok(css) = prop.to_css_string(false, PrinterOptions::default())
    {
        let slot = style.svg_paint_css.get_or_insert_with(String::new);
        slot.push_str(&css);
        slot.push(';');
    }
    match prop {
        Property::Display(d) => match d {
            Display::Pair(pair) => {
                style.is_flex = matches!(pair.inside, DisplayInside::Flex(_));
                style.is_grid = matches!(pair.inside, DisplayInside::Grid);
                style.inline_level = pair.outside == DisplayOutside::Inline;
                style.inline_atomic =
                    style.inline_level && !matches!(pair.inside, DisplayInside::Flow);
                style.display_block_level = !style.inline_level;
                style.display_list_item = pair.is_list_item;
            }
            _ => {
                style.is_flex = false;
                style.is_grid = false;
                if !matches!(d, Display::Keyword(DisplayKeyword::None)) {
                    style.inline_level = false;
                    style.inline_atomic = false;
                    style.display_block_level = true;
                }
                style.display_list_item = false;
            }
        },
        Property::VerticalAlign(v) => {
            use crate::style::VerticalAlign as Va;
            use lightningcss::properties::font::{
                VerticalAlign as CssVa, VerticalAlignKeyword as K,
            };
            style.vertical_align = Some(match v {
                CssVa::Keyword(K::Top) => Va::Top,
                CssVa::Keyword(K::Middle) => Va::Middle,
                CssVa::Keyword(K::Bottom) => Va::Bottom,
                CssVa::Keyword(K::TextTop) => Va::TextTop,
                CssVa::Keyword(K::TextBottom) => Va::TextBottom,
                CssVa::Keyword(_) => Va::Baseline,
                CssVa::Length(lp) => lp_to_px(lp, ctx).map_or(Va::Baseline, Va::Shift),
            });
        }
        Property::Position(v) => {
            style.position = match v {
                CssPosition::Absolute | CssPosition::Fixed => {
                    Some(crate::style::Position::Absolute)
                }
                CssPosition::Relative => Some(crate::style::Position::Relative),
                CssPosition::Static => None,
                CssPosition::Sticky(_) => Some(crate::style::Position::Relative),
            };
        }
        Property::ZIndex(v) => {
            if let lightningcss::properties::position::ZIndex::Integer(i) = v {
                style.z_index = Some(*i);
            }
        }
        Property::Order(v, _) => style.order = Some(*v),
        Property::Overflow(v) => {
            style.overflow_hidden = matches!(v.x, OverflowKeyword::Hidden | OverflowKeyword::Clip);
            style.overflow_y_visible =
                !matches!(v.y, OverflowKeyword::Hidden | OverflowKeyword::Clip);
            style.overflow_visible = matches!(v.x, OverflowKeyword::Visible);
        }
        Property::OverflowX(k) => {
            style.overflow_hidden = matches!(k, OverflowKeyword::Hidden | OverflowKeyword::Clip);
            if matches!(k, OverflowKeyword::Visible) {
                style.overflow_visible = true;
            }
        }
        Property::OverflowY(k) => {
            style.overflow_y_visible =
                !matches!(k, OverflowKeyword::Hidden | OverflowKeyword::Clip);
        }
        Property::BackgroundColor(c) => {
            style.bg_color = color_token(c);
            style.bg_color_current = matches!(c, CssColor::CurrentColor);
        }
        Property::Background(layers) => {
            let mut position_list = Vec::new();
            let mut repeat_list = Vec::new();
            let mut size_list = Vec::new();
            for bg in layers.iter() {
                style.bg_color = color_token(&bg.color);
                style.bg_color_current = matches!(bg.color, CssColor::CurrentColor);
                if let Some(mut fill) = image_to_fill(&bg.image) {
                    apply_shorthand_box(&mut fill, bg);
                    position_list.push(bg_position_parts(&bg.position));
                    repeat_list.push(bg_repeat_axes(&bg.repeat));
                    size_list.push(bg_image_size(&bg.size));
                    style.background_layers.push(fill);
                }
            }
            if let Some(first) = position_list.first() {
                style.bg_position = Some(*first);
            }
            if let Some(first) = repeat_list.first() {
                style.bg_repeat = Some(*first);
            }
            if let Some(first) = size_list.first() {
                style.bg_image_size = Some(*first);
            }
            style.bg_position_list = position_list;
            style.bg_repeat_list = repeat_list;
            style.bg_size_list = size_list;
        }
        Property::BackgroundImage(images) => {
            for image in images {
                if let Some(mut fill) = image_to_fill(image) {
                    let index = style.background_layers.len();
                    if let Some(parts) = cycle_slice(&style.bg_position_list, index) {
                        gradient_set_position(&mut fill, parts);
                    }
                    if let Some(rep) = cycle_slice(&style.bg_repeat_list, index) {
                        gradient_set_repeat(&mut fill, *rep);
                    }
                    if let Some(size) = cycle_slice(&style.bg_size_list, index) {
                        layer_set_size(&mut fill, size);
                    }
                    style.background_layers.push(fill);
                }
            }
        }
        Property::BackgroundPosition(positions) => {
            let list: Vec<[[f32; 2]; 2]> = positions.iter().map(bg_position_parts).collect();
            if let Some(first) = list.first() {
                style.bg_position = Some(*first);
            }
            style.bg_position_list = list;
            for (index, layer) in style.background_layers.iter_mut().enumerate() {
                if let Some(parts) = cycle_slice(&style.bg_position_list, index) {
                    gradient_set_position(layer, parts);
                }
            }
        }
        Property::BackgroundRepeat(repeats) => {
            let list: Vec<[bool; 2]> = repeats.iter().map(bg_repeat_axes).collect();
            if let Some(first) = list.first() {
                style.bg_repeat = Some(*first);
            }
            style.bg_repeat_list = list;
            for (index, layer) in style.background_layers.iter_mut().enumerate() {
                if let Some(rep) = cycle_slice(&style.bg_repeat_list, index) {
                    gradient_set_repeat(layer, *rep);
                }
            }
        }
        Property::BackgroundClip(v, _) => {
            if v.iter().any(|c| matches!(c, BackgroundClip::Text)) {
                style.background_clip = crate::style::BackgroundClip::Text;
            }
        }
        Property::BackgroundSize(sizes) => {
            let list: Vec<crate::style::BackgroundImageSize> =
                sizes.iter().map(bg_image_size).collect();
            if let Some(first) = list.first() {
                style.bg_image_size = Some(*first);
            }
            style.bg_size_list = list;
            if let Some(BackgroundSize::Explicit { width, height }) = sizes.first() {
                let side = |v: &LengthPercentageOrAuto| match v {
                    LengthPercentageOrAuto::LengthPercentage(lp) => lp_to_len_percent(lp, ctx),
                    LengthPercentageOrAuto::Auto => None,
                };
                match (side(width), side(height)) {
                    (Some(LenPercent::Px(w)), Some(LenPercent::Px(h))) => {
                        style.bg_size = Some([w, h]);
                    }
                    (Some(LenPercent::Pct(w)), Some(LenPercent::Pct(h))) => {
                        style.bg_size_pct = Some([w, h]);
                    }
                    _ => {}
                }
            }
            for (index, layer) in style.background_layers.iter_mut().enumerate() {
                if let Some(size) = cycle_slice(&style.bg_size_list, index) {
                    layer_set_size(layer, size);
                }
            }
        }
        Property::BorderColor(v) => {
            style.border_color = color_token(&v.top);
            style.border_top_color = color_token(&v.top);
            style.border_right_color = color_token(&v.right);
            style.border_bottom_color = color_token(&v.bottom);
            style.border_left_color = color_token(&v.left);
        }
        Property::BorderWidth(v) => border_side(&mut style.border_width, &v.top, ctx),
        Property::BorderTopWidth(v) => border_side(&mut style.border_top_width, v, ctx),
        Property::BorderRightWidth(v) => border_side(&mut style.border_right_width, v, ctx),
        Property::BorderBottomWidth(v) => border_side(&mut style.border_bottom_width, v, ctx),
        Property::BorderLeftWidth(v) => border_side(&mut style.border_left_width, v, ctx),
        Property::BorderStyle(v) => style.border_style = line_style_to_cat(&v.top),
        Property::BorderTopColor(v) => style.border_top_color = color_token(v),
        Property::BorderRightColor(v) => style.border_right_color = color_token(v),
        Property::BorderBottomColor(v) => style.border_bottom_color = color_token(v),
        Property::BorderLeftColor(v) => style.border_left_color = color_token(v),
        Property::BorderTopStyle(v) => style.border_style = line_style_to_cat(v),
        Property::BorderRightStyle(v) => style.border_style = line_style_to_cat(v),
        Property::BorderBottomStyle(v) => style.border_style = line_style_to_cat(v),
        Property::BorderLeftStyle(v) => style.border_style = line_style_to_cat(v),
        Property::Border(v) => apply_border(style, v, ctx),
        Property::BorderRadius(v, _) => apply_border_radius(style, v, ctx),
        Property::BorderTopLeftRadius(val, _) => apply_border_radius_corner(
            style,
            &val.0,
            &val.1,
            ctx,
            |r, x, y| {
                r.top_left = x;
                r.top_left_y = y;
            },
        ),
        Property::BorderTopRightRadius(val, _) => apply_border_radius_corner(
            style,
            &val.0,
            &val.1,
            ctx,
            |r, x, y| {
                r.top_right = x;
                r.top_right_y = y;
            },
        ),
        Property::BorderBottomRightRadius(val, _) => apply_border_radius_corner(
            style,
            &val.0,
            &val.1,
            ctx,
            |r, x, y| {
                r.bottom_right = x;
                r.bottom_right_y = y;
            },
        ),
        Property::BorderBottomLeftRadius(val, _) => apply_border_radius_corner(
            style,
            &val.0,
            &val.1,
            ctx,
            |r, x, y| {
                r.bottom_left = x;
                r.bottom_left_y = y;
            },
        ),
        Property::BorderStartStartRadius(val) => apply_border_radius_corner(
            style,
            &val.0,
            &val.1,
            ctx,
            |r, x, y| {
                r.top_left = x;
                r.top_left_y = y;
            },
        ),
        Property::BorderStartEndRadius(val) => apply_border_radius_corner(
            style,
            &val.0,
            &val.1,
            ctx,
            |r, x, y| {
                r.top_right = x;
                r.top_right_y = y;
            },
        ),
        Property::BorderEndEndRadius(val) => apply_border_radius_corner(
            style,
            &val.0,
            &val.1,
            ctx,
            |r, x, y| {
                r.bottom_right = x;
                r.bottom_right_y = y;
            },
        ),
        Property::BorderEndStartRadius(val) => apply_border_radius_corner(
            style,
            &val.0,
            &val.1,
            ctx,
            |r, x, y| {
                r.bottom_left = x;
                r.bottom_left_y = y;
            },
        ),
        Property::BoxShadow(shadows, _) => {
            style.box_shadow.clear();
            style.inset_shadow.clear();
            for shadow in shadows {
                apply_box_shadow(style, shadow, ctx);
            }
        }
        Property::Opacity(v) => style.opacity = Some(v.0),
        Property::Visibility(v) => {
            use lightningcss::properties::display::Visibility as CssVisibility;
            style.visibility = Some(match v {
                CssVisibility::Visible => crate::style::Visibility::Visible,
                CssVisibility::Hidden | CssVisibility::Collapse => crate::style::Visibility::Hidden,
            });
        }
        Property::MixBlendMode(v) => style.blend_mode = blend_to_cat(*v),
        Property::ListStyleType(t) => style.list_style_type = list_style_type_to_cat(t),
        Property::ListStyle(ls) => {
            style.list_style_type = list_style_type_to_cat(&ls.list_style_type)
        }
        Property::ListStylePosition(_) => {}
        Property::Filter(list, _) => style.css_filter = filter_list_to_css_filter(list, ctx),
        Property::ClipPath(clip, _) => {
            if let Ok(css) = clip.to_css_string(PrinterOptions::default()) {
                style.clip_path = crate::style::ClipPath::parse_css(&css);
            }
        }
        Property::BackdropFilter(list, _) => {
            if let FilterList::Filters(filters) = list {
                for filter in filters {
                    match filter {
                        Filter::Blur(radius) => {
                            style.backdrop_blur_sigma = Some(len_to_px(radius, ctx));
                        }
                        Filter::Brightness(n) => style
                            .backdrop_filter
                            .push(CssFilterKind::Brightness, number_or_percentage(n)),
                        Filter::Contrast(n) => style
                            .backdrop_filter
                            .push(CssFilterKind::Contrast, number_or_percentage(n)),
                        Filter::Saturate(n) => style
                            .backdrop_filter
                            .push(CssFilterKind::Saturate, number_or_percentage(n)),
                        Filter::Grayscale(n) => style
                            .backdrop_filter
                            .push(CssFilterKind::Grayscale, number_or_percentage(n)),
                        Filter::Invert(n) => style
                            .backdrop_filter
                            .push(CssFilterKind::Invert, number_or_percentage(n)),
                        Filter::Sepia(n) => style
                            .backdrop_filter
                            .push(CssFilterKind::Sepia, number_or_percentage(n)),
                        Filter::HueRotate(angle) => style
                            .backdrop_filter
                            .push(CssFilterKind::HueRotate, angle.to_degrees()),
                        Filter::DropShadow(_) | Filter::Opacity(_) | Filter::Url(_) => {}
                    }
                }
            }
        }
        Property::Transform(list, _) => apply_transform(style, list, ctx),
        Property::Translate(translate) => {
            use lightningcss::properties::transform::Translate;
            if let Translate::XYZ { x, y, z } = translate {
                let mut fns = vec![CssTransform::Translate(x.clone(), y.clone())];
                if len_to_px(z, ctx) != 0.0 {
                    fns.push(CssTransform::TranslateZ(z.clone()));
                }
                let before = style.transforms.len();
                apply_transform(style, &TransformList(fns), ctx);
                let mut added = style.transforms.split_off(before);
                style.transforms_indep.append(&mut added);
            }
        }
        Property::Rotate(rotate) => {
            use lightningcss::properties::transform::Rotate;
            if let Rotate::XYZ { x, y, z, angle } = rotate
                && (*x, *y) == (0.0, 0.0)
                && *z == 1.0
            {
                style.transforms_indep.push(CatTransform::RotateDeg {
                    value: angle.to_degrees(),
                });
            }
        }
        Property::Scale(scale) => {
            use lightningcss::properties::transform::Scale;
            if let Scale::XYZ { x, y, .. } = scale {
                let (sx, sy) = (number_or_percentage(x), number_or_percentage(y));
                if (sx - sy).abs() < 1e-6 {
                    style.transforms_indep.push(CatTransform::Scale { value: sx });
                } else {
                    style.transforms_indep.push(CatTransform::ScaleX { value: sx });
                    style.transforms_indep.push(CatTransform::ScaleY { value: sy });
                }
            }
        }
        Property::TransformOrigin(pos, _) => style.transform_origin = position_to_origin(pos, ctx),
        Property::Perspective(perspective, _) => {
            use lightningcss::properties::transform::Perspective;
            style.perspective = match perspective {
                Perspective::None => None,
                Perspective::Length(len) => Some(len_to_px(len, ctx)),
            };
        }
        Property::PerspectiveOrigin(pos, _) => {
            style.perspective_origin = position_to_origin(pos, ctx);
        }
        Property::TransformStyle(transform_style, _) => {
            use lightningcss::properties::transform::TransformStyle;
            style.transform_style_preserve_3d =
                Some(matches!(transform_style, TransformStyle::Preserve3d));
        }
        Property::BackfaceVisibility(visibility, _) => {
            style.backface_visibility_hidden =
                Some(matches!(visibility, BackfaceVisibility::Hidden));
        }
        Property::Unparsed(unparsed) => {
            if matches!(unparsed.property_id, PropertyId::TransformStyle(_))
                && serialize_tokens(&unparsed.value).as_deref() == Some("preserve-3d")
            {
                style.transform_style_preserve_3d = Some(true);
            } else if !is_taffy_only_property(&unparsed.property_id)
                && !is_css_wide_keyword(&unparsed.value)
                && !is_silent_skip_property(&unparsed.property_id)
            {
                let name = unparsed
                    .property_id
                    .to_css_string(PrinterOptions::default())
                    .unwrap_or_default();
                let text = serialize_tokens(&unparsed.value)
                    .map(|text| text.trim().to_ascii_lowercase());
                match (name.as_str(), text.as_deref()) {
                    ("box-shadow", Some("none")) => {
                        style.box_shadow.clear();
                        style.inset_shadow.clear();
                    }
                    ("text-shadow", Some("none")) => style.text_shadows.clear(),
                    _ => warn_unsupported(unparsed.property_id.clone(), "第一阶段未接入"),
                }
            }
        }

        Property::Color(c) => style.text_color = color_token(c),
        Property::FontSize(size) => {
            if let FontSize::Length(lp) = size {
                match lp_to_len_percent(lp, ctx) {
                    Some(LenPercent::Px(px)) => style.text_px = Some(px),
                    Some(LenPercent::Pct(p)) => style.text_px = Some(ctx.em_base * p),
                    None => warn_unsupported(PropertyId::FontSize, "calc"),
                }
            }
        }
        Property::FontWeight(w) => {
            style.font_weight = Some(match w {
                CssFontWeight::Absolute(n) => crate::style::FontWeight(match n {
                    AbsoluteFontWeight::Weight(v) => *v as u16,
                    AbsoluteFontWeight::Normal => 400,
                    AbsoluteFontWeight::Bold => 700,
                }),
                CssFontWeight::Bolder | CssFontWeight::Lighter => {
                    warn_unsupported(PropertyId::FontWeight, "相对字重");
                    return;
                }
            });
        }
        Property::FontStyle(v) => {
            style.font_style = Some(match v {
                CssFontStyle::Italic | CssFontStyle::Oblique(_) => crate::style::FontStyle::Italic,
                CssFontStyle::Normal => crate::style::FontStyle::Normal,
            });
        }
        Property::FontFamily(list) => {
            let inter_primary = hf_generic_primary(list);
            let mut stack: Vec<String> = Vec::new();
            if inter_primary {
                stack.push("Inter".to_string());
            }
            stack.extend(list.iter().filter_map(|f| match f {
                CssFontFamily::FamilyName(name) => name
                    .to_css_string(PrinterOptions::default())
                    .ok()
                    .map(|s| s.trim_matches(|c| c == '"' || c == '\'').to_string()),
                CssFontFamily::Generic(
                    GenericFontFamily::SystemUI | GenericFontFamily::UISansSerif,
                ) => Some(".SF NS".to_string()),
                CssFontFamily::Generic(_) => None,
            }));
            style.font_stack = stack;
            if inter_primary {
                style.font_face_id = Some("Inter".to_string());
                style.font_family = Some("Inter".to_string());
            } else if matches!(list.first(), Some(CssFontFamily::Generic(_))) {
                if is_generic_sans_stack(list) {
                    style.use_document_default_font = true;
                }
            } else if let Some(CssFontFamily::FamilyName(name)) = list.first()
                && let Ok(s) = name.to_css_string(PrinterOptions::default())
            {
                let cleaned = s.trim_matches(|c| c == '"' || c == '\'');
                style.font_face_id = Some(cleaned.to_string());
                style.font_family = Some(cleaned.to_string());
            }
            if !style.use_document_default_font
                && let Some(g) = list.iter().find_map(|f| match f {
                    CssFontFamily::Generic(g) => generic_to_cat(g),
                    _ => None,
                })
            {
                style.font_generic = Some(g);
            }
        }
        Property::LineHeight(v) => match v {
            CssLineHeight::Number(n) => style.line_height = Some(*n),
            CssLineHeight::Length(lp) => match lp {
                LengthPercentage::Dimension(LengthValue::Em(n)) => style.line_height = Some(*n),
                LengthPercentage::Percentage(p) => style.line_height = Some(p.0 / 100.0),
                _ => style.line_height_px = lp_to_px(lp, ctx),
            },
            CssLineHeight::Normal => {}
        },
        Property::LetterSpacing(v) => match v {
            Spacing::Normal => {
                style.letter_spacing = Some(0.0);
                style.letter_spacing_em = None;
            }
            Spacing::Length(len) => {
                match len {
                    Length::Value(LengthValue::Em(n)) => {
                        style.letter_spacing_em = Some(*n);
                    }
                    other => {
                        style.letter_spacing = Some(len_to_px(other, ctx));
                    }
                }
            }
        },
        Property::TextAlign(v) => {
            style.text_align = Some(match v {
                CssTextAlign::Left | CssTextAlign::Start => TextAlign::Left,
                CssTextAlign::Right | CssTextAlign::End => TextAlign::Right,
                CssTextAlign::Center => TextAlign::Center,
                CssTextAlign::Justify | CssTextAlign::MatchParent | CssTextAlign::JustifyAll => {
                    return;
                }
            });
        }
        Property::TextDecorationLine(lines, _)
        | Property::TextDecoration(
            lightningcss::properties::text::TextDecoration { line: lines, .. },
            _,
        ) => {
            style.line_through = lines.contains(TextDecorationLine::LineThrough);
            style.underline = lines.contains(TextDecorationLine::Underline);
        }
        Property::TextShadow(shadows) => {
            style.text_shadows = shadows
                .iter()
                .map(|s| CatTextShadow {
                    offset_x: len_to_px(&s.x_offset, ctx),
                    offset_y: len_to_px(&s.y_offset, ctx),
                    blur_sigma: len_to_px(&s.blur, ctx) / 2.0,
                    color: color_token(&s.color).unwrap_or(ColorToken::Custom(0, 0, 0, 255)),
                })
                .collect();
        }
        Property::WhiteSpace(v) => {
            style.no_wrap = matches!(v, WhiteSpace::NoWrap | WhiteSpace::Pre);
            style.wrap_text = matches!(v, WhiteSpace::Normal | WhiteSpace::PreWrap);
        }
        Property::OverflowWrap(v) => {
            style.overflow_wrap_break = Some(!matches!(v, OverflowWrap::Normal));
        }
        Property::WordWrap(v) => {
            style.overflow_wrap_break = Some(!matches!(v, OverflowWrap::Normal));
        }
        Property::WordBreak(v) => {
            style.word_break = Some(match v {
                CssWordBreak::Normal => WordBreakMode::Normal,
                CssWordBreak::KeepAll => WordBreakMode::KeepAll,
                CssWordBreak::BreakAll => WordBreakMode::BreakAll,
                CssWordBreak::BreakWord => WordBreakMode::BreakWord,
            });
        }
        Property::TextOverflow(v, _) => {
            if matches!(v, TextOverflow::Ellipsis) {
                style.truncate = true;
            }
        }
        Property::TextTransform(v) => {
            style.text_transform = Some(match v.case {
                TextTransformCase::Uppercase => TextTransform::Uppercase,
                TextTransformCase::None => TextTransform::None,
                TextTransformCase::Lowercase => TextTransform::Lowercase,
                TextTransformCase::Capitalize => TextTransform::Capitalize,
            });
        }

        Property::Fill(paint) => match paint {
            SVGPaint::Color(c) => {
                style.fill_color = color_token(c);
                style.fill_none = false;
            }
            SVGPaint::None => {
                style.fill_color = None;
                style.fill_none = true;
            }
            _ => {}
        },
        Property::Stroke(paint) => {
            if let SVGPaint::Color(c) = paint {
                style.stroke_color = color_token(c);
            }
        }
        Property::StrokeWidth(v) => style.stroke_width = lp_to_px(v, ctx),
        Property::StrokeDasharray(v) => {
            if let lightningcss::properties::svg::StrokeDasharray::Values(pattern) = v
                && let Some(dash) = pattern.first().and_then(|first| lp_to_px(first, ctx))
            {
                let gap = pattern
                    .get(1)
                    .and_then(|v| lp_to_px(v, ctx))
                    .filter(|gap| *gap > 0.0);
                style.stroke_dasharray = Some(crate::style::StrokeDash::from_pair(dash, gap));
            }
        }
        Property::StrokeDashoffset(v) => style.stroke_dashoffset = lp_to_px(v, ctx),

        Property::Custom(cp) => apply_custom_property(style, cp, &EmptyVars, ctx),

        Property::BoxSizing(_, _)
        | Property::JustifyItems(_)
        | Property::GridColumnStart(_)
        | Property::GridColumnEnd(_)
        | Property::GridRowStart(_)
        | Property::GridRowEnd(_)
        | Property::Transition(_, _)
        | Property::TransitionProperty(_, _)
        | Property::TransitionDuration(_, _)
        | Property::TransitionDelay(_, _)
        | Property::TransitionTimingFunction(_, _)
        | Property::FillRule(_)
        | Property::FillOpacity(_)
        | Property::StrokeOpacity(_)
        | Property::StrokeLinecap(_)
        | Property::StrokeLinejoin(_)
        | Property::StrokeMiterlimit(_) => {}

        other => {
            if !is_silent_skip_property(&other.property_id()) {
                warn_unsupported(other.property_id(), "第一阶段未接入");
            }
        }
    }
}

fn mixed_calc_px(prop: &Property<'static>, ctx: &EvalContext) -> Option<f32> {
    use lightningcss::properties::size::Size;
    let calc = match prop {
        Property::Width(Size::LengthPercentage(LengthPercentage::Calc(c)))
        | Property::Height(Size::LengthPercentage(LengthPercentage::Calc(c))) => c,
        _ => return None,
    };
    let (px, pct) = super::to_taffy::calc_px_pct(calc, ctx)?;
    (px != 0.0 && pct != 0.0).then_some(px)
}

pub fn sync_layout_from_taffy(
    style: &mut crate::style::NodeStyle,
    taffy_style: &taffy::Style,
    property: &Property<'static>,
    ctx: &EvalContext,
) {
    use crate::style::{FlexDirection as CatFlexDirection, FlexWrap as CatFlexWrap};
    use taffy::style::{ExpandedDimension, ExpandedLengthPercentageAuto};

    match property {
        Property::Width(_) => {
            style.calc_width_px = mixed_calc_px(property, ctx);
            match taffy_style.size.width.expand() {
                ExpandedDimension::Length(px) => {
                    style.width = Some(px);
                    style.width_percent = None;
                }
                ExpandedDimension::Percent(p) => {
                    style.width = None;
                    style.width_percent = Some(p);
                }
                _ => {
                    style.width = None;
                    style.width_percent = None;
                }
            }
        }
        Property::Height(_) => {
            style.calc_height_px = mixed_calc_px(property, ctx);
            match taffy_style.size.height.expand() {
                ExpandedDimension::Length(px) => {
                    style.height = Some(px);
                    style.height_percent = None;
                }
                ExpandedDimension::Percent(p) => {
                    style.height = None;
                    style.height_percent = Some(p);
                }
                _ => {
                    style.height = None;
                    style.height_percent = None;
                }
            }
        }
        Property::MinWidth(_) => style.min_width = sync_lpa(taffy_style.min_size.width),
        Property::MinHeight(_) => style.min_height = sync_lpa(taffy_style.min_size.height),
        Property::MaxWidth(_) => style.max_width = match taffy_style.max_size.width.expand() {
            ExpandedLengthPercentageAuto::Length(px) => Some(px),
            _ => None,
        },
        Property::Padding(_) => {
            style.padding_top = sync_padding(taffy_style.padding.top);
            style.padding_right = sync_padding(taffy_style.padding.right);
            style.padding_bottom = sync_padding(taffy_style.padding.bottom);
            style.padding_left = sync_padding(taffy_style.padding.left);
        }
        Property::PaddingTop(_) => style.padding_top = sync_padding(taffy_style.padding.top),
        Property::PaddingRight(_) => style.padding_right = sync_padding(taffy_style.padding.right),
        Property::PaddingBottom(_) => {
            style.padding_bottom = sync_padding(taffy_style.padding.bottom);
        }
        Property::PaddingLeft(_) => style.padding_left = sync_padding(taffy_style.padding.left),
        Property::PaddingBlock(_) => {
            style.padding_top = sync_padding(taffy_style.padding.top);
            style.padding_bottom = sync_padding(taffy_style.padding.bottom);
        }
        Property::PaddingInline(_) => {
            style.padding_left = sync_padding(taffy_style.padding.left);
            style.padding_right = sync_padding(taffy_style.padding.right);
        }
        Property::PaddingBlockStart(_) => style.padding_top = sync_padding(taffy_style.padding.top),
        Property::PaddingBlockEnd(_) => {
            style.padding_bottom = sync_padding(taffy_style.padding.bottom);
        }
        Property::PaddingInlineStart(_) => {
            style.padding_left = sync_padding(taffy_style.padding.left);
        }
        Property::PaddingInlineEnd(_) => {
            style.padding_right = sync_padding(taffy_style.padding.right);
        }
        Property::Margin(_) => {
            style.margin_top = sync_lpa(taffy_style.margin.top);
            style.margin_right = sync_lpa(taffy_style.margin.right);
            style.margin_bottom = sync_lpa(taffy_style.margin.bottom);
            style.margin_left = sync_lpa(taffy_style.margin.left);
        }
        Property::MarginTop(_) => style.margin_top = sync_lpa(taffy_style.margin.top),
        Property::MarginRight(_) => style.margin_right = sync_lpa(taffy_style.margin.right),
        Property::MarginBottom(_) => style.margin_bottom = sync_lpa(taffy_style.margin.bottom),
        Property::MarginLeft(_) => style.margin_left = sync_lpa(taffy_style.margin.left),
        Property::MarginInlineStart(_) => style.margin_left = sync_lpa(taffy_style.margin.left),
        Property::MarginInlineEnd(_) => style.margin_right = sync_lpa(taffy_style.margin.right),
        Property::Top(_) => style.inset_top = sync_lpa(taffy_style.inset.top),
        Property::Right(_) => style.inset_right = sync_lpa(taffy_style.inset.right),
        Property::Bottom(_) => style.inset_bottom = sync_lpa(taffy_style.inset.bottom),
        Property::Left(_) => style.inset_left = sync_lpa(taffy_style.inset.left),
        Property::Inset(_) => {
            style.inset_top = sync_lpa(taffy_style.inset.top);
            style.inset_right = sync_lpa(taffy_style.inset.right);
            style.inset_bottom = sync_lpa(taffy_style.inset.bottom);
            style.inset_left = sync_lpa(taffy_style.inset.left);
        }
        Property::FlexDirection(_, _) => {
            style.flex_direction = Some(match taffy_style.flex_direction {
                taffy::prelude::FlexDirection::Row => CatFlexDirection::Row,
                taffy::prelude::FlexDirection::RowReverse => CatFlexDirection::RowReverse,
                taffy::prelude::FlexDirection::Column => CatFlexDirection::Col,
                taffy::prelude::FlexDirection::ColumnReverse => CatFlexDirection::ColReverse,
            });
        }
        Property::FlexWrap(_, _) => {
            style.flex_wrap = Some(match taffy_style.flex_wrap {
                taffy::prelude::FlexWrap::NoWrap => CatFlexWrap::NoWrap,
                taffy::prelude::FlexWrap::Wrap => CatFlexWrap::Wrap,
                taffy::prelude::FlexWrap::WrapReverse => CatFlexWrap::WrapReverse,
                taffy::prelude::FlexWrap::Balance | taffy::prelude::FlexWrap::BalanceReverse => {
                    CatFlexWrap::Wrap
                }
            });
        }
        Property::JustifyContent(_, _) => {
            style.justify_content = sync_content_keyword(taffy_style.justify_content.keyword);
        }
        Property::AlignContent(_, _) => {
            style.align_content = sync_content_keyword(taffy_style.align_content.keyword);
        }
        Property::AlignItems(_, _) => {
            style.align_items = sync_align_keyword(taffy_style.align_items.keyword);
        }
        Property::AlignSelf(_, _) => {
            style.align_self = taffy_style
                .align_self
                .and_then(|value| sync_align_keyword(value.keyword));
        }
        Property::Gap(_) => {
            let row = sync_gap(taffy_style.gap.height);
            let column = sync_gap(taffy_style.gap.width);
            style.gap = row;
            style.gap_y = row;
            style.gap_x = column;
        }
        Property::RowGap(_) => style.gap_y = sync_gap(taffy_style.gap.height),
        Property::ColumnGap(_) => style.gap_x = sync_gap(taffy_style.gap.width),
        Property::AspectRatio(_) => {
            style.aspect_ratio = taffy_style.aspect_ratio.filter(|ratio| ratio.is_finite());
        }
        Property::FlexBasis(_, _) => style.flex_basis = Some(sync_dimension(taffy_style.flex_basis)),
        Property::FlexGrow(_, _) => style.flex_grow = Some(taffy_style.flex_grow),
        Property::FlexShrink(_, _) => style.flex_shrink = Some(taffy_style.flex_shrink),
        Property::Flex(_, _) => {
            style.flex_grow = Some(taffy_style.flex_grow);
            style.flex_shrink = Some(taffy_style.flex_shrink);
            style.flex_basis = Some(sync_dimension(taffy_style.flex_basis));
        }
        _ => {}
    }
}

fn sync_dimension(value: taffy::prelude::Dimension) -> crate::style::LengthPercentageAuto {
    use taffy::style::ExpandedDimension;
    match value.expand() {
        ExpandedDimension::Length(px) => crate::style::LengthPercentageAuto::Length(px),
        ExpandedDimension::Percent(p) => crate::style::LengthPercentageAuto::Percent(p),
        _ => crate::style::LengthPercentageAuto::Auto,
    }
}

fn sync_lpa(value: taffy::style::LengthPercentageAuto) -> Option<crate::style::LengthPercentageAuto> {
    use taffy::style::ExpandedLengthPercentageAuto;
    Some(match value.expand() {
        ExpandedLengthPercentageAuto::Length(px) => crate::style::LengthPercentageAuto::Length(px),
        ExpandedLengthPercentageAuto::Percent(p) => crate::style::LengthPercentageAuto::Percent(p),
        ExpandedLengthPercentageAuto::Auto => crate::style::LengthPercentageAuto::Auto,
    })
}

fn sync_padding(value: taffy::style::LengthPercentage) -> Option<f32> {
    match value.expand() {
        taffy::style::ExpandedLengthPercentage::Length(px) => Some(px),
        taffy::style::ExpandedLengthPercentage::Percent(_) => {
            super::warn_dedup("css: 百分比 padding 暂无载体，已跳过".into());
            None
        }
    }
}

fn sync_gap(value: taffy::style::LengthPercentage) -> Option<f32> {
    match value.expand() {
        taffy::style::ExpandedLengthPercentage::Length(px) if px != 0.0 => Some(px),
        _ => None,
    }
}

fn sync_align_keyword(keyword: taffy::style::AlignItemsKeyword) -> Option<crate::style::AlignItems> {
    use taffy::style::AlignItemsKeyword as K;
    Some(match keyword {
        K::Start | K::FlexStart => crate::style::AlignItems::Start,
        K::Center => crate::style::AlignItems::Center,
        K::End | K::FlexEnd => crate::style::AlignItems::End,
        K::Baseline => crate::style::AlignItems::Baseline,
        K::Stretch => crate::style::AlignItems::Stretch,
        K::Normal | K::SelfStart | K::SelfEnd => return None,
    })
}

fn sync_content_keyword(keyword: taffy::style::AlignContentKeyword) -> Option<crate::style::JustifyContent> {
    use taffy::style::AlignContentKeyword as K;
    Some(match keyword {
        K::Start | K::FlexStart => crate::style::JustifyContent::Start,
        K::Center => crate::style::JustifyContent::Center,
        K::End | K::FlexEnd => crate::style::JustifyContent::End,
        K::Stretch => crate::style::JustifyContent::Stretch,
        K::SpaceBetween => crate::style::JustifyContent::Between,
        K::SpaceAround => crate::style::JustifyContent::Around,
        K::SpaceEvenly => crate::style::JustifyContent::Evenly,
        K::Normal => return None,
    })
}

struct EmptyVars;

impl VarSource for EmptyVars {
    fn var(&self, _key: &str) -> Option<&TokenList<'static>> {
        None
    }
}

pub fn apply_custom_property<V: VarSource + ?Sized>(
    style: &mut crate::style::NodeStyle,
    cp: &CustomProperty<'static>,
    vars: &V,
    ctx: &EvalContext,
) {
    let CustomPropertyName::Unknown(name) = &cp.name else {
        return;
    };
    match name.as_ref() {
        "object-fit" => {
            if let Some(text) = serialize_tokens(&cp.value) {
                style.object_fit = match text.trim() {
                    "contain" => Some(crate::style::ObjectFit::Contain),
                    "cover" => Some(crate::style::ObjectFit::Cover),
                    "fill" => Some(crate::style::ObjectFit::Fill),
                    "none" => Some(crate::style::ObjectFit::None),
                    "scale-down" => Some(crate::style::ObjectFit::ScaleDown),
                    other => {
                        log::warn!("css: object-fit 值 {other} 无法识别，已跳过");
                        None
                    }
                };
            }
        }
        "object-position" => {
            if let Some(text) = serialize_tokens(&cp.value) {
                style.object_position = object_position_parts(&text).map(ObjectPosition);
            }
        }
        "will-change" => {
            if let Some(text) = serialize_tokens(&cp.value) {
                style.will_change_backdrop_root = text.split(',').any(|kw| {
                    matches!(
                        kw.trim().to_ascii_lowercase().as_str(),
                        "opacity"
                            | "filter"
                            | "mask"
                            | "mask-image"
                            | "mask-border"
                            | "clip-path"
                            | "mix-blend-mode"
                            | "backdrop-filter"
                    )
                });
            }
        }
        "-webkit-text-stroke" | "text-stroke" => {
            apply_text_stroke(style, cp, vars, ctx);
        }
        "-webkit-text-fill-color" => apply_text_fill_color(style, cp, vars),
        "pointer-events" | "content" => {},
        "isolation" => {
            if let Some(text) = crate::css::eval::serialize_tokens(&cp.value) {
                match text.trim() {
                    "isolate" => style.isolate = true,
                    "auto" => style.isolate = false,
                    other => log::warn!("css: isolation 值 {other} 无法识别，已跳过"),
                }
            }
        }
        "background-blend-mode" => {
            if let Some(text) = crate::css::eval::serialize_tokens(&cp.value) {
                let modes: Option<Vec<BlendMode>> = text
                    .split(',')
                    .map(|part| match part.trim() {
                        "normal" => Some(BlendMode::SrcOver),
                        "multiply" => Some(BlendMode::Multiply),
                        "screen" => Some(BlendMode::Screen),
                        "overlay" => Some(BlendMode::Overlay),
                        "darken" => Some(BlendMode::Darken),
                        "lighten" => Some(BlendMode::Lighten),
                        "color-dodge" => Some(BlendMode::ColorDodge),
                        "color-burn" => Some(BlendMode::ColorBurn),
                        "hard-light" => Some(BlendMode::HardLight),
                        "soft-light" => Some(BlendMode::SoftLight),
                        "difference" => Some(BlendMode::Difference),
                        "exclusion" => Some(BlendMode::Exclusion),
                        "hue" => Some(BlendMode::Hue),
                        "saturation" => Some(BlendMode::Saturation),
                        "color" => Some(BlendMode::Color),
                        "luminosity" => Some(BlendMode::Luminosity),
                        _ => None,
                    })
                    .collect();
                match modes {
                    Some(modes) => style.background_blend_mode = Some(modes),
                    None => log::warn!("css: background-blend-mode 值 {text} 无法识别，已跳过"),
                }
            }
        }
        "font-kerning" => {
            if let Some(text) = serialize_tokens(&cp.value) {
                style.font_kerning = match text.trim() {
                    "none" => Some(false),
                    "auto" | "normal" => Some(true),
                    other => {
                        log::warn!("css: font-kerning 值 {other} 无法识别，已跳过");
                        None
                    }
                };
            }
        }
        "font-variant-ligatures" => {
            if let Some(text) = serialize_tokens(&cp.value) {
                style.font_variant_ligatures_none = match text.trim() {
                    "none" => Some(true),
                    "normal" => Some(false),
                    other => {
                        log::warn!("css: font-variant-ligatures 值 {other} 无法识别，已跳过");
                        None
                    }
                };
            }
        }
        "font-variant-numeric" => {
            let mut tabular = false;
            for item in cp.value.0.iter() {
                if let TokenOrValue::Token(Token::Ident(name)) = item
                    && name.eq_ignore_ascii_case("tabular-nums")
                {
                    tabular = true;
                }
            }
            if tabular {
                let mut list = style.font_features.take().unwrap_or_default();
                set_font_feature(&mut list, b"tnum", 1);
                style.font_features = Some(list);
            }
        }
        "font-feature-settings" => {
            if !is_css_wide_keyword(&cp.value) {
                style.font_features = Some(parse_font_feature_settings(&cp.value));
            }
        }
        other => {
            if !matches!(cp.name, CustomPropertyName::Custom(_)) {
                log::debug!("css: {other} 暂不支持（lightningcss 属性表缺项），已跳过");
            }
        }
    }
}

fn is_css_wide_keyword(value: &TokenList<'static>) -> bool {
    value.0.iter().any(|item| {
        matches!(
            item,
            TokenOrValue::Token(Token::Ident(name))
                if name.eq_ignore_ascii_case("inherit")
                    || name.eq_ignore_ascii_case("initial")
                    || name.eq_ignore_ascii_case("unset")
                    || name.eq_ignore_ascii_case("revert")
                    || name.eq_ignore_ascii_case("revert-layer")
        )
    })
}

fn set_font_feature(list: &mut Vec<crate::style::OpenTypeFeature>, tag: &[u8; 4], value: u32) {
    let tag = crate::style::OpenTypeFeature::from_bytes(tag).tag;
    match list.iter_mut().find(|f| f.tag == tag) {
        Some(f) => f.value = value,
        None => list.push(crate::style::OpenTypeFeature { tag, value }),
    }
}

fn parse_font_feature_settings(value: &TokenList<'static>) -> Vec<crate::style::OpenTypeFeature> {
    let mut out: Vec<crate::style::OpenTypeFeature> = Vec::new();
    let mut cur_tag: Option<u32> = None;
    let mut cur_value: Option<u32> = None;
    let flush = |cur_tag: &mut Option<u32>,
                 cur_value: &mut Option<u32>,
                 out: &mut Vec<crate::style::OpenTypeFeature>| {
        if let Some(tag) = cur_tag.take() {
            out.push(crate::style::OpenTypeFeature {
                tag,
                value: cur_value.take().unwrap_or(1),
            });
        }
    };
    for item in value.0.iter() {
        match item {
            TokenOrValue::Token(Token::String(s)) => {
                flush(&mut cur_tag, &mut cur_value, &mut out);
                let b = s.as_bytes();
                if b.len() == 4 {
                    cur_tag = Some(crate::style::OpenTypeFeature::from_bytes(&[b[0], b[1], b[2], b[3]]).tag);
                } else {
                    log::warn!("css: font-feature-settings 特性 tag {s} 长度非 4，已跳过");
                }
            }
            TokenOrValue::Token(Token::Ident(name)) => {
                if name.eq_ignore_ascii_case("on") {
                    cur_value = Some(1);
                } else if name.eq_ignore_ascii_case("off") {
                    cur_value = Some(0);
                }
            }
            TokenOrValue::Token(Token::Number { value, int_value, .. }) => {
                let v = int_value.unwrap_or_else(|| value.round() as i32);
                cur_value = Some(v.max(0) as u32);
            }
            TokenOrValue::Token(Token::Comma) => {
                flush(&mut cur_tag, &mut cur_value, &mut out);
            }
            TokenOrValue::Token(Token::WhiteSpace(_)) | TokenOrValue::Token(Token::Comment(_)) => {}
            _ => {}
        }
    }
    flush(&mut cur_tag, &mut cur_value, &mut out);
    out
}

fn apply_text_fill_color<V: VarSource + ?Sized>(
    style: &mut crate::style::NodeStyle,
    cp: &CustomProperty<'static>,
    vars: &V,
) {
    for item in cp.value.0.iter() {
        let color = match item {
            TokenOrValue::Color(c) => color_token(c),
            TokenOrValue::Function(f) => color_from_function(f),
            TokenOrValue::Var(v) => color_from_var(v, vars),
            TokenOrValue::Token(Token::Hash(h)) => hex_color(h),
            TokenOrValue::Token(Token::IDHash(h)) => hex_color(h),
            TokenOrValue::Token(Token::Ident(name))
                if name.eq_ignore_ascii_case("transparent") =>
            {
                Some(ColorToken::Custom(0, 0, 0, 0))
            }
            _ => None,
        };
        if color.is_some() {
            style.text_color = color;
            return;
        }
    }
}

fn apply_text_stroke<V: VarSource + ?Sized>(
    style: &mut crate::style::NodeStyle,
    cp: &CustomProperty<'static>,
    vars: &V,
    ctx: &EvalContext,
) {
    let mut width: Option<f32> = None;
    let mut color: Option<ColorToken> = None;
    for item in cp.value.0.iter() {
        match item {
            TokenOrValue::Token(Token::Dimension { value, unit, .. }) if width.is_none() => {
                width = dimension_to_px(*value, unit, ctx);
            }
            TokenOrValue::Token(Token::Number { value, .. }) if width.is_none() => {
                width = Some(*value);
            }
            TokenOrValue::Length(len) if width.is_none() => {
                width = length_to_px(len.clone(), ctx);
            }
            TokenOrValue::Color(c) => color = color_token(c),
            TokenOrValue::Function(f) => color = color_from_function(f),
            TokenOrValue::Var(v) => color = color_from_var(v, vars),
            _ => {}
        }
    }
    let Some(width) = width else {
        log::warn!("css: -webkit-text-stroke 缺宽度，已跳过");
        return;
    };
    if width <= 0.0 {
        style.text_stroke = None;
        return;
    }
    let color = color.unwrap_or(ColorToken::Custom(0, 0, 0, 255));
    style.text_stroke = Some(crate::style::TextStroke { width, color });
}

fn color_from_function(f: &Function<'static>) -> Option<ColorToken> {
    let name = f.name.0.to_ascii_lowercase();
    if name != "rgb" && name != "rgba" {
        return None;
    }
    let mut comps: Vec<f32> = Vec::new();
    for item in f.arguments.0.iter() {
        match item {
            TokenOrValue::Token(Token::Number { value, .. }) => comps.push(*value),
            TokenOrValue::Token(Token::Percentage { unit_value, .. }) => {
                comps.push(*unit_value * 255.0 / 100.0)
            }
            _ => {}
        }
    }
    if comps.len() < 3 {
        return None;
    }
    let alpha = if comps.len() >= 4 {
        (comps[3].clamp(0.0, 1.0) * 255.0).round() as u8
    } else {
        255
    };
    let ch = |v: f32| v.clamp(0.0, 255.0).round() as u8;
    Some(ColorToken::Custom(
        ch(comps[0]),
        ch(comps[1]),
        ch(comps[2]),
        alpha,
    ))
}

fn color_from_var<V: VarSource + ?Sized>(v: &Variable<'static>, vars: &V) -> Option<ColorToken> {
    let key = v.name.ident.0.trim_start_matches("--");
    let list = vars.var(key)?;
    for item in list.0.iter() {
        match item {
            TokenOrValue::Color(c) => return color_token(c),
            TokenOrValue::Function(f) => return color_from_function(f),
            TokenOrValue::Token(Token::Hash(h)) => return hex_color(h),
            TokenOrValue::Token(Token::IDHash(h)) => return hex_color(h),
            _ => {}
        }
    }
    None
}

fn hex_color(hex: &str) -> Option<ColorToken> {
    let h = hex.trim_start_matches('#');
    let byte = |s: &str| u8::from_str_radix(s, 16).ok();
    match h.len() {
        3 => {
            let r = byte(&h[0..1])?;
            let g = byte(&h[1..2])?;
            let b = byte(&h[2..3])?;
            Some(ColorToken::Custom(r * 17, g * 17, b * 17, 255))
        }
        6 => {
            let r = byte(&h[0..2])?;
            let g = byte(&h[2..4])?;
            let b = byte(&h[4..6])?;
            Some(ColorToken::Custom(r, g, b, 255))
        }
        8 => {
            let r = byte(&h[0..2])?;
            let g = byte(&h[2..4])?;
            let b = byte(&h[4..6])?;
            let a = byte(&h[6..8])?;
            Some(ColorToken::Custom(r, g, b, a))
        }
        _ => None,
    }
}

fn apply_border(style: &mut crate::style::NodeStyle, v: &Border, ctx: &EvalContext) {
    border_side(&mut style.border_width, &v.width, ctx);
    style.border_style = line_style_to_cat(&v.style);
    let color = color_token(&v.color);
    style.border_color = color;
    style.border_top_color = color;
    style.border_right_color = color;
    style.border_bottom_color = color;
    style.border_left_color = color;
}

fn border_side(slot: &mut Option<f32>, v: &BorderSideWidth, ctx: &EvalContext) {
    if let BorderSideWidth::Length(l) = v {
        *slot = Some(super::border_used_px(len_to_px(l, ctx)));
    }
}

fn line_style_to_cat(v: &LineStyle) -> Option<crate::style::BorderStyle> {
    Some(match v {
        LineStyle::Solid => crate::style::BorderStyle::Solid,
        LineStyle::Dashed => crate::style::BorderStyle::Dashed,
        LineStyle::Dotted => crate::style::BorderStyle::Dotted,
        _ => return None,
    })
}

fn apply_border_radius(
    style: &mut crate::style::NodeStyle,
    v: &CssBorderRadius,
    ctx: &EvalContext,
) {
    let corner = |lp: &LengthPercentage| match lp {
        LengthPercentage::Percentage(_) => Some(1.0e4),
        _ => lp_to_px(lp, ctx),
    };
    let corner_y = |lp: &LengthPercentage, x: f32| match lp {
        LengthPercentage::Percentage(_) => None,
        _ => lp_to_px(lp, ctx).and_then(|y| (y != x).then_some(y)),
    };
    if let (Some(tl), Some(tr), Some(br), Some(bl)) = (
        corner(&v.top_left.0),
        corner(&v.top_right.0),
        corner(&v.bottom_right.0),
        corner(&v.bottom_left.0),
    ) {
        style.border_radius = Some(BorderRadius {
            top_left: tl,
            top_right: tr,
            bottom_right: br,
            bottom_left: bl,
            top_left_y: corner_y(&v.top_left.1, tl),
            top_right_y: corner_y(&v.top_right.1, tr),
            bottom_right_y: corner_y(&v.bottom_right.1, br),
            bottom_left_y: corner_y(&v.bottom_left.1, bl),
        });
    }
}

fn apply_border_radius_corner(
    style: &mut crate::style::NodeStyle,
    x_lp: &LengthPercentage,
    y_lp: &LengthPercentage,
    ctx: &EvalContext,
    set: impl FnOnce(&mut BorderRadius, f32, Option<f32>),
) {
    let x = match x_lp {
        LengthPercentage::Percentage(_) => 1.0e4,
        _ => match lp_to_px(x_lp, ctx) {
            Some(px) => px,
            None => return,
        },
    };
    let y = match y_lp {
        LengthPercentage::Percentage(_) => None,
        _ => lp_to_px(y_lp, ctx).and_then(|y| (y != x).then_some(y)),
    };
    set(
        style.border_radius.get_or_insert_with(BorderRadius::default),
        x,
        y,
    );
}

fn apply_box_shadow(style: &mut crate::style::NodeStyle, s: &CssBoxShadow, ctx: &EvalContext) {
    let color = color_token(&s.color).unwrap_or(ColorToken::Custom(0, 0, 0, 102));
    if matches!(color, ColorToken::Custom(_, _, _, 0)) {
        return;
    }
    let (x, y, blur, spread) = (
        len_to_px(&s.x_offset, ctx),
        len_to_px(&s.y_offset, ctx),
        len_to_px(&s.blur, ctx) / 2.0,
        len_to_px(&s.spread, ctx),
    );
    if s.inset {
        style.inset_shadow.push(InsetShadow {
            offset_x: x,
            offset_y: y,
            blur_sigma: blur,
            spread,
            color,
        });
    } else {
        style.box_shadow.push(CatBoxShadow {
            offset_x: x,
            offset_y: y,
            blur_sigma: blur,
            spread,
            color,
        });
    }
}

fn blend_to_cat(v: CssBlendMode) -> Option<BlendMode> {
    use CssBlendMode as B;
    Some(match v {
        B::Multiply => BlendMode::Multiply,
        B::Screen => BlendMode::Screen,
        B::Overlay => BlendMode::Overlay,
        B::Darken => BlendMode::Darken,
        B::Lighten => BlendMode::Lighten,
        B::ColorDodge => BlendMode::ColorDodge,
        B::ColorBurn => BlendMode::ColorBurn,
        B::HardLight => BlendMode::HardLight,
        B::SoftLight => BlendMode::SoftLight,
        B::Difference => BlendMode::Difference,
        B::Exclusion => BlendMode::Exclusion,
        B::Hue => BlendMode::Hue,
        B::Saturation => BlendMode::Saturation,
        B::Color => BlendMode::Color,
        B::Luminosity => BlendMode::Luminosity,
        _ => return None,
    })
}

fn filter_list_to_css_filter(list: &FilterList<'static>, ctx: &EvalContext) -> CssFilter {
    let mut ops = Vec::new();
    if let FilterList::Filters(filters) = list {
        for filter in filters {
            let op = match filter {
                Filter::Blur(radius) => {
                    CssFilterOp::new(CssFilterKind::Blur, len_to_px(radius, ctx))
                }
                Filter::Brightness(n) => {
                    CssFilterOp::new(CssFilterKind::Brightness, number_or_percentage(n))
                }
                Filter::Contrast(n) => {
                    CssFilterOp::new(CssFilterKind::Contrast, number_or_percentage(n))
                }
                Filter::Saturate(n) => {
                    CssFilterOp::new(CssFilterKind::Saturate, number_or_percentage(n))
                }
                Filter::Grayscale(n) => {
                    CssFilterOp::new(CssFilterKind::Grayscale, number_or_percentage(n))
                }
                Filter::Invert(n) => {
                    CssFilterOp::new(CssFilterKind::Invert, number_or_percentage(n))
                }
                Filter::Sepia(n) => CssFilterOp::new(CssFilterKind::Sepia, number_or_percentage(n)),
                Filter::HueRotate(angle) => {
                    CssFilterOp::new(CssFilterKind::HueRotate, angle.to_degrees())
                }
                Filter::DropShadow(shadow) => {
                    let color =
                        color_token(&shadow.color).unwrap_or(ColorToken::Custom(0, 0, 0, 255));
                    CssFilterOp::new_drop_shadow(crate::style::DropShadow {
                        offset_x: len_to_px(&shadow.x_offset, ctx),
                        offset_y: len_to_px(&shadow.y_offset, ctx),
                        blur_sigma: len_to_px(&shadow.blur, ctx) / 2.0,
                        color,
                    })
                }
                Filter::Opacity(_) => continue,
                Filter::Url(url) => match
                    crate::style::blur_op_from_filter_url(&url.url, ctx.svg_filters.as_deref())
                {
                    Some(op) => op,
                    None => continue,
                },
            };
            ops.push(op);
        }
    }
    CssFilter { ops }
}

fn apply_transform(style: &mut crate::style::NodeStyle, list: &TransformList, ctx: &EvalContext) {
    fn lp_component(lp: &LengthPercentage, ctx: &EvalContext) -> Vec<TransformComponent> {
        fn one(lp: LenPercent) -> Vec<TransformComponent> {
            vec![match lp {
                LenPercent::Px(px) => TransformComponent::Px(px),
                LenPercent::Pct(pct) => TransformComponent::Pct(pct * 100.0),
            }]
        }
        fn walk(
            calc: &lightningcss::values::calc::Calc<LengthPercentage>,
            ctx: &EvalContext,
        ) -> Vec<TransformComponent> {
            if let lightningcss::values::calc::Calc::Sum(a, b) = calc {
                let mut out = walk(a, ctx);
                out.extend(walk(b, ctx));
                return out;
            }
            if let lightningcss::values::calc::Calc::Function(f) = calc {
                if let lightningcss::values::calc::MathFunction::Calc(inner) = &**f {
                    return walk(inner, ctx);
                }
            }
            match calc_len_percent(calc, ctx) {
                Some(v) => one(v),
                None => Vec::new(),
            }
        }
        match lp {
            LengthPercentage::Calc(calc) => walk(calc, ctx),
            _ => match lp_to_len_percent(lp, ctx) {
                Some(v) => one(v),
                None => Vec::new(),
            },
        }
    }
    enum TransformComponent {
        Px(f32),
        Pct(f32),
    }
    for t in &list.0 {
        match t {
            CssTransform::Translate(x, y) => {
                for c in lp_component(x, ctx) {
                    match c {
                        TransformComponent::Px(v) => {
                            style.transforms.push(CatTransform::TranslateX { value: v });
                        }
                        TransformComponent::Pct(p) => {
                            style
                                .transforms
                                .push(CatTransform::TranslateXPercent { value: p });
                        }
                    }
                }
                for c in lp_component(y, ctx) {
                    match c {
                        TransformComponent::Px(v) => {
                            style.transforms.push(CatTransform::TranslateY { value: v });
                        }
                        TransformComponent::Pct(p) => {
                            style
                                .transforms
                                .push(CatTransform::TranslateYPercent { value: p });
                        }
                    }
                }
            }
            CssTransform::TranslateX(x) => {
                for c in lp_component(x, ctx) {
                    match c {
                        TransformComponent::Px(v) => {
                            style.transforms.push(CatTransform::TranslateX { value: v });
                        }
                        TransformComponent::Pct(p) => {
                            style
                                .transforms
                                .push(CatTransform::TranslateXPercent { value: p });
                        }
                    }
                }
            }
            CssTransform::TranslateY(y) => {
                for c in lp_component(y, ctx) {
                    match c {
                        TransformComponent::Px(v) => {
                            style.transforms.push(CatTransform::TranslateY { value: v });
                        }
                        TransformComponent::Pct(p) => {
                            style
                                .transforms
                                .push(CatTransform::TranslateYPercent { value: p });
                        }
                    }
                }
            }
            CssTransform::Scale(x, y) => {
                style.transforms.push(CatTransform::Scale {
                    value: number_or_percentage(x),
                });
                let sy = number_or_percentage(y);
                if sy != number_or_percentage(x) {
                    style.transforms.push(CatTransform::ScaleY { value: sy });
                }
            }
            CssTransform::ScaleX(x) => style.transforms.push(CatTransform::ScaleX {
                value: number_or_percentage(x),
            }),
            CssTransform::ScaleY(y) => style.transforms.push(CatTransform::ScaleY {
                value: number_or_percentage(y),
            }),
            CssTransform::Rotate(angle) => style.transforms.push(CatTransform::RotateDeg {
                value: angle.to_degrees(),
            }),
            CssTransform::TranslateZ(z) => style.transforms.push(CatTransform::TranslateZ {
                value: len_to_px(z, ctx),
            }),
            CssTransform::RotateX(angle) => style.transforms.push(CatTransform::RotateXDeg {
                value: angle.to_degrees(),
            }),
            CssTransform::RotateY(angle) => style.transforms.push(CatTransform::RotateYDeg {
                value: angle.to_degrees(),
            }),
            CssTransform::RotateZ(angle) => style.transforms.push(CatTransform::RotateDeg {
                value: angle.to_degrees(),
            }),
            CssTransform::Skew(x, y) => style.transforms.push(CatTransform::SkewDeg {
                x: x.to_degrees(),
                y: y.to_degrees(),
            }),
            CssTransform::SkewX(x) => style.transforms.push(CatTransform::SkewXDeg {
                value: x.to_degrees(),
            }),
            CssTransform::SkewY(y) => style.transforms.push(CatTransform::SkewYDeg {
                value: y.to_degrees(),
            }),
            CssTransform::Perspective(length) => style.transforms.push(CatTransform::Rotate3 {
                rotation_x: 0.0,
                rotation_y: 0.0,
                perspective: len_to_px(length, ctx),
            }),
            CssTransform::Matrix(m) => style.transforms.push(CatTransform::Matrix3d {
                values: [
                    m.a, m.b, 0.0, 0.0, m.c, m.d, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, m.e, m.f, 0.0,
                    1.0,
                ],
            }),
            CssTransform::Matrix3d(m) => style.transforms.push(CatTransform::Matrix3d {
                values: [
                    m.m11, m.m12, m.m13, m.m14, m.m21, m.m22, m.m23, m.m24, m.m31, m.m32, m.m33,
                    m.m34, m.m41, m.m42, m.m43, m.m44,
                ],
            }),
            _ => {}
        }
    }
}

fn position_to_origin(pos: &CssPositionValue, ctx: &EvalContext) -> Option<TransformOrigin> {
    fn axis(lp: &LengthPercentage, ctx: &EvalContext) -> Option<(f32, f32)> {
        match lp_to_len_percent(lp, ctx)? {
            LenPercent::Pct(p) => Some((p, 0.0)),
            LenPercent::Px(px) => Some((0.0, px)),
        }
    }
    fn comp<S: Copy>(
        c: &PositionComponent<S>,
        side: impl Fn(&S) -> Option<f32>,
        ctx: &EvalContext,
    ) -> Option<(f32, f32)> {
        match c {
            PositionComponent::Center => Some((0.5, 0.0)),
            PositionComponent::Length(lp) => axis(lp, ctx),
            PositionComponent::Side { side: s, offset } => {
                let base = side(s)?;
                let sign = (0.5 - base) * 2.0;
                Some(match offset {
                    None => (base, 0.0),
                    Some(o) => {
                        let (f, px) = axis(o, ctx)?;
                        (base + sign * f, sign * px)
                    }
                })
            }
        }
    }
    let h = |s: &HorizontalPositionKeyword| match s {
        HorizontalPositionKeyword::Left => Some(0.0),
        HorizontalPositionKeyword::Right => Some(1.0),
    };
    let v = |s: &VerticalPositionKeyword| match s {
        VerticalPositionKeyword::Top => Some(0.0),
        VerticalPositionKeyword::Bottom => Some(1.0),
    };
    Some(TransformOrigin::from_axes(
        comp(&pos.x, h, ctx)?,
        comp(&pos.y, v, ctx)?,
    ))
}

fn is_generic_sans_stack(list: &[CssFontFamily]) -> bool {
    list.iter()
        .any(|f| matches!(f, CssFontFamily::Generic(GenericFontFamily::SansSerif)))
}

fn hf_generic_primary(list: &[CssFontFamily]) -> bool {
    match list.first() {
        Some(CssFontFamily::Generic(generic)) => matches!(
            generic,
            GenericFontFamily::SansSerif
                | GenericFontFamily::Serif
                | GenericFontFamily::Monospace
                | GenericFontFamily::Cursive
                | GenericFontFamily::Fantasy
                | GenericFontFamily::SystemUI
                | GenericFontFamily::Emoji
                | GenericFontFamily::Math
                | GenericFontFamily::FangSong
                | GenericFontFamily::UISerif
                | GenericFontFamily::UISansSerif
                | GenericFontFamily::UIMonospace
        ),
        Some(CssFontFamily::FamilyName(name)) => name
            .to_css_string(PrinterOptions::default())
            .ok()
            .is_some_and(|s| {
                crate::style::hf_generic_family_name(&s.trim_matches(|c| c == '"' || c == '\''))
            }),
        _ => false,
    }
}

fn generic_to_cat(generic: &GenericFontFamily) -> Option<GenericFamily> {
    Some(match generic {
        GenericFontFamily::SansSerif => GenericFamily::SansSerif,
        GenericFontFamily::Serif => GenericFamily::Serif,
        GenericFontFamily::Monospace => GenericFamily::Monospace,
        _ => return None,
    })
}

pub fn apply_background_size_to_layers(style: &mut crate::style::NodeStyle) {
    for (index, layer) in style.background_layers.iter_mut().enumerate() {
        if let Some(parts) = cycle_slice(&style.bg_position_list, index) {
            gradient_set_position(layer, parts);
        }
        if let Some(rep) = cycle_slice(&style.bg_repeat_list, index) {
            gradient_set_repeat(layer, *rep);
        }
        if let Some(size) = cycle_slice(&style.bg_size_list, index) {
            layer_set_size(layer, size);
        }
    }
}

fn image_to_fill(image: &Image) -> Option<BackgroundFill> {
    match image {
        Image::Gradient(g) => gradient_to_fill(g),
        Image::Url(url) => {
            let src = url.url.trim();
            (!src.is_empty() && !src.starts_with("data:")).then(|| BackgroundFill::Image {
                image: crate::style::BackgroundImage {
                    src: src.to_string(),
                    ..Default::default()
                },
            })
        }
        _ => None,
    }
}

pub fn mask_image_from_css(image: Option<&Image>) -> Option<crate::style::MaskImage> {
    image
        .and_then(image_to_fill)
        .map(|fill| crate::style::MaskImage { fill })
}

pub fn mask_shorthand_from_css(
    mask: &lightningcss::properties::masking::Mask<'_>,
) -> Option<crate::style::MaskImage> {
    let mut fill = image_to_fill(&mask.image)?;
    if let crate::style::BackgroundFill::Image { image } = &mut fill {
        image.size = bg_image_size(&mask.size);
        image.position = position_parts(&mask.position);
        image.repeat = bg_repeat_axes(&mask.repeat);
    }
    Some(crate::style::MaskImage { fill })
}

fn bg_image_size(size: &BackgroundSize) -> crate::style::BackgroundImageSize {
    use crate::style::BackgroundImageSize as S;
    let side = |v: &LengthPercentageOrAuto| match v {
        LengthPercentageOrAuto::LengthPercentage(lp) => {
            let (f, px) = lp_split(lp);
            Some([f, px])
        }
        LengthPercentageOrAuto::Auto => None,
    };
    match size {
        BackgroundSize::Cover => S::Cover,
        BackgroundSize::Contain => S::Contain,
        BackgroundSize::Explicit { width, height } => match (side(width), side(height)) {
            (None, None) => S::Auto,
            (width, height) => S::Explicit { width, height },
        },
    }
}

fn bg_position_parts(
    position: &lightningcss::properties::background::BackgroundPosition,
) -> [[f32; 2]; 2] {
    position_parts(&position.into())
}

fn position_parts(pos: &CssPositionValue) -> [[f32; 2]; 2] {
    let x = match &pos.x {
        PositionComponent::Center => [0.5, 0.0],
        PositionComponent::Length(lp) => lp_split(lp).into(),
        PositionComponent::Side { side, offset } => {
            let (f, p) = offset.as_ref().map(lp_split).unwrap_or((0.0, 0.0));
            if matches!(side, HorizontalPositionKeyword::Right) {
                [1.0 - f, -p]
            } else {
                [f, p]
            }
        }
    };
    let y = match &pos.y {
        PositionComponent::Center => [0.5, 0.0],
        PositionComponent::Length(lp) => lp_split(lp).into(),
        PositionComponent::Side { side, offset } => {
            let (f, p) = offset.as_ref().map(lp_split).unwrap_or((0.0, 0.0));
            if matches!(side, VerticalPositionKeyword::Bottom) {
                [1.0 - f, -p]
            } else {
                [f, p]
            }
        }
    };
    [x, y]
}

fn object_position_parts(text: &str) -> Option<[[f32; 2]; 2]> {
    let part = |token: &str| -> Option<[f32; 2]> {
        match token {
            "left" | "top" => Some([0.0, 0.0]),
            "center" => Some([0.5, 0.0]),
            "right" | "bottom" => Some([1.0, 0.0]),
            _ => {
                if let Some(pct) = token.strip_suffix('%') {
                    pct.trim().parse::<f32>().ok().map(|v| [v / 100.0, 0.0])
                } else if let Some(px) = token.strip_suffix("px") {
                    px.trim().parse::<f32>().ok().map(|v| [0.0, v])
                } else {
                    None
                }
            }
        }
    };
    let tokens: Vec<&str> = text.split_whitespace().collect();
    match tokens.as_slice() {
        [one] => {
            let [x, y] = part(one)?;
            if matches!(*one, "top" | "bottom") {
                Some([[0.5, 0.0], [x, y]])
            } else {
                Some([[x, y], [0.5, 0.0]])
            }
        }
        [x_tok, y_tok] => {
            let x = part(x_tok)?;
            let y = part(y_tok)?;
            Some([x, y])
        }
        _ => None,
    }
}

fn list_style_type_to_cat(
    t: &lightningcss::properties::list::ListStyleType<'static>,
) -> Option<crate::style::ListStyleType> {
    use lightningcss::properties::list::{CounterStyle, ListStyleType as Css, PredefinedCounterStyle};
    Some(match t {
        Css::None => crate::style::ListStyleType::None,
        Css::String(_) => crate::style::ListStyleType::None,
        Css::CounterStyle(CounterStyle::Predefined(p)) => match p {
            PredefinedCounterStyle::Disc
            | PredefinedCounterStyle::Circle
            | PredefinedCounterStyle::Square
            | PredefinedCounterStyle::DisclosureOpen
            | PredefinedCounterStyle::DisclosureClosed => crate::style::ListStyleType::Disc,
            _ => crate::style::ListStyleType::Decimal,
        },
        Css::CounterStyle(_) => crate::style::ListStyleType::Decimal,
    })
}

fn bg_repeat_axes(repeat: &lightningcss::properties::background::BackgroundRepeat) -> [bool; 2] {
    use lightningcss::properties::background::BackgroundRepeatKeyword as K;
    [
        !matches!(repeat.x, K::NoRepeat),
        !matches!(repeat.y, K::NoRepeat),
    ]
}

fn gradient_to_fill(g: &Gradient) -> Option<BackgroundFill> {
    match g {
        Gradient::Linear(lg) => linear_to_fill(lg, false),
        Gradient::RepeatingLinear(lg) => linear_to_fill(lg, true),
        Gradient::Radial(rg) => radial_to_fill(rg, false),
        Gradient::RepeatingRadial(rg) => radial_to_fill(rg, true),
        Gradient::Conic(cg) => conic_to_fill(cg, false),
        Gradient::RepeatingConic(cg) => conic_to_fill(cg, true),
        _ => None,
    }
}

fn linear_to_fill(
    lg: &lightningcss::values::gradient::LinearGradient,
    repeat: bool,
) -> Option<BackgroundFill> {
    let (angle, direction) = match &lg.direction {
        LineDirection::Angle(a) => (Some(a.to_degrees()), None),
        LineDirection::Horizontal(h) => (
            None,
            Some(match h {
                HorizontalPositionKeyword::Right => GradientDirection::ToRight,
                _ => GradientDirection::ToLeft,
            }),
        ),
        LineDirection::Vertical(v) => (
            None,
            Some(match v {
                VerticalPositionKeyword::Bottom => GradientDirection::ToBottom,
                _ => GradientDirection::ToTop,
            }),
        ),
        LineDirection::Corner {
            horizontal,
            vertical,
        } => (
            None,
            Some(match (horizontal, vertical) {
                (HorizontalPositionKeyword::Right, VerticalPositionKeyword::Bottom) => {
                    GradientDirection::ToBottomRight
                }
                (HorizontalPositionKeyword::Right, _) => GradientDirection::ToRight,
                (_, VerticalPositionKeyword::Bottom) => GradientDirection::ToBottom,
                _ => GradientDirection::ToTop,
            }),
        ),
    };
    Some(BackgroundFill::ArbitraryGradient {
        gradient: crate::style::ArbitraryGradient::LinearGradient {
            angle_deg: angle,
            direction,
            stops: gradient_items_to_stops(&lg.items)?,
            size: None,
            repeat,
            position: None,
            position_px: None,
            size_pct: None,
            bg_repeat: None,
        },
    })
}

fn radial_to_fill(
    rg: &lightningcss::values::gradient::RadialGradient,
    repeat: bool,
) -> Option<BackgroundFill> {
    use lightningcss::values::gradient::{Circle, Ellipse, EndingShape};

    let (shape, radii, extent) = match &rg.shape {
        EndingShape::Circle(c) => (
            crate::style::RadialShape::Circle,
            match c {
                Circle::Radius(r) => {
                    Some([length_to_gradient_length(r), length_to_gradient_length(r)])
                }
                Circle::Extent(_) => None,
            },
            match c {
                Circle::Extent(e) => extent_from_css(e),
                Circle::Radius(_) => crate::style::RadialExtent::FarthestCorner,
            },
        ),
        EndingShape::Ellipse(e) => (
            crate::style::RadialShape::Ellipse,
            match e {
                Ellipse::Size { x, y } => Some([
                    length_percentage_to_gradient_length(x),
                    length_percentage_to_gradient_length(y),
                ]),
                Ellipse::Extent(_) => None,
            },
            match e {
                Ellipse::Extent(e) => extent_from_css(e),
                Ellipse::Size { .. } => crate::style::RadialExtent::FarthestCorner,
            },
        ),
    };

    let center = css_position_ratio(&rg.position);

    Some(BackgroundFill::ArbitraryGradient {
        gradient: crate::style::ArbitraryGradient::RadialGradient {
            center,
            stops: gradient_items_to_stops(&rg.items)?,
            size: None,
            repeat,
            size_pct: None,
            position: None,
            position_px: None,
            bg_repeat: None,
            shape,
            radii,
            extent,
        },
    })
}

fn css_position_ratio(position: &lightningcss::values::position::Position) -> [f32; 2] {
    use lightningcss::values::position::{PositionComponent, VerticalPositionKeyword};
    let x = match &position.x {
        PositionComponent::Center => 0.5,
        PositionComponent::Length(LengthPercentage::Percentage(p)) => p.0,
        PositionComponent::Length(LengthPercentage::Dimension(d)) => {
            length_value_to_px(d, &EvalContext::default())
        }
        PositionComponent::Side { side, .. } => {
            if matches!(
                side,
                lightningcss::values::position::HorizontalPositionKeyword::Right
            ) {
                1.0
            } else {
                0.0
            }
        }
        _ => 0.5,
    };
    let y = match &position.y {
        PositionComponent::Center => 0.5,
        PositionComponent::Length(LengthPercentage::Percentage(p)) => p.0,
        PositionComponent::Length(LengthPercentage::Dimension(d)) => {
            length_value_to_px(d, &EvalContext::default())
        }
        PositionComponent::Side { side, .. } => {
            if matches!(side, VerticalPositionKeyword::Bottom) {
                1.0
            } else {
                0.0
            }
        }
        _ => 0.5,
    };
    [x, y]
}

fn conic_to_fill(
    cg: &lightningcss::values::gradient::ConicGradient,
    repeat: bool,
) -> Option<BackgroundFill> {
    Some(BackgroundFill::ArbitraryGradient {
        gradient: crate::style::ArbitraryGradient::ConicGradient {
            angle_deg: Some(cg.angle.to_degrees()),
            center: Some(css_position_ratio(&cg.position)),
            stops: conic_items_to_stops(&cg.items)?,
            size: None,
            repeat,
        },
    })
}

fn conic_items_to_stops(
    items: &[lightningcss::values::gradient::GradientItem<
        lightningcss::values::angle::AnglePercentage,
    >],
) -> Option<Vec<GradientStop>> {
    let mut stops = Vec::new();
    let total = items.len().max(2) as f32;
    for (i, item) in items.iter().enumerate() {
        let lightningcss::values::gradient::GradientItem::ColorStop(stop) = item else {
            continue;
        };
        let color = css_color_to_f32(&stop.color)?;
        let ch = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;

        use lightningcss::values::percentage::DimensionPercentage;
        let (pos, unit) = match &stop.position {
            Some(DimensionPercentage::Percentage(p)) => (p.0, StopUnit::Fraction),
            Some(DimensionPercentage::Dimension(a)) => (a.to_degrees() / 360.0, StopUnit::Fraction),
            None => (i as f32 / (total - 1.0), StopUnit::Fraction),
            _ => continue,
        };
        stops.push(GradientStop {
            pos,
            unit,
            color: ColorToken::Custom(ch(color[0]), ch(color[1]), ch(color[2]), ch(color[3])),
        });
    }
    Some(stops)
}

fn extent_from_css(e: &lightningcss::values::gradient::ShapeExtent) -> crate::style::RadialExtent {
    use lightningcss::values::gradient::ShapeExtent;
    match e {
        ShapeExtent::ClosestSide => crate::style::RadialExtent::ClosestSide,
        ShapeExtent::FarthestSide => crate::style::RadialExtent::FarthestSide,
        ShapeExtent::ClosestCorner => crate::style::RadialExtent::ClosestCorner,
        ShapeExtent::FarthestCorner => crate::style::RadialExtent::FarthestCorner,
    }
}

fn length_to_gradient_length(l: &Length) -> crate::style::GradientLength {
    match l {
        Length::Value(v) => crate::style::GradientLength::Px {
            value: length_value_to_px(v, &EvalContext::default()),
        },
        Length::Calc(_) => crate::style::GradientLength::Px { value: 0.0 },
    }
}

fn length_percentage_to_gradient_length(lp: &LengthPercentage) -> crate::style::GradientLength {
    match lp {
        LengthPercentage::Percentage(p) => {
            crate::style::GradientLength::Percent { value: p.0 * 100.0 }
        }
        LengthPercentage::Dimension(d) => crate::style::GradientLength::Px {
            value: length_value_to_px(d, &EvalContext::default()),
        },
        LengthPercentage::Calc(_) => crate::style::GradientLength::Percent { value: 0.0 },
    }
}

fn gradient_items_to_stops(items: &[GradientItem<LengthPercentage>]) -> Option<Vec<GradientStop>> {
    let mut stops = Vec::new();
    let total = items.len().max(2) as f32;
    for (i, item) in items.iter().enumerate() {
        let GradientItem::ColorStop(stop) = item else {
            continue;
        };
        let color = css_color_to_f32(&stop.color)?;
        let ch = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        let (pos, unit) = match &stop.position {
            Some(LengthPercentage::Percentage(p)) => (p.0, StopUnit::Fraction),
            Some(LengthPercentage::Dimension(d)) => {
                (length_value_to_px(d, &EvalContext::default()), StopUnit::Px)
            }
            None => (i as f32 / (total - 1.0), StopUnit::Fraction),
            _ => continue,
        };
        stops.push(GradientStop {
            pos,
            unit,
            color: ColorToken::Custom(ch(color[0]), ch(color[1]), ch(color[2]), ch(color[3])),
        });
    }
    Some(stops)
}

fn length_value_to_px(v: &LengthValue, ctx: &EvalContext) -> f32 {
    match v {
        LengthValue::Px(x) => *x,
        LengthValue::Rem(x) => x * ctx.rem_base,
        LengthValue::Em(x) => x * ctx.em_base,
        LengthValue::Ch(x) => x * 0.6 * ctx.em_base,
        LengthValue::Vw(x) => x * ctx.viewport.0 / 100.0,
        LengthValue::Vh(x) => x * ctx.viewport.1 / 100.0,
        LengthValue::Vmin(x) => x * ctx.viewport.0.min(ctx.viewport.1) / 100.0,
        LengthValue::Vmax(x) => x * ctx.viewport.0.max(ctx.viewport.1) / 100.0,
        LengthValue::Lvw(x) | LengthValue::Svw(x) | LengthValue::Dvw(x) => {
            x * ctx.viewport.0 / 100.0
        }
        LengthValue::Lvh(x) | LengthValue::Svh(x) | LengthValue::Dvh(x) => {
            x * ctx.viewport.1 / 100.0
        }
        LengthValue::Lvmin(x) | LengthValue::Svmin(x) | LengthValue::Dvmin(x) => {
            x * ctx.viewport.0.min(ctx.viewport.1) / 100.0
        }
        LengthValue::Lvmax(x) | LengthValue::Svmax(x) | LengthValue::Dvmax(x) => {
            x * ctx.viewport.0.max(ctx.viewport.1) / 100.0
        }
        LengthValue::Cqw(x) => x * ctx.query_size().0 / 100.0,
        LengthValue::Cqh(x) => x * ctx.query_size().1 / 100.0,
        LengthValue::Pt(x) => x * 96.0 / 72.0,
        LengthValue::In(x) => x * 96.0,
        LengthValue::Cm(x) => x * 96.0 / 2.54,
        LengthValue::Mm(x) => x * 96.0 / 25.4,
        LengthValue::Pc(x) => x * 16.0,
        _ => 0.0,
    }
}

fn lp_split(lp: &LengthPercentage) -> (f32, f32) {
    match lp {
        LengthPercentage::Percentage(p) => (p.0, 0.0),
        LengthPercentage::Dimension(l) => (0.0, l.to_px().unwrap_or(0.0)),
        _ => (0.0, 0.0),
    }
}

fn cycle_slice<T>(list: &[T], index: usize) -> Option<&T> {
    if list.is_empty() {
        None
    } else {
        Some(&list[index % list.len()])
    }
}

fn gradient_set_position(fill: &mut crate::style::BackgroundFill, parts: &[[f32; 2]; 2]) {
    match fill {
        crate::style::BackgroundFill::Image { image } => image.position = *parts,
        crate::style::BackgroundFill::ArbitraryGradient {
            gradient:
                ArbitraryGradient::LinearGradient {
                    position,
                    position_px,
                    ..
                }
                | ArbitraryGradient::RadialGradient {
                    position,
                    position_px,
                    ..
                },
        } => {
            *position = Some([parts[0][0], parts[1][0]]);
            *position_px = Some([parts[0][1], parts[1][1]]);
        }
        _ => {}
    }
}

fn gradient_set_repeat(fill: &mut crate::style::BackgroundFill, rep: [bool; 2]) {
    match fill {
        crate::style::BackgroundFill::Image { image } => image.repeat = rep,
        crate::style::BackgroundFill::ArbitraryGradient {
            gradient:
                ArbitraryGradient::LinearGradient { bg_repeat, .. }
                | ArbitraryGradient::RadialGradient { bg_repeat, .. },
        } => *bg_repeat = Some(rep),
        _ => {}
    }
}

fn gradient_box_set_size(
    size: &mut Option<[f32; 2]>,
    size_pct: &mut Option<[f32; 2]>,
    spec: &crate::style::BackgroundImageSize,
) {
    if let crate::style::BackgroundImageSize::Explicit { width, height } = spec
        && let (Some(w), Some(h)) = (width, height)
    {
        *size = Some([w[1], h[1]]);
        *size_pct = [w[0], h[0]]
            .iter()
            .any(|f| *f != 0.0)
            .then_some([w[0], h[0]]);
    }
}

fn layer_set_size(
    fill: &mut crate::style::BackgroundFill,
    spec: &crate::style::BackgroundImageSize,
) {
    match fill {
        crate::style::BackgroundFill::Image { image } => image.size = *spec,
        crate::style::BackgroundFill::ArbitraryGradient { gradient } => match gradient {
            ArbitraryGradient::LinearGradient { size, size_pct, .. }
            | ArbitraryGradient::RadialGradient { size, size_pct, .. } => {
                gradient_box_set_size(size, size_pct, spec);
            }
            ArbitraryGradient::ConicGradient { size, .. }
            | ArbitraryGradient::Turbulence { size, .. } => {
                if let crate::style::BackgroundImageSize::Explicit { width, height } = spec
                    && let (Some(w), Some(h)) = (width, height)
                    && w[0] == 0.0
                    && h[0] == 0.0
                {
                    *size = Some([w[1], h[1]]);
                }
            }
        },
        _ => {}
    }
}

fn apply_shorthand_box(fill: &mut crate::style::BackgroundFill, bg: &Background) {
    use crate::style::ArbitraryGradient;
    use lightningcss::properties::background::BackgroundSize;

    if let crate::style::BackgroundFill::Image { image } = fill {
        image.size = bg_image_size(&bg.size);
        image.position = bg_position_parts(&bg.position);
        image.repeat = bg_repeat_axes(&bg.repeat);
        return;
    }
    let crate::style::BackgroundFill::ArbitraryGradient {
        gradient:
            ArbitraryGradient::LinearGradient {
                size,
                position,
                position_px,
                size_pct,
                bg_repeat,
                ..
            }
            | ArbitraryGradient::RadialGradient {
                size,
                position,
                position_px,
                size_pct,
                bg_repeat,
                ..
            },
    } = fill
    else {
        return;
    };

    let rep = bg_repeat_axes(&bg.repeat);
    *bg_repeat = (rep != [true, true]).then_some(rep);

    if let BackgroundSize::Explicit { width, height } = &bg.size {
        let mut pct = [0.0f32; 2];
        let mut px = [0.0f32; 2];
        let mut auto = false;
        for (i, v) in [width, height].into_iter().enumerate() {
            match v {
                LengthPercentageOrAuto::LengthPercentage(lp) => {
                    let (f, p) = lp_split(lp);
                    pct[i] = f;
                    px[i] = p;
                }
                LengthPercentageOrAuto::Auto => auto = true,
            }
        }
        if auto {
            return;
        }
        *size = Some(px);
        *size_pct = pct.iter().any(|f| *f != 0.0).then_some(pct);
    }

    let [x, y] = bg_position_parts(&bg.position);
    if x != [0.0, 0.0] || y != [0.0, 0.0] || rep != [true, true] {
        *position = Some([x[0], y[0]]);
        *position_px = Some([x[1], y[1]]);
    }
}

pub fn background_from_css(
    value: &str,
) -> (
    Option<crate::style::ColorToken>,
    Vec<crate::style::BackgroundFill>,
) {
    use std::cell::RefCell;
    use std::collections::HashMap;

    type Parsed = (
        Option<crate::style::ColorToken>,
        Vec<crate::style::BackgroundFill>,
    );
    thread_local! {
        static CACHE: RefCell<HashMap<String, Parsed>> = RefCell::new(HashMap::new());
    }

    if let Some(hit) = CACHE.with(|c| c.borrow().get(value).cloned()) {
        return hit;
    }

    let leaked: &'static str = Box::leak(value.to_string().into_boxed_str());
    let mut color = None;
    let mut layers = Vec::new();
    let parsed = Property::parse_string(
        PropertyId::BackgroundImage,
        leaked,
        lightningcss::stylesheet::ParserOptions::default(),
    );
    if let Ok(Property::BackgroundImage(images)) = parsed {
        layers.extend(images.iter().filter_map(image_to_fill));
    }
    if layers.is_empty()
        && let Ok(Property::Background(bgs)) = Property::parse_string(
            PropertyId::Background,
            leaked,
            lightningcss::stylesheet::ParserOptions::default(),
        )
    {
        for bg in bgs.iter() {
            color = color.or_else(|| color_token(&bg.color));
            if let Some(mut fill) = image_to_fill(&bg.image) {
                apply_shorthand_box(&mut fill, bg);
                layers.push(fill);
            }
        }
    }
    let out = (color, layers);
    CACHE.with(|c| {
        let mut cache = c.borrow_mut();
        if cache.len() > 512 {
            cache.clear();
        }
        cache.insert(value.to_string(), out.clone());
    });
    out
}

pub fn box_shadow_from_css(value: &str) -> (Vec<CatBoxShadow>, Vec<InsetShadow>) {
    let mut style = crate::style::NodeStyle::default();
    if let Ok(Property::BoxShadow(shadows, _)) = Property::parse_string(
        PropertyId::BoxShadow(lightningcss::vendor_prefix::VendorPrefix::None),
        value,
        lightningcss::stylesheet::ParserOptions::default(),
    ) {
        for shadow in &shadows {
            apply_box_shadow(&mut style, shadow, &EvalContext::default());
        }
    }
    (style.box_shadow, style.inset_shadow)
}
