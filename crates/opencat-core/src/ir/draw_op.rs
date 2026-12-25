use super::draw_types::{
    BytesRangeId, ChildRange, DrawOpRange, EffectId, FillType, ImageRef, PaintId, PathId, PathOp,
    SubtreeId,
};
#[allow(unused_imports)]
use crate::canvas::paint::{BlendMode, StrokeSpec};


#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum LineCap {
    #[default]
    Butt,
    Round,
    Square,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum LineJoin {
    #[default]
    Miter,
    Round,
    Bevel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PointMode {
    Points,
    Lines,
    Polygon,
}


#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect4 {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl std::hash::Hash for Rect4 {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.x.to_bits().hash(state);
        self.y.to_bits().hash(state);
        self.width.to_bits().hash(state);
        self.height.to_bits().hash(state);
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Radii4 {
    pub top_left: f32,
    pub top_left_y: f32,
    pub top_right: f32,
    pub top_right_y: f32,
    pub bottom_right: f32,
    pub bottom_right_y: f32,
    pub bottom_left: f32,
    pub bottom_left_y: f32,
}

impl Radii4 {
    pub const fn uniform(r: f32) -> Self {
        Self {
            top_left: r,
            top_left_y: r,
            top_right: r,
            top_right_y: r,
            bottom_right: r,
            bottom_right_y: r,
            bottom_left: r,
            bottom_left_y: r,
        }
    }
}

impl std::hash::Hash for Radii4 {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.top_left.to_bits().hash(state);
        self.top_left_y.to_bits().hash(state);
        self.top_right.to_bits().hash(state);
        self.top_right_y.to_bits().hash(state);
        self.bottom_right.to_bits().hash(state);
        self.bottom_right_y.to_bits().hash(state);
        self.bottom_left.to_bits().hash(state);
        self.bottom_left_y.to_bits().hash(state);
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DRRectSpec {
    pub rect: Rect4,
    pub radii: Radii4,
}

impl std::hash::Hash for DRRectSpec {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.rect.hash(state);
        self.radii.hash(state);
    }
}


pub type Matrix3 = [f32; 9];


#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ColorU8 {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColorF32 {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl std::hash::Hash for ColorF32 {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.r.to_bits().hash(state);
        self.g.to_bits().hash(state);
        self.b.to_bits().hash(state);
        self.a.to_bits().hash(state);
    }
}

impl ColorF32 {
    pub const TRANSPARENT: Self = ColorF32 {
        r: 0.0,
        g: 0.0,
        b: 0.0,
        a: 0.0,
    };
}


#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct F32Range {
    pub start: u32,
    pub len: u32,
}


#[derive(Clone, Debug, PartialEq)]
pub enum DrawOp {
    Save,

    SaveLayer {
        bounds: Option<Rect4>,
        paint: Option<PaintId>,
        alpha: f32,
        backdrop: bool,
    },

    SaveBackdropLayer {
        bounds: Option<Rect4>,
        radius: [f32; 4],
        paint: Option<PaintId>,
    },

    BackdropRootStart,

    BackdropRootEnd,

    Restore,

    RestoreToCount {
        count: i32,
    },

    Translate {
        x: f32,
        y: f32,
    },

    Scale {
        x: f32,
        y: f32,
    },

    Rotate {
        degrees: f32,
        cx: f32,
        cy: f32,
    },

    Skew {
        sx: f32,
        sy: f32,
    },

    Concat {
        matrix: Matrix3,
    },

    SetMatrix44 {
        m: [f32; 16],
    },

    SetFillStyle {
        color: ColorU8,
    },

    SetStrokeStyle {
        color: ColorU8,
    },

    SetStyleLinearGradient {
        stroke: bool,
        start: [f32; 2],
        end: [f32; 2],
        stops: F32Range,
    },

    SetLineWidth {
        width: f32,
    },

    SetLineCap {
        cap: LineCap,
    },

    SetLineJoin {
        join: LineJoin,
    },

    SetLineDash {
        intervals: F32Range,
        phase: f32,
    },

    ClearLineDash,

    SetGlobalAlpha {
        alpha: f32,
    },

