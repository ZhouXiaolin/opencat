//! 强类型 [`Property`] → [`NodeStyle`] 映射。
//!
//! NodeStyle 是引擎既有消费端（taffy 布局、Skia 绘制、每帧 mutations）
//! 的稳定契约，这里只做「CSS 值 → 既有字段」的搬运；字段形态里 tailwind
//! 特化的部分（width/width_percent 二分、text_px 等）按现状适配，待
//! NodeStyle 归一为标准 CSS 值模型后本模块同步简化。
//!
//! sigma 约定与浏览器标准对齐：box/text-shadow 的 CSS blur radius 折半，
//! backdrop-filter 的 blur 值直用。

use lightningcss::properties::align::{
    AlignContent, AlignItems as CssAlignItems, AlignSelf as CssAlignSelf, ContentDistribution,
    ContentPosition, GapValue, JustifyContent as CssJustifyContent, SelfPosition,
};
use lightningcss::properties::background::{Background, BackgroundClip, BackgroundSize};
use lightningcss::properties::border::{Border, BorderSideWidth, LineStyle};
use lightningcss::properties::border_radius::BorderRadius as CssBorderRadius;
use lightningcss::properties::box_shadow::BoxShadow as CssBoxShadow;
use lightningcss::properties::custom::{
    CustomProperty, CustomPropertyName, Function, Token, TokenList, TokenOrValue, Variable,
};
use lightningcss::properties::display::{Display, DisplayInside, DisplayOutside};
use lightningcss::properties::effects::{BlendMode as CssBlendMode, Filter, FilterList};
use lightningcss::properties::flex::{FlexDirection as CssFlexDirection, FlexWrap as CssFlexWrap};
use lightningcss::properties::font::{
    AbsoluteFontWeight, FontFamily as CssFontFamily, FontSize, FontStyle as CssFontStyle,
    FontWeight as CssFontWeight, GenericFontFamily, LineHeight as CssLineHeight,
};
use lightningcss::properties::overflow::{OverflowKeyword, TextOverflow};
use lightningcss::properties::position::Position as CssPosition;
use lightningcss::properties::size::{MaxSize, Size};
use lightningcss::properties::svg::SVGPaint;
use lightningcss::properties::text::{
    Spacing, TextAlign as CssTextAlign, TextDecorationLine, TextTransformCase, WhiteSpace,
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
    CssFilter, CssFilterKind, CssFilterOp, FlexDirection, FlexWrap, GenericFamily,
    GradientDirection, GradientStop, InsetShadow, JustifyContent, LengthPercentageAuto,
    ObjectPosition, StopUnit,
    TextAlign, TextShadow as CatTextShadow, TextTransform, Transform as CatTransform,
    TransformOrigin,
};

use super::EvalContext;
use super::VarSource;
use super::eval::{css_color_to_f32, dimension_to_px, length_to_px, serialize_tokens};

