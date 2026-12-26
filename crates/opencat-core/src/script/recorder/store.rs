use serde_json::json;
use std::collections::HashMap;

use super::MutationRecorder;
use crate::script::ScriptTextSource;
use crate::script::js_context::{AssetReader, GlslReflector, ImageDecoder, VideoFrameDecoder};
use crate::script::mutations::{CanvasMutations, NodeStyleMutations, StyleMutations};
use crate::script::tree::TreeOverlay;
use crate::script::{
    align_items_from_name, blend_mode_from_name, flex_direction_from_name,
    justify_content_from_name, object_fit_from_name, position_from_name, text_align_from_name,
};
use crate::style::{
    BorderStyle, ClipPath, CssFilter, CssFilterKind, FontWeight, NodeStyle, Transform,
    TransformOrigin, color_token_from_script_string,
};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct GpuStreamRecord {
    pub target_id: String,
    pub width: u32,
    pub height: u32,
    pub x: f32,
    pub y: f32,
    pub backend: u8,
    pub attrs_bits: u8,
    pub ops: Vec<u8>,
    pub bytes: Vec<u8>,
    pub byte_ranges: Vec<crate::ir::draw_types::TableRange>,
    pub inter_frame: bool,
}

const OFFSCREEN_CANVAS_CAP: usize = 64;

fn css_filter_from_value(
    value: &serde_json::Value,
    svg_filters: Option<&HashMap<String, (f32, f32)>>,
) -> Option<CssFilter> {
    if let Some(filter) = value.as_str() {
        return Some(CssFilter::parse_css_filter_string(filter, svg_filters));
    }

    if let Some(ops) = value.get("ops").and_then(|ops| ops.as_array()) {
        let mut filter = CssFilter::default();
        for op in ops {
            let Some(kind) = op
                .get("kind")
                .and_then(|kind| kind.as_str())
                .and_then(CssFilterKind::from_property)
            else {
                continue;
            };
            if kind == CssFilterKind::DropShadow {
                if let Some(shadow) = op.get("shadow").and_then(|s| {
                    serde_json::from_value::<crate::style::DropShadow>(s.clone()).ok()
                }) {
                    filter.push_drop_shadow(shadow);
                }
                continue;
            }
            let Some(value) = op.get("value").and_then(|value| value.as_f64()) else {
                continue;
            };
            filter.push(kind, value as f32);
        }
        return Some(filter);
    }

    let mut filter = CssFilter::default();
    let object = value.as_object()?;
    for (name, value) in object {
        let Some(kind) = CssFilterKind::from_property(name) else {
            continue;
        };
        if kind == CssFilterKind::DropShadow {
            if let Ok(shadow) = serde_json::from_value::<crate::style::DropShadow>(value.clone()) {
                filter.push_drop_shadow(shadow);
            }
            continue;
        }
        let Some(value) = value.as_f64() else {
            continue;
        };
        filter.push(kind, value as f32);
    }
    Some(filter)
}


fn css_transform_string(transforms: &[Transform]) -> String {
    use crate::geom::Mat4;
    let mut m = Mat4::IDENTITY;
    for t in transforms {
        let local = match *t {
            Transform::TranslateX { value } => Mat4::translate(value, 0.0, 0.0),
            Transform::TranslateY { value } => Mat4::translate(0.0, value, 0.0),
            Transform::Translate { x, y } => Mat4::translate(x, y, 0.0),
            Transform::Scale { value } => Mat4::scale(value, value),
            Transform::ScaleX { value } => Mat4::scale(value, 1.0),
            Transform::ScaleY { value } => Mat4::scale(1.0, value),
            Transform::RotateDeg { value } => Mat4::rotate_z_deg(value),
            Transform::SkewXDeg { value } => Mat4::skew(value, 0.0),
            Transform::SkewYDeg { value } => Mat4::skew(0.0, value),
            Transform::SkewDeg { x, y } => Mat4::skew(x, y),
            Transform::Rotate3 {
                rotation_x,
                rotation_y,
                perspective,
            } => Mat4::rotate3(rotation_x, rotation_y, perspective),
            Transform::TranslateZ { value } => Mat4::translate(0.0, 0.0, value),
            Transform::RotateXDeg { value } => Mat4::rotate_x_deg(value),
            Transform::RotateYDeg { value } => Mat4::rotate_y_deg(value),
            Transform::TranslateXPercent { .. } | Transform::TranslateYPercent { .. } => {
                Mat4::IDENTITY
            }
            Transform::Matrix3d { values } => Mat4(values),
        };
        m = m.mul(&local);
    }
    let v = m.0;
    if m.is_3d() {
        format!(
            "matrix3d({}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {})",
            v[0], v[1], v[2], v[3], v[4], v[5], v[6], v[7], v[8], v[9], v[10], v[11], v[12],
            v[13], v[14], v[15]
        )
    } else {
        format!(
            "matrix({}, {}, {}, {}, {}, {})",
            v[0], v[1], v[4], v[5], v[12], v[13]
        )
    }
}

fn pct_from_value(value: &serde_json::Value) -> Option<f32> {
    let text = value.as_str()?.trim().strip_suffix('%')?;
    text.trim().parse::<f32>().ok().map(|v| v / 100.0)
}

fn num_from_value(value: &serde_json::Value) -> Option<f32> {
    match value {
        serde_json::Value::Number(n) => n.as_f64().map(|v| v as f32),
        serde_json::Value::String(text) => {
            let text = text.trim();
            let bare = text.strip_suffix("px").unwrap_or(text).trim();
            bare.parse::<f32>().ok()
        }
        _ => None,
    }
}

fn num_from_str(text: &str) -> Option<f32> {
    let text = text.trim();
    let bare = text.strip_suffix("px").unwrap_or(text).trim();
    bare.parse::<f32>().ok()
}

fn radius_token_px(token: &str, dim: Option<f64>) -> Option<f32> {
    let token = token.trim();
    if let Some(pct) = token.strip_suffix('%') {
        let p: f32 = pct.trim().parse().ok()?;
        Some(p / 100.0 * (dim? as f32))
    } else {
        num_from_str(token)
    }
}

fn expand_radius_quad(vals: &[f32]) -> Option<[f32; 4]> {
    match vals.len() {
        1 => Some([vals[0]; 4]),
        2 => Some([vals[0], vals[1], vals[0], vals[1]]),
        3 => Some([vals[0], vals[1], vals[2], vals[1]]),
        4 => Some([vals[0], vals[1], vals[2], vals[3]]),
        _ => None,
    }
}

fn radius_shorthand_pairs(
    value: &serde_json::Value,
    dims: (Option<f64>, Option<f64>),
) -> Option<[(f32, f32); 4]> {
    let text = value.as_str()?.trim();
    let (x_part, y_part) = match text.split_once('/') {
        Some((x, y)) => (x, Some(y)),
        None => (text, None),
    };
    let parse_list = |part: &str, dim: Option<f64>| -> Option<Vec<f32>> {
        part.split_whitespace()
            .map(|token| radius_token_px(token, dim))
            .collect()
    };
    let xs = expand_radius_quad(&parse_list(x_part, dims.0)?)?;
    let ys = match y_part {
        Some(y) => expand_radius_quad(&parse_list(y, dims.1)?)?,
        None => xs,
    };
    Some(std::array::from_fn(|i| (xs[i], ys[i])))
}

fn radius_longhand(
    value: &serde_json::Value,
    dims: (Option<f64>, Option<f64>),
) -> (Option<f32>, Option<f32>) {
    match value {
        serde_json::Value::Number(n) => (n.as_f64().map(|v| v as f32), None),
        serde_json::Value::String(text) => {
            let text = text.trim();
            if let Some(pct) = text.strip_suffix('%') {
                match pct.trim().parse::<f32>() {
                    Ok(p) => match (dims.0, dims.1) {
                        (Some(w), Some(h)) => {
                            let x = p / 100.0 * w as f32;
                            let y = p / 100.0 * h as f32;
                            (Some(x), (x != y).then_some(y))
                        }
                        _ => (None, None),
                    },
                    Err(_) => (None, None),
                }
            } else {
                (num_from_str(text), None)
            }
        }
        _ => (None, None),
    }
}

fn font_family_from_value(value: &serde_json::Value) -> Option<String> {
    let text = value.as_str()?.trim();
    if text.starts_with("var(") {
        return None;
    }
    let name = text.split(',').next()?.trim();
    let cleaned = name.trim_matches(|c| c == '"' || c == '\'');
    (!cleaned.is_empty()).then(|| cleaned.to_string())
}

pub(crate) fn font_stack_from_value(value: &serde_json::Value) -> Option<Vec<String>> {
    let text = value.as_str()?.trim();
    if text.starts_with("var(") {
        return None;
    }
    let stack: Vec<String> = text
        .split(',')
        .map(|name| {
            name.trim()
                .trim_matches(|c| c == '"' || c == '\'')
                .to_string()
        })
        .filter(|name| !name.is_empty())
        .collect();
    (!stack.is_empty()).then_some(stack)
}

