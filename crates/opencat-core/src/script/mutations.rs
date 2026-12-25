use std::collections::HashMap;

use lightningcss::traits::Parse;

use crate::canvas::paint::BlendMode;
use crate::style::{
    BorderRadius, BorderStyle, BoxShadow, ClipPath, ColorToken, CssFilter, DropShadow,
    FlexDirection, FontWeight, InsetShadow, JustifyContent, LengthPercentageAuto, ObjectFit,
    Position, TextAlign, Transform,
};


#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TextUnitGranularity {
    Grapheme,
    Word,
}

#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextUnitOverride {
    pub opacity: Option<f32>,
    pub translate_x: Option<f32>,
    pub translate_y: Option<f32>,
    pub scale: Option<f32>,
    pub rotation_deg: Option<f32>,
    pub color: Option<ColorToken>,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextUnitOverrideBatch {
    pub granularity: TextUnitGranularity,
    pub overrides: Vec<TextUnitOverride>,
}

#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NodeStyleMutations {
    pub position: Option<Position>,
    pub inset_left: Option<f32>,
    pub inset_top: Option<f32>,
    pub inset_right: Option<f32>,
    pub inset_bottom: Option<f32>,
    pub inset_left_pct: Option<f32>,
    pub inset_top_pct: Option<f32>,
    pub inset_right_pct: Option<f32>,
    pub inset_bottom_pct: Option<f32>,
    pub width: Option<f32>,
    pub height: Option<f32>,
    pub width_pct: Option<f32>,
    pub height_pct: Option<f32>,
    #[serde(default)]
    pub width_auto: bool,
    pub padding: Option<f32>,
    pub padding_left: Option<f32>,
    pub padding_top: Option<f32>,
    pub padding_right: Option<f32>,
    pub padding_bottom: Option<f32>,
    pub margin: Option<f32>,
    pub margin_left: Option<f32>,
    pub margin_top: Option<f32>,
    pub margin_right: Option<f32>,
    pub margin_bottom: Option<f32>,
    pub flex_direction: Option<FlexDirection>,
    pub justify_content: Option<JustifyContent>,
    pub align_items: Option<crate::style::AlignItems>,
    pub gap: Option<f32>,
    pub flex_grow: Option<f32>,
    pub opacity: Option<f32>,
    pub display_none: Option<bool>,
    pub visibility: Option<crate::style::Visibility>,
    pub z_index: Option<i32>,
    #[serde(default)]
    pub blend_mode: Option<BlendMode>,
    pub bg_color: Option<ColorToken>,
    pub bg_image: Option<String>,
    pub bg_position: Option<String>,
    pub box_shadow_css: Option<String>,
    pub fill_color: Option<ColorToken>,
    pub fill_none: bool,
    pub stroke_color: Option<ColorToken>,
    pub stroke_width: Option<f32>,
    pub stroke_dasharray: Option<crate::style::StrokeDash>,
    pub stroke_dashoffset: Option<f32>,
    pub border_radius: Option<f32>,
    pub border_width: Option<f32>,
    pub border_top_width: Option<f32>,
    pub border_right_width: Option<f32>,
    pub border_bottom_width: Option<f32>,
    pub border_left_width: Option<f32>,
    pub border_color: Option<ColorToken>,
    pub border_top_color: Option<ColorToken>,
    pub border_right_color: Option<ColorToken>,
    pub border_bottom_color: Option<ColorToken>,
    pub border_left_color: Option<ColorToken>,
    pub border_style: Option<BorderStyle>,
    pub object_fit: Option<ObjectFit>,
    pub transforms: Vec<Transform>,
    pub transform_css: Option<String>,
    pub transform_origin: Option<crate::style::TransformOrigin>,
    pub perspective: Option<f32>,
    pub perspective_origin: Option<crate::style::TransformOrigin>,
    pub transform_style_preserve_3d: Option<bool>,
    pub backface_visibility_hidden: Option<bool>,
    pub text_color: Option<ColorToken>,
    pub text_px: Option<f32>,
    pub font_family: Option<String>,
    pub font_stack: Option<Vec<String>>,
    pub font_weight: Option<FontWeight>,
    pub letter_spacing: Option<f32>,
    pub text_align: Option<TextAlign>,
    pub line_height: Option<f32>,
    pub white_space_nowrap: Option<bool>,
    pub box_shadow: Option<BoxShadow>,
    pub box_shadow_color: Option<ColorToken>,
    pub inset_shadow: Option<InsetShadow>,
    pub inset_shadow_color: Option<ColorToken>,
    pub drop_shadow: Option<DropShadow>,
    pub drop_shadow_color: Option<ColorToken>,
    pub text_content: Option<String>,
    pub svg_path: Option<String>,
    pub css_filter: CssFilter,
    pub backdrop_blur_sigma: Option<f32>,
    pub clip_path: Option<ClipPath>,
    pub text_shadows: Option<Vec<crate::style::TextShadow>>,
    #[serde(default)]
    pub custom_props: Vec<(String, String)>,
    #[serde(default)]
    pub corner_radii: [Option<f32>; 4],
    #[serde(default)]
    pub corner_radii_y: [Option<f32>; 4],
    #[serde(default)]
    pub corner_radius_text: [Option<String>; 4],
}

