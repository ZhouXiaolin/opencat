use std::{hash::Hash, sync::Arc};

use crate::canvas::paint::BlendMode;
use crate::script::ScriptDriver;

/// 主题色令牌。Tailwind 类名解析退役后只保留语义色：具体颜色一律走
/// CSS 管线的 [`ColorToken::Custom`]（rgba 字面量），不再内嵌调色板表。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize)]
#[serde(rename_all = "camelCase", into = "ColorRgba")]
pub enum ColorToken {
    Primary,
    Transparent,
    Custom(u8, u8, u8, u8),
}

/// Wire-format RGBA color used when serializing [`ColorToken`] to JSON
/// (so JS/CanvasKit can consume it directly without enum-variant decoding).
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
            // 历史语义：primary 即 blue-500
            ColorToken::Primary => (0x2b, 0x7f, 0xff, 0xff),
            ColorToken::Transparent => (0, 0, 0, 0),
            ColorToken::Custom(r, g, b, a) => (r, g, b, a),
        }
    }
}

/// 脚本/桥接侧的颜色名解析：只认语义名，具体颜色请写 hex / rgb() / hsl()。
pub fn color_token_from_script_name(name: &str) -> Option<ColorToken> {
    match name {
        "primary" => Some(ColorToken::Primary),
        "transparent" => Some(ColorToken::Transparent),
        _ => None,
    }
}

/// Position mode - Tailwind: relative, absolute
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Default, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "camelCase")]
pub enum Position {
    #[default]
    Relative,
    Absolute,
}

/// Flex direction - Tailwind: flex-row, flex-col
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

/// Main axis alignment - Tailwind: justify-*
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

/// Cross axis alignment - Tailwind: items-*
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

/// CSS `mask-image` 的第一层渐变遮罩。只携带标准 CSS 可表达的线性渐变；
/// 其余 mask 形态按 CSS 错误恢复忽略。遮罩按元素边框盒求值，绘制期用
/// `DstIn` 把渐变 alpha 罩回该元素的合成子树。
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

/// CSS `vertical-align`：行内流里原子行内盒相对行盒的对齐。
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum VerticalAlign {
    #[default]
    Baseline,
    Top,
    Middle,
    Bottom,
    TextTop,
    TextBottom,
    /// `<length>`：基线上移的 px（负值下移）。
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

/// CSS `visibility`（继承属性）。`Inherit` 是脚本显式写回的 `inherit`
/// （gsap `autoAlpha` 可见时写的就是它），要压过样式表声明的 `hidden`。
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
    pub const LIGHT: Self = Self(300);
    pub const NORMAL: Self = Self(400);
    pub const MEDIUM: Self = Self(500);
    pub const SEMIBOLD: Self = Self(600);
    pub const BOLD: Self = Self(700);
}

/// CSS `font-style`. Only the two upright/slanted values the engine can satisfy
/// are modelled: `oblique` resolves to italic (CSS itself falls back that way
/// when no oblique face exists).
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Default, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "camelCase")]
pub enum FontStyle {
    #[default]
    Normal,
    Italic,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Default, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "camelCase")]
pub enum TextTransform {
    #[default]
    None,
    Uppercase,
}

/// CSS generic-family keyword at the tail of a font stack (`serif`, `sans-serif`,
/// `monospace`, `system-ui`, …). Browsers resolve a missing glyph through the
/// stack's generics with fontconfig's per-generic preference order; opencat
/// mirrors that by letting the shaper reorder its fallback list by this class.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum GenericFamily {
    Serif,
    SansSerif,
    Monospace,
}

impl GenericFamily {
    /// Parse one CSS generic-family keyword. `system-ui`/`ui-*` map onto the
    /// platform class Chrome resolves them to (system-ui → sans-serif on Linux).
    /// Returns `None` for anything else (unknown keywords are skipped by CSS too).
    pub fn parse_css(token: &str) -> Option<Self> {
        match token.trim().to_ascii_lowercase().as_str() {
            "serif" | "ui-serif" => Some(Self::Serif),
            "sans-serif" | "system-ui" | "ui-sans-serif" | "ui-rounded" => Some(Self::SansSerif),
            "monospace" | "ui-monospace" => Some(Self::Monospace),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BorderRadius {
    pub top_left: f32,
    pub top_right: f32,
    pub bottom_right: f32,
    pub bottom_left: f32,
}

impl BorderRadius {
    pub const fn uniform(r: f32) -> Self {
        Self {
            top_left: r,
            top_right: r,
            bottom_right: r,
            bottom_left: r,
        }
    }
}

impl std::hash::Hash for BorderRadius {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.top_left.to_bits().hash(state);
        self.top_right.to_bits().hash(state);
        self.bottom_right.to_bits().hash(state);
        self.bottom_left.to_bits().hash(state);
    }
}

/// Border stroke style - Tailwind: border-solid / border-dashed / border-dotted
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

/// CSS `stroke-dasharray` 的一段。SVG 允许任意长的间隔序列，但引擎只需要
/// 「实线段 + 空白段」这一个形状——`stroke-dasharray: 1200px,1400px` 是
/// DrawSVG 画「描边逐渐出现」的写法：实线段 = 已画出的长度，空白段 = 剩余
/// 长度。单值 `stroke-dasharray: 8` 按 CSS 语义复制成 `[8, 8]`。
#[derive(Debug, Clone, Copy, PartialEq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StrokeDash {
    pub dash: f32,
    pub gap: f32,
}

impl StrokeDash {
    /// 单值写法：CSS 把一段列表补齐成 `[v, v]`，绘制出来是等距虚线。
    pub fn from_len(v: f32) -> Self {
        Self { dash: v, gap: v }
    }

    /// 从 CSS / 脚本的 `[dash, gap?]` 列表构造。单值补齐成等距虚线。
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

/// CSS `background-clip`. `Text` is the one case the renderer acts on: the
/// element's background paints through the glyph outlines instead of behind
/// them (the `bg-clip-text` + `text-transparent` gradient-wordmark idiom).
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, Default, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "camelCase")]
pub enum BackgroundClip {
    #[default]
    BorderBox,
    Text,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BoxShadowStyle {
    TwoXs,
    Xs,
    Sm,
    Base,
    Md,
    Lg,
    Xl,
    TwoXl,
    ThreeXl,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DropShadowStyle {
    Xs,
    Sm,
    Base,
    Md,
    Lg,
    Xl,
    TwoXl,
    ThreeXl,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum InsetShadowStyle {
    TwoXs,
    Xs,
    Base,
    Sm,
    Md,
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
    pub fn from_style(style: BoxShadowStyle) -> Self {
        match style {
            BoxShadowStyle::TwoXs => Self::new(0.0, 1.0, 0.5 / 6.0, 0.0, 0.05),
            BoxShadowStyle::Xs => Self::new(0.0, 1.0, 2.0 / 6.0, 0.0, 0.05),
            BoxShadowStyle::Sm => Self::new(0.0, 1.0, 3.0 / 6.0, 0.0, 0.10),
            BoxShadowStyle::Base => Self::new(0.0, 1.0, 4.0 / 6.0, 0.0, 0.10),
            BoxShadowStyle::Md => Self::new(0.0, 4.0, 1.0, 0.0, 0.10),
            BoxShadowStyle::Lg => Self::new(0.0, 10.0, 15.0 / 6.0, 0.0, 0.10),
            BoxShadowStyle::Xl => Self::new(0.0, 20.0, 25.0 / 6.0, 0.0, 0.10),
            BoxShadowStyle::TwoXl => Self::new(0.0, 25.0, 50.0 / 6.0, 0.0, 0.18),
            BoxShadowStyle::ThreeXl => Self::new(0.0, 35.0, 60.0 / 6.0, 0.0, 0.22),
        }
    }

    pub const fn new(
        offset_x: f32,
        offset_y: f32,
        blur_sigma: f32,
        spread: f32,
        alpha: f32,
    ) -> Self {
        Self {
            offset_x,
            offset_y,
            blur_sigma,
            spread,
            color: shadow_color(alpha),
        }
    }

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
    pub fn from_style(style: InsetShadowStyle) -> Self {
        match style {
            InsetShadowStyle::TwoXs => Self::new(0.0, 1.0, 1.0 / 6.0, 0.0, 0.05),
            InsetShadowStyle::Xs => Self::new(0.0, 1.0, 2.0 / 6.0, 0.0, 0.08),
            InsetShadowStyle::Base => Self::new(0.0, 2.0, 4.0 / 6.0, 0.0, 0.10),
            InsetShadowStyle::Sm => Self::new(0.0, 2.0, 5.0 / 6.0, 0.0, 0.12),
            InsetShadowStyle::Md => Self::new(0.0, 3.0, 7.0 / 6.0, 1.0, 0.14),
        }
    }

    pub const fn new(
        offset_x: f32,
        offset_y: f32,
        blur_sigma: f32,
        spread: f32,
        alpha: f32,
    ) -> Self {
        Self {
            offset_x,
            offset_y,
            blur_sigma,
            spread,
            color: shadow_color(alpha),
        }
    }

    pub const fn with_color(mut self, color: ColorToken) -> Self {
        self.color = color;
        self
    }
}

impl DropShadow {
    pub fn from_style(style: DropShadowStyle) -> Self {
        match style {
            DropShadowStyle::Xs => Self::new(0.0, 1.0, 1.0 / 6.0, 0.05),
            DropShadowStyle::Sm => Self::new(0.0, 1.0, 2.0 / 6.0, 30.0 / 255.0),
            DropShadowStyle::Base => Self::new(0.0, 1.0, 2.0 / 6.0, 30.0 / 255.0),
            DropShadowStyle::Md => Self::new(0.0, 3.0, 4.0 / 6.0, 0.14),
            DropShadowStyle::Lg => Self::new(0.0, 6.0, 8.0 / 6.0, 0.16),
            DropShadowStyle::Xl => Self::new(0.0, 10.0, 14.0 / 6.0, 0.18),
            DropShadowStyle::TwoXl => Self::new(0.0, 16.0, 24.0 / 6.0, 0.20),
            DropShadowStyle::ThreeXl => Self::new(0.0, 24.0, 36.0 / 6.0, 0.22),
        }
    }

    pub const fn new(offset_x: f32, offset_y: f32, blur_sigma: f32, alpha: f32) -> Self {
        Self {
            offset_x,
            offset_y,
            blur_sigma,
            color: shadow_color(alpha),
        }
    }

    pub const fn with_color(mut self, color: ColorToken) -> Self {
        self.color = color;
        self
    }

    pub fn outsets(self) -> (f32, f32, f32, f32) {
        shadow_outsets(self.blur_sigma, self.offset_x, self.offset_y, 0.0)
    }
}

/// CSS `text-shadow` 阴影。与 `DropShadow` 结构一致（offset + blur + color，无 spread），
/// 但语义上是文本专属、支持多个并列（RGB-split / 多层辉光）。
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextShadow {
    pub offset_x: f32,
    pub offset_y: f32,
    /// 高斯模糊 σ（CSS blur-radius 经 /6 换算，与 box-shadow 一致）。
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

/// CSS `-webkit-text-stroke: <width> <color>`. Center-stroke drawn UNDER the
/// fill (webkit paint order), so the fill keeps its full coverage.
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

const fn shadow_color(alpha: f32) -> ColorToken {
    ColorToken::Custom(0, 0, 0, (alpha * 255.0) as u8)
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

/// 渐变停止点位置的单位。
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, Default, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "camelCase")]
pub enum StopUnit {
    /// 归一化比例，`pos` 位于 `0..1`（相对渐变线长度，或重复渐变的周期）。
    #[default]
    Fraction,
    /// CSS 像素（相对渐变线长度，或重复渐变的周期解析为比例）。
    Px,
}

#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GradientStop {
    /// Stop position. Interpretation depends on `unit`.
    #[serde(rename = "pos")]
    pub pos: f32,
    /// Unit for `pos` (fraction of the gradient line, or CSS px).
    #[serde(default, rename = "unit")]
    pub unit: StopUnit,
    #[serde(rename = "color")]
    pub color: ColorToken,
}

// `GradientStop.pos` 含 `f32`，无法 derive `Eq`/`Hash`，按 `to_bits` 手动实现。
impl Eq for GradientStop {}

impl std::hash::Hash for GradientStop {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.pos.to_bits().hash(state);
        self.unit.hash(state);
        self.color.hash(state);
    }
}

/// 径向渐变的形状。
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, Default, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "camelCase")]
pub enum RadialShape {
    Circle,
    /// CSS 默认形状为椭圆。
    #[default]
    Ellipse,
}