fn stroke_dash_from_value(value: &serde_json::Value) -> Option<crate::style::StrokeDash> {
    use crate::style::StrokeDash;
    match value {
        serde_json::Value::String(text) => {
            let text = text.trim();
            if text.is_empty() || text.eq_ignore_ascii_case("none") {
                return None;
            }
            let lens: Vec<f32> = text
                .split(|c: char| c == ',' || c.is_whitespace())
                .filter(|part| !part.is_empty())
                .filter_map(|part| part.trim().trim_end_matches("px").parse::<f32>().ok())
                .collect();
            let dash = *lens.first()?;
            Some(StrokeDash::from_pair(dash, lens.get(1).copied()))
        }
        serde_json::Value::Number(n) => n.as_f64().map(|v| StrokeDash::from_len(v as f32)),
        serde_json::Value::Array(items) => {
            let dash = items.first().and_then(|v| v.as_f64())? as f32;
            let gap = items.get(1).and_then(|v| v.as_f64()).map(|v| v as f32);
            Some(StrokeDash::from_pair(dash, gap))
        }
        _ => None,
    }
}

fn clip_path_from_value(value: &serde_json::Value) -> Option<Option<ClipPath>> {
    let raw = value.as_str()?;
    if raw.trim().eq_ignore_ascii_case("none") {
        return Some(None);
    }
    ClipPath::parse_css(raw).map(Some)
}


#[derive(Default)]
struct StyleStore {
    styles: HashMap<String, std::sync::Arc<NodeStyleMutations>>,
    initial_styles: HashMap<String, HashMap<String, serde_json::Value>>,
    computed_bg_position: HashMap<String, serde_json::Value>,
    transform_cache: std::cell::RefCell<HashMap<String, (u32, u32, String)>>,
    text_writes: u64,
    persistent: bool,
    svg_filters: Option<std::sync::Arc<HashMap<String, (f32, f32)>>>,
}

impl StyleStore {
    fn clear_frame(&mut self) {
        if !self.persistent {
            self.styles.clear();
            self.transform_cache.borrow_mut().clear();
        }
    }

    fn set_initial_style_from_node(&mut self, id: &str, style: &NodeStyle) {
        if self.initial_styles.contains_key(id) {
            return;
        }
        let mut props = HashMap::new();

        macro_rules! add_f32 {
            ($key:expr, $field:ident) => {
                if let Some(v) = style.$field {
                    props.insert($key.into(), json!(v));
                }
            };
        }
        macro_rules! add_color {
            ($key:expr, $field:ident) => {
                if let Some(ref c) = style.$field {
                    let (r, g, b, a) = c.rgba();
                    props.insert(
                        $key.into(),
                        json!(format!("#{:02x}{:02x}{:02x}{:02x}", r, g, b, a)),
                    );
                }
            };
        }

        add_f32!("opacity", opacity);
        add_f32!("strokeDashoffset", stroke_dashoffset);
        add_f32!("strokeWidth", stroke_width);
        add_f32!("borderWidth", border_width);
        add_f32!("borderTopWidth", border_top_width);
        add_f32!("borderRightWidth", border_right_width);
        add_f32!("borderBottomWidth", border_bottom_width);
        add_f32!("borderLeftWidth", border_left_width);
        if let Some(css) = &style.css_layout {
            props.insert(
                "boxSizing".into(),
                json!(if css.0.box_sizing == taffy::style::BoxSizing::BorderBox {
                    "border-box"
                } else {
                    "content-box"
                }),
            );
        }
        if let Some(position) = style.position {
            props.insert(
                "position".into(),
                json!(match position {
                    crate::style::Position::Relative => "relative",
                    crate::style::Position::Absolute => "absolute",
                }),
            );
        }
        add_f32!("fontSize", text_px);
        if let Some(v) = &style.font_family {
            props.insert("fontFamily".into(), json!(v));
        }
        add_f32!("letterSpacing", letter_spacing);
        add_f32!("lineHeight", line_height);
        props.insert(
            "whiteSpace".into(),
            json!(if style.no_wrap { "nowrap" } else { "normal" }),
        );
        add_f32!("width", width);
        add_f32!("height", height);
        add_f32!("gap", gap);
        add_f32!("flexGrow", flex_grow);
        if let Some(radius) = style.border_radius {
            props.insert("borderRadius".into(), json!(radius.top_left));
            let corners = [
                radius.top_left,
                radius.top_right,
                radius.bottom_right,
                radius.bottom_left,
            ];
            for (key, value) in crate::script::mutations::CORNER_RADIUS_KEYS
                .iter()
                .zip(corners)
            {
                props.insert((*key).into(), json!(value));
            }
        }
        if let Some(dash) = style.stroke_dasharray {
            props.insert(
                "strokeDasharray".into(),
                json!(format!("{}px,{}px", dash.dash, dash.gap)),
            );
        }
        for (key, value) in [
            ("left", style.inset_left),
            ("top", style.inset_top),
            ("right", style.inset_right),
            ("bottom", style.inset_bottom),
        ] {
            match value {
                Some(crate::style::LengthPercentageAuto::Length(v)) => {
                    props.insert(key.into(), json!(v));
                }
                Some(crate::style::LengthPercentageAuto::Percent(p)) => {
                    props.insert(key.into(), json!(format!("{}%", p * 100.0)));
                }
                _ => {}
            }
        }
        for op in &style.css_filter.ops {
            if let Some(shadow) = op.shadow {
                props.insert(
                    op.kind.property_name().into(),
                    serde_json::to_value(shadow).unwrap_or_default(),
                );
            } else {
                props.insert(op.kind.property_name().into(), json!(op.value));
            }
        }
        if !style.css_filter.is_empty() {
            props.insert("filter".into(), json!(style.css_filter.to_css_string()));
        }
        if let Some(clip_path) = style.clip_path {
            props.insert("clipPath".into(), json!(clip_path.to_css_string()));
        }
        if !style.transforms.is_empty() {
            props.insert("transform".into(), json!(style.transforms));
        }

        if style.fill_none {
            props.insert("fill".into(), json!("none"));
        } else if let Some(ref c) = style.fill_color {
            let (r, g, b, a) = c.rgba();
            props.insert(
                "fill".into(),
                json!(format!("#{:02x}{:02x}{:02x}{:02x}", r, g, b, a)),
            );
        }
        if let Some(ref c) = style.stroke_color {
            let (r, g, b, a) = c.rgba();
            props.insert(
                "stroke".into(),
                json!(format!("#{:02x}{:02x}{:02x}{:02x}", r, g, b, a)),
            );
        }
        add_color!("backgroundColor", bg_color);
        add_color!("color", text_color);
        add_color!("borderColor", border_color);

        if let Some(ref s) = style.svg_path {
            props.insert("morphSVG".into(), json!(s));
        }
        if let Some(deps) = &style.var_deps {
            for (name, text) in &deps.own_text {
                props.insert(name.clone(), json!(text));
            }
        }

        if !props.is_empty() {
            self.initial_styles.insert(id.to_string(), props);
        }
    }

    fn origin_px_to_fractions(&self, id: &str, value: &str) -> String {
        let dim = |key: &str| {
            self.initial_styles
                .get(id)
                .and_then(|props| props.get(key))
                .and_then(serde_json::Value::as_f64)
                .filter(|v| *v > 0.0)
        };
        crate::css::origin_px_to_fractions(value, dim("width"), dim("height"))
    }

    fn radius_dims(&self, id: &str) -> (Option<f64>, Option<f64>) {
        let dim = |key: &str| {
            self.initial_styles
                .get(id)
                .and_then(|props| props.get(key))
                .and_then(serde_json::Value::as_f64)
                .filter(|v| *v > 0.0)
        };
        (dim("width"), dim("height"))
    }

