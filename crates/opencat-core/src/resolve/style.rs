use crate::canvas::paint::BlendMode;
use crate::style::{
    AlignItems, BackgroundFill, BoxShadow, ClipPath, ComputedTextStyle, CssFilter, CssLayout,
    DropShadow, FlexDirection, FlexWrap, GridAutoFlow, GridAutoRows, GridPlacement, InsetShadow,
    JustifyContent, LengthPercentageAuto, ObjectFit, Position, TextShadow, Transform,
    TransformOrigin,
};

fn absolute_definite_width(layout: &ComputedLayoutStyle) -> bool {
    let definite = |v: Option<crate::style::LengthPercentageAuto>| {
        matches!(
            v,
            Some(crate::style::LengthPercentageAuto::Length(_))
                | Some(crate::style::LengthPercentageAuto::Percent(_))
        )
    };
    definite(layout.inset_left) && definite(layout.inset_right)
}

pub fn text_element_allows_wrap(element: &crate::resolve::tree::ElementNode) -> bool {
    if element.style.layout.truncate {
        return false;
    }

    if element.style.text.no_wrap {
        return false;
    }

    let has_definite_width = element.style.layout.width.is_some()
        || element.style.layout.width_percent.is_some()
        || (element.style.layout.position == Position::Absolute
            && absolute_definite_width(&element.style.layout));

    if element.style.layout.position == Position::Absolute && !has_definite_width {
        return false;
    }

    element.style.text.wrap_text || has_definite_width
}

#[derive(Clone, Debug)]
pub struct ComputedStyle {
    pub layout: ComputedLayoutStyle,
    pub visual: ComputedVisualStyle,
    pub text: ComputedTextStyle,
    pub id: String,
    pub css_layout: Option<CssLayout>,
    pub container_type: Option<crate::style::ContainerType>,
    pub query_container: Option<(f32, f32)>,
}

#[derive(Clone, Debug, Default)]
pub struct InheritedStyle {
    pub text: ComputedTextStyle,
    pub hidden: bool,
    pub vars: Option<std::sync::Arc<crate::css::VarLink>>,
    pub query_container: Option<(f32, f32)>,
    pub list_style_type: crate::style::ListStyleType,
    pub text_shadows: Vec<TextShadow>,
}

impl InheritedStyle {
    pub fn for_child(style: &ComputedStyle) -> Self {
        let mut text = style.text.clone();
        let container_has_definite_width = style.layout.width.is_some()
            || style.layout.width_percent.is_some()
            || (style.layout.position == Position::Absolute
                && absolute_definite_width(&style.layout));
        let breaks_width_inheritance =
            style.layout.position == Position::Absolute && !container_has_definite_width;
        let parent_has_inline_constraint = if breaks_width_inheritance {
            false
        } else {
            container_has_definite_width || style.text.wrap_text
        };
        let parent_stacks_text_vertically = !style.layout.is_flex
            || ((style.layout.flex_direction == FlexDirection::Col
                || style.layout.flex_direction == FlexDirection::ColReverse)
                && style.layout.align_items == AlignItems::Stretch);
        text.wrap_text = parent_has_inline_constraint && parent_stacks_text_vertically;
        Self {
            text,
            hidden: style.visual.hidden,
            vars: None,
            query_container: style.query_container,
            list_style_type: style.visual.list_style_type,
            text_shadows: style.visual.text_shadows.clone(),
        }
    }

    pub fn with_vars(mut self, vars: Option<std::sync::Arc<crate::css::VarLink>>) -> Self {
        self.vars = vars;
        self
    }
}