/// 径向渐变的 extent 关键字。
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

/// 径向渐变显式半径的长度（像素或相对盒子对应维度的百分比）。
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
    /// 按参考长度解析为像素值（`Percent` 使用 `reference`）。
    pub fn resolve(self, reference: f32) -> f32 {
        match self {
            GradientLength::Px { value } => value,
            GradientLength::Percent { value } => value / 100.0 * reference,
        }
    }
}

/// CSS 渐变函数解析结果：支持任意色标位置与 background-size（local matrix）。
///
/// `size` 为 `Some([w, h])` 时，渲染层把渐变定义在 `[0,0]..[w,h]` 的像素空间内，
/// 并用一个把单位正方形缩放到节点 rect 的 local matrix 让该瓦片铺满节点。
/// `repeat` 为真时使用 `TileMode::Repeat`，否则 `TileMode::Clamp`。
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum ArbitraryGradient {
    #[serde(rename = "linear")]
    LinearGradient {
        /// CSS 角度（deg）。若提供则优先于 `direction`。
        #[serde(rename = "angleDeg")]
        angle_deg: Option<f32>,
        /// 预设方向（`to right` 等）。仅当 `angle_deg` 为 `None` 时使用。
        direction: Option<GradientDirection>,
        #[serde(rename = "stops")]
        stops: Vec<GradientStop>,
        #[serde(rename = "size")]
        size: Option<[f32; 2]>,
        #[serde(rename = "repeat")]
        repeat: bool,
        /// `background-position`：图像左上角落在「盒减图像」剩余空间里的
        /// 比例（`0 0`→`[0,0]`，`100% 100%`→`[1,1]`）。带此字段的层不铺满
        /// 节点，绘制侧只画被定位出来的那一块矩形。
        #[serde(rename = "position", default, skip_serializing_if = "Option::is_none")]
        position: Option<[f32; 2]>,
        /// `background-position` 的像素形态（绝对值）。
        #[serde(
            rename = "positionPx",
            default,
            skip_serializing_if = "Option::is_none"
        )]
        position_px: Option<[f32; 2]>,
        /// `background-size` 的百分比形态（占盒宽高的比例），优先于 `size`。
        #[serde(rename = "sizePct", default, skip_serializing_if = "Option::is_none")]
        size_pct: Option<[f32; 2]>,
    },
    #[serde(rename = "radial")]
    RadialGradient {
        /// 单位正方形内圆心 `[x, y]`。
        #[serde(rename = "center")]
        center: [f32; 2],
        #[serde(rename = "stops")]
        stops: Vec<GradientStop>,
        #[serde(rename = "size")]
        size: Option<[f32; 2]>,
        #[serde(rename = "repeat")]
        repeat: bool,
        /// 形状（`circle` / `ellipse`）。
        #[serde(default, rename = "shape")]
        shape: RadialShape,
        /// 显式半径 `[rx, ry]`；`None` 时回退到 `extent` 关键字。
        #[serde(default, rename = "radii")]
        radii: Option<[GradientLength; 2]>,
        /// extent 关键字（无显式半径时生效）。
        #[serde(default, rename = "extent")]
        extent: RadialExtent,
    },
    /// SVG `feTurbulence`（fractalNoise）原语（`bg-[fe-turbulence(...)]`）。
    /// Chrome 光栅化该 SVG 滤镜用的就是 Skia 的 fractal-noise shader，
    /// 同参数可逐位复现原始渲染的颗粒场。
    #[serde(rename = "turbulence")]
    Turbulence {
        /// `baseFrequency`（单值，x/y 同频）。
        #[serde(rename = "baseFrequency")]
        base_frequency: f32,
        /// `numOctaves`。
        #[serde(rename = "numOctaves")]
        num_octaves: u32,
        /// `seed`。
        seed: u32,
        /// `background-size` 瓦片（px）。`Some` 时噪声先烘进瓦片再 Repeat
        /// 平铺（data-URL SVG 背景的平铺语义），`None` 时整个盒子铺一个
        /// 未拼接的噪声场。
        #[serde(rename = "size")]
        size: Option<[f32; 2]>,
    },
    /// CSS `conic-gradient`。色带从 `from` 角起顺时针绕中心一周。
    #[serde(rename = "conic")]
    ConicGradient {
        /// `from <angle>`（deg，0 = 12 点方向，顺时针）。`None` = 0。
        #[serde(rename = "angleDeg")]
        angle_deg: Option<f32>,
        /// `at <position>`（单位盒内比例）。`None` = 盒中心 `[0.5, 0.5]`。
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
            }
            ArbitraryGradient::RadialGradient {
                center,
                stops,
                size,
                repeat,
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
    /// 径向渐变。`center` 为单位正方形内的圆心坐标 `[0,1]`，
    /// 半径在渲染层取圆心到最远角的距离（`farthest-corner`）。
    RadialGradient {
        center: [f32; 2],
        stops: Vec<GradientStop>,
    },
    /// 从 CSS 任意值语法（`bg-[linear-gradient(...)]` 等）解析得到的渐变。
    /// 携带任意色标位置、background-size 与平铺模式。
    #[serde(rename = "arbitrary")]
    ArbitraryGradient {
        #[serde(rename = "gradient")]
        gradient: ArbitraryGradient,
    },
    /// `background-image: url(...)` 位图层。
    #[serde(rename = "image")]
    Image {
        #[serde(rename = "image")]
        image: BackgroundImage,
    },
}

/// 位图背景层（CSS Backgrounds 3）。尺寸/定位/平铺来自同元素的
/// `background-size/position/repeat` 长写：它们常与 `background-image` 分处
/// 不同规则，声明全部落地后由 `apply_background_size_to_layers` 统一回填。
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct BackgroundImage {
    /// 逻辑定位串（文档相对路径或 URL），与 `<img src>` 同口径。
    pub src: String,
    pub size: BackgroundImageSize,
    /// 每轴定位 `[比例, 像素]`：图像左上角 = 盒原点 + (盒 − 图) × 比例 + 像素。
    pub position: [[f32; 2]; 2],
    /// `[repeat-x, repeat-y]`。
    pub repeat: [bool; 2],
}