pub const CORNER_RADIUS_KEYS: [&str; 4] = [
    "borderTopLeftRadius",
    "borderTopRightRadius",
    "borderBottomRightRadius",
    "borderBottomLeftRadius",
];

fn parse_transform_origin(value: &str) -> Option<crate::style::TransformOrigin> {
    let normalized = value
        .split_whitespace()
        .map(|tok| {
            let bare = tok.strip_suffix("px").or_else(|| tok.strip_suffix("em"));
            match bare.and_then(|b| b.trim().parse::<f32>().ok()) {
                Some(0.0) => "0",
                _ => tok,
            }
        })
        .collect::<Vec<_>>()
        .join(" ");
    crate::style::TransformOrigin::parse(&normalized)
}

impl NodeStyleMutations {
    pub fn set_transform_origin(&mut self, value: &str) -> bool {
        match parse_transform_origin(value) {
            Some(origin) => {
                self.transform_origin = Some(origin);
                true
            }
            None => false,
        }
    }

    pub fn set_perspective_origin(&mut self, value: &str) -> bool {
        match parse_transform_origin(value) {
            Some(origin) => {
                self.perspective_origin = Some(origin);
                true
            }
            None => false,
        }
    }

    pub fn read_transform_value(&self, property: &str) -> Option<f32> {
        self.transforms
            .iter()
            .rev()
            .find_map(|t| match (property, t) {
                ("x" | "translateX", Transform::TranslateX { value }) => Some(*value),
                ("y" | "translateY", Transform::TranslateY { value }) => Some(*value),
                ("scale" | "scaleX", Transform::ScaleX { value }) => Some(*value),
                ("scale" | "scaleY", Transform::ScaleY { value }) => Some(*value),
                ("scale", Transform::Scale { value }) => Some(*value),
                ("rotation" | "rotate", Transform::RotateDeg { value }) => Some(*value),
                ("skewX", Transform::SkewXDeg { value }) => Some(*value),
                ("skewY", Transform::SkewYDeg { value }) => Some(*value),
                _ => None,
            })
    }

