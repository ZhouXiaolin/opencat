use crate::{
    ir::asset_id::AssetId,
    media::VideoFrameTiming,
    parse::transition::TransitionKind,
    script::TextUnitOverrideBatch,
    style::{
        BackgroundFill, BorderRadius, BorderStyle, BoxShadow, ColorToken, ComputedTextStyle,
        DropShadow, InsetShadow, ObjectFit, TextShadow,
    },
};

use crate::canvas::paint::BlendMode;

#[derive(Clone, Copy, Debug)]
pub struct DisplayRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Clone, Debug)]
pub struct DisplayClip {
    pub bounds: DisplayRect,
    pub border_radius: BorderRadius,
}

#[derive(Clone, Debug)]
pub struct DisplayTransform {
    pub translation_x: f32,
    pub translation_y: f32,
    pub bounds: DisplayRect,
    pub transforms: Vec<crate::style::Transform>,
    pub origin: crate::style::TransformOrigin,
    pub local_m4: Option<crate::geom::Mat4>,
    pub perspective: Option<f32>,
    pub perspective_origin: crate::style::TransformOrigin,
    pub preserve_3d: bool,
    pub backface_hidden: bool,
    pub rotation_m4: Option<crate::geom::Mat4>,
}

#[derive(Clone, Debug)]
pub enum DisplayItem {
    Rect(RectDisplayItem),
    Timeline(TimelineDisplayItem),
    Text(TextDisplayItem),
    Bitmap(BitmapDisplayItem),
    Lottie(LottieDisplayItem),
    DrawScript(DrawScriptDisplayItem),
    SvgPath(SvgPathDisplayItem),
    Svg(SvgDisplayItem),
}

#[derive(Clone, Debug)]
pub struct RectDisplayItem {
    pub bounds: DisplayRect,
    pub paint: RectPaintStyle,
}

#[derive(Clone, Debug)]
pub struct TextDisplayItem {
    pub bounds: DisplayRect,
    pub text: String,
    pub style: ComputedTextStyle,
    pub text_fill: Option<Vec<crate::style::BackgroundFill>>,
    pub text_fill_box: Option<DisplayRect>,
    pub background: Vec<crate::style::BackgroundFill>,
    pub background_border_radius: crate::style::BorderRadius,
    pub background_blend_mode: Vec<BlendMode>,
    pub allow_wrap: bool,
    pub truncate: bool,
    pub wrap_width: f32,
    pub fragments: Option<std::sync::Arc<[crate::layout::tree::TextFragment]>>,
    pub drop_shadow: Vec<DropShadow>,
    pub text_shadows: Vec<TextShadow>,
    pub text_unit_overrides: Option<TextUnitOverrideBatch>,
    pub visual_expand_x: f32,
    pub visual_expand_y: f32,
    pub pad_left: f32,
    pub pad_top: f32,
    pub pad_right: f32,
    pub pad_bottom: f32,
    pub inline_bg: bool,
    pub border_ring: Option<TextBorderRing>,
}

#[derive(Clone, Debug)]
pub struct TextBorderRing {
    pub widths: [f32; 4],
    pub colors: [Option<crate::style::ColorToken>; 4],
    pub style: Option<crate::style::BorderStyle>,
    pub radius: crate::style::BorderRadius,
}

#[derive(Clone, Debug)]
pub struct TimelineDisplayItem {
    pub bounds: DisplayRect,
    pub paint: RectPaintStyle,
    pub transition: Option<TimelineTransitionDisplay>,
}

#[derive(Clone, Debug)]
pub struct TimelineTransitionDisplay {
    pub progress: f32,
    pub kind: TransitionKind,
}

#[derive(Clone, Debug)]
pub struct LottieDisplayItem {
    pub bounds: DisplayRect,
    pub bundle_id: AssetId,
    pub width: u32,
    pub height: u32,
    pub fps: f32,
    pub in_frame: f32,
    pub out_frame: f32,
    pub timing: VideoFrameTiming,
    pub paint_epoch: u64,
    pub object_fit: ObjectFit,
    pub paint: BitmapPaintStyle,
}