    fn read_style_value(&self, id: &str, property: &str) -> Option<serde_json::Value> {
        if let Some(mutations) = self.styles.get(id) {
            let v: Option<serde_json::Value> = match property {
                "opacity" => mutations.opacity.map(|f| json!(f)),
                "strokeDasharray" => mutations
                    .stroke_dasharray
                    .map(|d| json!(format!("{}px,{}px", d.dash, d.gap))),
                "strokeDashoffset" => mutations.stroke_dashoffset.map(|f| json!(f)),
                "strokeWidth" => mutations.stroke_width.map(|f| json!(f)),
                "borderRadius" => mutations.border_radius.map(|f| json!(f)),
                corner if crate::script::mutations::CORNER_RADIUS_KEYS.contains(&corner) => {
                    let slot = crate::script::mutations::CORNER_RADIUS_KEYS
                        .iter()
                        .position(|key| *key == corner)
                        .unwrap_or_default();
                    match mutations.corner_radius_text[slot].as_deref() {
                        Some(text) => Some(json!(text)),
                        None => mutations
                            .corner_radii[slot]
                            .or(mutations.border_radius)
                            .map(|f| json!(f)),
                    }
                }
                "borderWidth" => mutations.border_width.map(|f| json!(f)),
                "borderTopWidth" => mutations
                    .border_top_width
                    .or(mutations.border_width)
                    .map(|f| json!(f)),
                "borderRightWidth" => mutations
                    .border_right_width
                    .or(mutations.border_width)
                    .map(|f| json!(f)),
                "borderBottomWidth" => mutations
                    .border_bottom_width
                    .or(mutations.border_width)
                    .map(|f| json!(f)),
                "borderLeftWidth" => mutations
                    .border_left_width
                    .or(mutations.border_width)
                    .map(|f| json!(f)),
                "fontSize" => mutations.text_px.map(|f| json!(f)),
                "fontFamily" => mutations.font_family.clone().map(serde_json::Value::String),
                "letterSpacing" => mutations.letter_spacing.map(|f| json!(f)),
                "lineHeight" => mutations.line_height.map(|f| json!(f)),
                "whiteSpace" => mutations
                    .white_space_nowrap
                    .map(|v| json!(if v { "nowrap" } else { "normal" })),
                "width" if mutations.width_auto => Some(json!("auto")),
                "width" => mutations.width.map(|f| json!(f)).or_else(|| {
                    mutations
                        .width_pct
                        .map(|p| json!(format!("{}%", p * 100.0)))
                }),
                "height" => mutations.height.map(|f| json!(f)).or_else(|| {
                    mutations
                        .height_pct
                        .map(|p| json!(format!("{}%", p * 100.0)))
                }),
                "gap" => mutations.gap.map(|f| json!(f)),
                "flexGrow" => mutations.flex_grow.map(|f| json!(f)),
                "left" => mutations.inset_left.map(|f| json!(f)).or_else(|| {
                    mutations
                        .inset_left_pct
                        .map(|p| json!(format!("{}%", p * 100.0)))
                }),
                "top" => mutations.inset_top.map(|f| json!(f)).or_else(|| {
                    mutations
                        .inset_top_pct
                        .map(|p| json!(format!("{}%", p * 100.0)))
                }),
                "right" => mutations.inset_right.map(|f| json!(f)).or_else(|| {
                    mutations
                        .inset_right_pct
                        .map(|p| json!(format!("{}%", p * 100.0)))
                }),
                "bottom" => mutations.inset_bottom.map(|f| json!(f)).or_else(|| {
                    mutations
                        .inset_bottom_pct
                        .map(|p| json!(format!("{}%", p * 100.0)))
                }),
                "transform"
                    if mutations.transform_css.is_some() || !mutations.transforms.is_empty() =>
                {
                    Some(json!(css_transform_string(&mutations.transforms)))
                }
                "transformOrigin" => {
                    let o = mutations.transform_origin.unwrap_or_default();
                    let axis = |frac: f32, px: f32| match (frac, px) {
                        (_, 0.0) => format!("{}%", frac * 100.0),
                        (0.0, _) => format!("{px}px"),
                        _ => format!("calc({}% + {px}px)", frac * 100.0),
                    };
                    Some(json!(format!(
                        "{} {}",
                        axis(o.x, o.x_px),
                        axis(o.y, o.y_px)
                    )))
                }
                "perspectiveOrigin" => {
                    let o = mutations.perspective_origin.unwrap_or_default();
                    let axis = |frac: f32, px: f32| match (frac, px) {
                        (_, 0.0) => format!("{}%", frac * 100.0),
                        (0.0, _) => format!("{px}px"),
                        _ => format!("calc({}% + {px}px)", frac * 100.0),
                    };
                    Some(json!(format!(
                        "{} {}",
                        axis(o.x, o.x_px),
                        axis(o.y, o.y_px)
                    )))
                }
                "cssText" => None,
                "filter" => (!mutations.css_filter.is_empty())
                    .then(|| json!(mutations.css_filter.to_css_string())),
                "clipPath" | "clip-path" => mutations
                    .clip_path
                    .map(|clip_path| json!(clip_path.to_css_string())),
                "marginLeft" => mutations.margin_left.map(|f| json!(f)),
                "marginTop" => mutations.margin_top.map(|f| json!(f)),
                "marginRight" => mutations.margin_right.map(|f| json!(f)),
                "marginBottom" => mutations.margin_bottom.map(|f| json!(f)),
                "paddingLeft" => mutations.padding_left.map(|f| json!(f)),
                "paddingTop" => mutations.padding_top.map(|f| json!(f)),
                "paddingRight" => mutations.padding_right.map(|f| json!(f)),
                "paddingBottom" => mutations.padding_bottom.map(|f| json!(f)),
                "position" => mutations.position.map(|p| match p {
                    crate::style::Position::Relative => json!("relative"),
                    crate::style::Position::Absolute => json!("absolute"),
                }),
                "fill" => mutations.fill_none.then(|| json!("none")).or_else(|| {
                    mutations.fill_color.as_ref().map(|c| {
                        let (r, g, b, a) = c.rgba();
                        json!(format!("#{:02x}{:02x}{:02x}{:02x}", r, g, b, a))
                    })
                }),
                "stroke" => mutations.stroke_color.as_ref().map(|c| {
                    let (r, g, b, a) = c.rgba();
                    json!(format!("#{:02x}{:02x}{:02x}{:02x}", r, g, b, a))
                }),
                "backgroundColor" => mutations.bg_color.as_ref().map(|c| {
                    let (r, g, b, a) = c.rgba();
                    json!(format!("#{:02x}{:02x}{:02x}{:02x}", r, g, b, a))
                }),
                "color" => mutations.text_color.as_ref().map(|c| {
                    let (r, g, b, a) = c.rgba();
                    json!(format!("#{:02x}{:02x}{:02x}{:02x}", r, g, b, a))
                }),
                "borderColor" => mutations.border_color.as_ref().map(|c| {
                    let (r, g, b, a) = c.rgba();
                    json!(format!("#{:02x}{:02x}{:02x}{:02x}", r, g, b, a))
                }),
                "morphSVG" | "d" => mutations.svg_path.as_ref().map(|s| json!(s)),
                "background" | "backgroundImage" => mutations.bg_image.as_ref().map(|s| json!(s)),
                "boxShadow" => mutations.box_shadow_css.as_ref().map(|s| json!(s)),
                "text" => mutations.text_content.as_ref().map(|s| json!(s)),
                "textShadow" => mutations
                    .text_shadows
                    .as_ref()
                    .map(|shadows| crate::script::mutations::text_shadows_to_value(shadows)),
                custom if custom.starts_with("--") => mutations
                    .custom_props
                    .iter()
                    .rev()
                    .find(|(name, _)| name == custom)
                    .map(|(_, value)| json!(value)),
                _ => None,
            };
            if v.is_some() {
                return v;
            }
        }
        if matches!(property, "backgroundPosition" | "background-position") {
            if let Some(v) = self.computed_bg_position.get(id) {
                return Some(v.clone());
            }
        }
        self.initial_styles
            .get(id)
            .and_then(|props| props.get(property).cloned())
    }

    fn push_computed_bg_position(&mut self, id: &str, parts: Option<[[f32; 2]; 2]>) {
        let value = match parts {
            Some(parts) => {
                let axis = |p: [f32; 2]| {
                    if p[1] != 0.0 {
                        format!("{}% {}px", p[0] * 100.0, p[1])
                    } else {
                        format!("{}%", p[0] * 100.0)
                    }
                };
                json!(format!("{} {}", axis(parts[0]), axis(parts[1])))
            }
            None => json!(null),
        };
        self.computed_bg_position.insert(id.to_string(), value);
    }