    pub fn apply_to(&self, style: &mut crate::style::NodeStyle) {
        if let Some(v) = self.position {
            style.position = Some(v);
        }
        if let Some(v) = self.inset_left {
            style.inset_left = Some(LengthPercentageAuto::length(v));
        }
        if let Some(v) = self.inset_top {
            style.inset_top = Some(LengthPercentageAuto::length(v));
        }
        if let Some(v) = self.inset_right {
            style.inset_right = Some(LengthPercentageAuto::length(v));
        }
        if let Some(v) = self.inset_bottom {
            style.inset_bottom = Some(LengthPercentageAuto::length(v));
        }
        if let Some(p) = self.inset_left_pct {
            style.inset_left = Some(LengthPercentageAuto::percent(p));
        }
        if let Some(p) = self.inset_top_pct {
            style.inset_top = Some(LengthPercentageAuto::percent(p));
        }
        if let Some(p) = self.inset_right_pct {
            style.inset_right = Some(LengthPercentageAuto::percent(p));
        }
        if let Some(p) = self.inset_bottom_pct {
            style.inset_bottom = Some(LengthPercentageAuto::percent(p));
        }
        if let Some(v) = self.width {
            style.width = Some(v);
            style.width_percent = None;
        }
        if let Some(p) = self.width_pct {
            style.width = None;
            style.width_percent = Some(p);
        }
        if self.width_auto {
            style.width = None;
            style.width_percent = None;
        }
        if let Some(v) = self.height {
            style.height = Some(v);
            style.height_percent = None;
        }
        if let Some(p) = self.height_pct {
            style.height = None;
            style.height_percent = Some(p);
        }
        if let Some(v) = self.padding {
            style.padding_top = Some(v);
            style.padding_right = Some(v);
            style.padding_bottom = Some(v);
            style.padding_left = Some(v);
        }
        if let Some(v) = self.padding_left {
            style.padding_left = Some(v);
        }
        if let Some(v) = self.padding_top {
            style.padding_top = Some(v);
        }
        if let Some(v) = self.padding_right {
            style.padding_right = Some(v);
        }
        if let Some(v) = self.padding_bottom {
            style.padding_bottom = Some(v);
        }
        if let Some(v) = self.margin {
            let m = LengthPercentageAuto::Length(v);
            style.margin_top = Some(m);
            style.margin_right = Some(m);
            style.margin_bottom = Some(m);
            style.margin_left = Some(m);
        }
        if let Some(v) = self.margin_left {
            style.margin_left = Some(LengthPercentageAuto::Length(v));
        }
        if let Some(v) = self.margin_top {
            style.margin_top = Some(LengthPercentageAuto::Length(v));
        }
        if let Some(v) = self.margin_right {
            style.margin_right = Some(LengthPercentageAuto::Length(v));
        }
        if let Some(v) = self.margin_bottom {
            style.margin_bottom = Some(LengthPercentageAuto::Length(v));
        }
        if let Some(v) = self.flex_direction {
            style.flex_direction = Some(v);
        }
        if let Some(v) = self.justify_content {
            style.justify_content = Some(v);
        }
        if let Some(v) = self.align_items {
            style.align_items = Some(v);
        }
        if let Some(v) = self.gap {
            style.gap = Some(v);
        }
        if let Some(v) = self.flex_grow {
            style.flex_grow = Some(v);
        }
        if let Some(css) = &mut style.css_layout {
            use taffy::geometry::Rect as TaffyRect;
            use taffy::prelude::{
                Dimension, LengthPercentage as TaffyLP, LengthPercentageAuto as TaffyLPA,
            };
            use taffy::style::AlignItems as TaffyAlignItems;
            let t = &mut css.0;
            if let Some(v) = self.position {
                t.position = match v {
                    crate::style::Position::Absolute => taffy::prelude::Position::Absolute,
                    crate::style::Position::Relative => taffy::prelude::Position::Relative,
                };
            }
            if let Some(v) = self.inset_left {
                t.inset.left = TaffyLPA::length(v);
            }
            if let Some(v) = self.inset_top {
                t.inset.top = TaffyLPA::length(v);
            }
            if let Some(v) = self.inset_right {
                t.inset.right = TaffyLPA::length(v);
            }
            if let Some(v) = self.inset_bottom {
                t.inset.bottom = TaffyLPA::length(v);
            }
            if let Some(p) = self.inset_left_pct {
                t.inset.left = TaffyLPA::percent(p);
            }
            if let Some(p) = self.inset_top_pct {
                t.inset.top = TaffyLPA::percent(p);
            }
            if let Some(p) = self.inset_right_pct {
                t.inset.right = TaffyLPA::percent(p);
            }
            if let Some(p) = self.inset_bottom_pct {
                t.inset.bottom = TaffyLPA::percent(p);
            }
            if let Some(v) = self.width {
                t.size.width = Dimension::length(v);
            }
            if let Some(p) = self.width_pct {
                t.size.width = Dimension::percent(p);
            }
            if self.width_auto {
                t.size.width = Dimension::auto();
            }
            if let Some(v) = self.height {
                t.size.height = Dimension::length(v);
            }
            if let Some(p) = self.height_pct {
                t.size.height = Dimension::percent(p);
            }
            if let Some(v) = self.padding {
                t.padding = TaffyRect {
                    top: TaffyLP::length(v),
                    right: TaffyLP::length(v),
                    bottom: TaffyLP::length(v),
                    left: TaffyLP::length(v),
                };
            }
            if let Some(v) = self.padding_left {
                t.padding.left = TaffyLP::length(v);
            }
            if let Some(v) = self.padding_top {
                t.padding.top = TaffyLP::length(v);
            }
            if let Some(v) = self.padding_right {
                t.padding.right = TaffyLP::length(v);
            }
            if let Some(v) = self.padding_bottom {
                t.padding.bottom = TaffyLP::length(v);
            }
            if let Some(v) = self.margin {
                t.margin = TaffyRect {
                    top: TaffyLPA::length(v),
                    right: TaffyLPA::length(v),
                    bottom: TaffyLPA::length(v),
                    left: TaffyLPA::length(v),
                };
            }
            if let Some(v) = self.margin_left {
                t.margin.left = TaffyLPA::length(v);
            }
            if let Some(v) = self.margin_top {
                t.margin.top = TaffyLPA::length(v);
            }
            if let Some(v) = self.margin_right {
                t.margin.right = TaffyLPA::length(v);
            }
            if let Some(v) = self.margin_bottom {
                t.margin.bottom = TaffyLPA::length(v);
            }
            if let Some(v) = self.flex_direction {
                t.flex_direction = match v {
                    crate::style::FlexDirection::Row => taffy::prelude::FlexDirection::Row,
                    crate::style::FlexDirection::Col => taffy::prelude::FlexDirection::Column,
                    crate::style::FlexDirection::RowReverse => {
                        taffy::prelude::FlexDirection::RowReverse
                    }
                    crate::style::FlexDirection::ColReverse => {
                        taffy::prelude::FlexDirection::ColumnReverse
                    }
                };
            }
            if let Some(v) = self.justify_content {
                use taffy::prelude::JustifyContent as TaffyJustifyContent;
                t.justify_content = match v {
                    crate::style::JustifyContent::Start => TaffyJustifyContent::START,
                    crate::style::JustifyContent::Center => TaffyJustifyContent::CENTER,
                    crate::style::JustifyContent::End => TaffyJustifyContent::END,
                    crate::style::JustifyContent::Between => TaffyJustifyContent::SPACE_BETWEEN,
                    crate::style::JustifyContent::Around => TaffyJustifyContent::SPACE_AROUND,
                    crate::style::JustifyContent::Evenly => TaffyJustifyContent::SPACE_EVENLY,
                    crate::style::JustifyContent::Stretch => TaffyJustifyContent::STRETCH,
                };
            }
            if let Some(v) = self.align_items {
                t.align_items = match v {
                    crate::style::AlignItems::Start => TaffyAlignItems::START,
                    crate::style::AlignItems::Center => TaffyAlignItems::CENTER,
                    crate::style::AlignItems::End => TaffyAlignItems::END,
                    crate::style::AlignItems::Baseline => TaffyAlignItems::BASELINE,
                    crate::style::AlignItems::Stretch => TaffyAlignItems::STRETCH,
                };
            }
            if let Some(v) = self.gap {
                t.gap = taffy::geometry::Size {
                    width: TaffyLP::length(v),
                    height: TaffyLP::length(v),
                };
            }
            if let Some(v) = self.flex_grow {
                t.flex_grow = v;
            }
        }
        if let Some(v) = self.opacity {
            style.opacity = Some(v.clamp(0.0, 1.0));
        }
        if let Some(v) = self.visibility {
            style.visibility = Some(v);
        }
        if let Some(v) = self.z_index {
            style.z_index = Some(v);
        }
        if let Some(v) = self.blend_mode {
            style.blend_mode = Some(v);
        }
        if let Some(css) = &self.bg_image {
            let (color, layers) = crate::css::background_from_css(css);
            if let Some(c) = color {
                style.bg_color = Some(c);
            }
            if !layers.is_empty() {
                style.background_layers = layers;
            }
        }
        if let Some(css) = &self.bg_position {
            apply_bg_position_to_layers(style, css);
        }
        if let Some(v) = self.bg_color {
            style.bg_color = Some(v);
        }
        if self.fill_none {
            style.fill_color = None;
            style.fill_none = true;
        } else if let Some(v) = self.fill_color {
            style.fill_color = Some(v);
            style.fill_none = false;
        }
        if let Some(v) = self.stroke_color {
            style.stroke_color = Some(v);
        }
        if let Some(v) = self.stroke_width {
            style.stroke_width = Some(v);
        }
        if let Some(v) = self.stroke_dasharray {
            style.stroke_dasharray = Some(v);
        }
        if let Some(v) = self.stroke_dashoffset {
            style.stroke_dashoffset = Some(v);
        }
        if let Some(v) = self.border_radius {
            style.border_radius = Some(BorderRadius::uniform(v));
        }
        if self.corner_radii.iter().any(Option::is_some)
            || self.corner_radii_y.iter().any(Option::is_some)
        {
            let mut radius = style.border_radius.unwrap_or(BorderRadius::uniform(0.0));
            let [tl, tr, br, bl] = self.corner_radii;
            let [tly, try_, bry, bly] = self.corner_radii_y;
            if let Some(x) = tl {
                radius.top_left = x;
                radius.top_left_y = tly.or(Some(x));
            }
            if let Some(x) = tr {
                radius.top_right = x;
                radius.top_right_y = try_.or(Some(x));
            }
            if let Some(x) = br {
                radius.bottom_right = x;
                radius.bottom_right_y = bry.or(Some(x));
            }
            if let Some(x) = bl {
                radius.bottom_left = x;
                radius.bottom_left_y = bly.or(Some(x));
            }
            style.border_radius = Some(radius);
        }
        if let Some(v) = self.border_width {
            style.border_width = Some(v);
        }
        if let Some(v) = self.border_top_width {
            style.border_top_width = Some(v);
        }
        if let Some(v) = self.border_right_width {
            style.border_right_width = Some(v);
        }
        if let Some(v) = self.border_bottom_width {
            style.border_bottom_width = Some(v);
        }
        if let Some(v) = self.border_left_width {
            style.border_left_width = Some(v);
        }
        if let Some(v) = self.border_color {
            style.border_color = Some(v);
        }
        if let Some(v) = self.border_top_color {
            style.border_top_color = Some(v);
        }
        if let Some(v) = self.border_right_color {
            style.border_right_color = Some(v);
        }
        if let Some(v) = self.border_bottom_color {
            style.border_bottom_color = Some(v);
        }
        if let Some(v) = self.border_left_color {
            style.border_left_color = Some(v);
        }
        if let Some(v) = self.border_style {
            style.border_style = Some(v);
        }
        if let Some(v) = self.object_fit {
            style.object_fit = Some(v);
        }
        if self.transform_css.is_some() {
            style.transforms = self.transforms.clone();
        } else if !self.transforms.is_empty() {
            style.transforms.extend(self.transforms.iter().cloned());
        }
        if let Some(origin) = self.transform_origin {
            style.transform_origin = Some(origin);
        }
        if let Some(v) = self.perspective {
            style.perspective = Some(v);
        }
        if let Some(v) = self.perspective_origin {
            style.perspective_origin = Some(v);
        }
        if let Some(v) = self.transform_style_preserve_3d {
            style.transform_style_preserve_3d = Some(v);
        }
        if let Some(v) = self.backface_visibility_hidden {
            style.backface_visibility_hidden = Some(v);
        }
        if let Some(v) = self.text_color {
            style.text_color = Some(v);
        }
        if let Some(v) = self.text_px {
            style.text_px = Some(v);
        }
        if let Some(v) = &self.font_family {
            let stack = self.font_stack.clone().unwrap_or_else(|| vec![v.clone()]);
            style.font_family = Some(v.clone());
            if let Some(g) = crate::style::GenericFamily::from_stack(&stack) {
                style.font_generic = Some(g);
            }
            style.font_stack = stack;
        }
        if let Some(v) = self.font_weight {
            style.font_weight = Some(v);
        }
        if let Some(v) = self.letter_spacing {
            style.letter_spacing = Some(v);
        }
        if let Some(v) = self.text_align {
            style.text_align = Some(v);
        }
        if let Some(v) = self.line_height {
            style.line_height = Some(v);
        }
        if let Some(v) = self.white_space_nowrap {
            style.no_wrap = v;
        }
        if let Some(css) = &self.box_shadow_css {
            (style.box_shadow, style.inset_shadow) = crate::css::box_shadow_from_css(css);
        }
        if let Some(v) = self.box_shadow {
            style.box_shadow.push(v);
        }
        if let Some(v) = self.box_shadow_color {
            style.box_shadow_color = Some(v);
        }
        if let Some(v) = self.inset_shadow {
            style.inset_shadow.push(v);
        }
        if let Some(v) = self.inset_shadow_color {
            style.inset_shadow_color = Some(v);
        }
        if let Some(v) = self.drop_shadow {
            style.drop_shadow.push(v);
        }
        if let Some(v) = self.drop_shadow_color {
            style.drop_shadow_color = Some(v);
        }
        if let Some(v) = &self.svg_path {
            style.svg_path = Some(v.clone());
        }
        if let Some(v) = self.backdrop_blur_sigma {
            style.backdrop_blur_sigma = Some(v.max(0.0));
        }
        if !self.css_filter.is_empty() {
            style.css_filter = self.css_filter.clone();
        }
        if let Some(v) = self.clip_path {
            style.clip_path = Some(v);
        }
        if let Some(v) = &self.text_shadows {
            style.text_shadows = v.clone();
        }
    }
}


