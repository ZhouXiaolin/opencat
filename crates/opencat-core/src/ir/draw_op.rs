use super::draw_types::{
    BytesRangeId, ChildRange, DrawOpRange, EffectId, FillType, ImageRef, PaintId, PathId, PathOp,
    SubtreeId,
};
#[allow(unused_imports)]
use crate::canvas::paint::{BlendMode, StrokeSpec};

// ---------------------------------------------------------------------------
// Line rendering enums
// ---------------------------------------------------------------------------

/// Line cap style for stroke operations.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum LineCap {
    #[default]
    Butt,
    Round,
    Square,
}

/// Line join style for stroke operations.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum LineJoin {
    #[default]
    Miter,
    Round,
    Bevel,
}

/// Point rendering mode — controls how point vertices are interpreted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PointMode {
    Points,
    Lines,
    Polygon,
}

// ---------------------------------------------------------------------------
// Geometry helpers
// ---------------------------------------------------------------------------

/// A 4-component rectangle: (x, y, width, height).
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

/// A 4-corner radius specification (top-left, top-right, bottom-right, bottom-left).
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

/// Specification for a rounded rectangle with separate outer/inner rects and radii.
/// Used by `DrawOp::DRRect` for compound rounded rectangle drawing.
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

// ---------------------------------------------------------------------------
// Transform helpers
// ---------------------------------------------------------------------------

/// A 3x3 affine transform matrix stored as [f32; 9] in row-major order.
pub type Matrix3 = [f32; 9];

// ---------------------------------------------------------------------------
// Color types
// ---------------------------------------------------------------------------

/// An 8-bit-per-channel RGBA color (0-255).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ColorU8 {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

/// A float RGBA color (0.0-1.0 per channel).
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

// ---------------------------------------------------------------------------
// Pool range helpers
// ---------------------------------------------------------------------------

/// Range into the f32 pool. `start` and `len` index `DrawOpFrame.f32_pool`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct F32Range {
    pub start: u32,
    pub len: u32,
}

// ---------------------------------------------------------------------------
// DrawOp — canonical draw instruction
// ---------------------------------------------------------------------------

/// The canonical draw instruction consumed by platform executors.
///
/// `DrawOp` is the core IR type for the rendering layer. It encodes every
/// graphical command that a platform executor needs to replay, including
/// stack management, affine transforms, paint state, path construction,
/// and immediate-mode drawing primitives.
#[derive(Clone, Debug, PartialEq)]
pub enum DrawOp {
    // =======================================================================
    // Stack management
    // =======================================================================
    /// Push a save point onto the transform/paint stack.
    Save,

    /// Push a save point and create a transparent layer with optional bounds,
    /// paint filter, and alpha. When `backdrop` is set, the paint's image
    /// filter applies to what is ALREADY on the canvas (CSS `backdrop-filter`
    /// semantics) instead of to the layer's own content.
    SaveLayer {
        bounds: Option<Rect4>,
        paint: Option<PaintId>,
        alpha: f32,
        backdrop: bool,
    },

    /// CSS `backdrop-filter` layer: `paint`'s image filter applies to the
    /// already-drawn content **beneath** the layer (or, in the two-pass
    /// fallback, to a pre-recorded prefix replay), while the layer's own
    /// content composites unfiltered on top. `bounds` is the *element* rect
    /// (border box) — the blurred backdrop is only visible inside it, unlike
    /// the shadow-padded layer bounds that box-shadow needs. `radius` carries
    /// the element's border-box corner radii (top-left, top-right,
    /// bottom-right, bottom-left; zeros = square corners): CSS clips the
    /// filtered backdrop to the *rounded* border box.
    SaveBackdropLayer {
        bounds: Option<Rect4>,
        radius: [f32; 4],
        paint: Option<PaintId>,
    },

    BackdropRootStart,

    BackdropRootEnd,

    /// Pop the most recent save point, restoring transforms and paint state.
    Restore,

    /// Pop save points until the stack reaches `count` entries.
    RestoreToCount {
        count: i32,
    },

    // =======================================================================
    // Transforms
    // =======================================================================
    /// Apply a 2D translation to the current transform.
    Translate {
        x: f32,
        y: f32,
    },

    /// Apply a 2D uniform scale to the current transform.
    Scale {
        x: f32,
        y: f32,
    },