    fn write_style_value(&mut self, id: &str, property: &str, value: serde_json::Value) {
        if property == "transform" {
            self.transform_cache.borrow_mut().remove(id);
        }
        let origin_px = match (property, value.as_str()) {
            ("transformOrigin" | "svgOrigin", Some(text)) => {
                Some(self.origin_px_to_fractions(id, text))
            }
            ("perspectiveOrigin", Some(text)) => Some(self.origin_px_to_fractions(id, text)),
            _ => None,
        };
        let radius_dims = if property == "borderRadius"
            || crate::script::mutations::CORNER_RADIUS_KEYS.contains(&property)
        {
            self.radius_dims(id)
        } else {
            (None, None)
        };
        let entry =
            std::sync::Arc::make_mut(self.styles.entry(id.to_string()).or_default());
        if property.starts_with("--") {
            let text = match &value {
                serde_json::Value::String(s) => s.clone(),
                serde_json::Value::Null => String::new(),
                other => other.to_string(),
            };
            entry.custom_props.retain(|(name, _)| name != property);
            if !text.trim().is_empty() {
                entry.custom_props.push((property.to_string(), text));
            }
            return;
        }
        match property {
            "opacity" => {
                entry.opacity = num_from_value(&value);
            }
            "display" => {
                entry.display_none = value
                    .as_str()
                    .map(|s| s.trim().eq_ignore_ascii_case("none"));
            }
            "visibility" => {
                use crate::style::Visibility;
                entry.visibility = value.as_str().map(str::trim).and_then(|s| {
                    if s.is_empty() {
                        None
                    } else if s.eq_ignore_ascii_case("visible") {
                        Some(Visibility::Visible)
                    } else if s.eq_ignore_ascii_case("hidden") || s.eq_ignore_ascii_case("collapse")
                    {
                        Some(Visibility::Hidden)
                    } else {
                        Some(Visibility::Inherit)
                    }
                });
            }
            "zIndex" => {
                entry.z_index = num_from_value(&value).map(|v| v.round() as i32);
            }
            "transformOrigin" => {
                if let Some(s) = origin_px.as_deref() {
                    entry.set_transform_origin(s);
                } else if let Some(arr) = value.as_array()
                    && let (Some(x), Some(y)) = (
                        arr.first().and_then(|v| v.as_f64()),
                        arr.get(1).and_then(|v| v.as_f64()),
                    )
                {
                    entry.transform_origin = Some(TransformOrigin {
                        x: x as f32,
                        y: y as f32,
                        ..Default::default()
                    });
                }
            }
            "perspectiveOrigin" => {
                if let Some(s) = origin_px.as_deref() {
                    entry.set_perspective_origin(s);
                }
            }
            "transform" => {
                if let Some(s) = value.as_str() {
                    entry.transforms = crate::css::parse_css_transform(s);
                    entry.transform_css = Some(s.to_string());
                }
            }
            "perspective" => match value.as_str() {
                Some(s) if s.trim().is_empty() || s.trim().eq_ignore_ascii_case("none") => {
                    entry.perspective = None;
                }
                _ => {
                    if let Some(v) = num_from_value(&value) {
                        entry.perspective = Some(v);
                    }
                }
            },
            "transformStyle" | "transform-style" => {
                if let Some(s) = value.as_str() {
                    let s = s.trim();
                    if s.is_empty() {
                        entry.transform_style_preserve_3d = None;
                    } else if s.eq_ignore_ascii_case("preserve-3d") {
                        entry.transform_style_preserve_3d = Some(true);
                    } else if s.eq_ignore_ascii_case("flat") {
                        entry.transform_style_preserve_3d = Some(false);
                    }
                }
            }
            "backfaceVisibility" | "backface-visibility" => {
                if let Some(s) = value.as_str() {
                    let s = s.trim();
                    if s.is_empty() {
                        entry.backface_visibility_hidden = None;
                    } else if s.eq_ignore_ascii_case("hidden") {
                        entry.backface_visibility_hidden = Some(true);
                    } else if s.eq_ignore_ascii_case("visible") {
                        entry.backface_visibility_hidden = Some(false);
                    }
                }
            }
            "left" => {
                entry.inset_left_pct = pct_from_value(&value);
                entry.inset_left = entry
                    .inset_left_pct
                    .is_none()
                    .then(|| num_from_value(&value))
                    .flatten();
            }
            "top" => {
                entry.inset_top_pct = pct_from_value(&value);
                entry.inset_top = entry
                    .inset_top_pct
                    .is_none()
                    .then(|| num_from_value(&value))
                    .flatten();
            }
            "right" => {
                entry.inset_right_pct = pct_from_value(&value);
                entry.inset_right = entry
                    .inset_right_pct
                    .is_none()
                    .then(|| num_from_value(&value))
                    .flatten();
            }
            "bottom" => {
                entry.inset_bottom_pct = pct_from_value(&value);
                entry.inset_bottom = entry
                    .inset_bottom_pct
                    .is_none()
                    .then(|| num_from_value(&value))
                    .flatten();
            }
            "inset" => {
                if let Some(s) = value.as_str() {
                    let parts: Vec<&str> = s.split_whitespace().collect();
                    if parts.is_empty() {
                        entry.inset_left = None;
                        entry.inset_top = None;
                        entry.inset_right = None;
                        entry.inset_bottom = None;
                        entry.inset_left_pct = None;
                        entry.inset_top_pct = None;
                        entry.inset_right_pct = None;
                        entry.inset_bottom_pct = None;
                    } else if parts.len() <= 4 {
                        let sides = match parts.len() {
                            1 => [parts[0], parts[0], parts[0], parts[0]],
                            2 => [parts[0], parts[1], parts[0], parts[1]],
                            3 => [parts[0], parts[1], parts[2], parts[1]],
                            _ => [parts[0], parts[1], parts[2], parts[3]],
                        };
                        let slots = [
                            (&mut entry.inset_top, &mut entry.inset_top_pct),
                            (&mut entry.inset_right, &mut entry.inset_right_pct),
                            (&mut entry.inset_bottom, &mut entry.inset_bottom_pct),
                            (&mut entry.inset_left, &mut entry.inset_left_pct),
                        ];
                        for ((slot, slot_pct), tok) in slots.into_iter().zip(sides) {
                            let v = serde_json::Value::String(tok.to_string());
                            if let Some(p) = pct_from_value(&v) {
                                *slot_pct = Some(p);
                                *slot = None;
                            } else if let Some(x) = num_from_value(&v) {
                                *slot = Some(x);
                                *slot_pct = None;
                            }
                        }
                    }
                } else if let Some(n) = value.as_f64() {
                    entry.inset_top = Some(n as f32);
                    entry.inset_right = Some(n as f32);
                    entry.inset_bottom = Some(n as f32);
                    entry.inset_left = Some(n as f32);
                    entry.inset_top_pct = None;
                    entry.inset_right_pct = None;
                    entry.inset_bottom_pct = None;
                    entry.inset_left_pct = None;
                }
            }
            "width" => {
                let text = value.as_str().map(str::trim);
                if matches!(text, Some("auto")) {
                    entry.width_auto = true;
                    entry.width = None;
                    entry.width_pct = None;
                } else if let Some(p) = pct_from_value(&value) {
                    entry.width_auto = false;
                    entry.width_pct = Some(p);
                    entry.width = None;
                } else if let Some(v) = num_from_value(&value) {
                    entry.width_auto = false;
                    entry.width = Some(v);
                    entry.width_pct = None;
                } else if matches!(text, None | Some("")) {
                    entry.width_auto = false;
                    entry.width = None;
                    entry.width_pct = None;
                }
            }
            "height" => {
                entry.height_pct = pct_from_value(&value);
                entry.height = entry
                    .height_pct
                    .is_none()
                    .then(|| num_from_value(&value))
                    .flatten();
            }
            "padding" => {
                entry.padding = num_from_value(&value);
            }
            "paddingLeft" => {
                entry.padding_left = num_from_value(&value);
            }
            "paddingTop" => {
                entry.padding_top = num_from_value(&value);
            }
            "paddingRight" => {
                entry.padding_right = num_from_value(&value);
            }
            "paddingBottom" => {
                entry.padding_bottom = num_from_value(&value);
            }
            "margin" => {
                entry.margin = num_from_value(&value);
            }
            "marginLeft" => {
                entry.margin_left = num_from_value(&value);
            }
            "marginTop" => {
                entry.margin_top = num_from_value(&value);
            }
            "marginRight" => {
                entry.margin_right = num_from_value(&value);
            }
            "marginBottom" => {
                entry.margin_bottom = num_from_value(&value);
            }
            "gap" => {
                entry.gap = num_from_value(&value);
            }
            "flexGrow" => {
                entry.flex_grow = num_from_value(&value);
            }
            "borderRadius" => {
                entry.border_radius = num_from_value(&value);
                if entry.border_radius.is_none()
                    && let Some(pairs) = radius_shorthand_pairs(&value, radius_dims)
                {
                    for slot in 0..4 {
                        entry.corner_radii[slot] = Some(pairs[slot].0);
                        entry.corner_radii_y[slot] =
                            (pairs[slot].0 != pairs[slot].1).then_some(pairs[slot].1);
                    }
                }
            }
            corner if crate::script::mutations::CORNER_RADIUS_KEYS.contains(&corner) => {
                let slot = crate::script::mutations::CORNER_RADIUS_KEYS
                    .iter()
                    .position(|key| *key == corner)
                    .unwrap_or_default();
                entry.corner_radius_text[slot] = value
                    .as_str()
                    .map(str::trim)
                    .filter(|t| !t.is_empty())
                    .map(str::to_string);
                let (x, y) = radius_longhand(&value, radius_dims);
                entry.corner_radii[slot] = x;
                entry.corner_radii_y[slot] = y;
            }
            "borderWidth" => {
                entry.border_width = num_from_value(&value);
            }
            "borderTopWidth" => {
                entry.border_top_width = num_from_value(&value);
            }
            "borderRightWidth" => {
                entry.border_right_width = num_from_value(&value);
            }
            "borderBottomWidth" => {
                entry.border_bottom_width = num_from_value(&value);
            }
            "borderLeftWidth" => {
                entry.border_left_width = num_from_value(&value);
            }
            "strokeWidth" => {
                entry.stroke_width = num_from_value(&value).map(|v| v.max(0.0));
            }
            "strokeDasharray" => {
                entry.stroke_dasharray = stroke_dash_from_value(&value);
            }
            "strokeDashoffset" => {
                entry.stroke_dashoffset = num_from_value(&value);
            }
            "fontSize" => {
                entry.text_px = num_from_value(&value);
            }
            "fontFamily" => {
                entry.font_family = font_family_from_value(&value);
                entry.font_stack = font_stack_from_value(&value);
            }
            "letterSpacing" => {
                entry.letter_spacing = num_from_value(&value);
            }
            "lineHeight" => {
                entry.line_height = num_from_value(&value);
            }
            "fontWeight" => {
                entry.font_weight = num_from_value(&value).map(|v| FontWeight(v as u16));
            }
            "filter" => {
                if let Some(filter) = css_filter_from_value(&value, self.svg_filters.as_deref()) {
                    entry.css_filter = filter;
                }
            }
            "clipPath" | "clip-path" => {
                if let Some(clip_path) = clip_path_from_value(&value) {
                    entry.clip_path = clip_path;
                }
            }

            "backgroundColor" => {
                if let Some(s) = value.as_str() {
                    entry.bg_color = color_token_from_script_string(s);
                }
            }
            "background" | "backgroundImage" => {
                if let Some(s) = value.as_str() {
                    entry.bg_image = Some(s.to_string());
                }
            }
            "backgroundPosition" | "background-position" => {
                if let Some(s) = value.as_str() {
                    entry.bg_position = Some(s.to_string());
                }
            }
            "boxShadow" => {
                if let Some(s) = value.as_str() {
                    entry.box_shadow_css = Some(s.to_string());
                }
            }
            "fill" => {
                if let Some(s) = value.as_str() {
                    if s.trim().eq_ignore_ascii_case("none") {
                        entry.fill_color = None;
                        entry.fill_none = true;
                    } else {
                        entry.fill_color = color_token_from_script_string(s);
                        entry.fill_none = false;
                    }
                }
            }
            "stroke" => {
                if let Some(s) = value.as_str() {
                    entry.stroke_color = color_token_from_script_string(s);
                }
            }
            "color" => {
                if let Some(s) = value.as_str() {
                    entry.text_color = color_token_from_script_string(s);
                }
            }
            "borderColor" => {
                if let Some(s) = value.as_str() {
                    entry.border_color = color_token_from_script_string(s);
                }
            }
            "borderTopColor" | "border-top-color" => {
                if let Some(s) = value.as_str() {
                    let s = s.trim();
                    if s.is_empty() {
                        entry.border_top_color = None;
                    } else if let Some(c) = color_token_from_script_string(s) {
                        entry.border_top_color = Some(c);
                    }
                }
            }
            "borderRightColor" | "border-right-color" => {
                if let Some(s) = value.as_str() {
                    let s = s.trim();
                    if s.is_empty() {
                        entry.border_right_color = None;
                    } else if let Some(c) = color_token_from_script_string(s) {
                        entry.border_right_color = Some(c);
                    }
                }
            }
            "borderBottomColor" | "border-bottom-color" => {
                if let Some(s) = value.as_str() {
                    let s = s.trim();
                    if s.is_empty() {
                        entry.border_bottom_color = None;
                    } else if let Some(c) = color_token_from_script_string(s) {
                        entry.border_bottom_color = Some(c);
                    }
                }
            }
            "borderLeftColor" | "border-left-color" => {
                if let Some(s) = value.as_str() {
                    let s = s.trim();
                    if s.is_empty() {
                        entry.border_left_color = None;
                    } else if let Some(c) = color_token_from_script_string(s) {
                        entry.border_left_color = Some(c);
                    }
                }
            }

            "position" => {
                if let Some(s) = value.as_str() {
                    entry.position = position_from_name(s);
                }
            }
            "flexDirection" => {
                if let Some(s) = value.as_str() {
                    entry.flex_direction = flex_direction_from_name(s);
                }
            }
            "justifyContent" => {
                if let Some(s) = value.as_str() {
                    entry.justify_content = justify_content_from_name(s);
                }
            }
            "alignItems" => {
                if let Some(s) = value.as_str() {
                    entry.align_items = align_items_from_name(s);
                }
            }
            "objectFit" => {
                if let Some(s) = value.as_str() {
                    entry.object_fit = object_fit_from_name(s);
                }
            }
            "borderStyle" => {
                if let Some(s) = value.as_str() {
                    entry.border_style = match s {
                        "solid" => Some(BorderStyle::Solid),
                        "dashed" => Some(BorderStyle::Dashed),
                        "dotted" => Some(BorderStyle::Dotted),
                        _ => None,
                    };
                }
            }
            "textAlign" => {
                if let Some(s) = value.as_str() {
                    entry.text_align = text_align_from_name(s);
                }
            }
            "whiteSpace" => {
                if let Some(s) = value.as_str() {
                    let s = s.trim().to_ascii_lowercase();
                    entry.white_space_nowrap = Some(s == "nowrap");
                }
            }
            "mixBlendMode" | "mix-blend-mode" => {
                if let Some(s) = value.as_str() {
                    let s = s.trim();
                    if s.is_empty() {
                        entry.blend_mode = None;
                    } else if let Some(mode) = blend_mode_from_name(s) {
                        entry.blend_mode = Some(mode);
                    }
                }
            }

            "text" => {
                if let Some(s) = value.as_str() {
                    entry.text_content = Some(s.to_string());
                }
            }
            "morphSVG" | "d" => {
                if let Some(s) = value.as_str() {
                    entry.svg_path = Some(s.to_string());
                }
            }
            "textShadow" => {
                if let Some(shadows) = crate::script::mutations::text_shadows_from_value(&value) {
                    entry.text_shadows = Some(shadows);
                }
            }

            "gridTemplateColumns" | "gridTemplateRows" | "gridAutoFlow" | "gridAutoColumns"
            | "gridAutoRows" | "contentVisibility" => {}

            _ => {
                if unknown_key_warn_once(property) {
                    eprintln!(
                        "[oc-store] unknown style key ignored: `{property}` (no store arm)"
                    );
                }
            }
        }
        self.text_writes = self.text_writes.wrapping_add(1);
    }
}

