use std::{hash::Hash, sync::Arc};

use crate::canvas::paint::BlendMode;
use crate::script::ScriptDriver;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize)]
#[serde(rename_all = "camelCase", into = "ColorRgba")]
pub enum ColorToken {
    Primary,
    Transparent,
    Custom(u8, u8, u8, u8),
}

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct ColorRgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl From<ColorToken> for ColorRgba {
    fn from(token: ColorToken) -> Self {
        let (r, g, b, a) = token.rgba();
        Self { r, g, b, a }
    }
}

impl<'de> serde::Deserialize<'de> for ColorToken {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        use serde::de;
        struct ColorTokenVisitor;
        impl<'de> de::Visitor<'de> for ColorTokenVisitor {
            type Value = ColorToken;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a color name string or RGBA object")
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<ColorToken, E> {
                color_token_from_script_name(v).ok_or_else(|| de::Error::unknown_variant(v, &[]))
            }
            fn visit_borrowed_str<E: de::Error>(self, v: &'de str) -> Result<ColorToken, E> {
                color_token_from_script_name(v).ok_or_else(|| de::Error::unknown_variant(v, &[]))
            }
            fn visit_map<A>(self, map: A) -> Result<ColorToken, A::Error>
            where
                A: de::MapAccess<'de>,
            {
                let rgba = <ColorRgba as serde::Deserialize>::deserialize(
                    de::value::MapAccessDeserializer::new(map),
                )?;
                Ok(ColorToken::Custom(rgba.r, rgba.g, rgba.b, rgba.a))
            }
        }
        deserializer.deserialize_any(ColorTokenVisitor)
    }
}

impl ColorToken {
    pub fn rgba(self) -> (u8, u8, u8, u8) {
        match self {
            ColorToken::Primary => (0x2b, 0x7f, 0xff, 0xff),
            ColorToken::Transparent => (0, 0, 0, 0),
            ColorToken::Custom(r, g, b, a) => (r, g, b, a),
        }
    }
}

pub fn color_token_from_script_name(name: &str) -> Option<ColorToken> {
    match name {
        "primary" => Some(ColorToken::Primary),
        "transparent" => Some(ColorToken::Transparent),
        _ => None,
    }
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Default, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "camelCase")]
pub enum Position {
    #[default]
    Relative,
    Absolute,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Default, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "camelCase")]
pub enum FlexDirection {
    #[default]
    Row,
    Col,
    RowReverse,
    ColReverse,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Default, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "camelCase")]
pub enum FlexWrap {
    #[default]
    NoWrap,
    Wrap,
    WrapReverse,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Default, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "camelCase")]
pub enum JustifyContent {
    #[default]
    Start,
    Center,
    End,
    Between,
    Around,
    Evenly,
    Stretch,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Default, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "camelCase")]
pub enum AlignItems {
    Start,
    Center,
    End,
    Baseline,
    #[default]
    Stretch,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LengthPercentage {
    Length(f32),
    Percent(f32),
}

impl LengthPercentage {
    pub const fn length(value: f32) -> Self {
        Self::Length(value)
    }

    pub const fn percent(value: f32) -> Self {
        Self::Percent(value)
    }
}

impl std::hash::Hash for LengthPercentage {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        match self {
            Self::Length(value) => {
                0_u8.hash(state);
                value.to_bits().hash(state);
            }
            Self::Percent(value) => {
                1_u8.hash(state);
                value.to_bits().hash(state);
            }
        }
    }
}

impl serde::Serialize for LengthPercentage {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(&format_length_percentage(*self))
    }
}

impl<'de> serde::Deserialize<'de> for LengthPercentage {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let raw = <String as serde::Deserialize>::deserialize(deserializer)?;
        parse_length_percentage_token(&raw)
            .ok_or_else(|| serde::de::Error::custom(format!("invalid length percentage `{raw}`")))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ClipPath {
    Inset(ClipInset),
}

#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipInset {
    pub top: LengthPercentage,
    pub right: LengthPercentage,
    pub bottom: LengthPercentage,
    pub left: LengthPercentage,
}

impl std::hash::Hash for ClipPath {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        match self {
            Self::Inset(inset) => {
                0_u8.hash(state);
                inset.hash(state);
            }
        }
    }
}

impl std::hash::Hash for ClipInset {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.top.hash(state);
        self.right.hash(state);
        self.bottom.hash(state);
        self.left.hash(state);
    }
}

impl ClipPath {
    pub fn parse_css(value: &str) -> Option<Self> {
        let value = value.trim();
        if value.eq_ignore_ascii_case("none") {
            return None;
        }
        let inner = value
            .strip_prefix("inset(")
            .and_then(|value| value.strip_suffix(')'))?;
        let before_round = inner.split_once(" round ").map_or(inner, |(head, _)| head);
        let parts = before_round
            .split_whitespace()
            .map(parse_length_percentage_token)
            .collect::<Option<Vec<_>>>()?;
        let [top, right, bottom, left] = expand_box_shorthand(&parts)?;
        Some(Self::Inset(ClipInset {
            top,
            right,
            bottom,
            left,
        }))
    }

    pub fn to_css_string(self) -> String {
        match self {
            Self::Inset(inset) => format!(
                "inset({} {} {} {})",
                format_length_percentage(inset.top),
                format_length_percentage(inset.right),
                format_length_percentage(inset.bottom),
                format_length_percentage(inset.left)
            ),
        }
    }
}

fn expand_box_shorthand(parts: &[LengthPercentage]) -> Option<[LengthPercentage; 4]> {
    match parts {
        [all] => Some([*all, *all, *all, *all]),
        [vertical, horizontal] => Some([*vertical, *horizontal, *vertical, *horizontal]),
        [top, horizontal, bottom] => Some([*top, *horizontal, *bottom, *horizontal]),
        [top, right, bottom, left] => Some([*top, *right, *bottom, *left]),
        _ => None,
    }
}

fn parse_length_percentage_token(raw: &str) -> Option<LengthPercentage> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    if let Some(percent) = raw.strip_suffix('%') {
        return percent
            .trim()
            .parse::<f32>()
            .ok()
            .map(|value| LengthPercentage::Percent(value / 100.0));
    }
    let px = raw.strip_suffix("px").unwrap_or(raw);
    px.trim().parse::<f32>().ok().map(LengthPercentage::Length)
}

fn format_length_percentage(value: LengthPercentage) -> String {
    match value {
        LengthPercentage::Length(value) => format_css_number_with_unit(value, "px"),
        LengthPercentage::Percent(value) => format_css_number_with_unit(value * 100.0, "%"),
    }
}

fn format_css_number_with_unit(value: f32, unit: &str) -> String {
    let number = if value.fract().abs() <= f32::EPSILON {
        format!("{}", value as i32)
    } else {
        format!("{value}")
    };
    format!("{number}{unit}")
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LengthPercentageAuto {
    Auto,
    Length(f32),
    Percent(f32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ContainerType {
    InlineSize,
    Size,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct MaskImage {
    pub fill: BackgroundFill,
}

impl Eq for MaskImage {}

impl std::hash::Hash for MaskImage {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.fill.hash(state);
    }
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, Default, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "camelCase")]
pub enum GridAutoFlow {
    #[default]
    Row,
    Column,
    RowDense,
    ColumnDense,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum GridAutoRows {
    Auto,
    Min,
    Max,
    Fr,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, Default, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "camelCase")]
pub enum GridPlacement {
    #[default]
    Auto,
    Line(i16),
    Span(u16),
}

impl std::hash::Hash for LengthPercentageAuto {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        std::mem::discriminant(self).hash(state);
        match self {
            LengthPercentageAuto::Auto => {}
            LengthPercentageAuto::Length(v) | LengthPercentageAuto::Percent(v) => {
                v.to_bits().hash(state);
            }
        }
    }
}

impl LengthPercentageAuto {
    pub const fn auto() -> Self {
        Self::Auto
    }

    pub const fn length(value: f32) -> Self {
        Self::Length(value)
    }

    pub const fn percent(value: f32) -> Self {
        Self::Percent(value)
    }
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Default, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "camelCase")]
pub enum TextAlign {
    #[default]
    Left,
    Center,
    Right,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Default, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "kebab-case")]