fn warn_unsupported(pid: PropertyId, why: &str) {
    let name = pid
        .to_css_string(PrinterOptions::default())
        .unwrap_or_else(|_| "<prop>".into());
    log::warn!("css: {name} 暂不支持（{why}），已跳过");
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

/// DimensionPercentage → px/percent。Calc 已在 eval 层化简；残余的
/// px/% 混合形态无载体。em/rem 等 typed 单位在此换算。
fn lp_to_len_percent(lp: &LengthPercentage, ctx: &EvalContext) -> Option<LenPercent> {
    Some(match lp {
        LengthPercentage::Dimension(unit) => match unit {
            LengthValue::Px(v) => LenPercent::Px(*v),
            LengthValue::Rem(v) => LenPercent::Px(v * ctx.rem_base),
            LengthValue::Em(v) => LenPercent::Px(v * ctx.em_base),
            // `1ch` = "0" 字形的 advance。级联期拿不到字体度量，取等宽编码
            // 字体的通用值 0.6em（JetBrains Mono/SF Mono/Menlo 的实测值；
            // 打字机 reveal、`Nch` 宽度动画是 ch 的主用场景，均为等宽字体）。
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

/// `calc()` 求值到 px/percent 两态。min()/max()/clamp() 只在参数可完全
/// 化简为单一 px（或单一 percent）时求值——混合 px/% 的比较依赖宿主
/// 尺寸，级联期无载体，保守放弃（语料 clamp 均为 px 形态，如
/// `clamp(110px, 16vw, 180px)`）。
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

/// [`Length`]（可含 calc()）→ px。eval 层已化简常规 calc；残余形态按 0 处理。
fn len_to_px(len: &Length, ctx: &EvalContext) -> f32 {
    match len {
        Length::Value(v) => length_value_to_px(v, ctx),
        Length::Calc(_) => 0.0,
    }
}

fn lpoa_to_cat(v: &LengthPercentageOrAuto, ctx: &EvalContext) -> Option<LengthPercentageAuto> {
    Some(match v {
        LengthPercentageOrAuto::Auto => LengthPercentageAuto::Auto,
        LengthPercentageOrAuto::LengthPercentage(lp) => match lp_to_len_percent(lp, ctx)? {
            LenPercent::Px(px) => LengthPercentageAuto::Length(px),
            LenPercent::Pct(p) => LengthPercentageAuto::Percent(p),
        },
    })
}

fn number_or_percentage(n: &NumberOrPercentage) -> f32 {
    match n {
        NumberOrPercentage::Number(v) => *v,
        NumberOrPercentage::Percentage(p) => p.0,
    }
}

/// 主入口：把一条类型化声明写进 NodeStyle。刻意不做 `use Property::*`——
/// 变体名与 style.rs 的类型名大量同名（FlexDirection/Display/…），
/// 全限定避免遮蔽。
pub fn apply_property(
    style: &mut crate::style::NodeStyle,
    prop: &Property<'static>,
    ctx: &EvalContext,
) {
    // SVG 绘制属性（可继承）原文留底：内联 `<svg>` 的根元素注入用
    // （NodeStyle::svg_paint_css）。按层叠序追加，同属性后者胜出。按属性 id
    // 判定：`stroke-width: 1.8` 这类无单位值走 Unparsed 变体，同样留底。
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
        // ---- 布局 ----
        Property::Display(d) => match d {
            Display::Pair(pair) => {
                style.is_flex = matches!(pair.inside, DisplayInside::Flex(_));
                style.is_grid = matches!(pair.inside, DisplayInside::Grid);
                style.inline_level = pair.outside == DisplayOutside::Inline;
                // inline 的内部类型是 flow 才是可断行的行内盒；flow-root
                // （inline-block）/flex/grid/table 都是原子盒。
                style.inline_atomic =
                    style.inline_level && !matches!(pair.inside, DisplayInside::Flow);
                style.display_block_level = !style.inline_level;
                style.display_list_item = pair.is_list_item;
            }
            _ => {
                style.is_flex = false;
                style.is_grid = false;
                style.inline_level = false;
                style.inline_atomic = false;
                style.display_block_level = true;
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
                // sub/super 的偏移依字体度量，按基线近似。
                CssVa::Keyword(_) => Va::Baseline,
                CssVa::Length(lp) => lp_to_px(lp, ctx).map_or(Va::Baseline, Va::Shift),
            });
        }
        Property::FlexDirection(v, _) => {
            style.flex_direction = Some(match v {
                CssFlexDirection::Row => FlexDirection::Row,
                CssFlexDirection::Column => FlexDirection::Col,
                CssFlexDirection::RowReverse => FlexDirection::RowReverse,
                CssFlexDirection::ColumnReverse => FlexDirection::ColReverse,
            });
        }
        Property::FlexWrap(v, _) => {
            style.flex_wrap = Some(match v {
                CssFlexWrap::NoWrap => FlexWrap::NoWrap,
                CssFlexWrap::Wrap => FlexWrap::Wrap,
                CssFlexWrap::WrapReverse => FlexWrap::WrapReverse,
            });
        }
        Property::FlexGrow(v, _) => style.flex_grow = Some(*v),
        Property::FlexShrink(v, _) => style.flex_shrink = Some(*v),
        Property::FlexBasis(v, _) => style.flex_basis = lpoa_to_cat(v, ctx),
        // `flex` 简写展开（tailwind `flex-1` / `flex-none`）。
        Property::Flex(flex, _) => {
            style.flex_grow = Some(flex.grow);
            style.flex_shrink = Some(flex.shrink);
            style.flex_basis = lpoa_to_cat(&flex.basis, ctx);
        }
        Property::JustifyContent(v, _) => style.justify_content = justify_to_cat(v),
        Property::AlignContent(v, _) => style.align_content = align_content_to_cat(v),
        Property::AlignItems(v, _) => style.align_items = align_items_to_cat(v),
        Property::AlignSelf(v, _) => style.align_self = align_self_to_cat(v),
        Property::Gap(g) => {
            if let Some(px) = gap_to_px(&g.row, ctx) {
                style.gap = Some(px);
                style.gap_y = Some(px);
            }
            if let Some(px) = gap_to_px(&g.column, ctx) {
                style.gap_x = Some(px);
            }
        }
        Property::RowGap(v) => style.gap_y = gap_to_px(v, ctx),
        Property::ColumnGap(v) => style.gap_x = gap_to_px(v, ctx),
        Property::Width(v) => {
            if let Size::LengthPercentage(lp) = v {
                match lp_to_len_percent(lp, ctx) {
                    Some(LenPercent::Px(px)) => style.width = Some(px),
                    Some(LenPercent::Pct(p)) => style.width_percent = Some(p),
                    None => warn_unsupported(PropertyId::Width, "calc"),
                }
            }
        }
        Property::Height(v) => {
            if let Size::LengthPercentage(lp) = v {
                match lp_to_len_percent(lp, ctx) {
                    Some(LenPercent::Px(px)) => style.height = Some(px),
                    Some(LenPercent::Pct(p)) => style.height_percent = Some(p),
                    None => warn_unsupported(PropertyId::Height, "calc"),
                }
            }
        }
        Property::MinWidth(v) => style.min_width = size_to_cat(v, ctx),
        Property::MinHeight(v) => style.min_height = size_to_cat(v, ctx),
        Property::MaxWidth(v) => {
            if let MaxSize::LengthPercentage(lp) = v {
                style.max_width = lp_to_px(lp, ctx);
            }
        }
        Property::Padding(v) => {
            padding_longhand(&mut style.padding_top, &v.top, ctx);
            padding_longhand(&mut style.padding_right, &v.right, ctx);
            padding_longhand(&mut style.padding_bottom, &v.bottom, ctx);
            padding_longhand(&mut style.padding_left, &v.left, ctx);
        }
        Property::PaddingTop(v) => padding_longhand(&mut style.padding_top, v, ctx),
        Property::PaddingRight(v) => padding_longhand(&mut style.padding_right, v, ctx),
        Property::PaddingBottom(v) => padding_longhand(&mut style.padding_bottom, v, ctx),
        Property::PaddingLeft(v) => padding_longhand(&mut style.padding_left, v, ctx),
        // tailwind v4 产物用逻辑属性承载 px-/py- 类（padding-inline/block）。
        Property::PaddingBlock(v) => {
            padding_longhand(&mut style.padding_top, &v.block_start, ctx);
            padding_longhand(&mut style.padding_bottom, &v.block_end, ctx);
        }
        Property::PaddingInline(v) => {
            padding_longhand(&mut style.padding_left, &v.inline_start, ctx);
            padding_longhand(&mut style.padding_right, &v.inline_end, ctx);
        }
        Property::PaddingInlineStart(v) => padding_longhand(&mut style.padding_left, v, ctx),
        Property::Margin(v) => {
            style.margin_top = lpoa_to_cat(&v.top, ctx);
            style.margin_right = lpoa_to_cat(&v.right, ctx);
            style.margin_bottom = lpoa_to_cat(&v.bottom, ctx);
            style.margin_left = lpoa_to_cat(&v.left, ctx);
        }
        Property::MarginTop(v) => style.margin_top = lpoa_to_cat(v, ctx),
        Property::MarginRight(v) => style.margin_right = lpoa_to_cat(v, ctx),
        Property::MarginBottom(v) => style.margin_bottom = lpoa_to_cat(v, ctx),
        Property::MarginLeft(v) => style.margin_left = lpoa_to_cat(v, ctx),
        Property::MarginInlineEnd(v) => style.margin_right = lpoa_to_cat(v, ctx),
        Property::Position(v) => {
            // static 是初始值，记 None（非包含块）；relative 才是显式定位。
            style.position = match v {
                CssPosition::Absolute | CssPosition::Fixed => {
                    Some(crate::style::Position::Absolute)
                }
                CssPosition::Relative => Some(crate::style::Position::Relative),
                CssPosition::Static => None,
                CssPosition::Sticky(_) => Some(crate::style::Position::Relative),
            };
        }
        Property::Top(v) => style.inset_top = lpoa_to_cat(v, ctx),
        Property::Right(v) => style.inset_right = lpoa_to_cat(v, ctx),
        Property::Bottom(v) => style.inset_bottom = lpoa_to_cat(v, ctx),
        Property::Left(v) => style.inset_left = lpoa_to_cat(v, ctx),
        Property::Inset(v) => {
            // `inset: 0` 这类简写（tailwind 的 inset-0/ inset-x-* 都会产生）。
            style.inset_top = lpoa_to_cat(&v.top, ctx);
            style.inset_right = lpoa_to_cat(&v.right, ctx);
            style.inset_bottom = lpoa_to_cat(&v.bottom, ctx);
            style.inset_left = lpoa_to_cat(&v.left, ctx);
        }
        Property::ZIndex(v) => {
            if let lightningcss::properties::position::ZIndex::Integer(i) = v {
                style.z_index = Some(*i);
            }
        }
        Property::Order(v, _) => style.order = Some(*v),
        Property::AspectRatio(v) => {
            if let Some(r) = &v.ratio {
                if r.1 != 0.0 {
                    style.aspect_ratio = Some(r.0 / r.1);
                }
            }
        }
        Property::Overflow(v) => {
            style.overflow_hidden = matches!(v.x, OverflowKeyword::Hidden | OverflowKeyword::Clip);
            style.overflow_y_visible =
                !matches!(v.y, OverflowKeyword::Hidden | OverflowKeyword::Clip);
            style.overflow_visible = matches!(v.x, OverflowKeyword::Visible);
        }
        // 单轴长写（打字揭示 `overflow-x:clip; overflow-y:visible`）。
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
        Property::BackgroundColor(c) => style.bg_color = color_token(c),
        // `background` 简写（hyperframes 页面的主力写法：`background:#010101`
        // / `background:repeating-linear-gradient(...)`）。lightningcss 只
        // 在 longhand 才拆成 BackgroundColor/BackgroundImage，简写整条进这里。
        Property::Background(layers) => {
            for (index, bg) in layers.iter().enumerate() {
                style.bg_color = color_token(&bg.color);
                if index == 0 {
                    // 简写同时重置位图层的尺寸/定位/平铺长写。
                    style.bg_image_size = Some(bg_image_size(&bg.size));
                    style.bg_position = Some(bg_position_parts(&bg.position));
                    style.bg_repeat = Some(bg_repeat_axes(&bg.repeat));
                }
                if let Some(mut fill) = image_to_fill(&bg.image) {
                    // 渐变层的 position/size/no-repeat 同样要落层
                    // （`linear-gradient(...) center / 100% 2px no-repeat`
                    // 的细线条带语义），与 var 展开兜底分支一致。
                    apply_shorthand_box(&mut fill, bg);
                    style.background_layers.push(fill);
                }
            }
        }
        Property::BackgroundImage(images) => {
            for image in images {
                if let Some(fill) = image_to_fill(image) {
                    style.background_layers.push(fill);
                }
            }
        }
        Property::BackgroundPosition(positions) => {
            if let Some(position) = positions.first() {
                style.bg_position = Some(bg_position_parts(position));
            }
        }
        Property::BackgroundRepeat(repeats) => {
            if let Some(repeat) = repeats.first() {
                style.bg_repeat = Some(bg_repeat_axes(repeat));
            }
        }
        Property::BackgroundClip(v, _) => {
            if v.iter().any(|c| matches!(c, BackgroundClip::Text)) {
                style.background_clip = crate::style::BackgroundClip::Text;
            }
        }
        Property::BackgroundSize(sizes) => {
            if let Some(size) = sizes.first() {
                style.bg_image_size = Some(bg_image_size(size));
            }
            if let Some(BackgroundSize::Explicit { width, height }) = sizes.first() {
                // 百分比尺寸解析期没有盒子，按口径原样留存（占盒比例），
                // `apply_background_size_to_layers` 回填进层的 `size_pct`。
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
        }
        // `border-color: a b c d` 展开成四条边的槽位；`border_top_color` 等
        // 都是 `Option`，没声明的边走 `border_color` 的统一色。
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
        // 分边单属性：tailwind 的 `border-t` / `border-b-[#232326]` 产出这些
        // 形态，颜色/宽度按边落位。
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
        // 后声明的 box-shadow 整体替换先前的（层叠语义），不累加。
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
        // `clip-path: inset(...)`（s4 均衡器的揭示裁切）。序列化回 CSS 文本
        // 再走 `ClipPath::parse_css`——只在脚本通道里存在的能力，样式表
        // 此前整条落空，被裁的元素从头到尾全露。
        Property::ClipPath(clip, _) => {
            if let Ok(css) = clip.to_css_string(PrinterOptions::default()) {
                style.clip_path = crate::style::ClipPath::parse_css(&css);
            }
        }
        Property::BackdropFilter(list, _) => {
            if let FilterList::Filters(filters) = list {
                for filter in filters {
                    match filter {
                        // 浏览器语义：backdrop-filter 的 blur px 直用。
                        // blur 单独走 `backdrop_blur_sigma`（两遍法要用 sigma），
                        // 不进 `backdrop_filter`，否则会被应用两次。
                        Filter::Blur(radius) => {
                            style.backdrop_blur_sigma = Some(len_to_px(radius, ctx));
                        }
                        // 其余算子按声明顺序折叠进 `backdrop_filter`，由
                        // `css_filter_image_filter` 在合成层上还原。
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
        // 独立 `translate` 属性（CSS Transforms 2）：hyperframes 语料的
        // studio 偏移走 `translate: var(--hf-studio-offset-x, 0px) ...`，
        // 不消费即整条丢弃、元素少一个 px 级位移。规范合成序 = translate
        // 最外层（先于 `transform` 列表），与声明先后无关——入独立向量，
        // 合成时置于 `transform` 列表之前，脚本写 transform 不波及。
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
        // 独立变换属性（CSS Transforms 2）。tailwind v4 的 `rotate-[x]` /
        // `scale-[x]` 直接产出它们，不是 `transform` 简写的一部分。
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
                // 内部 `Scale` 只有一个值：等比例时直接用它，非等比拆成
                // 两个单轴缩放（渲染顺序 x→y 与 CSS 的 `scale(sx, sy)` 等价）。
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
        Property::TransformStyle(transform_style, _) => {
            use lightningcss::properties::transform::TransformStyle;
            style.transform_style_preserve_3d =
                Some(matches!(transform_style, TransformStyle::Preserve3d));
        }
        Property::BackfaceVisibility(visibility, _) => {
            style.backface_visibility_hidden =
                Some(matches!(visibility, BackfaceVisibility::Hidden));
        }
        // lightningcss 1.0.0-alpha.72 的 `enum_property!` 按 kebab 拼关键字，
        // 把 `Preserve3d` 拼成 `preserve3d`，与规范的 `preserve-3d` 不符，
        // 于是这个值落到 Unparsed。按原文补救。
        Property::Unparsed(unparsed) => {
            if matches!(unparsed.property_id, PropertyId::TransformStyle(_))
                && serialize_tokens(&unparsed.value).as_deref() == Some("preserve-3d")
            {
                style.transform_style_preserve_3d = Some(true);
            } else {
                warn_unsupported(unparsed.property_id.clone(), "第一阶段未接入");
            }
        }

        // ---- 文本 ----
        Property::Color(c) => style.text_color = color_token(c),
        Property::FontSize(size) => {
            if let FontSize::Length(lp) = size {
                match lp_to_len_percent(lp, ctx) {
                    Some(LenPercent::Px(px)) => style.text_px = Some(px),
                    // 字号百分比相对父字号（级联第一段 em_base = 父字号）。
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
            // 整条族栈按声明顺序留存：排版层按「第一个装了的族」选面，与
            // 浏览器一致（k3 的 `"Inter","Helvetica Neue",Arial,sans-serif`
            // 要落到 Arial，而不是随便挑一个 generic 面）。
            style.font_stack = list
                .iter()
                .filter_map(|f| match f {
                    CssFontFamily::FamilyName(name) => name
                        .to_css_string(PrinterOptions::default())
                        .ok()
                        .map(|s| s.trim_matches(|c| c == '"' || c == '\'').to_string()),
                    CssFontFamily::Generic(_) => None,
                })
                .collect();
            // 栈首是通用族（`ui-sans-serif`/`system-ui`/`sans-serif`）表示
            // 「系统默认族」——tailwind `font-sans` 展开后正是这种形态。
            // 这类栈交给文档字体清单里 role=sans 的 face 接管。
            if matches!(list.first(), Some(CssFontFamily::Generic(_))) {
                if is_generic_sans_stack(list) {
                    style.use_document_default_font = true;
                }
            } else if let Some(CssFontFamily::FamilyName(name)) = list.first() {
                // 显式族名（`font-[display]` 的产物是 `font-family: display`）
                // 与 manifest face id 同形时落 face 通道；
                // apply_font_refs_to_styles 会把可解析的 id 换成真实 family，
                // 解析不了的原样保留为字面 family。
                if let Ok(s) = name.to_css_string(PrinterOptions::default()) {
                    let cleaned = s.trim_matches(|c| c == '"' || c == '\'');
                    style.font_face_id = Some(cleaned.to_string());
                    style.font_family = Some(cleaned.to_string());
                }
            }
            // 通用族尾（`font-[mono4,monospace]` 的 `monospace`）只在本节点
            // 明确指定了字体栈时生效，不覆盖文档默认族。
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
            // `line-height: <em|%>` 是与本元素字号挂钩的倍数。级联期折成
            // px 会把当时字号焊死：脚本随后改 `font-size`（heygen `.txt`
            // 的 `line-height:1em` + JS 设 60px），行盒停在 16px，字顶被
            // 顶出盒外 20px。存倍数，按 text_px 折算。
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
                // em 相对本元素字号（tracking-[-0.02em] 在 108px 字号下是
                // -2.16px）；走 letter_spacing_em 由 resolve_text_style 按
                // text_px 折算，rem/其余单位按根基准换 px。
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
            // 简写 `text-decoration: underline` 产 TextDecoration 变体（lightningcss
            // finalize 拼装），子属性产 TextDecorationLine——两条都要接。
            // 下划线与 line-through 都有渲染载体（字形基线 + post 表
            // underlinePosition/Thickness）；overline 暂无。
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
            // `pre` 同样不自动折行（只在源文本的换行处断）。
            style.no_wrap = matches!(v, WhiteSpace::NoWrap | WhiteSpace::Pre);
            style.wrap_text = matches!(v, WhiteSpace::Normal | WhiteSpace::PreWrap);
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
                TextTransformCase::Lowercase | TextTransformCase::Capitalize => {
                    warn_unsupported(PropertyId::TextTransform, "lowercase/capitalize");
                    return;
                }
            });
        }

        // ---- SVG ----
        Property::Fill(paint) => match paint {
            SVGPaint::Color(c) => {
                style.fill_color = color_token(c);
                style.fill_none = false;
            }
            SVGPaint::None => {
                style.fill_color = None;
                style.fill_none = true;
            }
            // `url(#gradient)` / `context-fill` 没有渲染载体；保持上一次的值。
            _ => {}
        },
        Property::Stroke(paint) => {
            if let SVGPaint::Color(c) = paint {
                style.stroke_color = color_token(c);
            }
        }
        Property::StrokeWidth(v) => style.stroke_width = lp_to_px(v, ctx),
        Property::StrokeDasharray(v) => {
            if let lightningcss::properties::svg::StrokeDasharray::Values(pattern) = v {
                // 引擎载体是「实线段 + 空白段」两值，即 SVG 的 dash/gap 语义。
                // 单值写法按 CSS 规则复制成 [v, v]（等距虚线）。
                if let Some(dash) = pattern.first().and_then(|first| lp_to_px(first, ctx)) {
                    let gap = pattern
                        .get(1)
                        .and_then(|v| lp_to_px(v, ctx))
                        .filter(|gap| *gap > 0.0);
                    style.stroke_dasharray = Some(crate::style::StrokeDash::from_pair(dash, gap));
                }
            }
        }
        Property::StrokeDashoffset(v) => style.stroke_dashoffset = lp_to_px(v, ctx),

        // lightningcss alpha.72 属性表缺项（object-fit 等）解析为 Custom，
        // 这里逐个识别引擎支持的；未知项照常告警。
        Property::Custom(cp) => apply_custom_property(style, cp, &EmptyVars, ctx),

        other => warn_unsupported(other.property_id(), "第一阶段未接入"),
    }
}

/// 无变量可查的 var 源（自定义属性分支的兜底）。
struct EmptyVars;

impl VarSource for EmptyVars {
    fn var(&self, _key: &str) -> Option<&TokenList<'static>> {
        None
    }
}

/// lightningcss 属性表缺项的属性（Custom）落到 NodeStyle。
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
        // `-webkit-text-stroke: <length> <color>`：webkit 专有属性，
        // lightningcss 属性表无此项（落 Custom）。描边画在填充之下（webkit
        // 绘制序），渲染端已有通路，缺的只是这里的一次搬运。语料 9 处
        // （texture 4 / frame-md 3 / spacex 1 / claude-paper 1）。
        "-webkit-text-stroke" | "text-stroke" => {
            apply_text_stroke(style, cp, vars, ctx);
        }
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
                let mode = match text.trim() {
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
                };
                if let Some(mode) = mode {
                    style.background_blend_mode = Some(mode);
                } else {
                    log::warn!("css: background-blend-mode 值 {text} 无法识别，已跳过");
                }
            }
        }
        other => {
            log::warn!("css: {other} 暂不支持（lightningcss 属性表缺项），已跳过");
        }
    }
}

/// `-webkit-text-stroke` → `NodeStyle::text_stroke`。
///
/// 语法：`<length> <color>`。宽度可省（`-webkit-text-stroke: 0` = 无描边）；
/// 颜色可省（= currentcolor，描边宽度为 0 时无差别）。颜色可以是
/// `rgb()/rgba()` 函数、十六进制、具名色，或 `var(--x)`（取自定义属性）。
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
            // 无单位数字当 px（`-webkit-text-stroke: 0`）。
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
        // 宽度 0 = 不描边（`text-stroke: 0` 是显式关闭）。
        style.text_stroke = None;
        return;
    }
    let color = color.unwrap_or(ColorToken::Custom(0, 0, 0, 255));
    style.text_stroke = Some(crate::style::TextStroke { width, color });
}

/// `rgb()/rgba()` 函数 → 颜色。自定义属性的值是原始 token 列表，函数体
/// 没有被 lightningcss 解析成 `CssColor`，这里自己读分量。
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

/// `var(--x)` → 颜色：查自定义属性表，再按同样的 token 规则读色。
fn color_from_var<V: VarSource + ?Sized>(v: &Variable<'static>, vars: &V) -> Option<ColorToken> {
    let key = v.name.ident.0.trim_start_matches("--");
    let list = vars.var(key)?;
    for item in list.0.iter() {
        match item {
            TokenOrValue::Color(c) => return color_token(c),
            TokenOrValue::Function(f) => return color_from_function(f),
            TokenOrValue::Token(Token::Hash(h)) => return hex_color(&h),
            TokenOrValue::Token(Token::IDHash(h)) => return hex_color(&h),
            _ => {}
        }
    }
    None
}

/// `#rgb` / `#rrggbb` → 颜色。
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

/// `border: W S C` 简写 → 三通道字段。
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

fn padding_longhand(slot: &mut Option<f32>, v: &LengthPercentageOrAuto, ctx: &EvalContext) {
    if let LengthPercentageOrAuto::LengthPercentage(lp) = v {
        match lp_to_len_percent(lp, ctx) {
            Some(LenPercent::Px(px)) => *slot = Some(px),
            Some(LenPercent::Pct(_)) => log::warn!("css: 百分比 padding 暂无载体，已跳过"),
            None => {}
        }
    }
}

fn gap_to_px(v: &GapValue, ctx: &EvalContext) -> Option<f32> {
    match v {
        GapValue::LengthPercentage(lp) => lp_to_px(lp, ctx),
        GapValue::Normal => None,
    }
}

fn size_to_cat(v: &Size, ctx: &EvalContext) -> Option<LengthPercentageAuto> {
    match v {
        Size::LengthPercentage(lp) => match lp_to_len_percent(lp, ctx) {
            Some(LenPercent::Px(px)) => Some(LengthPercentageAuto::Length(px)),
            Some(LenPercent::Pct(p)) => Some(LengthPercentageAuto::Percent(p)),
            None => None,
        },
        Size::Auto => Some(LengthPercentageAuto::Auto),
        _ => None,
    }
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

/// CSS 分布关键字 → cat 枚举（justify/align 共用 NodeStyle::JustifyContent 载体）。
fn content_distribution_to_cat(d: &ContentDistribution) -> Option<JustifyContent> {
    Some(match d {
        ContentDistribution::SpaceBetween => JustifyContent::Between,
        ContentDistribution::SpaceAround => JustifyContent::Around,
        ContentDistribution::SpaceEvenly => JustifyContent::Evenly,
        ContentDistribution::Stretch => JustifyContent::Stretch,
    })
}

fn content_position_to_cat(v: &ContentPosition) -> Option<JustifyContent> {
    Some(match v {
        ContentPosition::Start | ContentPosition::FlexStart => JustifyContent::Start,
        ContentPosition::Center => JustifyContent::Center,
        ContentPosition::End | ContentPosition::FlexEnd => JustifyContent::End,
    })
}

fn justify_to_cat(v: &CssJustifyContent) -> Option<JustifyContent> {
    match v {
        CssJustifyContent::ContentDistribution(d) => content_distribution_to_cat(d),
        CssJustifyContent::ContentPosition { value, .. } => content_position_to_cat(value),
        _ => None,
    }
}

fn align_content_to_cat(v: &AlignContent) -> Option<JustifyContent> {
    match v {
        AlignContent::ContentDistribution(d) => content_distribution_to_cat(d),
        AlignContent::ContentPosition { value, .. } => content_position_to_cat(value),
        _ => None,
    }
}

fn self_position_to_cat(v: &SelfPosition) -> Option<crate::style::AlignItems> {
    Some(match v {
        SelfPosition::Center => crate::style::AlignItems::Center,
        SelfPosition::Start | SelfPosition::FlexStart => crate::style::AlignItems::Start,
        SelfPosition::End | SelfPosition::FlexEnd => crate::style::AlignItems::End,
        _ => return None,
    })
}

fn align_items_to_cat(v: &CssAlignItems) -> Option<crate::style::AlignItems> {
    match v {
        CssAlignItems::Stretch => Some(crate::style::AlignItems::Stretch),
        CssAlignItems::BaselinePosition(_) => Some(crate::style::AlignItems::Baseline),
        CssAlignItems::SelfPosition { value, .. } => self_position_to_cat(value),
        _ => None,
    }
}

fn align_self_to_cat(v: &CssAlignSelf) -> Option<crate::style::AlignItems> {
    match v {
        CssAlignSelf::Stretch => Some(crate::style::AlignItems::Stretch),
        CssAlignSelf::BaselinePosition(_) => Some(crate::style::AlignItems::Baseline),
        CssAlignSelf::SelfPosition { value, .. } => self_position_to_cat(value),
        _ => None, // Auto/Normal 交给父容器
    }
}

fn apply_border_radius(
    style: &mut crate::style::NodeStyle,
    v: &CssBorderRadius,
    ctx: &EvalContext,
) {
    // 字段是 Size2D<LengthPercentage>（x, y 圆角）；x、y 不同的椭圆角记录 y，
    // 相同则不记（圆形旧路径）。百分比圆角在这里还没有盒尺寸可依，按「贴到半高/半宽」
    // 处理：给一个远大于任何盒的 px，绘制侧按像素圆角裁到半尺寸即为浏览器
    // 的 50% 圆/椭圆。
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

fn apply_box_shadow(style: &mut crate::style::NodeStyle, s: &CssBoxShadow, ctx: &EvalContext) {
    let color = color_token(&s.color).unwrap_or(ColorToken::Custom(0, 0, 0, 102));
    // tailwind v4 的 box-shadow var 链给未用分量填 `0 0 #0000` 占位；
    // alpha 0 无绘制语义，跳过（与浏览器对透明阴影的渲染一致）。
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
                // CSS filter: blur(x) 的 x 就是标准差，直用；折半的是
                // box/text-shadow 的 blur radius（σ≈radius/2）。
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
                // CSS `filter: drop-shadow(dx dy blur color)`：blur 是模糊
                // 半径，σ = radius/2（与 box-shadow 同一规则）。Skia 的
                // `drop_shadow` 收 σ，故此处折半。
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
                Filter::Opacity(_) | Filter::Url(_) => continue,
            };
            ops.push(op);
        }
    }
    CssFilter { ops }
}