impl BackgroundImage {
    /// 与 `<img src>` 同规则：http(s) 走 URL 通道，其余是文档相对定位串。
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
    /// 每轴 `Some([比例, 像素])`（比例相对盒尺寸）；`None` 为 auto，按图像宽高比补。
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

impl BackgroundFill {
    /// 由 `from`/`via`/`to` 构造一个固定色标（0 / 0.5 / 1）的线性渐变。
    pub fn linear_from_via_to(
        direction: GradientDirection,
        from: ColorToken,
        via: Option<ColorToken>,
        to: ColorToken,
    ) -> Self {
        let stops = match via {
            Some(mid) => vec![
                GradientStop {
                    pos: 0.0,
                    unit: StopUnit::Fraction,
                    color: from,
                },
                GradientStop {
                    pos: 0.5,
                    unit: StopUnit::Fraction,
                    color: mid,
                },
                GradientStop {
                    pos: 1.0,
                    unit: StopUnit::Fraction,
                    color: to,
                },
            ],
            None => vec![
                GradientStop {
                    pos: 0.0,
                    unit: StopUnit::Fraction,
                    color: from,
                },
                GradientStop {
                    pos: 1.0,
                    unit: StopUnit::Fraction,
                    color: to,
                },
            ],
        };
        BackgroundFill::LinearGradient { direction, stops }
    }