pub enum WordBreakMode {
    #[default]
    Normal,
    KeepAll,
    BreakAll,
    BreakWord,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum VerticalAlign {
    #[default]
    Baseline,
    Top,
    Middle,
    Bottom,
    TextTop,
    TextBottom,
    Shift(f32),
}

impl std::hash::Hash for VerticalAlign {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        std::mem::discriminant(self).hash(state);
        if let VerticalAlign::Shift(px) = self {
            px.to_bits().hash(state);
        }
    }
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Default, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "camelCase")]
pub enum ObjectFit {
    #[default]
    Contain,
    Cover,
    Fill,
    None,
    ScaleDown,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ObjectPosition(pub [[f32; 2]; 2]);

impl std::hash::Hash for ObjectPosition {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        for axis in &self.0 {
            for v in axis {
                v.to_bits().hash(state);
            }
        }
    }
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Default, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "camelCase")]
pub enum ListStyleType {
    #[default]
    Disc,
    Decimal,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Visibility {
    Visible,
    Hidden,
    Inherit,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Default, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(transparent)]
pub struct FontWeight(pub u16);

impl FontWeight {
    pub const NORMAL: Self = Self(400);
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Default, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "camelCase")]
pub enum FontStyle {
    #[default]
    Normal,
    Italic,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct OpenTypeFeature {
    pub tag: u32,
    pub value: u32,
}

impl OpenTypeFeature {
    pub const fn from_bytes(tag: &[u8; 4]) -> Self {
        Self {
            tag: ((tag[0] as u32) << 24)
                | ((tag[1] as u32) << 16)
                | ((tag[2] as u32) << 8)
                | (tag[3] as u32),
            value: 1,
        }
    }

    pub const fn to_bytes(&self) -> [u8; 4] {
        self.tag.to_be_bytes()
    }
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Default, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "camelCase")]
pub enum TextTransform {
    #[default]
    None,
    Uppercase,
    Lowercase,
    Capitalize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum GenericFamily {
    Serif,
    SansSerif,
    Monospace,
}

impl GenericFamily {
    pub fn parse_css(token: &str) -> Option<Self> {
        match token.trim().to_ascii_lowercase().as_str() {
            "serif" | "ui-serif" => Some(Self::Serif),
            "sans-serif" | "system-ui" | "ui-sans-serif" | "ui-rounded" => Some(Self::SansSerif),
            "monospace" | "ui-monospace" => Some(Self::Monospace),
            _ => None,
        }
    }

    pub fn from_stack(stack: &[String]) -> Option<Self> {
        stack.iter().rev().find_map(|name| Self::parse_css(name))
    }
}

pub const HF_GENERIC_PRIMARY_FAMILIES: [&str; 14] = [
    "sans-serif",
    "serif",
    "monospace",
    "cursive",
    "fantasy",
    "system-ui",
    "ui-sans-serif",
    "ui-serif",
    "ui-monospace",
    "emoji",
    "math",
    "fangsong",
    "-apple-system",
    "blinkmacsystemfont",
];

pub fn hf_generic_family_name(name: &str) -> bool {
    HF_GENERIC_PRIMARY_FAMILIES.contains(&name.trim().to_ascii_lowercase().as_str())
}

#[derive(Debug, Clone, Copy, PartialEq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BorderRadius {
    pub top_left: f32,
    pub top_right: f32,
    pub bottom_right: f32,
    pub bottom_left: f32,
    #[serde(default)]
    pub top_left_y: Option<f32>,
    #[serde(default)]
    pub top_right_y: Option<f32>,
    #[serde(default)]
    pub bottom_right_y: Option<f32>,
    #[serde(default)]
    pub bottom_left_y: Option<f32>,
}

impl BorderRadius {
    pub const fn uniform(r: f32) -> Self {
        Self {
            top_left: r,
            top_right: r,
            bottom_right: r,
            bottom_left: r,
            top_left_y: None,
            top_right_y: None,
            bottom_right_y: None,
            bottom_left_y: None,
        }
    }

    pub fn xys(&self) -> [(f32, f32); 4] {
        [
            (
                self.top_left,
                self.top_left_y.unwrap_or(self.top_left),
            ),
            (
                self.top_right,
                self.top_right_y.unwrap_or(self.top_right),
            ),
            (
                self.bottom_right,
                self.bottom_right_y.unwrap_or(self.bottom_right),
            ),
            (
                self.bottom_left,
                self.bottom_left_y.unwrap_or(self.bottom_left),
            ),
        ]
    }

    pub fn is_circular(&self) -> bool {
        self.xys().iter().all(|&(x, y)| x == y)
    }
}

impl std::hash::Hash for BorderRadius {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.top_left.to_bits().hash(state);
        self.top_right.to_bits().hash(state);
        self.bottom_right.to_bits().hash(state);
        self.bottom_left.to_bits().hash(state);
        self.top_left_y.map(f32::to_bits).hash(state);
        self.top_right_y.map(f32::to_bits).hash(state);
        self.bottom_right_y.map(f32::to_bits).hash(state);
        self.bottom_left_y.map(f32::to_bits).hash(state);
    }
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, Default, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "camelCase")]
pub enum BorderStyle {
    #[default]
    Solid,
    Dashed,
    Dotted,
}

#[derive(Debug, Clone, Copy, PartialEq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StrokeDash {
    pub dash: f32,
    pub gap: f32,
}

impl StrokeDash {
    pub fn from_len(v: f32) -> Self {
        Self { dash: v, gap: v }
    }

    pub fn from_pair(dash: f32, gap: Option<f32>) -> Self {
        Self {
            dash,
            gap: gap.unwrap_or(dash),
        }
    }
}

impl Eq for StrokeDash {}

impl std::hash::Hash for StrokeDash {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.dash.to_bits().hash(state);
        self.gap.to_bits().hash(state);
    }
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, Default, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "camelCase")]
pub enum BackgroundClip {
    #[default]
    BorderBox,
    Text,
}

#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoxShadow {
    pub offset_x: f32,
    pub offset_y: f32,
    pub blur_sigma: f32,
    pub spread: f32,
    pub color: ColorToken,
}

#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InsetShadow {
    pub offset_x: f32,
    pub offset_y: f32,
    pub blur_sigma: f32,
    pub spread: f32,
    pub color: ColorToken,
}

#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DropShadow {
    pub offset_x: f32,
    pub offset_y: f32,
    pub blur_sigma: f32,
    pub color: ColorToken,
}

impl std::hash::Hash for BoxShadow {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.offset_x.to_bits().hash(state);
        self.offset_y.to_bits().hash(state);
        self.blur_sigma.to_bits().hash(state);
        self.spread.to_bits().hash(state);
        self.color.hash(state);
    }
}

impl std::hash::Hash for InsetShadow {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.offset_x.to_bits().hash(state);
        self.offset_y.to_bits().hash(state);
        self.blur_sigma.to_bits().hash(state);
        self.spread.to_bits().hash(state);
        self.color.hash(state);
    }
}

impl std::hash::Hash for DropShadow {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.offset_x.to_bits().hash(state);
        self.offset_y.to_bits().hash(state);
        self.blur_sigma.to_bits().hash(state);
        self.color.hash(state);
    }
}

impl BoxShadow {
    pub const fn with_color(mut self, color: ColorToken) -> Self {
        self.color = color;
        self
    }