pub fn text_shadows_to_value(shadows: &[crate::style::TextShadow]) -> serde_json::Value {
    serde_json::Value::Array(
        shadows
            .iter()
            .map(|s| {
                let (r, g, b, a) = s.color.rgba();
                serde_json::json!([
                    s.offset_x,
                    s.offset_y,
                    s.blur_sigma,
                    format!("#{:02x}{:02x}{:02x}{:02x}", r, g, b, a)
                ])
            })
            .collect(),
    )
}

pub fn text_shadows_from_value(value: &serde_json::Value) -> Option<Vec<crate::style::TextShadow>> {
    let arr = value.as_array()?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let (x, y, blur, color) = if let Some(parts) = item.as_array() {
            if parts.len() < 4 {
                return None;
            }
            (
                parts[0].as_f64()? as f32,
                parts[1].as_f64()? as f32,
                parts[2].as_f64()? as f32,
                crate::style::color_token_from_script_string(parts[3].as_str()?)?,
            )
        } else {
            let obj = item.as_object()?;
            let get_f = |keys: &[&str]| -> Option<f32> {
                keys.iter()
                    .find_map(|k| obj.get(*k).and_then(|v| v.as_f64()))
                    .map(|v| v as f32)
            };
            let color_str = obj.get("color").and_then(|v| v.as_str())?;
            (
                get_f(&["offsetX", "x"])?,
                get_f(&["offsetY", "y"])?,
                get_f(&["blurSigma", "blur", "sigma"])?,
                crate::style::color_token_from_script_string(color_str)?,
            )
        };
        out.push(crate::style::TextShadow {
            offset_x: x,
            offset_y: y,
            blur_sigma: blur.max(0.0),
            color,
        });
    }
    Some(out)
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct CanvasMutations {
    pub commands: std::sync::Arc<Vec<crate::script::canvas_op::CanvasOp>>,
    pub svg: Option<String>,
}