crate::fp_struct! {
    #[derive(Clone, Debug)]
    pub struct ComputedLayoutStyle {
        pub position: Position => [Layout],
        pub positioned: bool => [Layout],
        pub inset_left: Option<LengthPercentageAuto> => [Layout],
        pub inset_top: Option<LengthPercentageAuto> => [Layout],
        pub inset_right: Option<LengthPercentageAuto> => [Layout],
        pub inset_bottom: Option<LengthPercentageAuto> => [Layout],
        pub width: Option<f32> => [Layout] opt_bits,
        pub width_percent: Option<f32> => [Layout] opt_bits,
        pub height_percent: Option<f32> => [Layout] opt_bits,
        pub height: Option<f32> => [Layout] opt_bits,
        pub max_width: Option<f32> => [Layout] opt_bits,
        pub calc_width_px: Option<f32> => [Layout] opt_bits,
        pub calc_height_px: Option<f32> => [Layout] opt_bits,
        pub padding_top: f32 => [Layout] bits,
        pub padding_right: f32 => [Layout] bits,
        pub padding_bottom: f32 => [Layout] bits,
        pub padding_left: f32 => [Layout] bits,
        pub margin_top: LengthPercentageAuto => [Layout],
        pub margin_right: LengthPercentageAuto => [Layout],
        pub margin_bottom: LengthPercentageAuto => [Layout],
        pub margin_left: LengthPercentageAuto => [Layout],
        pub min_height: Option<LengthPercentageAuto> => [Layout],
        pub min_width: Option<LengthPercentageAuto> => [Layout],
        pub is_flex: bool => [Layout],
        pub is_grid: bool => [Layout],
        pub inline_flow: bool => [Layout],
        pub inline_level: bool => [Layout],
        pub inline_atomic: bool => [Layout],
        pub vertical_align: crate::style::VerticalAlign => [Layout],
        pub grid_template_columns: Option<u16> => [Layout],
        pub grid_template_rows: Option<u16> => [Layout],
        pub grid_auto_flow: Option<GridAutoFlow> => [Layout],
        pub grid_auto_rows: Option<GridAutoRows> => [Layout],
        pub col_start: Option<GridPlacement> => [Layout],
        pub col_end: Option<GridPlacement> => [Layout],
        pub row_start: Option<GridPlacement> => [Layout],
        pub row_end: Option<GridPlacement> => [Layout],
        pub auto_size: bool => [Layout],
        pub flex_direction: FlexDirection => [Layout],
        pub justify_content: JustifyContent => [Layout],
        pub align_items: AlignItems => [Layout],
        pub flex_wrap: FlexWrap => [Layout],
        pub align_content: Option<JustifyContent> => [Layout],
        pub align_self: Option<AlignItems> => [Layout],
        pub justify_items: Option<AlignItems> => [Layout],
        pub justify_self: Option<AlignItems> => [Layout],
        pub gap: f32 => [Layout] bits,
        pub gap_x: Option<f32> => [Layout] opt_bits,
        pub gap_y: Option<f32> => [Layout] opt_bits,
        pub order: i32 => [Layout],
        pub aspect_ratio: Option<f32> => [Layout] opt_bits,
        pub flex_basis: Option<LengthPercentageAuto> => [Layout],
        pub flex_grow: f32 => [Layout] bits,
        pub flex_shrink: Option<f32> => [Layout] opt_bits,
        pub z_index: i32 => [Layout],
        pub truncate: bool => [Layout],
    }
}

crate::fp_struct! {
    #[derive(Clone, Debug)]
    pub struct ComputedVisualStyle {
        pub opacity: f32 => [Apply] bits,
        pub hidden: bool => [Paint],
        pub blend_mode: BlendMode => [Paint],
        pub background_blend_mode: Vec<BlendMode> => [Paint],
        pub isolate: bool => [Paint],
        pub background: Vec<BackgroundFill> => [Paint],
        pub background_clip: crate::style::BackgroundClip => [],
        pub fill: Option<BackgroundFill> => [Paint],
        pub border_radius: crate::style::BorderRadius => [Paint],
        pub border_width: Option<f32> => [Paint] opt_bits,
        pub border_top_width: Option<f32> => [Paint] opt_bits,
        pub border_right_width: Option<f32> => [Paint] opt_bits,
        pub border_bottom_width: Option<f32> => [Paint] opt_bits,
        pub border_left_width: Option<f32> => [Paint] opt_bits,
        pub border_color: Option<crate::style::ColorToken> => [Paint],
        pub border_top_color: Option<crate::style::ColorToken> => [Paint],
        pub border_right_color: Option<crate::style::ColorToken> => [Paint],
        pub border_bottom_color: Option<crate::style::ColorToken> => [Paint],
        pub border_left_color: Option<crate::style::ColorToken> => [Paint],
        pub stroke_color: Option<crate::style::ColorToken> => [Paint],
        pub stroke_width: Option<f32> => [Paint] opt_bits,
        pub stroke_dasharray: Option<crate::style::StrokeDash> => [Paint],
        pub stroke_dashoffset: Option<f32> => [Paint] opt_bits,
        pub border_style: Option<crate::style::BorderStyle> => [Paint],
        pub css_filter: CssFilter => [Apply],
        pub backdrop_blur_sigma: Option<f32> => [Apply] opt_bits,
        pub backdrop_filter: CssFilter => [Apply],
        pub backdrop_root: bool => [Apply],
        pub mask_image: Option<crate::style::MaskImage> => [Apply],
        pub object_fit: ObjectFit => [Paint],
        pub object_position: Option<crate::style::ObjectPosition> => [Paint],
        pub display_list_item: bool => [Paint],
        pub list_style_type: crate::style::ListStyleType => [Paint],
        pub marker_color: Option<crate::style::ColorToken> => [Paint],
        pub clip_contents: bool => [Paint],
        pub clip_x_only: bool => [Paint],
        pub overflow_visible: bool => [],
        pub clip_path: Option<ClipPath> => [Paint],
        pub transforms: Vec<Transform> => [Apply],
        pub transform_origin: TransformOrigin => [Apply],
        pub perspective: Option<f32> => [Apply] opt_bits,
        pub perspective_origin: TransformOrigin => [Apply],
        pub transform_style_preserve_3d: bool => [Apply],
        pub backface_visibility_hidden: bool => [Apply],
        pub box_shadow: Vec<BoxShadow> => [Paint],
        pub inset_shadow: Vec<InsetShadow> => [Paint],
        pub drop_shadow: Vec<DropShadow> => [Paint],
        pub text_shadows: Vec<TextShadow> => [],
        pub svg_path: Option<String> => [Paint],
    }
}