    pub fn outsets(self) -> (f32, f32, f32, f32) {
        shadow_outsets(
            self.blur_sigma,
            self.offset_x,
            self.offset_y,
            self.spread.max(0.0),
        )
    }
}

impl InsetShadow {
    pub const fn with_color(mut self, color: ColorToken) -> Self {
        self.color = color;
        self
    }
}

impl DropShadow {
    pub const fn with_color(mut self, color: ColorToken) -> Self {
        self.color = color;
        self
    }

    pub fn outsets(self) -> (f32, f32, f32, f32) {
        shadow_outsets(self.blur_sigma, self.offset_x, self.offset_y, 0.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextShadow {
    pub offset_x: f32,
    pub offset_y: f32,
    pub blur_sigma: f32,
    pub color: ColorToken,
}

impl Eq for TextShadow {}

impl std::hash::Hash for TextShadow {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.offset_x.to_bits().hash(state);
        self.offset_y.to_bits().hash(state);
        self.blur_sigma.to_bits().hash(state);
        self.color.hash(state);
    }
}

impl TextShadow {
    pub fn outsets(self) -> (f32, f32, f32, f32) {
        shadow_outsets(self.blur_sigma, self.offset_x, self.offset_y, 0.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextStroke {
    pub width: f32,
    pub color: ColorToken,
}

impl std::hash::Hash for TextStroke {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.width.to_bits().hash(state);
        self.color.hash(state);
    }
}

fn shadow_outsets(
    blur_sigma: f32,
    offset_x: f32,
    offset_y: f32,
    spread: f32,
) -> (f32, f32, f32, f32) {
    let extent = blur_sigma * 3.0;
    let left = (extent + spread - offset_x).max(0.0);
    let top = (extent + spread - offset_y).max(0.0);
    let right = (extent + spread + offset_x).max(0.0);
    let bottom = (extent + spread + offset_y).max(0.0);
    (left, top, right, bottom)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum GradientDirection {
    ToRight,
    ToLeft,
    ToBottom,
    ToTop,
    ToBottomRight,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, Default, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "camelCase")]
pub enum StopUnit {
    #[default]
    Fraction,
    Px,
}

#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GradientStop {
    #[serde(rename = "pos")]
    pub pos: f32,
    #[serde(default, rename = "unit")]
    pub unit: StopUnit,
    #[serde(rename = "color")]
    pub color: ColorToken,
}

impl Eq for GradientStop {}

impl std::hash::Hash for GradientStop {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.pos.to_bits().hash(state);
        self.unit.hash(state);
        self.color.hash(state);
    }
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, Default, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "camelCase")]
pub enum RadialShape {
    Circle,
    #[default]
    Ellipse,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, Default, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "camelCase")]
pub enum RadialExtent {
    ClosestSide,
    ClosestCorner,
    FarthestSide,
    #[default]
    FarthestCorner,
}

#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "unit", rename_all = "camelCase")]
pub enum GradientLength {
    #[serde(rename = "px")]
    Px {
        #[serde(rename = "value")]
        value: f32,
    },
    #[serde(rename = "percent")]
    Percent {
        #[serde(rename = "value")]
        value: f32,
    },
}

impl Eq for GradientLength {}

impl std::hash::Hash for GradientLength {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        std::mem::discriminant(self).hash(state);
        match self {
            GradientLength::Px { value } | GradientLength::Percent { value } => {
                value.to_bits().hash(state)
            }
        }
    }
}

impl GradientLength {
    pub fn resolve(self, reference: f32) -> f32 {
        match self {
            GradientLength::Px { value } => value,
            GradientLength::Percent { value } => value / 100.0 * reference,
        }
    }
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum ArbitraryGradient {
    #[serde(rename = "linear")]
    LinearGradient {
        #[serde(rename = "angleDeg")]
        angle_deg: Option<f32>,
        direction: Option<GradientDirection>,
        #[serde(rename = "stops")]
        stops: Vec<GradientStop>,
        #[serde(rename = "size")]
        size: Option<[f32; 2]>,
        #[serde(rename = "repeat")]
        repeat: bool,
        #[serde(rename = "position", default, skip_serializing_if = "Option::is_none")]
        position: Option<[f32; 2]>,
        #[serde(
            rename = "positionPx",
            default,
            skip_serializing_if = "Option::is_none"
        )]
        position_px: Option<[f32; 2]>,
        #[serde(rename = "sizePct", default, skip_serializing_if = "Option::is_none")]
        size_pct: Option<[f32; 2]>,
        #[serde(rename = "bgRepeat", default, skip_serializing_if = "Option::is_none")]
        bg_repeat: Option<[bool; 2]>,
    },
    #[serde(rename = "radial")]
    RadialGradient {
        #[serde(rename = "center")]
        center: [f32; 2],
        #[serde(rename = "stops")]
        stops: Vec<GradientStop>,
        #[serde(rename = "size")]
        size: Option<[f32; 2]>,
        #[serde(rename = "repeat")]
        repeat: bool,
        #[serde(rename = "sizePct", default, skip_serializing_if = "Option::is_none")]
        size_pct: Option<[f32; 2]>,
        #[serde(rename = "position", default, skip_serializing_if = "Option::is_none")]
        position: Option<[f32; 2]>,
        #[serde(rename = "positionPx", default, skip_serializing_if = "Option::is_none")]
        position_px: Option<[f32; 2]>,
        #[serde(rename = "bgRepeat", default, skip_serializing_if = "Option::is_none")]
        bg_repeat: Option<[bool; 2]>,
        #[serde(default, rename = "shape")]
        shape: RadialShape,
        #[serde(default, rename = "radii")]
        radii: Option<[GradientLength; 2]>,
        #[serde(default, rename = "extent")]
        extent: RadialExtent,
    },
    #[serde(rename = "turbulence")]
    Turbulence {
        #[serde(rename = "baseFrequency")]
        base_frequency: f32,
        #[serde(rename = "numOctaves")]
        num_octaves: u32,
        seed: u32,
        #[serde(rename = "size")]
        size: Option<[f32; 2]>,
    },
    #[serde(rename = "conic")]
    ConicGradient {
        #[serde(rename = "angleDeg")]
        angle_deg: Option<f32>,
        #[serde(rename = "center")]
        center: Option<[f32; 2]>,
        #[serde(rename = "stops")]
        stops: Vec<GradientStop>,
        #[serde(rename = "size")]
        size: Option<[f32; 2]>,
        #[serde(rename = "repeat")]
        repeat: bool,
    },
}