#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChildOverride {
    pub chain: Vec<ChainNode>,
    pub children: Vec<serde_json::Value>,
}

#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChainNode {
    pub tag: String,
    pub id: String,
    pub class: String,
    #[serde(default)]
    pub attrs: Vec<(String, String)>,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StyleMutations {
    pub mutations: HashMap<String, std::sync::Arc<NodeStyleMutations>>,
    #[serde(skip)]
    pub canvas_mutations: HashMap<String, CanvasMutations>,
    #[serde(skip)]
    pub child_overrides: HashMap<String, ChildOverride>,
}

impl StyleMutations {
    pub fn get(&self, id: &str) -> Option<&NodeStyleMutations> {
        self.mutations.get(id).map(|m| &**m)
    }

    pub fn is_empty(&self) -> bool {
        self.mutations.is_empty()
            && self.canvas_mutations.is_empty()
            && self.child_overrides.is_empty()
    }

    pub fn apply_to_node(&self, node_style: &mut crate::style::NodeStyle, id: &str) {
        if let Some(mutation) = self.mutations.get(id) {
            mutation.apply_to(node_style);
        }
    }

    pub fn svg_markup_for(&self, id: &str) -> Option<&str> {
        self.canvas_mutations.get(id).and_then(|m| m.svg.as_deref())
    }