#[derive(Clone, Debug)]
pub struct BitmapDisplayItem {
    pub bounds: DisplayRect,
    pub asset_id: AssetId,
    pub width: u32,
    pub height: u32,
    pub video_timing: Option<VideoFrameTiming>,
    pub paint_epoch: u64,
    pub object_fit: ObjectFit,
    pub object_position: Option<crate::style::ObjectPosition>,
    pub paint: BitmapPaintStyle,
}

#[derive(Clone, Debug)]
pub struct DrawScriptDisplayItem {
    pub bounds: DisplayRect,
    pub commands: std::sync::Arc<Vec<crate::script::canvas_op::CanvasOp>>,
    pub bitmap_scale: Option<(f32, f32)>,
    pub drop_shadow: Vec<DropShadow>,
    pub hidden_subtree: Vec<crate::display::tree::HiddenChildDisplayNode>,
}

crate::fp_struct! {
    @impl_hash [Paint]
    #[derive(Clone, Debug, Default)]
    pub struct RectPaintStyle {
        pub background: Vec<BackgroundFill> => [Paint],
        pub blend_mode: BlendMode => [Paint],
        pub background_blend_mode: Vec<BlendMode> => [Paint],
        pub border_radius: BorderRadius => [Paint],
        pub border_width: Option<f32> => [Paint] opt_bits,
        pub border_top_width: Option<f32> => [Paint] opt_bits,
        pub border_right_width: Option<f32> => [Paint] opt_bits,
        pub border_bottom_width: Option<f32> => [Paint] opt_bits,
        pub border_left_width: Option<f32> => [Paint] opt_bits,
        pub border_color: Option<ColorToken> => [Paint],
        pub border_top_color: Option<ColorToken> => [Paint],
        pub border_right_color: Option<ColorToken> => [Paint],
        pub border_bottom_color: Option<ColorToken> => [Paint],
        pub border_left_color: Option<ColorToken> => [Paint],
        pub border_style: Option<BorderStyle> => [Paint],
        pub box_shadow: Vec<BoxShadow> => [Paint],
        pub inset_shadow: Vec<InsetShadow> => [Paint],
        pub drop_shadow: Vec<DropShadow> => [Paint],
    }
}

crate::fp_struct! {
    @impl_hash [Paint]
    #[derive(Clone, Debug)]
    pub struct BitmapPaintStyle {
        pub background: Vec<BackgroundFill> => [Paint],
        pub border_radius: BorderRadius => [Paint],
        pub border_width: Option<f32> => [Paint] opt_bits,
        pub border_top_width: Option<f32> => [Paint] opt_bits,
        pub border_right_width: Option<f32> => [Paint] opt_bits,
        pub border_bottom_width: Option<f32> => [Paint] opt_bits,
        pub border_left_width: Option<f32> => [Paint] opt_bits,
        pub border_color: Option<ColorToken> => [Paint],
        pub border_top_color: Option<ColorToken> => [Paint],
        pub border_right_color: Option<ColorToken> => [Paint],
        pub border_bottom_color: Option<ColorToken> => [Paint],
        pub border_left_color: Option<ColorToken> => [Paint],
        pub border_style: Option<BorderStyle> => [Paint],
        pub box_shadow: Vec<BoxShadow> => [Paint],
        pub inset_shadow: Vec<InsetShadow> => [Paint],
        pub drop_shadow: Vec<DropShadow> => [Paint],
    }
}

crate::fp_struct! {
    @impl_hash [Paint]
    #[derive(Clone, Debug)]
    pub struct SvgPathPaintStyle {
        pub fill: Option<BackgroundFill> => [Paint],
        pub stroke_width: Option<f32> => [Paint] opt_bits,
        pub stroke_color: Option<ColorToken> => [Paint],
        pub drop_shadow: Vec<DropShadow> => [Paint],
        pub stroke_dasharray: Option<crate::style::StrokeDash> => [Paint],
        pub stroke_dashoffset: Option<f32> => [Paint] opt_bits,
    }
}