impl std::hash::Hash for ArbitraryGradient {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        std::mem::discriminant(self).hash(state);
        match self {
            ArbitraryGradient::LinearGradient {
                angle_deg,
                direction,
                stops,
                size,
                repeat,
                position,
                position_px,
                size_pct,
                bg_repeat,
            } => {
                if let Some(a) = angle_deg {
                    a.to_bits().hash(state);
                }
                direction.hash(state);
                for stop in stops {
                    stop.hash(state);
                }
                if let Some(s) = size {
                    s[0].to_bits().hash(state);
                    s[1].to_bits().hash(state);
                }
                repeat.hash(state);
                if let Some(p) = position {
                    p[0].to_bits().hash(state);
                    p[1].to_bits().hash(state);
                }
                if let Some(p) = position_px {
                    p[0].to_bits().hash(state);
                    p[1].to_bits().hash(state);
                }
                if let Some(s) = size_pct {
                    s[0].to_bits().hash(state);
                    s[1].to_bits().hash(state);
                }
                if let Some(r) = bg_repeat {
                    r[0].hash(state);
                    r[1].hash(state);
                }
            }
            ArbitraryGradient::RadialGradient {
                center,
                stops,
                size,
                repeat,
                size_pct,
                position,
                position_px,
                bg_repeat,
                shape,
                radii,
                extent,
            } => {
                center[0].to_bits().hash(state);
                center[1].to_bits().hash(state);
                for stop in stops {
                    stop.hash(state);
                }
                if let Some(s) = size {
                    s[0].to_bits().hash(state);
                    s[1].to_bits().hash(state);
                }
                repeat.hash(state);
                if let Some(s) = size_pct {
                    s[0].to_bits().hash(state);
                    s[1].to_bits().hash(state);
                }
                if let Some(p) = position {
                    p[0].to_bits().hash(state);
                    p[1].to_bits().hash(state);
                }
                if let Some(p) = position_px {
                    p[0].to_bits().hash(state);
                    p[1].to_bits().hash(state);
                }
                if let Some(r) = bg_repeat {
                    r[0].hash(state);
                    r[1].hash(state);
                }
                shape.hash(state);
                if let Some(r) = radii {
                    r[0].hash(state);
                    r[1].hash(state);
                }
                extent.hash(state);
            }
            ArbitraryGradient::Turbulence {
                base_frequency,
                num_octaves,
                seed,
                size,
            } => {
                base_frequency.to_bits().hash(state);
                num_octaves.hash(state);
                seed.hash(state);
                if let Some(s) = size {
                    s[0].to_bits().hash(state);
                    s[1].to_bits().hash(state);
                }
            }
            ArbitraryGradient::ConicGradient {
                angle_deg,
                center,
                stops,
                size,
                repeat,
            } => {
                if let Some(a) = angle_deg {
                    a.to_bits().hash(state);
                }
                if let Some(c) = center {
                    c[0].to_bits().hash(state);
                    c[1].to_bits().hash(state);
                }
                for stop in stops {
                    stop.hash(state);
                }
                if let Some(s) = size {
                    s[0].to_bits().hash(state);
                    s[1].to_bits().hash(state);
                }
                repeat.hash(state);
            }
        }
    }
}

impl ArbitraryGradient {
    pub fn stops(&self) -> &[GradientStop] {
        match self {
            ArbitraryGradient::LinearGradient { stops, .. }
            | ArbitraryGradient::RadialGradient { stops, .. }
            | ArbitraryGradient::ConicGradient { stops, .. } => stops,
            ArbitraryGradient::Turbulence { .. } => &[],
        }
    }