    pub fn text_content_for(&self, id: &str) -> Option<&str> {
        self.mutations
            .get(id)
            .and_then(|m| m.text_content.as_deref())
    }
}

fn apply_bg_position_to_layers(style: &mut crate::style::NodeStyle, css: &str) {
    let mut pos = [0.0f32, 0.0f32];
    let mut pos_px = [None, None];
    for (i, token) in css.split_whitespace().take(2).enumerate() {
        let t = token.trim();
        if let Some(p) = t.strip_suffix('%').and_then(|s| s.parse::<f32>().ok()) {
            pos[i] = p / 100.0;
        } else if let Some(v) = t.strip_suffix("px").and_then(|s| s.parse::<f32>().ok()) {
            pos_px[i] = Some(v);
        } else if t.eq_ignore_ascii_case("center") {
            pos[i] = 0.5;
        } else if t.eq_ignore_ascii_case("right") || t.eq_ignore_ascii_case("bottom") {
            pos[i] = 1.0;
        }
    }
    let px_pair = [pos_px[0].unwrap_or(0.0), pos_px[1].unwrap_or(0.0)];
    let parts = [[pos[0], px_pair[0]], [pos[1], px_pair[1]]];
    style.bg_position = Some(parts);
    style.bg_position_list = vec![parts];
    for layer in &mut style.background_layers {
        if let crate::style::BackgroundFill::Image { image } = layer {
            image.position = parts;
            continue;
        }
        if let crate::style::BackgroundFill::ArbitraryGradient { gradient } = layer
            && let crate::style::ArbitraryGradient::LinearGradient {
                position,
                position_px,
                ..
            }
            | crate::style::ArbitraryGradient::RadialGradient {
                position,
                position_px,
                ..
            } = gradient
        {
            *position = Some(pos);
            *position_px = Some(px_pair);
        }
    }
}