#[derive(Clone, Debug)]
pub struct SvgPathDisplayItem {
    pub bounds: DisplayRect,
    pub path_data: Vec<String>,
    pub paint: SvgPathPaintStyle,
    pub view_box: [f32; 4],
}

#[derive(Clone, Debug)]
pub struct SvgDisplayItem {
    pub bounds: DisplayRect,
    pub src: std::path::PathBuf,
    pub inline: Option<std::sync::Arc<str>>,
    pub preserve_aspect_ratio: Option<String>,
    pub clip_overflow: bool,
}

impl DisplayRect {
    pub fn outset(self, left: f32, top: f32, right: f32, bottom: f32) -> Self {
        Self {
            x: self.x - left,
            y: self.y - top,
            width: self.width + left + right,
            height: self.height + top + bottom,
        }
    }

    pub fn translate(self, dx: f32, dy: f32) -> Self {
        Self {
            x: self.x + dx,
            y: self.y + dy,
            ..self
        }
    }

    pub fn union(self, other: Self) -> Self {
        let left = self.x.min(other.x);
        let top = self.y.min(other.y);
        let right = (self.x + self.width).max(other.x + other.width);
        let bottom = (self.y + self.height).max(other.y + other.height);
        Self {
            x: left,
            y: top,
            width: right - left,
            height: bottom - top,
        }
    }
}

impl DisplayItem {
    pub fn bounds(&self) -> DisplayRect {
        match self {
            Self::Rect(rect) => rect.bounds,
            Self::Timeline(timeline) => timeline.bounds,
            Self::Text(text) => text.bounds,
            Self::Bitmap(bitmap) => bitmap.bounds,
            Self::Lottie(lottie) => lottie.bounds,
            Self::DrawScript(script) => script.bounds,
            Self::SvgPath(svg) => svg.bounds,
            Self::Svg(item) => item.bounds,
        }
    }

    pub fn visual_bounds(&self) -> DisplayRect {
        let bounds = match self {
            Self::Text(text) => text.bounds.outset(
                text.visual_expand_x,
                text.visual_expand_y,
                text.visual_expand_x,
                text.visual_expand_y,
            ),
            _ => self.bounds(),
        };
        let mut visual_bounds = bounds;

        let box_shadows: &[BoxShadow] = match self {
            Self::Rect(rect) => &rect.paint.box_shadow,
            Self::Timeline(timeline) => &timeline.paint.box_shadow,
            Self::Bitmap(bitmap) => &bitmap.paint.box_shadow,
            Self::Lottie(lottie) => &lottie.paint.box_shadow,
            Self::Text(_) | Self::DrawScript(_) | Self::SvgPath(_) | Self::Svg(_) => &[],
        };
        for shadow in box_shadows {
            let (left, top, right, bottom) = shadow.outsets();
            visual_bounds = visual_bounds.union(bounds.outset(left, top, right, bottom));
        }

        let drop_shadows: &[DropShadow] = match self {
            Self::Rect(rect) => &rect.paint.drop_shadow,
            Self::Timeline(timeline) => &timeline.paint.drop_shadow,
            Self::Text(text) => &text.drop_shadow,
            Self::Bitmap(bitmap) => &bitmap.paint.drop_shadow,
            Self::Lottie(lottie) => &lottie.paint.drop_shadow,
            Self::DrawScript(script) => &script.drop_shadow,
            Self::SvgPath(svg) => &svg.paint.drop_shadow,
            Self::Svg(_) => &[],
        };
        for shadow in drop_shadows {
            let (left, top, right, bottom) = shadow.outsets();
            visual_bounds = visual_bounds.union(bounds.outset(left, top, right, bottom));
        }

        visual_bounds
    }
}