fn unknown_key_warn_once(property: &str) -> bool {
    use std::collections::HashSet;
    use std::sync::Mutex;
    static ONCE: std::sync::OnceLock<Mutex<HashSet<String>>> = std::sync::OnceLock::new();
    let set = ONCE.get_or_init(|| Mutex::new(HashSet::new()));
    let mut set = set.lock().unwrap();
    set.insert(property.to_string())
}

#[derive(Default)]
struct CanvasStreams {
    canvases: HashMap<String, CanvasMutations>,
    offscreen_canvases: HashMap<String, CanvasMutations>,
    offscreen_recency: std::collections::VecDeque<String>,
    persistent: bool,
    touched: std::collections::HashSet<String>,
}

impl CanvasStreams {
    fn commands(&mut self, node_id: &str) -> Option<&CanvasMutations> {
        if node_id.starts_with("__oc_offscreen_") {
            let key = node_id.to_string();
            self.offscreen_recency.retain(|k| k != &key);
            self.offscreen_recency.push_back(key);
            return self.offscreen_canvases.get(node_id);
        }
        self.canvases.get(node_id)
    }

    fn entry(&mut self, id: &str) -> &mut CanvasMutations {
        if id.starts_with("__oc_offscreen_") {
            if !self.offscreen_canvases.contains_key(id) {
                self.offscreen_canvases
                    .insert(id.to_string(), CanvasMutations::default());
            }
            self.offscreen_recency.retain(|k| k != id);
            self.offscreen_recency.push_back(id.to_string());
            while self.offscreen_recency.len() > OFFSCREEN_CANVAS_CAP {
                let evicted = self.offscreen_recency.pop_front().unwrap();
                self.offscreen_canvases.remove(&evicted);
            }
            return self.offscreen_canvases.get_mut(id).unwrap();
        }
        if self.persistent && self.touched.insert(id.to_string()) {
            self.canvases.remove(id);
        }
        self.canvases.entry(id.to_string()).or_default()
    }

    fn reset_offscreen_canvas(&mut self, id: &str) {
        if id.starts_with("__oc_offscreen_") {
            self.offscreen_canvases.remove(id);
        }
    }