pub fn line_cap_from_name(name: &str) -> Option<crate::ir::draw_op::LineCap> {
    match name {
        "butt" => Some(crate::ir::draw_op::LineCap::Butt),
        "round" => Some(crate::ir::draw_op::LineCap::Round),
        "square" => Some(crate::ir::draw_op::LineCap::Square),
        _ => None,
    }
}

pub fn line_join_from_name(name: &str) -> Option<crate::ir::draw_op::LineJoin> {
    match name {
        "miter" => Some(crate::ir::draw_op::LineJoin::Miter),
        "round" => Some(crate::ir::draw_op::LineJoin::Round),
        "bevel" => Some(crate::ir::draw_op::LineJoin::Bevel),
        _ => None,
    }
}

pub fn blend_mode_from_name(name: &str) -> Option<BlendMode> {
    match name.to_ascii_lowercase().as_str() {
        "normal" | "source-over" => Some(BlendMode::SrcOver),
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
    }
}


pub fn script_color_from_value(value: &str) -> Option<crate::ir::draw_op::ColorU8> {
    if value.trim().eq_ignore_ascii_case("currentcolor") {
        return Some(crate::ir::draw_op::ColorU8 {
            r: 0,
            g: 0,
            b: 0,
            a: 255,
        });
    }

    let color = crate::style::color_token_from_script_name(value).map(|color| color.rgba());
    if let Some((r, g, b, a)) = color {
        return Some(crate::ir::draw_op::ColorU8 { r, g, b, a });
    }

    if let Some(color) = parse_rgb_function(value) {
        return Some(color);
    }

    if let Ok(lightningcss::values::color::CssColor::RGBA(rgba)) =
        lightningcss::values::color::CssColor::parse_string(value.trim())
    {
        return Some(crate::ir::draw_op::ColorU8 {
            r: rgba.red,
            g: rgba.green,
            b: rgba.blue,
            a: rgba.alpha,
        });
    }

    let hex = value.strip_prefix('#')?;
    let (r, g, b, a) = match hex.len() {
        3 => {
            let r = parse_hex_nibble(hex.as_bytes()[0])?;
            let g = parse_hex_nibble(hex.as_bytes()[1])?;
            let b = parse_hex_nibble(hex.as_bytes()[2])?;
            (r * 17, g * 17, b * 17, 255)
        }
        6 => {
            let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
            let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
            let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
            (r, g, b, 255)
        }
        8 => {
            let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
            let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
            let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
            let a = u8::from_str_radix(&hex[6..8], 16).ok()?;
            (r, g, b, a)
        }
        _ => return None,
    };

    Some(crate::ir::draw_op::ColorU8 { r, g, b, a })
}