fn apply_transform(style: &mut crate::style::NodeStyle, list: &TransformList, ctx: &EvalContext) {
    // 百分比分量：解析期没有盒子尺寸，落 TranslateX/YPercent 变体，
    // display build 折算成 px（参考长度 = 元素边界盒）。
    fn lp_component(lp: &LengthPercentage, ctx: &EvalContext) -> Option<TransformComponent> {
        Some(match lp_to_len_percent(lp, ctx)? {
            LenPercent::Px(px) => TransformComponent::Px(px),
            // `TranslateXPercent` 存百分数（-50 = -50%，与 gsap 写入、内联
            // 解析同约定，display build 除以 100）；lightningcss 给的是分数。
            LenPercent::Pct(pct) => TransformComponent::Pct(pct * 100.0),
        })
    }
    enum TransformComponent {
        Px(f32),
        Pct(f32),
    }
    for t in &list.0 {
        match t {
            CssTransform::Translate(x, y) => {
                let (Some(tx), Some(ty)) = (lp_component(x, ctx), lp_component(y, ctx)) else {
                    continue;
                };
                match (tx, ty) {
                    (TransformComponent::Px(x), TransformComponent::Px(y)) => {
                        style.transforms.push(CatTransform::Translate { x, y });
                    }
                    (TransformComponent::Px(x), TransformComponent::Pct(py)) => {
                        style.transforms.push(CatTransform::TranslateX { value: x });
                        style
                            .transforms
                            .push(CatTransform::TranslateYPercent { value: py });
                    }
                    (TransformComponent::Pct(px), TransformComponent::Px(y)) => {
                        style
                            .transforms
                            .push(CatTransform::TranslateXPercent { value: px });
                        style.transforms.push(CatTransform::TranslateY { value: y });
                    }
                    (TransformComponent::Pct(px), TransformComponent::Pct(py)) => {
                        style
                            .transforms
                            .push(CatTransform::TranslateXPercent { value: px });
                        style
                            .transforms
                            .push(CatTransform::TranslateYPercent { value: py });
                    }
                }
            }
            CssTransform::TranslateX(x) => {
                if let Some(tx) = lp_component(x, ctx) {
                    match tx {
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
                if let Some(ty) = lp_component(y, ctx) {
                    match ty {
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
            _ => {}
        }
    }
}

fn position_to_origin(pos: &CssPositionValue, ctx: &EvalContext) -> Option<TransformOrigin> {
    // transform-origin 每轴归一为（盒子分数, px 偏移）：百分比进分数，长度
    // 进偏移，关键字映射端点；`side offset` 沿 CSS 语义自该侧起算（右/下侧
    // 的偏移朝内取负）。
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

/// 字体栈是否以通用 `sans-serif` 结尾（tailwind `font-sans` 的产物形态）。
/// 是则交给文档默认族，与 `font-sans` 的既有语义一致。
fn is_generic_sans_stack(list: &[CssFontFamily]) -> bool {
    list.iter()
        .any(|f| matches!(f, CssFontFamily::Generic(GenericFontFamily::SansSerif)))
}

fn generic_to_cat(generic: &GenericFontFamily) -> Option<GenericFamily> {
    Some(match generic {
        GenericFontFamily::SansSerif => GenericFamily::SansSerif,
        GenericFontFamily::Serif => GenericFamily::Serif,
        GenericFontFamily::Monospace => GenericFamily::Monospace,
        _ => return None,
    })
}

/// CSS 里 `background-size` 与 `background-image` 是独立声明，声明顺序不固定
/// （tailwind 产出的 `bg-[...] bg-[length:...]` 类之间没有顺序保证）。因此
/// 尺寸不能在 `BackgroundSize` 分支里就地写进渐变，而是在整份声明应用完后
/// 统一回填：缺 size 的渐变层补上盒子的 tile 尺寸。
pub fn apply_background_size_to_layers(style: &mut crate::style::NodeStyle) {
    // 位图层：长写按层叠结果整组覆盖（层本身只带 src 与初始值）。
    for layer in &mut style.background_layers {
        if let BackgroundFill::Image { image } = layer {
            if let Some(size) = style.bg_image_size {
                image.size = size;
            }
            if let Some(position) = style.bg_position {
                image.position = position;
            }
            if let Some(repeat) = style.bg_repeat {
                image.repeat = repeat;
            }
        }
    }
    let px = style.bg_size;
    let pct = style.bg_size_pct;
    if px.is_none() && pct.is_none() {
        return;
    }
    for layer in &mut style.background_layers {
        if let BackgroundFill::ArbitraryGradient { gradient } = layer {
            match gradient {
                // 只有线性层带 `size_pct`/定位语义；其余变体只回填 px tile。
                ArbitraryGradient::LinearGradient { size, size_pct, .. } => {
                    if size.is_none() {
                        *size = px;
                    }
                    if size_pct.is_none() {
                        *size_pct = pct;
                    }
                }
                g => {
                    let size = match g {
                        ArbitraryGradient::RadialGradient { size, .. }
                        | ArbitraryGradient::ConicGradient { size, .. }
                        | ArbitraryGradient::Turbulence { size, .. } => size,
                        ArbitraryGradient::LinearGradient { .. } => unreachable!(),
                    };
                    if size.is_none() {
                        *size = px;
                    }
                }
            }
        }
    }
}

fn image_to_fill(image: &Image) -> Option<BackgroundFill> {
    match image {
        Image::Gradient(g) => gradient_to_fill(g),
        Image::Url(url) => {
            // data: URI 不走资源通道（宿主按定位串取字节），跳过。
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

/// `mask-image` 的第一层渐变。CSS 遮罩用图像的 alpha 通道；标准线性渐变
/// 的黑/透明色标直接给出 alpha 曲线，复用背景渐变的求值结构。
pub fn mask_image_from_css(image: Option<&Image>) -> Option<crate::style::MaskImage> {
    image
        .and_then(image_to_fill)
        .map(|fill| crate::style::MaskImage { fill })
}

/// `background-size` → 位图层尺寸。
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

/// `background-position` → 每轴 `[比例, 像素]`（比例落在「盒 − 图」的剩余
/// 空间里；`right 10px` 是 `100% − 10px`）。
fn bg_position_parts(
    position: &lightningcss::properties::background::BackgroundPosition,
) -> [[f32; 2]; 2] {
    let pos: CssPositionValue = position.into();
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

/// `background-repeat` → `[repeat-x, repeat-y]`（space/round 近似为 repeat）。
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

    // `center` 位置是单位盒内的比例；像素位置暂按比例近似（径向中心实际
    // 只用到百分比形态）。
    let center = css_position_ratio(&rg.position);

    Some(BackgroundFill::ArbitraryGradient {
        gradient: crate::style::ArbitraryGradient::RadialGradient {
            center,
            stops: gradient_items_to_stops(&rg.items)?,
            size: None,
            repeat,
            shape,
            radii,
            extent,
        },
    })
}

/// CSS `at <position>` 解析为单位盒内比例（与 radial/conic 共用；像素位置
/// 暂按比例近似，语料只用到百分比形态）。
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
            angle_deg: Some(cg.angle.to_degrees() as f32),
            center: Some(css_position_ratio(&cg.position)),
            stops: conic_items_to_stops(&cg.items)?,
            size: None,
            repeat,
        },
    })
}

/// conic 的色标位置是角度（deg）或比例；长度单位在 conic 里不合法，含 calc
/// 的色标整段丢弃（与 linear 分支对未知形态的 `continue` 一致）。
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
            Some(DimensionPercentage::Dimension(a)) => {
                (a.to_degrees() as f32 / 360.0, StopUnit::Fraction)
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
        // 1ch ≈ 0.6em（等宽字体 "0" 的 advance，见 lp_to_len_percent 注释）。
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

/// 长度/百分比拆成「比例部分 + 像素部分」。
fn lp_split(lp: &LengthPercentage) -> (f32, f32) {
    match lp {
        LengthPercentage::Percentage(p) => (p.0, 0.0),
        LengthPercentage::Dimension(l) => (0.0, l.to_px().unwrap_or(0.0)),
        _ => (0.0, 0.0),
    }
}

/// 把 `background` 简写里逐层的 `background-position` / `background-size`
/// / `no-repeat` 补到线性渐变层上。
///
/// 只处理不重复的层：平铺层本来就铺满节点，定位与尺寸没有观测意义。百分比
/// 位置落在「盒减图像」的剩余空间里（`0 0`/`100% 100%` 是关键用例），像素
/// 位置是绝对值；两者分开存，绘制侧相加。
fn apply_shorthand_box(fill: &mut crate::style::BackgroundFill, bg: &Background) {
    use crate::style::ArbitraryGradient;
    use lightningcss::properties::background::{BackgroundRepeatKeyword, BackgroundSize};

    // 位图层：简写的尺寸/定位/平铺整组落到层上。
    if let crate::style::BackgroundFill::Image { image } = fill {
        image.size = bg_image_size(&bg.size);
        image.position = bg_position_parts(&bg.position);
        image.repeat = bg_repeat_axes(&bg.repeat);
        return;
    }
    if !matches!(bg.repeat.x, BackgroundRepeatKeyword::NoRepeat)
        || !matches!(bg.repeat.y, BackgroundRepeatKeyword::NoRepeat)
    {
        return;
    }
    let crate::style::BackgroundFill::ArbitraryGradient {
        gradient:
            ArbitraryGradient::LinearGradient {
                size,
                position,
                position_px,
                size_pct,
                ..
            },
    } = fill
    else {
        return;
    };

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
                // auto = 用图像固有尺寸（渐变即整盒），退回铺满。
                LengthPercentageOrAuto::Auto => auto = true,
            }
        }
        if auto {
            return;
        }
        // pct 与 px 两段独立保留（`center / 100% 2px` = 宽 100% 高 2px 的
        // 混合形态），绘制侧 `extent * frac + px` 合成。
        *size = Some(px);
        *size_pct = pct.iter().any(|f| *f != 0.0).then_some(pct);
    }

    let [x, y] = bg_position_parts(&bg.position);
    *position = Some([x[0], y[0]]);
    *position_px = Some([x[1], y[1]]);
}

/// 脚本按帧写进 `el.style.background` 的 CSS 文本 → 颜色 + 背景层。
///
/// 静态树只带一份样式，渐变/瓦片背景只能靠每帧 mutation 通道送进来。
/// lightningcss 的 `Property::parse_string` 要求 `'static` 输入，因此按文本
/// 缓存：同一串只泄漏一次，条目过多时整体丢弃重建（渐变的字符串集合很小）。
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
    match parsed {
        Ok(Property::BackgroundImage(images)) => {
            layers.extend(images.iter().filter_map(image_to_fill));
        }
        _ => {}
    }
    if layers.is_empty() {
        if let Ok(Property::Background(bgs)) = Property::parse_string(
            PropertyId::Background,
            leaked,
            lightningcss::stylesheet::ParserOptions::default(),
        ) {
            for bg in bgs.iter() {
                color = color.or_else(|| color_token(&bg.color));
                if let Some(mut fill) = image_to_fill(&bg.image) {
                    apply_shorthand_box(&mut fill, bg);
                    layers.push(fill);
                }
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

/// 脚本写的 CSS `box-shadow` 原文 → 外阴影 + 内阴影两组（gsap `boxShadow`
/// 补间每帧写插值串）。解析不了返回两组空。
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