    /// Apply a 2D rotation (in degrees) around (cx, cy).
    Rotate {
        degrees: f32,
        cx: f32,
        cy: f32,
    },

    /// Apply a 2D skew along the x and y axes.
    Skew {
        sx: f32,
        sy: f32,
    },

    /// Concatenate a 3x3 affine matrix with the current transform.
    Concat {
        matrix: Matrix3,
    },

    // =======================================================================
    // Paint state setters (script canvas immediate-mode)
    // =======================================================================
    /// Set the fill color.
    SetFillStyle {
        color: ColorU8,
    },

    /// Set the stroke color.
    SetStrokeStyle {
        color: ColorU8,
    },

    /// Set the fill or stroke paint to a linear gradient (CSS
    /// createLinearGradient semantics). Stops live in the f32 pool as flat
    /// quintuples (offset, r, g, b, a), sorted by offset.
    SetStyleLinearGradient {
        stroke: bool,
        start: [f32; 2],
        end: [f32; 2],
        stops: F32Range,
    },

    /// Set the stroke width.
    SetLineWidth {
        width: f32,
    },

    /// Set the line cap style.
    SetLineCap {
        cap: LineCap,
    },

    /// Set the line join style.
    SetLineJoin {
        join: LineJoin,
    },

    /// Set the dash pattern from a range of floats and a phase offset.
    SetLineDash {
        intervals: F32Range,
        phase: f32,
    },

    /// Clear any active dash pattern (restore solid lines).
    ClearLineDash,

    /// Set the global alpha multiplier (0.0-1.0).
    SetGlobalAlpha {
        alpha: f32,
    },

    /// Toggle anti-aliasing.
    SetAntiAlias {
        enabled: bool,
    },

    /// Canvas 2D `globalCompositeOperation`（sticky 状态 op）。wire 值是
    /// `encode_blend_mode` 的规范编号；执行端把它折进当前 fill/stroke 漆
    /// （engine `replay.rs` 的镜像漆、web `interpret.ts` 的 state）。
    SetBlendMode {
        mode: BlendMode,
    },

    // =======================================================================
    // Path construction
    // =======================================================================
    /// Begin a new path, discarding any previously recorded path.
    BeginPath,

    /// Append a path operation to the current path.
    Path(PathOp),

    /// Fill the current path with the current fill paint.
    FillPath,

    /// 批量椭圆填充（canvas 2D `beginPath+满圈 arc+fill` 点列的紧凑形，
    /// halftone 语料每帧 ~30 万点）。一条 op 持整批数据，执行端展开逐点
    /// 「设填充色 + 椭圆路径 + 填充」——与逐条 `SetFillStyle+BeginPath+
    /// AddOval+FillPath` 的位图逐位一致，但 op 流/翻译/fingerprint 五层
    /// 全部从 480 万条/帧 降到 count 条/帧。rects 每 4 个 f32 一点
    /// (x, y, w, h)，colors 每 4 个 u8 一点 (r, g, b, a)。
    FillOvalBatch {
        rects: std::sync::Arc<[f32]>,
        colors: std::sync::Arc<[u8]>,
        count: u32,
    },

    /// Stroke the current path with the current stroke paint.
    StrokePath,

    /// Clip to the current path, with optional anti-aliasing.
    ClipPath {
        anti_alias: bool,
        /// 路径填充规则（SVG clip-rule；canvas script 恒为 Winding）。
        fill_type: FillType,
    },

    // =======================================================================
    // Drawing — immediate-mode primitives
    // =======================================================================
    /// Clear the canvas to a solid float color.
    Clear {
        color: ColorF32,
    },

    /// Draw a pre-built paint (covers the current clip).
    Paint {
        paint: PaintId,
    },

    /// Draw a filled rectangle.
    Rect {
        rect: Rect4,
        paint: PaintId,
    },

    /// Draw a filled rounded rectangle.
    RRect {
        rect: Rect4,
        radii: Radii4,
        paint: PaintId,
    },

    /// Draw a filled double rounded rectangle (outer minus inner).
    DRRect {
        outer: DRRectSpec,
        inner: DRRectSpec,
        paint: PaintId,
    },

    /// Draw a filled oval inscribed in `rect`.
    Oval {
        rect: Rect4,
        paint: PaintId,
    },