    fn set_svg(&mut self, node_id: &str, markup: String) {
        self.entry(node_id).svg = Some(markup);
    }

    fn clear_frame(&mut self) {
        if self.persistent {
            self.touched.clear();
        } else {
            self.canvases.clear();
        }
    }
}

#[derive(Default)]
struct GlStreams {
    streams: Vec<GpuStreamRecord>,
    stream_headers: HashMap<String, (u32, u32, u8, u8, f32, f32)>,
    next_handle: u32,
    taken: bool,
}

impl GlStreams {
    #[allow(clippy::too_many_arguments)]
    fn begin(
        &mut self,
        target_id: &str,
        width: u32,
        height: u32,
        backend: u8,
        attrs_bits: u8,
        x: f32,
        y: f32,
    ) {
        if let Some(existing) = self.streams.iter_mut().find(|s| s.target_id == target_id) {
            existing.width = width;
            existing.height = height;
            existing.x = x;
            existing.y = y;
            self.stream_headers.insert(
                target_id.to_string(),
                (width, height, backend, attrs_bits, x, y),
            );
            return;
        }
        self.stream_headers.insert(
            target_id.to_string(),
            (width, height, backend, attrs_bits, x, y),
        );
        self.streams.push(GpuStreamRecord {
            target_id: target_id.to_string(),
            width,
            height,
            x,
            y,
            backend,
            attrs_bits,
            ..Default::default()
        });
    }

    fn emit(&mut self, target_id: &str, cmd: Vec<u8>) -> anyhow::Result<()> {
        if self.streams.iter().all(|s| s.target_id != target_id)
            && let Some(&(w, h, backend, attrs, sx, sy)) = self.stream_headers.get(target_id)
        {
            self.begin(target_id, w, h, backend, attrs, sx, sy);
            if self.taken
                && let Some(s) = self.streams.iter_mut().find(|s| s.target_id == target_id)
            {
                s.inter_frame = true;
            }
        }
        let stream = self
            .streams
            .iter_mut()
            .find(|s| s.target_id == target_id)
            .ok_or_else(|| anyhow::anyhow!("gl emit: no stream open for canvas '{target_id}'"))?;
        stream.ops.extend_from_slice(&cmd);
        Ok(())
    }

    fn intern(&mut self, target_id: &str, data: Vec<u8>) -> anyhow::Result<u32> {
        if self.streams.iter().all(|s| s.target_id != target_id)
            && let Some(&(w, h, backend, attrs, sx, sy)) = self.stream_headers.get(target_id)
        {
            self.begin(target_id, w, h, backend, attrs, sx, sy);
            if self.taken
                && let Some(s) = self.streams.iter_mut().find(|s| s.target_id == target_id)
            {
                s.inter_frame = true;
            }
        }
        let stream = self
            .streams
            .iter_mut()
            .find(|s| s.target_id == target_id)
            .ok_or_else(|| anyhow::anyhow!("gl intern: no stream open for canvas '{target_id}'"))?;
        for (i, range) in stream.byte_ranges.iter().enumerate() {
            let existing = &stream.bytes[range.start as usize..(range.start + range.len) as usize];
            if existing.len() == data.len() && existing == data.as_slice() {
                return Ok(i as u32);
            }
        }
        let start = stream.bytes.len() as u32;
        stream.bytes.extend_from_slice(&data);
        stream.byte_ranges.push(crate::ir::draw_types::TableRange {
            start,
            len: data.len() as u32,
        });
        Ok((stream.byte_ranges.len() - 1) as u32)
    }

    fn alloc_handle(&mut self) -> u32 {
        self.next_handle = self.next_handle.max(1) + 1;
        self.next_handle - 1
    }

    fn take_streams(&mut self) -> Vec<GpuStreamRecord> {
        self.taken = true;
        std::mem::take(&mut self.streams)
    }

    fn clear_frame(&mut self) {
        self.streams.retain_mut(|s| {
            if s.inter_frame {
                s.inter_frame = false;
                true
            } else {
                false
            }
        });
        self.taken = false;
    }
}

#[derive(Default)]
struct HostBridges {
    glsl_reflector: Option<GlslReflector>,
    asset_reader: Option<AssetReader>,
    image_decoder: Option<ImageDecoder>,
    video_frame_decoder: Option<VideoFrameDecoder>,
}

impl HostBridges {
    fn set_glsl_reflector(&mut self, f: GlslReflector) {
        self.glsl_reflector = Some(f);
    }

    fn glsl_reflect(&self, vs: &str, fs: &str) -> anyhow::Result<serde_json::Value> {
        match &self.glsl_reflector {
            Some(f) => f(vs, fs),
            None => Ok(serde_json::json!({ "uniforms": [], "attributes": [] })),
        }
    }

    fn set_asset_reader(&mut self, f: AssetReader) {
        self.asset_reader = Some(f);
    }
    fn set_image_decoder(&mut self, f: ImageDecoder) {
        self.image_decoder = Some(f);
    }
    fn set_video_frame_decoder(&mut self, f: VideoFrameDecoder) {
        self.video_frame_decoder = Some(f);
    }

    fn asset_read(&self, path: &str) -> anyhow::Result<Vec<u8>> {
        match &self.asset_reader {
            Some(f) => f(path),
            None => anyhow::bail!("asset_read `{path}`: no asset reader host"),
        }
    }

    fn image_decode(&self, bytes: &[u8]) -> anyhow::Result<(u32, u32, Vec<u8>)> {
        match &self.image_decoder {
            Some(f) => f(bytes),
            None => anyhow::bail!("image_decode: no image decoder host"),
        }
    }

    fn video_frame_decode(
        &self,
        path: &str,
        time_secs: f64,
    ) -> anyhow::Result<(Vec<u8>, u32, u32)> {
        match &self.video_frame_decoder {
            Some(f) => f(path, time_secs),
            None => anyhow::bail!("video_frame_decode `{path}`: no video decoder host"),
        }
    }
}

#[derive(Default)]
struct GeneratedImages {
    pending: Vec<crate::ir::FrameGeneratedImage>,
}

impl GeneratedImages {
    fn push(&mut self, image: crate::ir::FrameGeneratedImage) {
        self.pending.push(image);
    }

    fn take(&mut self) -> Vec<crate::ir::FrameGeneratedImage> {
        std::mem::take(&mut self.pending)
    }

    fn latest(
        &self,
        id: &crate::ir::GeneratedImageId,
    ) -> Option<(u32, u32, &std::sync::Arc<[u8]>)> {
        self.pending
            .iter()
            .rev()
            .find(|img| &img.id == id)
            .map(|img| (img.width, img.height, &img.rgba))
    }
}

#[derive(Default)]
struct TreeAndText {
    text_sources: HashMap<String, ScriptTextSource>,
    text_styles: std::sync::Arc<HashMap<String, crate::style::ComputedTextStyle>>,
    tree: TreeOverlay,
}

#[derive(Default)]
struct ChildOverrides {
    map: HashMap<String, crate::script::mutations::ChildOverride>,
    persistent: bool,
    version: u64,
}

impl ChildOverrides {
    fn clear_frame(&mut self) {
        if !self.persistent {
            self.map.clear();
        }
    }
}

#[derive(Default)]
pub struct MutationStore {
    style: StyleStore,
    canvases: CanvasStreams,
    gl: GlStreams,
    bridges: HostBridges,
    generated: GeneratedImages,
    tree_text: TreeAndText,
    children: ChildOverrides,
    current_frame: u32,
    frame_override: Option<u32>,
    time_override_secs: Option<f64>,
    fps: u32,
    viewport: (f32, f32),
}