    /// 由 `from`/`via`/`to` 构造一个固定色标（0 / 0.5 / 1）的径向渐变。
    pub fn radial_from_via_to(
        center: [f32; 2],
        from: ColorToken,
        via: Option<ColorToken>,
        to: ColorToken,
    ) -> Self {
        let stops = match via {
            Some(mid) => vec![
                GradientStop {
                    pos: 0.0,
                    unit: StopUnit::Fraction,
                    color: from,
                },
                GradientStop {
                    pos: 0.5,
                    unit: StopUnit::Fraction,
                    color: mid,
                },
                GradientStop {
                    pos: 1.0,
                    unit: StopUnit::Fraction,
                    color: to,
                },
            ],
            None => vec![
                GradientStop {
                    pos: 0.0,
                    unit: StopUnit::Fraction,
                    color: from,
                },
                GradientStop {
                    pos: 1.0,
                    unit: StopUnit::Fraction,
                    color: to,
                },
            ],
        };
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
    /// GSAP `rotationX`/`rotationY` with `transformPerspective`, folded into
    /// ONE variant: the CSS chain `perspective(P) rotateX(rx) rotateY(ry)`
    /// applied to a z=0 plane is a single projective (3×3, non-affine)
    /// transform, so the renderer can emit it as one `DrawOp::Concat`. `rx`/`ry`
    /// are last-write-wins fields — a later `rotationX` write replaces only `rx`.
    /// `perspective <= 0` means no perspective (orthographic projection, the
    /// historical behaviour for anything that never writes these properties).
    #[serde(rename = "rotate3")]
    Rotate3 {
        #[serde(rename = "rotationX")]
        rotation_x: f32,
        #[serde(rename = "rotationY")]
        rotation_y: f32,
        #[serde(rename = "perspective")]
        perspective: f32,
    },
    /// CSS `translateZ()` — moves the node off its parent's plane. Only
    /// meaningful inside a 3-D context (an ancestor with `perspective`); on its
    /// own it has no visible effect, exactly like the browser.
    #[serde(rename = "translateZ")]
    TranslateZ {
        #[serde(rename = "value")]
        value: f32,
    },
    /// CSS `translateX()`/`translate()` 的百分比分量。参考长度是元素自身的
    /// 边界盒（CSS `transform: translate(50%)` 语义），解析层没有盒子尺寸，
    /// display build 折算成 `TranslateX`/`TranslateY` 后才进渲染。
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
    /// CSS `rotateX()` — tips the node about its horizontal axis.
    #[serde(rename = "rotateX")]
    RotateXDeg {
        #[serde(rename = "value")]
        value: f32,
    },
    /// CSS `rotateY()` — turns the node about its vertical axis.
    #[serde(rename = "rotateY")]
    RotateYDeg {
        #[serde(rename = "value")]
        value: f32,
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
        }
    }
}

/// CSS `transform-origin` — the anchor point a node's transforms pivot around.
///
/// This is a **static** style property, not an animation channel: a script's
/// `scaleY(...)`/`scale(...)` reads it to know where to pin the node. Defaults to
/// the box centre (`50% 50%`), matching `apply_transform`'s historical behaviour.
crate::fp_struct! {
    @impl_hash [Apply]
    #[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct TransformOrigin {
        /// Horizontal anchor as a fraction of the box width (`0` = left, `1` = right).
        pub x: f32 => [Apply] bits,
        /// Vertical anchor as a fraction of the box height (`0` = top, `1` = bottom).
        pub y: f32 => [Apply] bits,
        /// Px offset added to the horizontal anchor (`transform-origin: 20px …`).
        #[serde(default)]
        pub x_px: f32 => [Apply] bits,
        /// Px offset added to the vertical anchor (`transform-origin: 50% -390px`).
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
    /// The anchor point in box-local px for a `width` × `height` box.
    pub fn point(&self, width: f32, height: f32) -> (f32, f32) {
        (width * self.x + self.x_px, height * self.y + self.y_px)
    }

    /// Build from per-axis `(fraction, px)` pairs.
    pub fn from_axes((x, x_px): (f32, f32), (y, y_px): (f32, f32)) -> Self {
        Self { x, y, x_px, y_px }
    }

    /// Parse a CSS `transform-origin` value. Accepts one or two components, each a
    /// percentage (`50%`), a keyword (`left`/`center`/`right`, `top`/`center`/`bottom`;
    /// `center` is ambiguous and only resolves positionally), or a length. The second
    /// component, if present, is the vertical anchor. Returns `None` when any token is
    /// unrecognized so the caller can keep default/previous values.
    pub fn parse(value: &str) -> Option<Self> {
        let tokens: Vec<&str> = value.split_whitespace().collect();
        match tokens.as_slice() {
            // A single component: a vertical keyword positions y (x centred),
            // anything else positions x (y centred). `center` centres both.
            [token] => match *token {
                "top" | "bottom" => Some(Self::from_axes((0.5, 0.0), parse_origin_axis(token)?)),
                _ => Some(Self::from_axes(parse_origin_axis(token)?, (0.5, 0.0))),
            },
            // Two components: CSS accepts either `[x] [y]` or `[y] [x]` keyword
            // order, so a leading `top`/`bottom` means the author wrote y-first.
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

/// Resolve a single transform-origin token into `(fraction, px)` along *either*
/// axis — `left`/`top` = 0, `right`/`bottom` = 1, a percentage is a fraction, a
/// px length an offset from the start edge.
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
                // A bare `0` is the box edge (the only unitless length).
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
    /// `drop-shadow(dx dy blur color)` — 参数不是单值，载体是
    /// [`CssFilterOp::shadow`]；`value` 恒为 0。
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

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CssFilterOp {
    pub kind: CssFilterKind,
    pub value: f32,
    /// `kind == DropShadow` 的参数。其它 kind 恒为 `None`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shadow: Option<DropShadow>,
}

impl CssFilterOp {
    pub fn new(kind: CssFilterKind, value: f32) -> Self {
        Self {
            kind,
            value: kind.clamp_value(value),
            shadow: None,
        }
    }

    pub fn new_drop_shadow(shadow: DropShadow) -> Self {
        Self {
            kind: CssFilterKind::DropShadow,
            value: 0.0,
            shadow: Some(shadow),
        }
    }

    pub fn is_identity(self) -> bool {
        match self.kind {
            CssFilterKind::Blur => self.value <= 0.0,
            // 全透明阴影不绘制（与浏览器一致）；参数为 0 也只剩原内容。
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

    pub fn merge_from(&mut self, other: &Self) {
        self.ops.extend(other.ops.iter().copied());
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
            .map(|op| match (op.kind, op.shadow) {
                // Chrome 的 computed 形式：颜色在前，第三长度是模糊半径（=2σ）。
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
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    pub fn parse_css_filter_string(value: &str) -> Self {
        let mut filter = Self::default();
        let mut rest = value.trim();
        while let Some(open) = rest.find('(') {
            let name = rest[..open].trim();
            let after_open = &rest[open + 1..];
            // 参数可嵌套颜色函数（`drop-shadow(0 2px 8px rgba(0,0,0,.6))`）：
            // 按括号深度找配对的 `)`。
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
            if let Some(kind) = CssFilterKind::from_property(name) {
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

impl std::hash::Hash for CssFilter {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.ops.hash(state);
    }
}

/// `drop-shadow(<dx> <dy> [blur] [color])` 参数串 → [`DropShadow`]。
/// 长度可为负（offset）或正（blur），颜色可出现在任意位置（CSS 规范）。
fn parse_drop_shadow_args(raw: &str) -> Option<DropShadow> {
    let mut lengths = Vec::new();
    let mut color = ColorToken::Custom(0, 0, 0, 255);
    // 颜色函数内部有空白（`rgba(0, 0, 0, 0.5)`）：只在括号外切词。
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
        // CSS `drop-shadow()` 的第三长度是模糊半径；Gaussian σ = radius/2
        //（与 box-shadow 同一条规则，CSS filter-effects-1 §drop-shadow）。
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

/// [`taffy::Style`] 的线程安全包装。
///
/// taffy 0.14 的 `CompactLength` 内部是 tagged pointer（`*const ()`），taffy
/// 自己没有为它实现 `Send`/`Sync`。该指针只在启用 `calc` feature 时才可能
/// 指向真实堆内存（calc 表达式节点）；opencat-core 关闭了 calc feature——
/// 无法构造出 calc 值，指针位恒为纯值编码——且 CSS 求值层保证布局腿不产生
/// calc 残值。因此跨线程共享是安全的。
pub struct CssLayout(pub taffy::Style, pub CssLayoutFp);
unsafe impl Send for CssLayout {}
unsafe impl Sync for CssLayout {}

/// 指纹 debug 串的跨帧值键备忘录。`cache` 由解析期源实例创建、resolve 期
/// 克隆共享（Arc）；槽存「上次哈希的值 + 串」。Debug 是值的纯函数：当前值
/// 与槽内值相等 ⇒ 串逐字节可复用，与值怎么来的（脚本补丁 / display 翻转 /
/// 行内整理 / var 重放）无关；不等则重算并覆盖。NaN 等自反不等值只会
/// miss，不会读到陈旧串。
#[derive(Clone, Default)]
pub struct CssLayoutFp {
    cache: Option<std::sync::Arc<std::sync::Mutex<Option<(taffy::Style, String)>>>>,
}

impl Clone for CssLayout {
    fn clone(&self) -> Self {
        Self(self.0.clone(), self.1.clone())
    }
}

impl CssLayout {
    /// 解析期构造：源实例，指纹串可跨帧缓存。
    pub fn sourced(style: taffy::Style) -> Self {
        Self(
            style,
            CssLayoutFp {
                cache: Some(std::sync::Arc::new(std::sync::Mutex::new(None))),
            },
        )
    }

    /// resolve 期逐帧新建的临时样式：无源可挂，缓存只增不享。
    pub fn ephemeral(style: taffy::Style) -> Self {
        Self(style, CssLayoutFp::default())
    }

    /// 把指纹 debug 串喂给 hasher，等价 `format!("{:?}", self.0)` 再
    /// `String::hash`（write(bytes) + write_u8(0xff)）；值键命中时免重算串。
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

/// Style context container - carries all possible style info for inheritance
#[derive(Debug, Clone, Default)]
pub struct NodeStyle {
    /// CSS 布局腿直通产物：标准 CSS 路径把 lightningcss 属性直接映射成
    /// taffy 样式（`css::to_taffy`），布局消费端优先用它，绕开下方
    /// tailwind 时代的特化形状。旧类名路径不产生此字段，仍是 `None`。
    pub css_layout: Option<CssLayout>,
    /// CSS `container-type`：本元素建立尺寸查询容器。
    pub container_type: Option<ContainerType>,
    /// 最近祖先尺寸查询容器的内容盒尺寸。CSS `cqw`/`cqh` 按它求值。
    pub query_container: Option<(f32, f32)>,

    // Positioning
    pub position: Option<Position>,
    pub inset_left: Option<LengthPercentageAuto>,
    pub inset_top: Option<LengthPercentageAuto>,
    pub inset_right: Option<LengthPercentageAuto>,
    pub inset_bottom: Option<LengthPercentageAuto>,

    // Size
    pub width: Option<f32>,
    /// 任意百分比宽度，对应 Tailwind 的 `w-[N%]`。
    pub width_percent: Option<f32>,
    /// 任意百分比高度，对应 Tailwind 的 `h-[N%]`。
    pub height_percent: Option<f32>,
    pub height: Option<f32>,
    pub max_width: Option<f32>,

    // Spacing
    pub padding_top: Option<f32>,
    pub padding_right: Option<f32>,
    pub padding_bottom: Option<f32>,
    pub padding_left: Option<f32>,
    pub margin_top: Option<LengthPercentageAuto>,
    pub margin_right: Option<LengthPercentageAuto>,
    pub margin_bottom: Option<LengthPercentageAuto>,
    pub margin_left: Option<LengthPercentageAuto>,

    // Layout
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

    // Visual
    pub opacity: Option<f32>,
    /// `None` = 未声明，取父元素的计算值。
    pub visibility: Option<Visibility>,
    /// CSS `mix-blend-mode` — per-node compositing blend mode. `None` means the
    /// default (`SrcOver`).
    pub blend_mode: Option<BlendMode>,
    /// CSS `background-blend-mode` — blend used between the element's own
    /// background layers. `None` means `normal` (`SrcOver`).
    pub background_blend_mode: Option<BlendMode>,
    pub isolate: bool,
    pub bg_color: Option<ColorToken>,
    pub bg_gradient_from: Option<ColorToken>,
    pub bg_gradient_via: Option<ColorToken>,
    pub bg_gradient_to: Option<ColorToken>,
    pub bg_gradient_direction: Option<GradientDirection>,
    /// `Some` 表示当前为径向渐变，值为单位正方形内的圆心 `[x, y]`。
    /// 与 `bg_gradient_direction` 互斥：解析时设置一方会清除另一方。
    pub bg_gradient_radial_center: Option<[f32; 2]>,
    /// 任意值语法（`bg-[linear-gradient(...)]` 等）解析得到的背景层。
    /// 多层时按声明顺序叠加（第一层在最底）。CSS 语义下 `bg_color` 与渐变层
    /// 共存：resolve 时 `bg_color` 作为 Solid 层沉到所有 image 层之下。
    pub background_layers: Vec<BackgroundFill>,
    /// 文档画布传播色（css-backgrounds 的 html/body 背景传播）：仅 HTML 根
    /// 节点在作者通道（id/class/inline）声明背景时由 DOM 构建期写入。语义是
    /// 画布底色，与根元素自身背景无关——resolve 时排在所有背景层之后
    /// （最远，最先画），作者半透明背景正确地叠在其上。
    pub bg_canvas_color: Option<ColorToken>,
    /// `bg-[length:Wpx_Hpx]`，绑定到最近添加的背景层（grid 等瓦片背景）。
    pub bg_size: Option<[f32; 2]>,
    /// `background-size` 的百分比声明（占盒宽高比例，0.5 = 50%）。解析期没有
    /// 盒子无法折 px，原样留存；`apply_background_size_to_layers` 回填进层的
    /// `size_pct`（渲染端优先于 px `size`）。
    pub bg_size_pct: Option<[f32; 2]>,
    /// 位图层的 `background-size/position/repeat` 长写（回填进 `Image` 层）。
    pub bg_image_size: Option<BackgroundImageSize>,
    pub bg_position: Option<[[f32; 2]; 2]>,
    pub bg_repeat: Option<[bool; 2]>,
    pub border_radius: Option<BorderRadius>,
    pub border_width: Option<f32>,
    pub border_top_width: Option<f32>,
    pub border_right_width: Option<f32>,
    pub border_bottom_width: Option<f32>,
    pub border_left_width: Option<f32>,
    pub border_color: Option<ColorToken>,
    /// 分边颜色（CSS `border-top-color` 等）。`None` 的边走 `border_color`。
    /// 语料的 spinner 写法是 `border: 3px solid transparent` 再加两条边
    /// 上色：单色模型会把整圈画成亮色，分边才画得出弧段。
    pub border_top_color: Option<ColorToken>,
    pub border_right_color: Option<ColorToken>,
    pub border_bottom_color: Option<ColorToken>,
    pub border_left_color: Option<ColorToken>,
    pub border_style: Option<BorderStyle>,
    pub css_filter: CssFilter,
    pub backdrop_blur_sigma: Option<f32>,
    /// CSS `backdrop-filter` 中非 blur 的算子（saturate/brightness/…）。
    /// blur 不放这里：两遍法需要 `backdrop_blur_sigma` 单独承载，放进来会被应用两次。
    pub backdrop_filter: CssFilter,
    /// CSS `mask-image`：本元素及其子树合成后按它裁剪 alpha。
    pub mask_image: Option<MaskImage>,
    pub object_fit: Option<ObjectFit>,
    pub object_position: Option<ObjectPosition>,
    pub display_list_item: bool,
    pub list_style_type: Option<ListStyleType>,
    pub marker_color: Option<ColorToken>,
    pub overflow_hidden: bool,
    /// `overflow-y: visible` 配裁剪的 `overflow-x`：只裁横向。
    pub overflow_y_visible: bool,
    /// 作者显式声明 `overflow: visible`（`svg.layer{overflow:visible}`）。
    /// 内联 svg 是视口，浏览器的 UA 样式给它 `overflow: hidden`，所以
    /// 「未声明」与「声明 visible」必须区分：只有显式 visible 才允许内容
    /// 溢出盒外（codex 的 `#typed` 层靠它露出 viewBox 外的字形）。
    pub overflow_visible: bool,
    pub clip_path: Option<ClipPath>,
    /// CSS `background-clip`. `Text` makes the element's background fill its
    /// glyphs (gradient text); the glyphs otherwise paint with `text_color`.
    pub background_clip: BackgroundClip,
    pub truncate: bool,
    pub transforms: Vec<Transform>,
    pub transforms_indep: Vec<Transform>,
    /// Static CSS `transform-origin` (the anchor for `transforms`). `None` = box centre.
    pub transform_origin: Option<TransformOrigin>,
    /// CSS `perspective` on this node: the distance a child's `translateZ` is
    /// projected from. `None` = no perspective (children stay orthographic).
    pub perspective: Option<f32>,
    /// CSS `transform-style`. `Some(true)` is `preserve-3d`: children share this
    /// node's 3-D space. The default (`flat`) still lets a child's own
    /// transforms project through an ancestor's `perspective` — only the
    /// *nesting* of a rotated child inside a rotated parent needs this flag.
    pub transform_style_preserve_3d: Option<bool>,
    /// CSS `backface-visibility: hidden`. The element is not painted when its
    /// own 3-D transform turns its front face away from the viewer.
    pub backface_visibility_hidden: Option<bool>,

    // SVG / Path (Tailwind align: fill-*, stroke-*)
    pub fill_color: Option<ColorToken>,
    /// `fill: none` —— 与「没声明 fill」不同：没声明时 SVG 的初始值是黑色，
    /// 声明 none 则不填充。MorphSVG 读 computed `fill` 决定 `fillSafe`
    /// （填充形状要考虑绕向，描边形状不用），所以两者不能合并。
    pub fill_none: bool,
    pub stroke_color: Option<ColorToken>,
    pub stroke_width: Option<f32>,
    pub stroke_dasharray: Option<StrokeDash>,
    pub stroke_dashoffset: Option<f32>,
    pub svg_path: Option<String>,

    // Text
    pub text_color: Option<ColorToken>,
    pub text_px: Option<f32>,
    /// Resolved `font-family` name for cosmic-text (from `<fonts>` + `font-[id]`).
    pub font_family: Option<String>,
    /// CSS `font-family` 的完整族栈（按声明顺序）。样式层只存名字，选面在
    /// 排版层做：第一个「库里有」的族胜出（浏览器行为）。`font_family`
    /// 是旧路径的单名入口，两者共存。
    pub font_stack: Vec<String>,
    /// Reference to `<font id="...">` before manifest resolution.
    pub font_face_id: Option<String>,
    /// Generic-family tail of the CSS font stack (`font-[mono4,monospace]`), or the
    /// `<font role>` class of the resolved face. Drives which system faces the shaper
    /// prefers when the primary face lacks a glyph — Chrome resolves the stack's
    /// generic tail per glyph (e.g. `'Spline Sans Mono',monospace` → DejaVu Sans Mono).
    pub font_generic: Option<GenericFamily>,
    /// Tailwind `font-sans` → document default face from `<fonts default="...">`.
    pub use_document_default_font: bool,
    pub font_weight: Option<FontWeight>,
    pub font_style: Option<FontStyle>,
    pub letter_spacing: Option<f32>,
    pub letter_spacing_em: Option<f32>,
    pub text_align: Option<TextAlign>,
    pub line_height: Option<f32>,
    pub line_height_px: Option<f32>,
    pub text_transform: Option<TextTransform>,
    pub line_through: bool,
    /// CSS `text-decoration-line: underline`（含 `text-decoration` 简写）。
    pub underline: bool,
    /// CSS `white-space: nowrap` (`whitespace-nowrap`). When `true`, this node's text
    /// never breaks lines even inside a definite-width container — it overflows.
    pub no_wrap: bool,
    /// CSS `white-space: normal` (`whitespace-normal`): opts a text node back into
    /// wrapping. The engine default keeps static title/label text on one line, so
    /// browser-parity wrapping is opt-in per text node.
    pub wrap_text: bool,

    // Shadow
    pub box_shadow: Vec<BoxShadow>,
    pub box_shadow_color: Option<ColorToken>,
    pub inset_shadow: Vec<InsetShadow>,
    pub inset_shadow_color: Option<ColorToken>,
    pub drop_shadow: Vec<DropShadow>,
    pub drop_shadow_color: Option<ColorToken>,

    // Text shadow（CSS text-shadow，文本专属，支持多个并列）
    pub text_shadows: Vec<TextShadow>,

    // CSS `-webkit-text-stroke`（描边画在 fill 之下）
    pub text_stroke: Option<TextStroke>,

    // Identity (for JS animation targeting and stable scene updates)
    pub id: String,

    // Node-local animation script scoped to this subtree.
    pub script_driver: Option<Arc<ScriptDriver>>,

    // HTML 前端可见窗（docs/html-align/DESIGN.md）：`[start, start+duration)`
    // 半开窗，窗外 resolve 期整子树退出布局与绘制。None = 无窗口语义。
    pub clip_start: Option<f64>,
    pub clip_duration: Option<f64>,
    /// 行内格式化容器（见 ComputedLayoutStyle::inline_flow）。
    pub inline_flow: bool,
    /// CSS `display` 外部类型为 inline（inline-block/inline-flex/inline-grid）。
    pub inline_level: bool,
    /// `display` 为原子行内（inline-block/inline-flex/inline-grid/inline-table）：
    /// 行内流里整体参与排行、不跨行断开。
    pub inline_atomic: bool,
    /// 声明了块级外部类型的 `display`（block/flex/grid 等）：行内标签
    /// （`span{display:block}`）据此退出行内流。
    pub display_block_level: bool,
    /// CSS `vertical-align`（行内流里原子盒的行内对齐）。
    pub vertical_align: Option<VerticalAlign>,
    /// 元素上生效的 SVG 绘制声明（fill/stroke 系，按层叠序拼成 `a:b;` 串）。
    /// 内联 `<svg>` 的 markup 不带页面 CSS，resolve 期注入根元素 style，
    /// 由 usvg 按继承下发给子图元。
    pub svg_paint_css: Option<String>,
    /// 行内流里的文本 run：边界空格是词间距；其余文本节点的脚本写入文本按
    /// 行首行尾裁掉可折叠空白（`textContent = 'Hello '` 的尾空格不参与对齐）。
    pub inline_run: bool,
    /// 自定义属性定义与 var() 依赖声明的重放现场（脚本按帧改写变量时
    /// resolve 期重算，见 [`crate::css::VarDeps`]）。
    pub var_deps: Option<Arc<crate::css::VarDeps>>,
}

crate::fp_struct! {
    #[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct ComputedTextStyle {
        pub color: ColorToken => [TextPaint, TextPaintDisplay],
        pub text_px: f32 => [TextLayout, TextPaint, TextPaintDisplay] bits,
        // 字体组四字段（2026-11-18 专项收口，原挂账前提证伪）：inspector
        // letterT 按帧 fontFamily 快换的 t 字形差，逐帧定位+偏移扫描+
        // 三态消融实证根因=字体资产环境差（ref=Chrome 系统 Georgia 衬线；
        // 引擎 fontdb 按确定性设计只装内嵌 Inter/JBM/Noto，族列表
        // "Fraunces, Georgia, serif" 全落空回 Inter 直角形）——非引擎
        // 缓存/时序缺陷：family 进 [TextPaintDisplay] 渲染逐位零变化
        // （切换即时生效，Skia 每帧按当前 style 光栅，无 stale）。四字段
        // 按 3b「查消费点定维」补进，维度与 font_weight/line_through 同构。
        pub font_family: Option<String> => [TextLayout, TextPaint, TextPaintDisplay],
        pub font_stack: Vec<String> => [TextLayout, TextPaint, TextPaintDisplay],
        pub font_generic: Option<GenericFamily> => [TextLayout, TextPaint, TextPaintDisplay],
        pub font_weight: FontWeight => [TextLayout, TextPaint, TextPaintDisplay],
        /// CSS `font-style`: picks the family's italic face when the manifest
        /// supplies one. Inherited like the other font properties.
        pub font_style: FontStyle => [TextLayout, TextPaint, TextPaintDisplay],
        pub letter_spacing: f32 => [TextLayout, TextPaint, TextPaintDisplay] bits,
        pub text_align: TextAlign => [TextPaint, TextPaintDisplay],
        pub line_height: Option<f32> => [TextLayout, TextPaint, TextPaintDisplay] opt_bits,
        pub line_height_px: Option<f32> => [TextLayout, TextPaint, TextPaintDisplay] opt_bits,
        pub text_transform: TextTransform => [TextLayout, TextPaint, TextPaintDisplay],
        pub wrap_text: bool => [TextLayout, TextPaint, TextPaintDisplay],
        /// Set by `whitespace-nowrap`: the text must lay out on a single line even when
        /// its container has a definite width (overflowing instead of wrapping).
        pub no_wrap: bool => [TextLayout],
        pub line_through: bool => [TextPaint, TextPaintDisplay],
        pub underline: bool => [TextPaint, TextPaintDisplay],
        // 描边是纯绘制属性（render/text.rs stroke_paint），与 line_through/
        // underline 同构。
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
        self.text_align.hash(state);
        self.line_height.map(f32::to_bits).hash(state);
        self.line_height_px.map(f32::to_bits).hash(state);
        self.text_transform.hash(state);
        self.wrap_text.hash(state);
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
            text_align: TextAlign::Left,
            line_height: None,
            line_height_px: None,
            text_transform: TextTransform::None,
            wrap_text: false,
            no_wrap: false,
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
        // CSS font-family 是继承属性；子节点没声明就整栈继承。
        font_stack: if style.font_stack.is_empty() {
            parent.font_stack.clone()
        } else {
            style.font_stack.clone()
        },
        // CSS font-family is inherited; so is the stack's generic class.
        font_generic: style.font_generic.or(parent.font_generic),
        font_weight: style.font_weight.unwrap_or(parent.font_weight),
        font_style: style.font_style.unwrap_or(parent.font_style),
        letter_spacing,
        text_align: style.text_align.unwrap_or(parent.text_align),
        line_height,
        line_height_px,
        text_transform: style.text_transform.unwrap_or(parent.text_transform),
        wrap_text: style.wrap_text || parent.wrap_text,
        // CSS `white-space` is inherited.
        no_wrap: style.no_wrap || parent.no_wrap,
        line_through: style.line_through,
        // underline 沿文本样式链传播（近似 CSS 装饰线穿透行内子盒）：
        // `<div class=u>text</div>` 的匿名 run（class=None、空 tag）拿不到
        // `.u` 规则，不继承就没线。`none` 显式重置因此不阻断，语料无比场景。
        underline: style.underline || parent.underline,
        text_stroke: style.text_stroke.or(parent.text_stroke),
    }
}

impl ComputedTextStyle {
    /// `None` is CSS `normal`/unset: sized from the shaped face's vertical
    /// metrics (hhea ascent+descent+lineGap), not a fixed multiplier.
    pub fn resolved_line_height_px(&self) -> Option<f32> {
        self.line_height_px
            .or_else(|| self.line_height.map(|m| self.text_px * m))
            .map(|v| v.max(1.0))
    }
}

macro_rules! impl_node_style_api {
    ($ty:ty) => {
        impl $ty {
            // === Positioning ===
            pub fn position(mut self, position: $crate::style::Position) -> Self {
                self.style.position = Some(position);
                self
            }

            pub fn absolute(self) -> Self {
                self.position($crate::style::Position::Absolute)
            }

            pub fn relative(self) -> Self {
                self.position($crate::style::Position::Relative)
            }

            pub fn left(mut self, value: f32) -> Self {
                self.style.inset_left = Some($crate::style::LengthPercentageAuto::length(value));
                self
            }

            pub fn top(mut self, value: f32) -> Self {
                self.style.inset_top = Some($crate::style::LengthPercentageAuto::length(value));
                self
            }

            pub fn right(mut self, value: f32) -> Self {
                self.style.inset_right = Some($crate::style::LengthPercentageAuto::length(value));
                self
            }

            pub fn bottom(mut self, value: f32) -> Self {
                self.style.inset_bottom = Some($crate::style::LengthPercentageAuto::length(value));
                self
            }

            pub fn inset(mut self, value: f32) -> Self {
                let value = $crate::style::LengthPercentageAuto::length(value);
                self.style.inset_left = Some(value);
                self.style.inset_top = Some(value);
                self.style.inset_right = Some(value);
                self.style.inset_bottom = Some(value);
                self
            }

            // === Size ===
            pub fn w(mut self, value: f32) -> Self {
                self.style.width = Some(value);
                self.style.width_percent = None;
                self
            }

            pub fn h(mut self, value: f32) -> Self {
                self.style.height = Some(value);
                self.style.height_percent = None;
                self
            }

            pub fn size(mut self, width: f32, height: f32) -> Self {
                self.style.width = Some(width);
                self.style.height = Some(height);
                self.style.width_percent = None;
                self.style.height_percent = None;
                self
            }

            // === Padding ===
            pub fn p(mut self, value: f32) -> Self {
                self.style.padding_top = Some(value);
                self.style.padding_right = Some(value);
                self.style.padding_bottom = Some(value);
                self.style.padding_left = Some(value);
                self
            }

            pub fn px(mut self, value: f32) -> Self {
                self.style.padding_left = Some(value);
                self.style.padding_right = Some(value);
                self
            }

            pub fn py(mut self, value: f32) -> Self {
                self.style.padding_top = Some(value);
                self.style.padding_bottom = Some(value);
                self
            }

            pub fn pt(mut self, value: f32) -> Self {
                self.style.padding_top = Some(value);
                self
            }

            pub fn pb(mut self, value: f32) -> Self {
                self.style.padding_bottom = Some(value);
                self
            }

            pub fn pl(mut self, value: f32) -> Self {
                self.style.padding_left = Some(value);
                self
            }

            pub fn pr(mut self, value: f32) -> Self {
                self.style.padding_right = Some(value);
                self
            }

            // === Margin ===
            pub fn m(mut self, value: f32) -> Self {
                self.style.margin_top = Some($crate::style::LengthPercentageAuto::Length(value));
                self.style.margin_right = Some($crate::style::LengthPercentageAuto::Length(value));
                self.style.margin_bottom = Some($crate::style::LengthPercentageAuto::Length(value));
                self.style.margin_left = Some($crate::style::LengthPercentageAuto::Length(value));
                self
            }

            pub fn mx(mut self, value: f32) -> Self {
                self.style.margin_left = Some($crate::style::LengthPercentageAuto::Length(value));
                self.style.margin_right = Some($crate::style::LengthPercentageAuto::Length(value));
                self
            }

            pub fn my(mut self, value: f32) -> Self {
                self.style.margin_top = Some($crate::style::LengthPercentageAuto::Length(value));
                self.style.margin_bottom = Some($crate::style::LengthPercentageAuto::Length(value));
                self
            }

            pub fn mt(mut self, value: f32) -> Self {
                self.style.margin_top = Some($crate::style::LengthPercentageAuto::Length(value));
                self
            }

            pub fn mb(mut self, value: f32) -> Self {
                self.style.margin_bottom = Some($crate::style::LengthPercentageAuto::Length(value));
                self
            }

            pub fn ml(mut self, value: f32) -> Self {
                self.style.margin_left = Some($crate::style::LengthPercentageAuto::Length(value));
                self
            }

            pub fn mr(mut self, value: f32) -> Self {
                self.style.margin_right = Some($crate::style::LengthPercentageAuto::Length(value));
                self
            }

            pub fn mx_auto(mut self) -> Self {
                self.style.margin_left = Some($crate::style::LengthPercentageAuto::Auto);
                self.style.margin_right = Some($crate::style::LengthPercentageAuto::Auto);
                self
            }

            pub fn my_auto(mut self) -> Self {
                self.style.margin_top = Some($crate::style::LengthPercentageAuto::Auto);
                self.style.margin_bottom = Some($crate::style::LengthPercentageAuto::Auto);
                self
            }

            pub fn m_auto(mut self) -> Self {
                self.style.margin_top = Some($crate::style::LengthPercentageAuto::Auto);
                self.style.margin_right = Some($crate::style::LengthPercentageAuto::Auto);
                self.style.margin_bottom = Some($crate::style::LengthPercentageAuto::Auto);
                self.style.margin_left = Some($crate::style::LengthPercentageAuto::Auto);
                self
            }

            pub fn ml_auto(mut self) -> Self {
                self.style.margin_left = Some($crate::style::LengthPercentageAuto::Auto);
                self
            }

            pub fn mr_auto(mut self) -> Self {
                self.style.margin_right = Some($crate::style::LengthPercentageAuto::Auto);
                self
            }

            pub fn mt_auto(mut self) -> Self {
                self.style.margin_top = Some($crate::style::LengthPercentageAuto::Auto);
                self
            }

            pub fn mb_auto(mut self) -> Self {
                self.style.margin_bottom = Some($crate::style::LengthPercentageAuto::Auto);
                self
            }

            // === Layout: Flex Direction ===
            pub fn flex_direction(mut self, direction: $crate::style::FlexDirection) -> Self {
                self.style.is_flex = true;
                self.style.flex_direction = Some(direction);
                self
            }

            pub fn flex_row(self) -> Self {
                self.flex_direction($crate::style::FlexDirection::Row)
            }

            pub fn flex_col(self) -> Self {
                self.flex_direction($crate::style::FlexDirection::Col)
            }

            pub fn flex_row_reverse(self) -> Self {
                self.flex_direction($crate::style::FlexDirection::RowReverse)
            }

            pub fn flex_col_reverse(self) -> Self {
                self.flex_direction($crate::style::FlexDirection::ColReverse)
            }

            pub fn flex(self) -> Self {
                self.flex_row()
            }

            pub fn grid(mut self) -> Self {
                self.style.is_grid = true;
                self
            }

            pub fn grid_cols(mut self, cols: u16) -> Self {
                self.style.is_grid = true;
                self.style.grid_template_columns = Some(cols);
                self
            }

            pub fn grid_rows(mut self, rows: u16) -> Self {
                self.style.is_grid = true;
                self.style.grid_template_rows = Some(rows);
                self
            }

            pub fn grid_auto_flow(mut self, flow: $crate::style::GridAutoFlow) -> Self {
                self.style.grid_auto_flow = Some(flow);
                self
            }

            pub fn col_start(mut self, line: i16) -> Self {
                self.style.col_start = Some($crate::style::GridPlacement::Line(line));
                self
            }

            pub fn col_end(mut self, line: i16) -> Self {
                self.style.col_end = Some($crate::style::GridPlacement::Line(line));
                self
            }

            pub fn row_start(mut self, line: i16) -> Self {
                self.style.row_start = Some($crate::style::GridPlacement::Line(line));
                self
            }

            pub fn row_end(mut self, line: i16) -> Self {
                self.style.row_end = Some($crate::style::GridPlacement::Line(line));
                self
            }

            pub fn max_w(mut self, value: f32) -> Self {
                self.style.max_width = Some(value);
                self
            }

            // === Layout: Justify Content (main axis) ===
            pub fn justify_content(
                mut self,
                justify_content: $crate::style::JustifyContent,
            ) -> Self {
                self.style.justify_content = Some(justify_content);
                self
            }

            pub fn justify_start(self) -> Self {
                self.justify_content($crate::style::JustifyContent::Start)
            }

            pub fn justify_center(self) -> Self {
                self.justify_content($crate::style::JustifyContent::Center)
            }

            pub fn justify_end(self) -> Self {
                self.justify_content($crate::style::JustifyContent::End)
            }

            pub fn justify_between(self) -> Self {
                self.justify_content($crate::style::JustifyContent::Between)
            }

            pub fn justify_around(self) -> Self {
                self.justify_content($crate::style::JustifyContent::Around)
            }

            pub fn justify_evenly(self) -> Self {
                self.justify_content($crate::style::JustifyContent::Evenly)
            }

            pub fn justify_stretch(self) -> Self {
                self.justify_content($crate::style::JustifyContent::Stretch)
            }

            pub fn align_content(mut self, align_content: $crate::style::JustifyContent) -> Self {
                self.style.align_content = Some(align_content);
                self
            }

            pub fn content_start(self) -> Self {
                self.align_content($crate::style::JustifyContent::Start)
            }

            pub fn content_center(self) -> Self {
                self.align_content($crate::style::JustifyContent::Center)
            }

            pub fn content_end(self) -> Self {
                self.align_content($crate::style::JustifyContent::End)
            }

            pub fn content_between(self) -> Self {
                self.align_content($crate::style::JustifyContent::Between)
            }

            pub fn content_around(self) -> Self {
                self.align_content($crate::style::JustifyContent::Around)
            }

            pub fn content_evenly(self) -> Self {
                self.align_content($crate::style::JustifyContent::Evenly)
            }

            pub fn content_stretch(self) -> Self {
                self.align_content($crate::style::JustifyContent::Stretch)
            }

            // === Layout: Align Items (cross axis) ===
            pub fn align_items(mut self, align_items: $crate::style::AlignItems) -> Self {
                self.style.align_items = Some(align_items);
                self
            }

            pub fn items_start(self) -> Self {
                self.align_items($crate::style::AlignItems::Start)
            }

            pub fn items_center(self) -> Self {
                self.align_items($crate::style::AlignItems::Center)
            }

            pub fn items_end(self) -> Self {
                self.align_items($crate::style::AlignItems::End)
            }

            pub fn items_baseline(self) -> Self {
                self.align_items($crate::style::AlignItems::Baseline)
            }

            pub fn items_stretch(self) -> Self {
                self.align_items($crate::style::AlignItems::Stretch)
            }

            pub fn align_self(mut self, align_self: $crate::style::AlignItems) -> Self {
                self.style.align_self = Some(align_self);
                self
            }

            pub fn self_start(self) -> Self {
                self.align_self($crate::style::AlignItems::Start)
            }

            pub fn self_center(self) -> Self {
                self.align_self($crate::style::AlignItems::Center)
            }

            pub fn self_end(self) -> Self {
                self.align_self($crate::style::AlignItems::End)
            }

            pub fn self_baseline(self) -> Self {
                self.align_self($crate::style::AlignItems::Baseline)
            }

            pub fn self_stretch(self) -> Self {
                self.align_self($crate::style::AlignItems::Stretch)
            }

            pub fn flex_wrap(mut self, flex_wrap: $crate::style::FlexWrap) -> Self {
                self.style.flex_wrap = Some(flex_wrap);
                self
            }

            pub fn wrap(self) -> Self {
                self.flex_wrap($crate::style::FlexWrap::Wrap)
            }

            pub fn wrap_reverse(self) -> Self {
                self.flex_wrap($crate::style::FlexWrap::WrapReverse)
            }

            pub fn nowrap(self) -> Self {
                self.flex_wrap($crate::style::FlexWrap::NoWrap)
            }

            // === Layout: Gap ===
            pub fn gap(mut self, gap: f32) -> Self {
                self.style.gap = Some(gap);
                self
            }

            pub fn flex_basis(mut self, basis: f32) -> Self {
                self.style.flex_basis = Some($crate::style::LengthPercentageAuto::length(basis));
                self
            }

            // === Layout: Flex Grow ===
            pub fn flex_grow(mut self, grow: f32) -> Self {
                self.style.flex_grow = Some(grow);
                self
            }

            pub fn flex_shrink(mut self, shrink: f32) -> Self {
                self.style.flex_shrink = Some(shrink);
                self
            }

            pub fn flex_1(self) -> Self {
                self.flex_grow(1.0)
            }

            // === Visual: Border Radius ===
            pub fn opacity(mut self, opacity: f32) -> Self {
                self.style.opacity = Some(opacity.clamp(0.0, 1.0));
                self
            }

            pub fn filter(mut self, value: impl AsRef<str>) -> Self {
                self.style.css_filter =
                    $crate::style::CssFilter::parse_css_filter_string(value.as_ref());
                self
            }

            pub fn filter_blur(mut self, value: f32) -> Self {
                self.style
                    .css_filter
                    .push($crate::style::CssFilterKind::Blur, value);
                self
            }

            pub fn filter_brightness(mut self, value: f32) -> Self {
                self.style
                    .css_filter
                    .push($crate::style::CssFilterKind::Brightness, value);
                self
            }

            pub fn filter_contrast(mut self, value: f32) -> Self {
                self.style
                    .css_filter
                    .push($crate::style::CssFilterKind::Contrast, value);
                self
            }

            pub fn filter_grayscale(mut self, value: f32) -> Self {
                self.style
                    .css_filter
                    .push($crate::style::CssFilterKind::Grayscale, value);
                self
            }

            pub fn filter_hue_rotate(mut self, degrees: f32) -> Self {
                self.style
                    .css_filter
                    .push($crate::style::CssFilterKind::HueRotate, degrees);
                self
            }

            pub fn filter_invert(mut self, value: f32) -> Self {
                self.style
                    .css_filter
                    .push($crate::style::CssFilterKind::Invert, value);
                self
            }

            pub fn filter_saturate(mut self, value: f32) -> Self {
                self.style
                    .css_filter
                    .push($crate::style::CssFilterKind::Saturate, value);
                self
            }

            pub fn filter_sepia(mut self, value: f32) -> Self {
                self.style
                    .css_filter
                    .push($crate::style::CssFilterKind::Sepia, value);
                self
            }

            pub fn object_fit(mut self, fit: $crate::style::ObjectFit) -> Self {
                self.style.object_fit = Some(fit);
                self
            }

            pub fn contain(self) -> Self {
                self.object_fit($crate::style::ObjectFit::Contain)
            }

            pub fn cover(self) -> Self {
                self.object_fit($crate::style::ObjectFit::Cover)
            }

            pub fn fill(self) -> Self {
                self.object_fit($crate::style::ObjectFit::Fill)
            }

            pub fn transform(mut self, transform: $crate::style::Transform) -> Self {
                self.style.transforms.push(transform);
                self
            }

            pub fn translate_x(self, value: f32) -> Self {
                self.transform($crate::style::Transform::TranslateX { value })
            }

            pub fn translate_y(self, value: f32) -> Self {
                self.transform($crate::style::Transform::TranslateY { value })
            }

            pub fn translate(self, x: f32, y: f32) -> Self {
                self.transform($crate::style::Transform::Translate { x, y })
            }

            pub fn scale(self, value: f32) -> Self {
                self.transform($crate::style::Transform::Scale { value })
            }

            pub fn scale_x(self, value: f32) -> Self {
                self.transform($crate::style::Transform::ScaleX { value })
            }

            pub fn scale_y(self, value: f32) -> Self {
                self.transform($crate::style::Transform::ScaleY { value })
            }

            pub fn rotate_deg(self, value: f32) -> Self {
                self.transform($crate::style::Transform::RotateDeg { value })
            }

            pub fn skew_x_deg(self, value: f32) -> Self {
                self.transform($crate::style::Transform::SkewXDeg { value })
            }

            pub fn skew_y_deg(self, value: f32) -> Self {
                self.transform($crate::style::Transform::SkewYDeg { value })
            }

            pub fn skew_deg(self, x_deg: f32, y_deg: f32) -> Self {
                self.transform($crate::style::Transform::SkewDeg { x: x_deg, y: y_deg })
            }

            pub fn rounded(mut self, radius: f32) -> Self {
                self.style.border_radius = Some($crate::style::BorderRadius::uniform(radius));
                self
            }

            pub fn rounded_none(self) -> Self {
                self.rounded(0.0)
            }

            pub fn rounded_sm(self) -> Self {
                self.rounded(4.0)
            }

            pub fn rounded_md(self) -> Self {
                self.rounded(8.0)
            }

            pub fn rounded_lg(self) -> Self {
                self.rounded(16.0)
            }

            pub fn rounded_xl(self) -> Self {
                self.rounded(24.0)
            }

            pub fn rounded_2xl(self) -> Self {
                self.rounded(32.0)
            }

            pub fn rounded_full(self) -> Self {
                self.rounded(9999.0)
            }

            // === Visual: Border ===
            pub fn border(mut self) -> Self {
                self.style.border_width = Some(1.0);
                self
            }

            pub fn border_w(mut self, width: f32) -> Self {
                self.style.border_width = Some(width);
                self
            }

            pub fn border_color(mut self, color: $crate::style::ColorToken) -> Self {
                self.style.border_color = Some(color);
                self
            }

            pub fn border_top_w(mut self, width: f32) -> Self {
                self.style.border_top_width = Some(width);
                self
            }

            pub fn border_right_w(mut self, width: f32) -> Self {
                self.style.border_right_width = Some(width);
                self
            }

            pub fn border_bottom_w(mut self, width: f32) -> Self {
                self.style.border_bottom_width = Some(width);
                self
            }

            pub fn border_left_w(mut self, width: f32) -> Self {
                self.style.border_left_width = Some(width);
                self
            }

            pub fn border_style(mut self, style: $crate::style::BorderStyle) -> Self {
                self.style.border_style = Some(style);
                self
            }

            pub fn stroke_width(mut self, width: f32) -> Self {
                self.style.stroke_width = Some(width.max(0.0));
                self
            }

            pub fn stroke_color(mut self, color: $crate::style::ColorToken) -> Self {
                self.style.stroke_color = Some(color);
                self
            }

            pub fn fill_color(mut self, color: $crate::style::ColorToken) -> Self {
                self.style.fill_color = Some(color);
                self
            }

            // === Visual: Background Colors ===
            pub fn bg(mut self, color: $crate::style::ColorToken) -> Self {
                self.style.bg_color = Some(color);
                self.style.bg_gradient_from = None;
                self.style.bg_gradient_via = None;
                self.style.bg_gradient_to = None;
                self.style.bg_gradient_direction = None;
                self.style.bg_gradient_radial_center = None;
                self
            }

            pub fn bg_primary(self) -> Self {
                self.bg($crate::style::ColorToken::Primary)
            }

            pub fn overflow_hidden(mut self) -> Self {
                self.style.overflow_hidden = true;
                self
            }

            // === Visual: Text Colors ===
            pub fn text_color(mut self, color: $crate::style::ColorToken) -> Self {
                self.style.text_color = Some(color);
                self
            }

            pub fn text_px(mut self, px: f32) -> Self {
                self.style.text_px = Some(px);
                self
            }

            pub fn text_primary(self) -> Self {
                self.text_color($crate::style::ColorToken::Primary)
            }

            // === Font Weight ===
            pub fn font_weight(mut self, weight: $crate::style::FontWeight) -> Self {
                self.style.font_weight = Some(weight);
                self
            }

            pub fn font_normal(self) -> Self {
                self.font_weight($crate::style::FontWeight::NORMAL)
            }

            pub fn font_light(self) -> Self {
                self.font_weight($crate::style::FontWeight::LIGHT)
            }

            pub fn font_medium(self) -> Self {
                self.font_weight($crate::style::FontWeight::MEDIUM)
            }

            pub fn font_semibold(self) -> Self {
                self.font_weight($crate::style::FontWeight::SEMIBOLD)
            }

            pub fn font_bold(self) -> Self {
                self.font_weight($crate::style::FontWeight::BOLD)
            }

            // === Font Style ===
            pub fn font_style(mut self, style: $crate::style::FontStyle) -> Self {
                self.style.font_style = Some(style);
                self
            }

            pub fn italic(self) -> Self {
                self.font_style($crate::style::FontStyle::Italic)
            }

            pub fn not_italic(self) -> Self {
                self.font_style($crate::style::FontStyle::Normal)
            }

            pub fn text_transform(mut self, transform: $crate::style::TextTransform) -> Self {
                self.style.text_transform = Some(transform);
                self
            }

            pub fn uppercase(self) -> Self {
                self.text_transform($crate::style::TextTransform::Uppercase)
            }

            // === Shadow ===
            pub fn shadow(mut self, style: $crate::style::BoxShadowStyle) -> Self {
                self.style
                    .box_shadow
                    .push($crate::style::BoxShadow::from_style(style));
                self
            }

            pub fn shadow_sm(self) -> Self {
                self.shadow($crate::style::BoxShadowStyle::Sm)
            }

            pub fn shadow_md(self) -> Self {
                self.shadow($crate::style::BoxShadowStyle::Md)
            }

            pub fn shadow_lg(self) -> Self {
                self.shadow($crate::style::BoxShadowStyle::Lg)
            }

            pub fn shadow_xl(self) -> Self {
                self.shadow($crate::style::BoxShadowStyle::Xl)
            }

            pub fn shadow_color(mut self, color: $crate::style::ColorToken) -> Self {
                self.style.box_shadow_color = Some(color);
                self
            }

            pub fn inset_shadow(mut self, style: $crate::style::InsetShadowStyle) -> Self {
                self.style
                    .inset_shadow
                    .push($crate::style::InsetShadow::from_style(style));
                self
            }

            pub fn inset_shadow_sm(self) -> Self {
                self.inset_shadow($crate::style::InsetShadowStyle::Sm)
            }

            pub fn inset_shadow_md(self) -> Self {
                self.inset_shadow($crate::style::InsetShadowStyle::Md)
            }

            pub fn inset_shadow_color(mut self, color: $crate::style::ColorToken) -> Self {
                self.style.inset_shadow_color = Some(color);
                self
            }

            pub fn drop_shadow(mut self, style: $crate::style::DropShadowStyle) -> Self {
                self.style
                    .drop_shadow
                    .push($crate::style::DropShadow::from_style(style));
                self
            }

            pub fn drop_shadow_sm(self) -> Self {
                self.drop_shadow($crate::style::DropShadowStyle::Sm)
            }

            pub fn drop_shadow_md(self) -> Self {
                self.drop_shadow($crate::style::DropShadowStyle::Md)
            }

            pub fn drop_shadow_lg(self) -> Self {
                self.drop_shadow($crate::style::DropShadowStyle::Lg)
            }

            pub fn drop_shadow_xl(self) -> Self {
                self.drop_shadow($crate::style::DropShadowStyle::Xl)
            }

            pub fn drop_shadow_color(mut self, color: $crate::style::ColorToken) -> Self {
                self.style.drop_shadow_color = Some(color);
                self
            }

            // === Letter Spacing ===
            pub fn letter_spacing(mut self, value: f32) -> Self {
                self.style.letter_spacing = Some(value);
                self
            }

            pub fn tracking_normal(self) -> Self {
                self.letter_spacing(0.0)
            }

            pub fn tracking_wide(self) -> Self {
                self.letter_spacing(0.5)
            }

            pub fn tracking_wider(self) -> Self {
                self.letter_spacing(1.0)
            }

            // === Text Alignment ===
            pub fn text_align(mut self, align: $crate::style::TextAlign) -> Self {
                self.style.text_align = Some(align);
                self
            }

            pub fn text_left(self) -> Self {
                self.text_align($crate::style::TextAlign::Left)
            }

            pub fn text_center(self) -> Self {
                self.text_align($crate::style::TextAlign::Center)
            }

            pub fn text_right(self) -> Self {
                self.text_align($crate::style::TextAlign::Right)
            }

            // === Line Height ===
            pub fn line_height(mut self, value: f32) -> Self {
                self.style.line_height = Some(value);
                self
            }

            pub fn leading(mut self, value: f32) -> Self {
                self.style.line_height = Some(value);
                self
            }

            // === Identity ===
            pub fn id(mut self, id: &str) -> Self {
                self.style.id = id.to_string();
                self
            }

            pub fn script_driver(mut self, driver: $crate::ScriptDriver) -> Self {
                self.style.script_driver = Some(std::sync::Arc::new(driver));
                self
            }

            pub fn script_source(self, source: &str) -> anyhow::Result<Self> {
                let driver = $crate::ScriptDriver::from_source(source)?;
                Ok(self.script_driver(driver))
            }
        }
    };
}

pub(crate) use impl_node_style_api;

/// Parse a color from a script-facing string (named color, hex, hsla, etc.)
/// into a `ColorToken`. Used by both engine and web script bridges.
pub fn color_token_from_script_string(name: &str) -> Option<ColorToken> {
    if let Some(c) = color_token_from_script_name(name) {
        return Some(c);
    }
    let hsla = crate::script::animate::parse_color(name)?;
    let (r, g, b) = crate::script::animate::hsl_to_rgb(hsla.h, hsla.s, hsla.l);
    let a = (hsla.a.clamp(0.0, 1.0) * 255.0).round() as u8;
    Some(ColorToken::Custom(r, g, b, a))
}