    /// Draw a filled circle centered at (cx, cy).
    Circle {
        cx: f32,
        cy: f32,
        radius: f32,
        paint: PaintId,
    },

    /// Draw a filled arc.
    Arc {
        rect: Rect4,
        start: f32,
        sweep: f32,
        use_center: bool,
        paint: PaintId,
    },

    /// Draw a single line segment.
    Line {
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        paint: PaintId,
    },

    /// Draw a set of points (or lines/polygon) from a float pool range.
    Points {
        mode: PointMode,
        points: F32Range,
        paint: PaintId,
    },

    /// Draw a pre-encoded path from the frame path table.
    DrawPath {
        path: PathId,
        paint: PaintId,
    },

    /// Draw an image at (x, y) with optional paint filter.
    Image {
        image: ImageRef,
        x: f32,
        y: f32,
        paint: Option<PaintId>,
    },

    /// Draw an image with source and destination rectangles.
    ImageRect {
        image: ImageRef,
        src: Option<Rect4>,
        dst: Rect4,
        paint: Option<PaintId>,
    },

    /// Draw a Skottie/Lottie animation frame into `dst` (web CanvasKit).
    LottieRect {
        bundle_id: String,
        frame: f32,
        dst: Rect4,
    },

    /// Draw a runtime shader effect with uniform data and child inputs.
    RuntimeEffect {
        effect: EffectId,
        uniforms: BytesRangeId,
        children: ChildRange,
        dst: Rect4,
    },

    /// Replay a previously-encoded range of DrawOps.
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

    /// svg `<pattern>` 填充：tile 内容是一次 picture recording（subtree），
    /// 引擎按设备密度（tile × (CTM ∘ patternTransform) 的 scale 分量）离屏
    /// 重放成 tile 图，再以 Repeat image shader 平铺填充 `path`。
    /// `pattern_transform` 是 asAffine 序 [sx ky kx sy tx ty]（skia
    /// to_affine 同序）。
    FillPattern {
        path: PathId,
        subtree: SubtreeId,
        tile: Rect4,
        pattern_transform: [f32; 6],
        opacity: f32,
        /// tile 位图的固定光栅化分辨率（像素）。`None` = 引擎默认按设备
        /// 密度（tile × (CTM ∘ patternTransform) 的 scale）。浏览器 canvas
        /// 语义：命令流先进 `width×height` 属性分辨率的位图、再整体缩放
        /// 显示——分辨率钉死在位图尺寸，不随设备缩放。
        rasterize_at: Option<[f32; 2]>,
    },

    /// svg `<pattern>` 描边：同 [`DrawOp::FillPattern`]，但平铺结果沿
    /// `stroke` 描边。stroke 内联（不进 paint 表），只有
    /// width/cap/join/miter 四个定长字段。
    StrokePattern {
        path: PathId,
        subtree: SubtreeId,
        tile: Rect4,
        pattern_transform: [f32; 6],
        opacity: f32,
        stroke: StrokeSpec,
    },

    /// svg `<mask>`：内容子树（user space 坐标，与使用处同系）离屏渲染成
    /// 逐像素遮罩——luminance（SVG spec：demul 后 0.2126R+0.7152G+0.0722B
    /// 再乘 alpha，sRGB 直算）或 alpha——作为连续 coverage clip 作用于其后
    /// 绘制。`region` 是 usvg 归一后的 mask 矩形（region 外遮罩为 0）。
    /// `kind`：0=luminance、1=alpha。嵌套 mask（mask.mask()）由 emit 侧
    /// 展开为串联的多个 MaskClip。
    MaskClip {
        subtree: SubtreeId,
        kind: u8,
        region: Rect4,
    },

    /// Standard radial gradient paint: `start` is the inner circle
    /// (x0, y0, r0), `end` the outer circle (x1, y1, r1); stops are interned
    /// f32 pool flat (offset, r, g, b, a) quintuples.
    SetStyleRadialGradient {
        stroke: bool,
        start: [f32; 3],
        end: [f32; 3],
        stops: F32Range,
    },
}

// ---------------------------------------------------------------------------
// Manual Hash impl for DrawOp (f32 fields can't derive Hash)
// ---------------------------------------------------------------------------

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