    pub fn repeat(&self) -> bool {
        match self {
            ArbitraryGradient::LinearGradient { repeat, .. }
            | ArbitraryGradient::RadialGradient { repeat, .. }
            | ArbitraryGradient::ConicGradient { repeat, .. } => *repeat,
            ArbitraryGradient::Turbulence { .. } => false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum BackgroundFill {
    #[serde(rename = "solid")]
    Solid {
        #[serde(rename = "color")]
        color: ColorToken,
    },
    LinearGradient {
        direction: GradientDirection,
        stops: Vec<GradientStop>,
    },
    RadialGradient {
        center: [f32; 2],
        stops: Vec<GradientStop>,
    },
    #[serde(rename = "arbitrary")]
    ArbitraryGradient {
        #[serde(rename = "gradient")]
        gradient: ArbitraryGradient,
    },
    #[serde(rename = "image")]
    Image {
        #[serde(rename = "image")]
        image: BackgroundImage,
    },
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct BackgroundImage {
    pub src: String,
    pub size: BackgroundImageSize,
    pub position: [[f32; 2]; 2],
    pub repeat: [bool; 2],
}

impl BackgroundImage {
    pub fn source(&self) -> crate::parse::primitives::ImageSource {
        use crate::parse::primitives::ImageSource;
        if self.src.starts_with("http://") || self.src.starts_with("https://") {
            ImageSource::Url(self.src.clone())
        } else {
            ImageSource::Path(self.src.clone())
        }
    }
}

impl Default for BackgroundImage {
    fn default() -> Self {
        Self {
            src: String::new(),
            size: BackgroundImageSize::Auto,
            position: [[0.0; 2]; 2],
            repeat: [true; 2],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub enum BackgroundImageSize {
    #[default]
    Auto,
    Cover,
    Contain,
    Explicit {
        width: Option<[f32; 2]>,
        height: Option<[f32; 2]>,
    },
}

impl std::hash::Hash for BackgroundImage {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.src.hash(state);
        std::mem::discriminant(&self.size).hash(state);
        if let BackgroundImageSize::Explicit { width, height } = self.size {
            for side in [width, height] {
                side.map(|[f, px]| (f.to_bits(), px.to_bits())).hash(state);
            }
        }
        for [f, px] in self.position {
            f.to_bits().hash(state);
            px.to_bits().hash(state);
        }
        self.repeat.hash(state);
    }
}

impl std::hash::Hash for BackgroundFill {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        std::mem::discriminant(self).hash(state);
        match self {
            BackgroundFill::Solid { color } => color.hash(state),
            BackgroundFill::LinearGradient { direction, stops } => {
                direction.hash(state);
                for stop in stops {
                    stop.hash(state);
                }
            }
            BackgroundFill::RadialGradient { center, stops } => {
                center[0].to_bits().hash(state);
                center[1].to_bits().hash(state);
                for stop in stops {
                    stop.hash(state);
                }
            }
            BackgroundFill::ArbitraryGradient { gradient } => gradient.hash(state),
            BackgroundFill::Image { image } => image.hash(state),
        }
    }
}

fn via_to_stops(from: ColorToken, via: Option<ColorToken>, to: ColorToken) -> Vec<GradientStop> {
    let mut stops = vec![GradientStop {
        pos: 0.0,
        unit: StopUnit::Fraction,
        color: from,
    }];
    if let Some(mid) = via {
        stops.push(GradientStop {
            pos: 0.5,
            unit: StopUnit::Fraction,
            color: mid,
        });
    }
    stops.push(GradientStop {
        pos: 1.0,
        unit: StopUnit::Fraction,
        color: to,
    });
    stops
}

impl BackgroundFill {
    pub fn linear_from_via_to(
        direction: GradientDirection,
        from: ColorToken,
        via: Option<ColorToken>,
        to: ColorToken,
    ) -> Self {
        let stops = via_to_stops(from, via, to);
        BackgroundFill::LinearGradient { direction, stops }
    }

    pub fn radial_from_via_to(
        center: [f32; 2],
        from: ColorToken,
        via: Option<ColorToken>,
        to: ColorToken,
    ) -> Self {
        let stops = via_to_stops(from, via, to);
        BackgroundFill::RadialGradient { center, stops }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Transform {
    #[serde(rename = "translateX")]
    TranslateX {
        #[serde(rename = "value")]
        value: f32,
    },
    #[serde(rename = "translateY")]
    TranslateY {
        #[serde(rename = "value")]
        value: f32,
    },
    #[serde(rename = "translate")]
    Translate {
        #[serde(rename = "x")]
        x: f32,
        #[serde(rename = "y")]
        y: f32,
    },
    #[serde(rename = "scale")]
    Scale {
        #[serde(rename = "value")]
        value: f32,
    },
    #[serde(rename = "scaleX")]
    ScaleX {
        #[serde(rename = "value")]
        value: f32,
    },
    #[serde(rename = "scaleY")]
    ScaleY {
        #[serde(rename = "value")]
        value: f32,
    },
    #[serde(rename = "rotate")]
    RotateDeg {
        #[serde(rename = "value")]
        value: f32,
    },
    #[serde(rename = "skewX")]
    SkewXDeg {
        #[serde(rename = "value")]
        value: f32,
    },
    #[serde(rename = "skewY")]
    SkewYDeg {
        #[serde(rename = "value")]
        value: f32,
    },
    #[serde(rename = "skew")]
    SkewDeg {
        #[serde(rename = "x")]
        x: f32,
        #[serde(rename = "y")]
        y: f32,
    },
    #[serde(rename = "rotate3")]
    Rotate3 {
        #[serde(rename = "rotationX")]
        rotation_x: f32,
        #[serde(rename = "rotationY")]
        rotation_y: f32,
        #[serde(rename = "perspective")]
        perspective: f32,
    },
    #[serde(rename = "translateZ")]
    TranslateZ {
        #[serde(rename = "value")]
        value: f32,
    },
    #[serde(rename = "translateXPercent")]
    TranslateXPercent {
        #[serde(rename = "value")]
        value: f32,
    },
    #[serde(rename = "translateYPercent")]
    TranslateYPercent {
        #[serde(rename = "value")]
        value: f32,
    },
    #[serde(rename = "rotateX")]
    RotateXDeg {
        #[serde(rename = "value")]
        value: f32,
    },
    #[serde(rename = "rotateY")]
    RotateYDeg {
        #[serde(rename = "value")]
        value: f32,
    },
    #[serde(rename = "matrix3d")]
    Matrix3d {
        #[serde(rename = "values")]
        values: [f32; 16],
    },
}

impl std::hash::Hash for Transform {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        match *self {
            Transform::TranslateX { value } => {
                0_u8.hash(state);
                value.to_bits().hash(state);
            }
            Transform::TranslateY { value } => {
                1_u8.hash(state);
                value.to_bits().hash(state);
            }
            Transform::Translate { x, y } => {
                2_u8.hash(state);
                x.to_bits().hash(state);
                y.to_bits().hash(state);
            }
            Transform::Scale { value } => {
                3_u8.hash(state);
                value.to_bits().hash(state);
            }
            Transform::ScaleX { value } => {
                4_u8.hash(state);
                value.to_bits().hash(state);
            }
            Transform::ScaleY { value } => {
                5_u8.hash(state);
                value.to_bits().hash(state);
            }
            Transform::RotateDeg { value } => {
                6_u8.hash(state);
                value.to_bits().hash(state);
            }
            Transform::SkewXDeg { value } => {
                7_u8.hash(state);
                value.to_bits().hash(state);
            }
            Transform::SkewYDeg { value } => {
                8_u8.hash(state);
                value.to_bits().hash(state);
            }
            Transform::SkewDeg { x, y } => {
                9_u8.hash(state);
                x.to_bits().hash(state);
                y.to_bits().hash(state);
            }
            Transform::Rotate3 {
                rotation_x,
                rotation_y,
                perspective,
            } => {
                10_u8.hash(state);
                rotation_x.to_bits().hash(state);
                rotation_y.to_bits().hash(state);
                perspective.to_bits().hash(state);
            }
            Transform::TranslateZ { value } => {
                11_u8.hash(state);
                value.to_bits().hash(state);
            }
            Transform::RotateXDeg { value } => {
                12_u8.hash(state);
                value.to_bits().hash(state);
            }
            Transform::RotateYDeg { value } => {
                11_u8.hash(state);
                value.to_bits().hash(state);
            }
            Transform::TranslateXPercent { value } => {
                12_u8.hash(state);
                value.to_bits().hash(state);
            }
            Transform::TranslateYPercent { value } => {
                13_u8.hash(state);
                value.to_bits().hash(state);
            }
            Transform::Matrix3d { values } => {
                14_u8.hash(state);
                for value in values {
                    value.to_bits().hash(state);
                }
            }
        }
    }
}

crate::fp_struct! {
    @impl_hash [Apply]
    #[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct TransformOrigin {
        pub x: f32 => [Apply] bits,
        pub y: f32 => [Apply] bits,
        #[serde(default)]
        pub x_px: f32 => [Apply] bits,
        #[serde(default)]
        pub y_px: f32 => [Apply] bits,
    }
}

impl Default for TransformOrigin {
    fn default() -> Self {
        Self {
            x: 0.5,
            y: 0.5,
            x_px: 0.0,
            y_px: 0.0,
        }
    }
}

impl TransformOrigin {
    pub fn point(&self, width: f32, height: f32) -> (f32, f32) {
        (width * self.x + self.x_px, height * self.y + self.y_px)
    }

    pub fn from_axes((x, x_px): (f32, f32), (y, y_px): (f32, f32)) -> Self {
        Self { x, y, x_px, y_px }
    }

    pub fn parse(value: &str) -> Option<Self> {
        let tokens: Vec<&str> = value.split_whitespace().collect();
        match tokens.as_slice() {
            [token] => match *token {
                "top" | "bottom" => Some(Self::from_axes((0.5, 0.0), parse_origin_axis(token)?)),
                _ => Some(Self::from_axes(parse_origin_axis(token)?, (0.5, 0.0))),
            },
            [a, b] => {
                let (h, v) = if matches!(*a, "top" | "bottom") {
                    (b, a)
                } else {
                    (a, b)
                };
                Some(Self::from_axes(
                    parse_origin_axis(h)?,
                    parse_origin_axis(v)?,
                ))
            }
            _ => None,
        }
    }
}

fn parse_origin_axis(token: &str) -> Option<(f32, f32)> {
    match token {
        "left" | "top" => Some((0.0, 0.0)),
        "right" | "bottom" => Some((1.0, 0.0)),
        "center" => Some((0.5, 0.0)),
        other => {
            if let Some(pct) = other.strip_suffix('%') {
                pct.trim().parse::<f32>().ok().map(|p| (p / 100.0, 0.0))
            } else if let Some(px) = other.strip_suffix("px") {
                px.trim().parse::<f32>().ok().map(|v| (0.0, v))
            } else if other.trim().parse::<f32>().ok() == Some(0.0) {
                Some((0.0, 0.0))
            } else {
                None
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CssFilterKind {
    Blur,
    Brightness,
    Contrast,
    Grayscale,
    HueRotate,
    Invert,
    Saturate,
    Sepia,
    DropShadow,
}

impl CssFilterKind {
    pub fn from_property(name: &str) -> Option<Self> {
        match name {
            "blur" | "blurSigma" => Some(Self::Blur),
            "brightness" => Some(Self::Brightness),
            "contrast" => Some(Self::Contrast),
            "grayscale" => Some(Self::Grayscale),
            "hue-rotate" | "hueRotate" => Some(Self::HueRotate),
            "invert" => Some(Self::Invert),
            "saturate" => Some(Self::Saturate),
            "sepia" => Some(Self::Sepia),
            "drop-shadow" | "dropShadow" => Some(Self::DropShadow),
            _ => None,
        }
    }

    pub fn css_name(self) -> &'static str {
        match self {
            Self::Blur => "blur",
            Self::Brightness => "brightness",
            Self::Contrast => "contrast",
            Self::Grayscale => "grayscale",
            Self::HueRotate => "hue-rotate",
            Self::Invert => "invert",
            Self::Saturate => "saturate",
            Self::Sepia => "sepia",
            Self::DropShadow => "drop-shadow",
        }
    }

    pub fn property_name(self) -> &'static str {
        match self {
            Self::Blur => "blur",
            Self::Brightness => "brightness",
            Self::Contrast => "contrast",
            Self::Grayscale => "grayscale",
            Self::HueRotate => "hueRotate",
            Self::Invert => "invert",
            Self::Saturate => "saturate",
            Self::Sepia => "sepia",
            Self::DropShadow => "dropShadow",
        }
    }

    fn identity_value(self) -> f32 {
        match self {
            Self::Brightness | Self::Contrast | Self::Saturate => 1.0,
            Self::Blur
            | Self::Grayscale
            | Self::HueRotate
            | Self::Invert
            | Self::Sepia
            | Self::DropShadow => 0.0,
        }
    }

    fn clamp_value(self, value: f32) -> f32 {
        match self {
            Self::Blur | Self::Brightness | Self::Contrast | Self::Saturate => value.max(0.0),
            Self::Grayscale | Self::Invert | Self::Sepia => value.clamp(0.0, 1.0),
            Self::HueRotate => value,
            Self::DropShadow => 0.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CssFilterOp {
    pub kind: CssFilterKind,
    pub value: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sy: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shadow: Option<DropShadow>,
}

impl CssFilterOp {
    pub fn new(kind: CssFilterKind, value: f32) -> Self {
        Self {
            kind,
            value: kind.clamp_value(value),
            sy: None,
            url_ref: None,
            shadow: None,
        }
    }

    pub fn new_drop_shadow(shadow: DropShadow) -> Self {
        Self {
            kind: CssFilterKind::DropShadow,
            value: 0.0,
            sy: None,
            url_ref: None,
            shadow: Some(shadow),
        }
    }

    pub fn new_blur_aniso(sx: f32, sy: f32) -> Self {
        Self {
            kind: CssFilterKind::Blur,
            value: sx.max(0.0),
            sy: Some(sy.max(0.0)),
            url_ref: None,
            shadow: None,
        }
    }

    pub fn is_identity(&self) -> bool {
        match self.kind {
            CssFilterKind::Blur => self.value <= 0.0 && self.sy.unwrap_or(self.value) <= 0.0,
            CssFilterKind::DropShadow => self.shadow.is_none_or(|s| {
                s.color.rgba().3 == 0
                    || (s.offset_x == 0.0 && s.offset_y == 0.0 && s.blur_sigma <= 0.0)
            }),
            _ => (self.value - self.kind.identity_value()).abs() <= f32::EPSILON,
        }
    }
}

impl std::hash::Hash for CssFilterOp {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.kind.hash(state);
        self.value.to_bits().hash(state);
        self.sy.map(f32::to_bits).hash(state);
        self.url_ref.hash(state);
        self.shadow.hash(state);
    }
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CssFilter {
    pub ops: Vec<CssFilterOp>,
}

impl CssFilter {
    pub fn is_identity(&self) -> bool {
        self.ops.iter().all(|op| op.is_identity())
    }

    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }

    pub fn push(&mut self, kind: CssFilterKind, value: f32) {
        self.ops.push(CssFilterOp::new(kind, value));
    }

    pub fn drop_shadow(&self) -> Option<DropShadow> {
        self.ops
            .iter()
            .rev()
            .find(|op| op.kind == CssFilterKind::DropShadow)
            .and_then(|op| op.shadow)
    }

    pub fn push_drop_shadow(&mut self, shadow: DropShadow) {
        self.ops.push(CssFilterOp::new_drop_shadow(shadow));
    }

    pub fn to_css_string(&self) -> String {
        self.ops
            .iter()
            .map(|op| {
                if let Some(id) = op.url_ref.as_deref() {
                    return format!("url(#{id})");
                }
                match (op.kind, op.shadow) {
                    (CssFilterKind::DropShadow, Some(s)) => {
                        let (r, g, b, a) = s.color.rgba();
                        format!(
                            "drop-shadow(rgba({r}, {g}, {b}, {}) {} {} {})",
                            a as f32 / 255.0,
                            px(s.offset_x),
                            px(s.offset_y),
                            px(s.blur_sigma * 2.0)
                        )
                    }
                    _ => format!(
                        "{}({})",
                        op.kind.css_name(),
                        format_css_filter_value(op.kind, op.value)
                    ),
                }
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    pub fn parse_css_filter_string(
        value: &str,
        svg_filters: Option<&std::collections::HashMap<String, (f32, f32)>>,
    ) -> Self {
        let mut filter = Self::default();
        let mut rest = value.trim();
        while let Some(open) = rest.find('(') {
            let name = rest[..open].trim();
            let after_open = &rest[open + 1..];
            let mut depth = 0usize;
            let Some(close) = after_open.find(|c| match c {
                '(' => {
                    depth += 1;
                    false
                }
                ')' if depth > 0 => {
                    depth -= 1;
                    false
                }
                c => c == ')',
            }) else {
                break;
            };
            let raw_value = after_open[..close].trim();
            if name.eq_ignore_ascii_case("url") {
                if let Some(op) = blur_op_from_filter_url(raw_value, svg_filters) {
                    filter.ops.push(op);
                }
            } else if let Some(kind) = CssFilterKind::from_property(name) {
                if kind == CssFilterKind::DropShadow {
                    if let Some(shadow) = parse_drop_shadow_args(raw_value) {
                        filter.push_drop_shadow(shadow);
                    }
                } else if let Some(parsed) = parse_css_filter_number(raw_value, kind) {
                    filter.push(kind, parsed);
                }
            }
            rest = after_open[close + 1..].trim_start();
        }
        filter
    }
}

pub fn blur_op_from_filter_url(
    url: &str,
    defs: Option<&std::collections::HashMap<String, (f32, f32)>>,
) -> Option<CssFilterOp> {
    let raw = url.trim().trim_matches(|c| c == '"' || c == '\'');
    let id = raw.strip_prefix('#')?;
    let (sx, sy) = defs.and_then(|d| d.get(id)).copied().unwrap_or((0.0, 0.0));
    let mut op = CssFilterOp::new_blur_aniso(sx, sy);
    op.url_ref = Some(id.to_string());
    Some(op)
}

impl std::hash::Hash for CssFilter {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.ops.hash(state);
    }
}

fn parse_drop_shadow_args(raw: &str) -> Option<DropShadow> {
    let mut lengths = Vec::new();
    let mut color = ColorToken::Custom(0, 0, 0, 255);
    let mut tokens = Vec::new();
    let (mut depth, mut start) = (0usize, None);
    for (i, c) in raw.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            c if c.is_whitespace() && depth == 0 => {
                tokens.extend(start.take().map(|s| &raw[s..i]));
                continue;
            }
            _ => {}
        }
        start.get_or_insert(i);
    }
    tokens.extend(start.map(|s| &raw[s..]));
    for token in tokens {
        let trimmed = token.trim_end_matches("px");
        if let Ok(v) = trimmed.parse::<f32>() {
            lengths.push(v);
            continue;
        }
        color = color_token_from_script_string(token)?;
    }
    let (offset_x, offset_y) = match lengths.as_slice() {
        [x, y, ..] => (*x, *y),
        _ => return None,
    };
    let blur_radius = lengths.get(2).copied().unwrap_or(0.0);
    Some(DropShadow {
        offset_x,
        offset_y,
        blur_sigma: blur_radius.max(0.0) / 2.0,
        color,
    })
}

fn px(v: f32) -> String {
    if v.fract().abs() <= f32::EPSILON {
        format!("{}px", v as i32)
    } else {
        format!("{v}px")
    }
}

fn parse_css_filter_number(raw: &str, kind: CssFilterKind) -> Option<f32> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    let value = if let Some(percent) = raw.strip_suffix('%') {
        percent.trim().parse::<f32>().ok()? / 100.0
    } else if kind == CssFilterKind::HueRotate {
        raw.strip_suffix("deg")
            .unwrap_or(raw)
            .trim()
            .parse::<f32>()
            .ok()?
    } else if kind == CssFilterKind::Blur {
        raw.strip_suffix("px")
            .unwrap_or(raw)
            .trim()
            .parse::<f32>()
            .ok()?
    } else {
        raw.parse::<f32>().ok()?
    };
    Some(kind.clamp_value(value))
}

fn format_css_filter_value(kind: CssFilterKind, value: f32) -> String {
    let unit = match kind {
        CssFilterKind::Blur => "px",
        CssFilterKind::HueRotate => "deg",
        _ => "",
    };
    let number = if value.fract().abs() <= f32::EPSILON {
        format!("{}", value as i32)
    } else {
        format!("{value}")
    };
    format!("{number}{unit}")
}

pub struct CssLayout(pub taffy::Style, pub CssLayoutFp);
unsafe impl Send for CssLayout {}
unsafe impl Sync for CssLayout {}

type FpCache = std::sync::Arc<std::sync::Mutex<Option<(taffy::Style, String)>>>;

#[derive(Clone, Default)]
pub struct CssLayoutFp {
    cache: Option<FpCache>,
}

impl Clone for CssLayout {
    fn clone(&self) -> Self {
        Self(self.0.clone(), self.1.clone())
    }
}

impl CssLayout {
    #[allow(clippy::arc_with_non_send_sync)]
    pub fn sourced(style: taffy::Style) -> Self {
        Self(
            style,
            CssLayoutFp {
                cache: Some(std::sync::Arc::new(std::sync::Mutex::new(None))),
            },
        )
    }

    pub fn ephemeral(style: taffy::Style) -> Self {
        Self(style, CssLayoutFp::default())
    }

    pub fn hash_debug_into<H: std::hash::Hasher>(&self, state: &mut H) {
        let Some(cache) = self.1.cache.as_ref() else {
            let s = format!("{:?}", self.0);
            state.write(s.as_bytes());
            state.write_u8(0xff);
            return;
        };
        let mut slot = cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let s = match slot.as_ref() {
            Some((value, s)) if *value == self.0 => s,
            _ => {
                *slot = Some((self.0.clone(), format!("{:?}", self.0)));
                &slot.as_ref().unwrap().1
            }
        };
        state.write(s.as_bytes());
        state.write_u8(0xff);
    }
}

impl std::fmt::Debug for CssLayout {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl Default for CssLayout {
    fn default() -> Self {
        Self::sourced(taffy::Style {
            display: taffy::prelude::Display::Block,
            box_sizing: taffy::style::BoxSizing::ContentBox,
            ..taffy::Style::default()
        })
    }
}

#[derive(Debug, Clone, Default)]
pub struct NodeStyle {
    pub css_layout: Option<CssLayout>,
    pub container_type: Option<ContainerType>,
    pub query_container: Option<(f32, f32)>,

    pub position: Option<Position>,
    pub inset_left: Option<LengthPercentageAuto>,
    pub inset_top: Option<LengthPercentageAuto>,
    pub inset_right: Option<LengthPercentageAuto>,
    pub inset_bottom: Option<LengthPercentageAuto>,

    pub width: Option<f32>,
    pub width_percent: Option<f32>,
    pub height_percent: Option<f32>,
    pub height: Option<f32>,
    pub max_width: Option<f32>,
    pub calc_width_px: Option<f32>,
    pub calc_height_px: Option<f32>,

    pub padding_top: Option<f32>,
    pub padding_right: Option<f32>,
    pub padding_bottom: Option<f32>,
    pub padding_left: Option<f32>,
    pub margin_top: Option<LengthPercentageAuto>,
    pub margin_right: Option<LengthPercentageAuto>,
    pub margin_bottom: Option<LengthPercentageAuto>,
    pub margin_left: Option<LengthPercentageAuto>,

    pub flex_direction: Option<FlexDirection>,
    pub justify_content: Option<JustifyContent>,
    pub align_items: Option<AlignItems>,
    pub is_flex: bool,
    pub is_grid: bool,
    pub grid_template_columns: Option<u16>,
    pub grid_template_rows: Option<u16>,
    pub grid_auto_flow: Option<GridAutoFlow>,
    pub grid_auto_rows: Option<GridAutoRows>,
    pub col_start: Option<GridPlacement>,
    pub col_end: Option<GridPlacement>,
    pub row_start: Option<GridPlacement>,
    pub row_end: Option<GridPlacement>,
    pub auto_size: bool,
    pub gap: Option<f32>,
    pub gap_x: Option<f32>,
    pub gap_y: Option<f32>,
    pub order: Option<i32>,
    pub aspect_ratio: Option<f32>,
    pub min_height: Option<LengthPercentageAuto>,
    pub min_width: Option<LengthPercentageAuto>,
    pub flex_wrap: Option<FlexWrap>,
    pub align_content: Option<JustifyContent>,
    pub align_self: Option<AlignItems>,
    pub justify_items: Option<AlignItems>,
    pub justify_self: Option<AlignItems>,
    pub flex_basis: Option<LengthPercentageAuto>,
    pub flex_grow: Option<f32>,
    pub flex_shrink: Option<f32>,
    pub z_index: Option<i32>,

    pub opacity: Option<f32>,
    pub visibility: Option<Visibility>,
    pub blend_mode: Option<BlendMode>,
    pub background_blend_mode: Option<Vec<BlendMode>>,
    pub isolate: bool,
    pub bg_color: Option<ColorToken>,
    pub bg_color_current: bool,
    pub bg_gradient_from: Option<ColorToken>,
    pub bg_gradient_via: Option<ColorToken>,
    pub bg_gradient_to: Option<ColorToken>,
    pub bg_gradient_direction: Option<GradientDirection>,
    pub bg_gradient_radial_center: Option<[f32; 2]>,
    pub background_layers: Vec<BackgroundFill>,
    pub bg_canvas_color: Option<ColorToken>,
    pub bg_size: Option<[f32; 2]>,
    pub bg_size_pct: Option<[f32; 2]>,
    pub bg_image_size: Option<BackgroundImageSize>,
    pub bg_position: Option<[[f32; 2]; 2]>,
    pub bg_repeat: Option<[bool; 2]>,
    pub bg_position_list: Vec<[[f32; 2]; 2]>,
    pub bg_repeat_list: Vec<[bool; 2]>,
    pub bg_size_list: Vec<BackgroundImageSize>,
    pub border_radius: Option<BorderRadius>,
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
    pub css_filter: CssFilter,
    pub backdrop_blur_sigma: Option<f32>,
    pub backdrop_filter: CssFilter,
    pub will_change_backdrop_root: bool,
    pub mask_image: Option<MaskImage>,
    pub object_fit: Option<ObjectFit>,
    pub object_position: Option<ObjectPosition>,
    pub display_list_item: bool,
    pub list_style_type: Option<ListStyleType>,
    pub marker_color: Option<ColorToken>,
    pub overflow_hidden: bool,
    pub overflow_y_visible: bool,
    pub overflow_visible: bool,
    pub clip_path: Option<ClipPath>,
    pub background_clip: BackgroundClip,
    pub truncate: bool,
    pub transforms: Vec<Transform>,
    pub transforms_indep: Vec<Transform>,
    pub transform_origin: Option<TransformOrigin>,
    pub perspective: Option<f32>,
    pub perspective_origin: Option<TransformOrigin>,
    pub transform_style_preserve_3d: Option<bool>,
    pub backface_visibility_hidden: Option<bool>,

    pub fill_color: Option<ColorToken>,
    pub fill_none: bool,
    pub stroke_color: Option<ColorToken>,
    pub stroke_width: Option<f32>,
    pub stroke_dasharray: Option<StrokeDash>,
    pub stroke_dashoffset: Option<f32>,
    pub svg_path: Option<String>,

    pub text_color: Option<ColorToken>,
    pub text_px: Option<f32>,
    pub font_family: Option<String>,
    pub font_stack: Vec<String>,
    pub font_face_id: Option<String>,
    pub font_generic: Option<GenericFamily>,
    pub use_document_default_font: bool,
    pub font_weight: Option<FontWeight>,
    pub font_style: Option<FontStyle>,
    pub letter_spacing: Option<f32>,
    pub letter_spacing_em: Option<f32>,
    pub overflow_wrap_break: Option<bool>,
    pub word_break: Option<WordBreakMode>,
    pub font_kerning: Option<bool>,
    pub font_variant_ligatures_none: Option<bool>,
    pub font_features: Option<Vec<OpenTypeFeature>>,
    pub text_align: Option<TextAlign>,
    pub line_height: Option<f32>,
    pub line_height_px: Option<f32>,
    pub text_transform: Option<TextTransform>,
    pub line_through: bool,
    pub underline: bool,
    pub no_wrap: bool,
    pub wrap_text: bool,

    pub box_shadow: Vec<BoxShadow>,
    pub box_shadow_color: Option<ColorToken>,
    pub inset_shadow: Vec<InsetShadow>,
    pub inset_shadow_color: Option<ColorToken>,
    pub drop_shadow: Vec<DropShadow>,
    pub drop_shadow_color: Option<ColorToken>,

    pub text_shadows: Vec<TextShadow>,

    pub text_stroke: Option<TextStroke>,

    pub id: String,

    pub script_driver: Option<Arc<ScriptDriver>>,

    pub clip_start: Option<f64>,
    pub clip_duration: Option<f64>,
    pub inline_flow: bool,
    pub inline_level: bool,
    pub inline_atomic: bool,
    pub display_block_level: bool,
    pub vertical_align: Option<VerticalAlign>,
    pub svg_paint_css: Option<String>,
    pub inline_run: bool,
    pub var_deps: Option<Arc<crate::css::VarDeps>>,
}

crate::fp_struct! {
    #[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct ComputedTextStyle {
        pub color: ColorToken => [TextPaint, TextPaintDisplay],
        pub text_px: f32 => [TextLayout, TextPaint, TextPaintDisplay] bits,
        pub font_family: Option<String> => [TextLayout, TextPaint, TextPaintDisplay],
        pub font_stack: Vec<String> => [TextLayout, TextPaint, TextPaintDisplay],
        pub font_generic: Option<GenericFamily> => [TextLayout, TextPaint, TextPaintDisplay],
        pub font_weight: FontWeight => [TextLayout, TextPaint, TextPaintDisplay],
        pub font_style: FontStyle => [TextLayout, TextPaint, TextPaintDisplay],
        pub letter_spacing: f32 => [TextLayout, TextPaint, TextPaintDisplay] bits,
        pub font_kerning: bool => [TextLayout, TextPaint, TextPaintDisplay],
        pub font_variant_ligatures_none: bool => [TextLayout, TextPaint, TextPaintDisplay],
        pub font_features: Vec<OpenTypeFeature> => [TextLayout, TextPaint, TextPaintDisplay],
        pub text_align: TextAlign => [TextPaint, TextPaintDisplay],
        pub line_height: Option<f32> => [TextLayout, TextPaint, TextPaintDisplay] opt_bits,
        pub line_height_px: Option<f32> => [TextLayout, TextPaint, TextPaintDisplay] opt_bits,
        pub text_transform: TextTransform => [TextLayout, TextPaint, TextPaintDisplay],
        pub wrap_text: bool => [TextLayout, TextPaint, TextPaintDisplay],
        pub no_wrap: bool => [TextLayout],
        pub overflow_wrap_break: bool => [TextLayout],
        pub word_break: WordBreakMode => [TextLayout],
        pub line_through: bool => [TextPaint, TextPaintDisplay],
        pub underline: bool => [TextPaint, TextPaintDisplay],
        pub text_stroke: Option<TextStroke> => [TextPaint, TextPaintDisplay],
    }
}

impl std::hash::Hash for ComputedTextStyle {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.color.hash(state);
        self.text_px.to_bits().hash(state);
        self.font_family.hash(state);
        self.font_stack.hash(state);
        self.font_generic.hash(state);
        self.font_weight.hash(state);
        self.font_style.hash(state);
        self.letter_spacing.to_bits().hash(state);
        self.font_kerning.hash(state);
        self.font_variant_ligatures_none.hash(state);
        self.font_features.hash(state);
        self.text_align.hash(state);
        self.line_height.map(f32::to_bits).hash(state);
        self.line_height_px.map(f32::to_bits).hash(state);
        self.text_transform.hash(state);
        self.wrap_text.hash(state);
        self.overflow_wrap_break.hash(state);
        self.word_break.hash(state);
        self.no_wrap.hash(state);
        self.line_through.hash(state);
        self.underline.hash(state);
        self.text_stroke.hash(state);
    }
}

impl Default for ComputedTextStyle {
    fn default() -> Self {
        Self {
            color: ColorToken::Custom(0, 0, 0, 255),
            text_px: 16.0,
            font_family: None,
            font_stack: Vec::new(),
            font_generic: None,
            font_weight: FontWeight::NORMAL,
            font_style: FontStyle::Normal,
            letter_spacing: 0.0,
            font_kerning: true,
            font_variant_ligatures_none: false,
            font_features: Vec::new(),
            text_align: TextAlign::Left,
            line_height: None,
            line_height_px: None,
            text_transform: TextTransform::None,
            wrap_text: false,
            no_wrap: false,
            overflow_wrap_break: false,
            word_break: WordBreakMode::Normal,
            line_through: false,
            underline: false,
            text_stroke: None,
        }
    }
}

pub fn resolve_text_style(parent: &ComputedTextStyle, style: &NodeStyle) -> ComputedTextStyle {
    let text_px = style.text_px.unwrap_or(parent.text_px);
    let letter_spacing = style
        .letter_spacing
        .or_else(|| style.letter_spacing_em.map(|em| em * text_px))
        .unwrap_or(parent.letter_spacing);
    let (line_height, line_height_px) = if let Some(px) = style.line_height_px {
        (parent.line_height, Some(px))
    } else if let Some(scale) = style.line_height {
        (Some(scale), None)
    } else {
        (parent.line_height, parent.line_height_px)
    };

    ComputedTextStyle {
        color: style.text_color.unwrap_or(parent.color),
        text_px,
        font_family: style
            .font_family
            .clone()
            .or_else(|| parent.font_family.clone()),
        font_stack: if style.font_stack.is_empty() {
            parent.font_stack.clone()
        } else {
            style.font_stack.clone()
        },
        font_generic: style.font_generic.or(parent.font_generic),
        font_weight: style.font_weight.unwrap_or(parent.font_weight),
        font_style: style.font_style.unwrap_or(parent.font_style),
        letter_spacing,
        font_kerning: style.font_kerning.unwrap_or(parent.font_kerning),
        font_variant_ligatures_none: style
            .font_variant_ligatures_none
            .unwrap_or(parent.font_variant_ligatures_none),
        font_features: style
            .font_features
            .clone()
            .unwrap_or_else(|| parent.font_features.clone()),
        text_align: style.text_align.unwrap_or(parent.text_align),
        line_height,
        line_height_px,
        text_transform: style.text_transform.unwrap_or(parent.text_transform),
        wrap_text: style.wrap_text || parent.wrap_text,
        no_wrap: style.no_wrap || parent.no_wrap,
        overflow_wrap_break: style
            .overflow_wrap_break
            .unwrap_or(parent.overflow_wrap_break),
        word_break: style.word_break.unwrap_or(parent.word_break),
        line_through: style.line_through,
        underline: style.underline || parent.underline,
        text_stroke: style.text_stroke.or(parent.text_stroke),
    }
}

impl ComputedTextStyle {
    pub fn resolved_line_height_px(&self) -> Option<f32> {
        self.line_height_px
            .or_else(|| self.line_height.map(|m| self.text_px * m))
            .map(|v| v.max(1.0))
    }
}

macro_rules! impl_node_style_api {
    ($ty:ty) => {
        impl $ty {
            pub fn id(mut self, id: &str) -> Self {
                self.style.id = id.to_string();
                self
            }
        }
    };
}

pub(crate) use impl_node_style_api;

pub fn color_token_from_script_string(name: &str) -> Option<ColorToken> {
    if let Some(c) = color_token_from_script_name(name) {
        return Some(c);
    }
    let hsla = crate::script::animate::parse_color(name)?;
    let (r, g, b) = crate::script::animate::hsl_to_rgb(hsla.h, hsla.s, hsla.l);
    let a = (hsla.a.clamp(0.0, 1.0) * 255.0).round() as u8;
    Some(ColorToken::Custom(r, g, b, a))
}