impl MutationStore {
    pub fn record_fill_oval_batch(
        &mut self,
        node_id: &str,
        rects: Vec<f32>,
        colors: Vec<u8>,
        count: usize,
    ) {
        debug_assert!(rects.len() >= count * 4 && colors.len() >= count * 4);
        self.record_draw_op(
            node_id,
            crate::ir::draw_op::DrawOp::FillOvalBatch {
                rects: std::sync::Arc::from(rects),
                colors: std::sync::Arc::from(colors),
                count: count as u32,
            },
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub fn record_frame_generated_image(
        &mut self,
        node_id: &str,
        id: crate::ir::GeneratedImageId,
        x: f32,
        y: f32,
        width: u32,
        height: u32,
        rgba: std::sync::Arc<[u8]>,
    ) {
        self.push_generated_image(id, width, height, rgba);
        self.record_draw_op(
            node_id,
            crate::ir::draw_op::DrawOp::Image {
                image: crate::ir::draw_types::ImageRef::Generated { id },
                x,
                y,
                paint: None,
            },
        );
    }

    fn push_generated_image(
        &mut self,
        id: crate::ir::GeneratedImageId,
        width: u32,
        height: u32,
        rgba: std::sync::Arc<[u8]>,
    ) {
        self.generated.push(crate::ir::FrameGeneratedImage {
            id,
            width,
            height,
            rgba,
            gpu: None,
        });
    }

    pub fn record_frame_generated_image_deferred(
        &mut self,
        node_id: &str,
        id: crate::ir::GeneratedImageId,
        x: f32,
        y: f32,
        width: u32,
        height: u32,
    ) {
        self.record_frame_generated_image(
            node_id,
            id,
            x,
            y,
            width,
            height,
            std::sync::Arc::from(Vec::new()),
        );
    }

    pub fn take_pending_generated_images(&mut self) -> Vec<crate::ir::FrameGeneratedImage> {
        self.generated.take()
    }

    pub fn set_canvas_svg(&mut self, node_id: &str, markup: String) {
        self.canvases.set_svg(node_id, markup);
    }

    pub fn canvas_commands(&mut self, node_id: &str) -> Option<&CanvasMutations> {
        self.canvases.commands(node_id)
    }

    pub fn register_frame_generated_image(
        &mut self,
        id: crate::ir::GeneratedImageId,
        width: u32,
        height: u32,
        rgba: std::sync::Arc<[u8]>,
    ) {
        self.push_generated_image(id, width, height, rgba);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn record_frame_put_image(
        &mut self,
        node_id: &str,
        id: crate::ir::GeneratedImageId,
        x: f32,
        y: f32,
        width: u32,
        height: u32,
        rgba: std::sync::Arc<[u8]>,
    ) {
        self.push_generated_image(id, width, height, rgba.clone());
        self.record_canvas_op(
            node_id,
            crate::script::canvas_op::CanvasOp::PutImage {
                image: crate::ir::draw_types::ImageRef::Generated { id },
                dst: crate::ir::draw_op::Rect4 {
                    x,
                    y,
                    width: width as f32,
                    height: height as f32,
                },
            },
        );
    }

    pub fn pending_generated_image(
        &self,
        id: &crate::ir::GeneratedImageId,
    ) -> Option<(u32, u32, &std::sync::Arc<[u8]>)> {
        self.generated.latest(id)
    }


    #[allow(clippy::too_many_arguments)]
    pub fn gl_stream_begin(
        &mut self,
        target_id: &str,
        width: u32,
        height: u32,
        backend: u8,
        attrs_bits: u8,
        x: f32,
        y: f32,
    ) {
        self.gl
            .begin(target_id, width, height, backend, attrs_bits, x, y);
    }

    pub fn gl_stream_emit(&mut self, target_id: &str, cmd: Vec<u8>) -> anyhow::Result<()> {
        self.gl.emit(target_id, cmd)
    }

    pub fn gl_stream_intern(&mut self, target_id: &str, data: Vec<u8>) -> anyhow::Result<u32> {
        self.gl.intern(target_id, data)
    }

    pub fn gl_alloc_handle(&mut self) -> u32 {
        self.gl.alloc_handle()
    }

    pub fn gl_reset_handles(&mut self) {
        self.gl.next_handle = 0;
    }

    pub fn set_glsl_reflector(&mut self, f: GlslReflector) {
        self.bridges.set_glsl_reflector(f);
    }

    pub fn glsl_reflect(&self, vs: &str, fs: &str) -> anyhow::Result<serde_json::Value> {
        self.bridges.glsl_reflect(vs, fs)
    }

    pub fn set_asset_reader(&mut self, f: AssetReader) {
        self.bridges.set_asset_reader(f);
    }
    pub fn set_image_decoder(&mut self, f: ImageDecoder) {
        self.bridges.set_image_decoder(f);
    }
    pub fn set_video_frame_decoder(&mut self, f: VideoFrameDecoder) {
        self.bridges.set_video_frame_decoder(f);
    }

    pub fn asset_read(&self, path: &str) -> anyhow::Result<Vec<u8>> {
        self.bridges.asset_read(path)
    }

    pub fn image_decode(&self, bytes: &[u8]) -> anyhow::Result<(u32, u32, Vec<u8>)> {
        self.bridges.image_decode(bytes)
    }

    pub fn video_frame_decode(
        &self,
        path: &str,
        time_secs: f64,
    ) -> anyhow::Result<(Vec<u8>, u32, u32)> {
        self.bridges.video_frame_decode(path, time_secs)
    }

    pub fn take_gpu_streams(&mut self) -> Vec<GpuStreamRecord> {
        self.gl.take_streams()
    }

    pub fn take_mutations(&mut self) -> StyleMutations {
        if self.style.persistent {
            return StyleMutations {
                mutations: self.style.styles.clone(),
                canvas_mutations: self.canvases.canvases.clone(),
                child_overrides: self.children.map.clone(),
            };
        }
        StyleMutations {
            mutations: std::mem::take(&mut self.style.styles),
            canvas_mutations: std::mem::take(&mut self.canvases.canvases),
            child_overrides: std::mem::take(&mut self.children.map),
        }
    }

    pub fn clear_canvas_mutations(&mut self) {
        self.canvases.canvases.clear();
    }

    pub fn persist_frame_state(&mut self) {
        self.style.persistent = true;
        self.canvases.persistent = true;
        self.tree_text.tree.set_persistent(true);
        self.children.persistent = true;
    }

    pub fn reset_offscreen_canvas(&mut self, id: &str) {
        self.canvases.reset_offscreen_canvas(id);
    }

    fn canvas_entry(&mut self, id: &str) -> &mut CanvasMutations {
        self.canvases.entry(id)
    }

    pub fn set_initial_style_from_node(&mut self, id: &str, style: &NodeStyle) {
        self.style.set_initial_style_from_node(id, style);
    }

    pub fn push_computed_style(&mut self, id: &str, style: &NodeStyle) {
        self.style.push_computed_bg_position(id, style.bg_position);
    }

    pub fn read_style_value(&self, id: &str, property: &str) -> Option<serde_json::Value> {
        self.style.read_style_value(id, property)
    }

    pub fn write_style_value(&mut self, id: &str, property: &str, value: serde_json::Value) {
        let value = self.font_relative_to_px(id, property, value);
        let value = self.transform_viewport_to_px(property, value);
        self.style.write_style_value(id, property, value)
    }

    fn transform_viewport_to_px(
        &self,
        property: &str,
        value: serde_json::Value,
    ) -> serde_json::Value {
        if property != "transform" || self.viewport.0 <= 0.0 {
            return value;
        }
        let Some(text) = value.as_str() else {
            return value;
        };
        if !["vw", "vh", "cqw", "cqh"].iter().any(|u| text.contains(u)) {
            return value;
        }
        let mut out = String::with_capacity(text.len());
        let bytes = text.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            let c = bytes[i] as char;
            if c.is_ascii_digit() || c == '.' || c == '-' || c == '+' {
                let start = i;
                i += 1;
                while i < bytes.len() && ((bytes[i] as char).is_ascii_digit() || bytes[i] == b'.') {
                    i += 1;
                }
                let number = &text[start..i];
                let rest = &text[i..];
                let (unit_len, base) = if rest.starts_with("cqw") {
                    (3, self.viewport.0)
                } else if rest.starts_with("cqh") {
                    (3, self.viewport.1)
                } else if rest.starts_with("vw") {
                    (2, self.viewport.0)
                } else if rest.starts_with("vh") {
                    (2, self.viewport.1)
                } else {
                    (0, 0.0)
                };
                match (unit_len, number.parse::<f32>()) {
                    (len, Ok(v)) if len > 0 && base > 0.0 => {
                        out.push_str(&format!("{}px", v * base / 100.0));
                        i += len;
                    }
                    _ => out.push_str(number),
                }
                continue;
            }
            out.push(c);
            i += 1;
        }
        serde_json::json!(out)
    }

    fn font_relative_to_px(
        &self,
        id: &str,
        property: &str,
        value: serde_json::Value,
    ) -> serde_json::Value {
        let is_length = matches!(
            property,
            "width"
                | "height"
                | "left"
                | "top"
                | "right"
                | "bottom"
                | "gap"
                | "letterSpacing"
                | "fontSize"
        ) || property.starts_with("margin")
            || property.starts_with("padding");
        if !is_length {
            return value;
        }
        let text = value.as_str().map(str::trim);
        let Some(text) = text else {
            return value;
        };
        let font_px = self
            .read_style_value(id, "fontSize")
            .and_then(|v| v.as_f64())
            .map(|v| v as f32)
            .or_else(|| self.tree_text.text_styles.get(id).map(|s| s.text_px))
            .unwrap_or(16.0);
        if let Some(px) = self.font_unit_to_px(id, text, font_px) {
            return serde_json::json!(px);
        }
        crate::css::css_text_to_px(text, font_px, self.viewport, None)
            .map(|px| serde_json::json!(px))
            .unwrap_or(value)
    }

    fn font_unit_to_px(&self, id: &str, text: &str, font_px: f32) -> Option<f32> {
        let (number, unit) = if let Some(rest) = text.strip_suffix("ch") {
            (rest, "ch")
        } else if let Some(rest) = text.strip_suffix("ex") {
            (rest, "ex")
        } else {
            return None;
        };
        let count: f32 = number.trim().parse().ok()?;
        let (ch_advance, x_height) = self
            .tree_text
            .text_styles
            .get(id)
            .map(|style| {
                let mut style = style.clone();
                style.text_px = font_px;
                crate::text::font_unit_advances(&style, &crate::text::script_font_db())
                    .unwrap_or((0.6 * font_px, 0.5 * font_px))
            })
            .unwrap_or((0.6 * font_px, 0.5 * font_px));
        let per_unit = if unit == "ch" { ch_advance } else { x_height };
        (per_unit > 0.0).then(|| count * per_unit)
    }

    pub fn computed_transform(&self, id: &str, width: f32, height: f32) -> Option<String> {
        let wb = width.to_bits();
        let hb = height.to_bits();
        if let Some((cw, ch, css)) = self.style.transform_cache.borrow().get(id)
            && *cw == wb
            && *ch == hb
        {
            return Some(css.clone());
        }
        let declared = match self.read_style_value(id, "transform")? {
            serde_json::Value::Array(items) => items,
            _ => return None,
        };
        let transforms: Vec<Transform> =
            serde_json::from_value(serde_json::Value::Array(declared)).ok()?;
        let bounds = crate::display::list::DisplayRect {
            x: 0.0,
            y: 0.0,
            width,
            height,
        };
        let css = css_transform_string(&crate::display::build::resolve_percent_transforms(
            &transforms, bounds,
        ));
        self.style
            .transform_cache
            .borrow_mut()
            .insert(id.to_string(), (wb, hb, css.clone()));
        Some(css)
    }

    pub fn text_writes(&self) -> u64 {
        self.style
            .text_writes
            .wrapping_add(self.children.version << 32)
    }

    pub fn bump_layout_probe(&mut self) {
        self.style.text_writes = self.style.text_writes.wrapping_add(1);
    }

    pub fn style_snapshot(&self) -> StyleMutations {
        StyleMutations {
            mutations: self.style.styles.clone(),
            canvas_mutations: HashMap::new(),
            child_overrides: self.children.map.clone(),
        }
    }
}

impl MutationRecorder for MutationStore {
    fn record_canvas_svg(&mut self, canvas_id: &str, markup: String) {
        self.set_canvas_svg(canvas_id, markup);
    }
    fn record_child_override(
        &mut self,
        host_id: &str,
        child_override: crate::script::mutations::ChildOverride,
    ) {
        self.children
            .map
            .insert(host_id.to_string(), child_override);
        self.children.version += 1;
    }





    fn record_canvas_op(&mut self, id: &str, cmd: crate::script::canvas_op::CanvasOp) {
        std::sync::Arc::make_mut(&mut self.canvas_entry(id).commands).push(cmd);
    }

    fn reset_canvas(&mut self, id: &str) {
        self.canvas_entry(id).commands = std::sync::Arc::new(Vec::new());
    }

    fn record_draw_picture(&mut self, target_id: &str, owner_id: &str, x: f32, y: f32) {
        self.record_draw_op(
            target_id,
            crate::ir::draw_op::DrawOp::DrawSubtreePicture {
                owner_id: owner_id.to_string(),
                x,
                y,
            },
        );
    }

    fn record_canvas_runtime_effect(
        &mut self,
        id: &str,
        sksl: String,
        uniforms_bytes: Vec<u8>,
        children: Vec<crate::ir::draw_types::ScriptRuntimeEffectChild>,
        dst: crate::ir::draw_op::Rect4,
    ) {
        self.record_canvas_op(
            id,
            crate::script::canvas_op::CanvasOp::RuntimeEffect {
                sksl,
                uniforms_bytes,
                children,
                dst,
            },
        );
    }

    fn reset_for_frame(&mut self, current_frame: u32, fps: u32) {
        self.style.clear_frame();
        self.canvases.clear_frame();
        self.gl.clear_frame();
        self.children.clear_frame();
        self.current_frame = current_frame;
        self.frame_override = None;
        self.time_override_secs = None;
        self.fps = fps.max(1);
    }

    fn snapshot_mutations(&self) -> StyleMutations {
        StyleMutations {
            mutations: self.style.styles.clone(),
            canvas_mutations: self.canvases.canvases.clone(),
            child_overrides: self.children.map.clone(),
        }
    }

    fn read_style_value(&self, id: &str, property: &str) -> Option<serde_json::Value> {
        self.read_style_value(id, property)
    }

    fn write_style_value(&mut self, id: &str, property: &str, value: serde_json::Value) {
        self.write_style_value(id, property, value)
    }

    fn register_text_source(&mut self, id: &str, source: ScriptTextSource) {
        self.tree_text.text_sources.insert(id.to_string(), source);
    }
    fn clear_text_sources(&mut self) {
        self.tree_text.text_sources.clear();
    }
    fn get_text_source(&self, id: &str) -> Option<&ScriptTextSource> {
        self.tree_text.text_sources.get(id)
    }
    fn tree_overlay(&self) -> Option<&TreeOverlay> {
        Some(&self.tree_text.tree)
    }
    fn tree_overlay_mut(&mut self) -> Option<&mut TreeOverlay> {
        Some(&mut self.tree_text.tree)
    }
    fn set_text_styles(
        &mut self,
        styles: &std::sync::Arc<HashMap<String, crate::style::ComputedTextStyle>>,
    ) {
        self.tree_text.text_styles = styles.clone();
    }
    fn set_viewport(&mut self, width: f32, height: f32) {
        self.viewport = (width, height);
    }
    fn set_svg_filters(
        &mut self,
        defs: Option<std::sync::Arc<HashMap<String, (f32, f32)>>>,
    ) {
        self.style.svg_filters = defs;
    }
    fn text_style(&self, id: &str) -> Option<&crate::style::ComputedTextStyle> {
        self.tree_text.text_styles.get(id)
    }

    fn effective_text_style(&self, id: &str) -> crate::style::ComputedTextStyle {
        let mut style = self
            .tree_text
            .text_styles
            .get(id)
            .cloned()
            .unwrap_or_default();
        let sources: Vec<&str> = id
            .strip_suffix(":t")
            .map(|parent| vec![parent, id])
            .unwrap_or_else(|| vec![id]);
        for source in sources {
            let inherited = self.tree_text.text_styles.get(source);
            let read_f32 = |property: &str| {
                self.read_style_value(source, property)
                    .and_then(|v| v.as_f64())
                    .map(|v| v as f32)
            };
            if let Some(px) = read_f32("fontSize") {
                style.text_px = px;
            }
            if let Some(px) = read_f32("letterSpacing") {
                style.letter_spacing = px;
            }
            if let Some(scale) = read_f32("lineHeight") {
                style.line_height = Some(scale);
            }
            let mut own_generic = None;
            if let Some(serde_json::Value::String(family)) =
                self.read_style_value(source, "fontFamily")
                && !family.starts_with("var(")
            {
                style.font_family = Some(family.clone());
                let stack = font_stack_from_value(&serde_json::Value::String(family.clone()))
                    .unwrap_or_else(|| vec![family]);
                own_generic = crate::style::GenericFamily::from_stack(&stack);
                style.font_stack = stack;
            }
            if let Some(weight) = read_f32("fontWeight") {
                style.font_weight = crate::style::FontWeight(weight as u16);
            }
            if let Some(serde_json::Value::String(space)) =
                self.read_style_value(source, "whiteSpace")
            {
                style.no_wrap = space.eq_ignore_ascii_case("nowrap");
            }
            if let Some(inherited) = inherited {
                style.font_generic = inherited.font_generic;
                style.font_style = inherited.font_style;
                style.wrap_text = inherited.wrap_text;
                style.text_transform = inherited.text_transform;
                style.text_stroke = inherited.text_stroke;
            }
            if let Some(g) = own_generic {
                style.font_generic = Some(g);
            }
        }
        style
    }
    fn text_leaf_ranges(&mut self, id: &str) -> Vec<(Vec<String>, usize, usize)> {
        self.tree_text.tree.leaf_ranges(id)
    }
    fn current_frame(&self) -> u32 {
        self.current_frame
    }
    fn script_frame(&self) -> u32 {
        self.frame_override.unwrap_or(self.current_frame)
    }
    fn set_frame_override(&mut self, frame: Option<u32>) {
        self.frame_override = frame;
    }
    fn script_time_secs(&self) -> f64 {
        self.time_override_secs
            .unwrap_or_else(|| self.script_frame() as f64 / self.fps.max(1) as f64)
    }
    fn set_time_override_secs(&mut self, secs: Option<f64>) {
        self.time_override_secs = secs;
    }
}