    SetAntiAlias {
        enabled: bool,
    },

    SetBlendMode {
        mode: BlendMode,
    },

    BeginPath,

    Path(PathOp),

    FillPath,

    FillOvalBatch {
        rects: std::sync::Arc<[f32]>,
        colors: std::sync::Arc<[u8]>,
        count: u32,
    },

    StrokePath,

    ClipPath {
        anti_alias: bool,
        fill_type: FillType,
    },

    Clear {
        color: ColorF32,
    },

    Paint {
        paint: PaintId,
    },

    Rect {
        rect: Rect4,
        paint: PaintId,
    },

    RRect {
        rect: Rect4,
        radii: Radii4,
        paint: PaintId,
    },

    DRRect {
        outer: DRRectSpec,
        inner: DRRectSpec,
        paint: PaintId,
    },

    Oval {
        rect: Rect4,
        paint: PaintId,
    },

    Circle {
        cx: f32,
        cy: f32,
        radius: f32,
        paint: PaintId,
    },

    Arc {
        rect: Rect4,
        start: f32,
        sweep: f32,
        use_center: bool,
        paint: PaintId,
    },

    Line {
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        paint: PaintId,
    },

    Points {
        mode: PointMode,
        points: F32Range,
        paint: PaintId,
    },

    DrawPath {
        path: PathId,
        paint: PaintId,
    },

    Image {
        image: ImageRef,
        x: f32,
        y: f32,
        paint: Option<PaintId>,
    },

    ImageRect {
        image: ImageRef,
        src: Option<Rect4>,
        dst: Rect4,
        paint: Option<PaintId>,
    },

    LottieRect {
        bundle_id: String,
        frame: f32,
        dst: Rect4,
    },

    RuntimeEffect {
        effect: EffectId,
        uniforms: BytesRangeId,
        children: ChildRange,
        dst: Rect4,
    },

    ReplayRange {
        range: DrawOpRange,
    },

    DrawSubtreePicture {
        owner_id: String,
        x: f32,
        y: f32,
    },

    ReplaySubtreePicture {
        subtree: SubtreeId,
        x: f32,
        y: f32,
    },

    FillPattern {
        path: PathId,
        subtree: SubtreeId,
        tile: Rect4,
        pattern_transform: [f32; 6],
        opacity: f32,
        rasterize_at: Option<[f32; 2]>,
    },

    StrokePattern {
        path: PathId,
        subtree: SubtreeId,
        tile: Rect4,
        pattern_transform: [f32; 6],
        opacity: f32,
        stroke: StrokeSpec,
    },

    MaskClip {
        subtree: SubtreeId,
        kind: u8,
        region: Rect4,
    },

    SetStyleRadialGradient {
        stroke: bool,
        start: [f32; 3],
        end: [f32; 3],
        stops: F32Range,
    },
}