fn parse_hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn parse_rgb_channel(value: &str) -> Option<u8> {
    let channel = value.trim().parse::<f32>().ok()?;
    if !(0.0..=255.0).contains(&channel) {
        return None;
    }
    Some(channel.round() as u8)
}

fn parse_alpha_channel(value: &str) -> Option<u8> {
    let alpha = value.trim().parse::<f32>().ok()?;
    if !(0.0..=1.0).contains(&alpha) {
        return None;
    }
    Some((alpha * 255.0).round() as u8)
}

fn parse_rgb_function(value: &str) -> Option<crate::ir::draw_op::ColorU8> {
    let (is_rgba, body) = if let Some(body) = value
        .strip_prefix("rgba(")
        .and_then(|body| body.strip_suffix(')'))
    {
        (true, body)
    } else {
        let body = value
            .strip_prefix("rgb(")
            .and_then(|body| body.strip_suffix(')'))?;
        (false, body)
    };

    let parts: Vec<_> = body.split(',').map(str::trim).collect();
    if (!is_rgba && parts.len() != 3) || (is_rgba && parts.len() != 4) {
        return None;
    }

    let r = parse_rgb_channel(parts[0])?;
    let g = parse_rgb_channel(parts[1])?;
    let b = parse_rgb_channel(parts[2])?;
    let a = if is_rgba {
        parse_alpha_channel(parts[3])?
    } else {
        255
    };

    Some(crate::ir::draw_op::ColorU8 { r, g, b, a })
}


pub fn parse_image_rect_coords(coords: &[f32]) -> Option<[f32; 4]> {
    if coords.len() < 4 {
        return None;
    }
    Some([coords[0], coords[1], coords[2], coords[3]])
}

pub type DrRectCoords = (f32, f32, f32, f32, f32, f32, f32, f32, f32, f32);

pub fn parse_drrect_coords(coords: &[f32]) -> Option<DrRectCoords> {
    if coords.len() < 10 {
        return None;
    }
    Some((
        coords[0], coords[1], coords[2], coords[3], coords[4], coords[5], coords[6], coords[7],
        coords[8], coords[9],
    ))
}