impl std::hash::Hash for DrawOp {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        match self {
            DrawOp::Save => 0_u8.hash(state),
            DrawOp::SaveLayer {
                bounds,
                paint,
                alpha,
                backdrop,
            } => {
                1_u8.hash(state);
                bounds.hash(state);
                paint.hash(state);
                alpha.to_bits().hash(state);
                backdrop.hash(state);
            }
            DrawOp::SaveBackdropLayer {
                bounds,
                radius,
                paint,
            } => {
                49_u8.hash(state);
                bounds.hash(state);
                for r in radius {
                    r.to_bits().hash(state);
                }
                paint.hash(state);
            }
            DrawOp::BackdropRootStart => 57_u8.hash(state),
            DrawOp::BackdropRootEnd => 58_u8.hash(state),
            DrawOp::Restore => 2_u8.hash(state),
            DrawOp::RestoreToCount { count } => {
                3_u8.hash(state);
                count.hash(state);
            }
            DrawOp::Translate { x, y } => {
                4_u8.hash(state);
                x.to_bits().hash(state);
                y.to_bits().hash(state);
            }
            DrawOp::Scale { x, y } => {
                5_u8.hash(state);
                x.to_bits().hash(state);
                y.to_bits().hash(state);
            }
            DrawOp::Rotate { degrees, cx, cy } => {
                6_u8.hash(state);
                degrees.to_bits().hash(state);
                cx.to_bits().hash(state);
                cy.to_bits().hash(state);
            }
            DrawOp::Skew { sx, sy } => {
                7_u8.hash(state);
                sx.to_bits().hash(state);
                sy.to_bits().hash(state);
            }
            DrawOp::Concat { matrix } => {
                8_u8.hash(state);
                matrix.map(f32::to_bits).hash(state);
            }
            DrawOp::SetMatrix44 { m } => {
                100_u8.hash(state);
                m.map(f32::to_bits).hash(state);
            }
            DrawOp::SetFillStyle { color } => {
                9_u8.hash(state);
                color.hash(state);
            }
            DrawOp::SetStrokeStyle { color } => {
                10_u8.hash(state);
                color.hash(state);
            }
            DrawOp::SetStyleLinearGradient {
                stroke,
                start,
                end,
                stops,
            } => {
                54_u8.hash(state);
                stroke.hash(state);
                start.map(f32::to_bits).hash(state);
                end.map(f32::to_bits).hash(state);
                stops.hash(state);
            }
            DrawOp::SetStyleRadialGradient {
                stroke,
                start,
                end,
                stops,
            } => {
                55_u8.hash(state);
                stroke.hash(state);
                start.map(f32::to_bits).hash(state);
                end.map(f32::to_bits).hash(state);
                stops.hash(state);
            }
            DrawOp::SetLineWidth { width } => {
                11_u8.hash(state);
                width.to_bits().hash(state);
            }
            DrawOp::SetLineCap { cap } => {
                12_u8.hash(state);
                cap.hash(state);
            }
            DrawOp::SetLineJoin { join } => {
                13_u8.hash(state);
                join.hash(state);
            }
            DrawOp::SetLineDash { intervals, phase } => {
                14_u8.hash(state);
                intervals.hash(state);
                phase.to_bits().hash(state);
            }
            DrawOp::ClearLineDash => 15_u8.hash(state),
            DrawOp::SetGlobalAlpha { alpha } => {
                16_u8.hash(state);
                alpha.to_bits().hash(state);
            }
            DrawOp::SetAntiAlias { enabled } => {
                17_u8.hash(state);
                enabled.hash(state);
            }
            DrawOp::SetBlendMode { mode } => {
                56_u8.hash(state);
                mode.hash(state);
            }
            DrawOp::BeginPath => 18_u8.hash(state),
            DrawOp::Path(p) => {
                19_u8.hash(state);
                p.hash(state);
            }
            DrawOp::FillPath => 20_u8.hash(state),
            DrawOp::FillOvalBatch {
                rects,
                colors,
                count,
            } => {
                51_u8.hash(state);
                count.hash(state);
                for v in rects.iter() {
                    v.to_bits().hash(state);
                }
                for v in colors.iter() {
                    v.hash(state);
                }
            }
            DrawOp::StrokePath => 21_u8.hash(state),
            DrawOp::ClipPath {
                anti_alias,
                fill_type: _,
            } => {
                22_u8.hash(state);
                anti_alias.hash(state);
            }
            DrawOp::Clear { color } => {
                23_u8.hash(state);
                color.hash(state);
            }
            DrawOp::Paint { paint } => {
                24_u8.hash(state);
                paint.hash(state);
            }
            DrawOp::Rect { rect, paint } => {
                25_u8.hash(state);
                rect.hash(state);
                paint.hash(state);
            }
            DrawOp::RRect { rect, radii, paint } => {
                26_u8.hash(state);
                rect.hash(state);
                radii.hash(state);
                paint.hash(state);
            }
            DrawOp::DRRect {
                outer,
                inner,
                paint,
            } => {
                27_u8.hash(state);
                outer.hash(state);
                inner.hash(state);
                paint.hash(state);
            }
            DrawOp::Oval { rect, paint } => {
                28_u8.hash(state);
                rect.hash(state);
                paint.hash(state);
            }
            DrawOp::Circle {
                cx,
                cy,
                radius,
                paint,
            } => {
                29_u8.hash(state);
                cx.to_bits().hash(state);
                cy.to_bits().hash(state);
                radius.to_bits().hash(state);
                paint.hash(state);
            }
            DrawOp::Arc {
                rect,
                start,
                sweep,
                use_center,
                paint,
            } => {
                30_u8.hash(state);
                rect.hash(state);
                start.to_bits().hash(state);
                sweep.to_bits().hash(state);
                use_center.hash(state);
                paint.hash(state);
            }
            DrawOp::Line {
                x0,
                y0,
                x1,
                y1,
                paint,
            } => {
                31_u8.hash(state);
                x0.to_bits().hash(state);
                y0.to_bits().hash(state);
                x1.to_bits().hash(state);
                y1.to_bits().hash(state);
                paint.hash(state);
            }
            DrawOp::Points {
                mode,
                points,
                paint,
            } => {
                32_u8.hash(state);
                mode.hash(state);
                points.hash(state);
                paint.hash(state);
            }
            DrawOp::DrawPath { path, paint } => {
                33_u8.hash(state);
                path.hash(state);
                paint.hash(state);
            }
            DrawOp::Image { image, x, y, paint } => {
                34_u8.hash(state);
                image.hash(state);
                x.to_bits().hash(state);
                y.to_bits().hash(state);
                paint.hash(state);
            }
            DrawOp::ImageRect {
                image,
                src,
                dst,
                paint,
            } => {
                35_u8.hash(state);
                image.hash(state);
                src.hash(state);
                dst.hash(state);
                paint.hash(state);
            }
            DrawOp::LottieRect {
                bundle_id,
                frame,
                dst,
            } => {
                39_u8.hash(state);
                bundle_id.hash(state);
                frame.to_bits().hash(state);
                dst.hash(state);
            }
            DrawOp::RuntimeEffect {
                effect,
                uniforms,
                children,
                dst,
            } => {
                36_u8.hash(state);
                effect.hash(state);
                uniforms.hash(state);
                children.hash(state);
                dst.hash(state);
            }
            DrawOp::ReplayRange { range } => {
                37_u8.hash(state);
                range.hash(state);
            }
            DrawOp::DrawSubtreePicture { owner_id, x, y } => {
                38_u8.hash(state);
                owner_id.hash(state);
                x.to_bits().hash(state);
                y.to_bits().hash(state);
            }
            DrawOp::ReplaySubtreePicture { subtree, x, y } => {
                39_u8.hash(state);
                subtree.hash(state);
                x.to_bits().hash(state);
                y.to_bits().hash(state);
            }
            DrawOp::FillPattern {
                path,
                subtree,
                tile,
                pattern_transform,
                opacity,
                rasterize_at,
            } => {
                40_u8.hash(state);
                path.hash(state);
                subtree.hash(state);
                for v in [tile.x, tile.y, tile.width, tile.height] {
                    v.to_bits().hash(state);
                }
                for v in pattern_transform {
                    v.to_bits().hash(state);
                }
                opacity.to_bits().hash(state);
                rasterize_at
                    .map(|[rx, ry]| [rx.to_bits(), ry.to_bits()])
                    .hash(state);
            }
            DrawOp::StrokePattern {
                path,
                subtree,
                tile,
                pattern_transform,
                opacity,
                stroke,
            } => {
                41_u8.hash(state);
                path.hash(state);
                subtree.hash(state);
                for v in [tile.x, tile.y, tile.width, tile.height] {
                    v.to_bits().hash(state);
                }
                for v in pattern_transform {
                    v.to_bits().hash(state);
                }
                opacity.to_bits().hash(state);
                stroke.width.to_bits().hash(state);
                stroke.cap.hash(state);
                stroke.join.hash(state);
                stroke.miter_limit.to_bits().hash(state);
            }
            DrawOp::MaskClip {
                subtree,
                kind,
                region,
            } => {
                42_u8.hash(state);
                subtree.hash(state);
                kind.hash(state);
                for v in [region.x, region.y, region.width, region.height] {
                    v.to_bits().hash(state);
                }
            }
        }
    }
}
