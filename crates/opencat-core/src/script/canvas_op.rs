
use crate::ir::draw_op::{ColorU8, DrawOp, Rect4};
use crate::ir::draw_types::{ImageRef, ScriptRuntimeEffectChild};

#[derive(Clone, Debug, PartialEq)]
pub enum CanvasOp {
    Op(DrawOp),

    Image {
        bytes: Vec<u8>,
        src: Option<Rect4>,
        dst: Rect4,
        alpha: f32,
    },

    PutImage { image: ImageRef, dst: Rect4 },

    SetLineDash { intervals: Vec<f32>, phase: f32 },

    SetStyleLinearGradient {
        stroke: bool,
        start: [f32; 2],
        end: [f32; 2],
        stops: Vec<f32>,
    },

    SetStyleRadialGradient {
        stroke: bool,
        start: [f32; 3],
        end: [f32; 3],
        stops: Vec<f32>,
    },

    RuntimeEffect {
        sksl: String,
        uniforms_bytes: Vec<u8>,
        children: Vec<ScriptRuntimeEffectChild>,
        dst: Rect4,
    },

    SetShadow {
        color: ColorU8,
        blur: f32,
        dx: f32,
        dy: f32,
    },

    BeginShadowLayer,

    SetCtxFilter { sigma: f32 },
}

impl std::hash::Hash for CanvasOp {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        match self {
            CanvasOp::Op(op) => {
                0_u8.hash(state);
                op.hash(state);
            }
            CanvasOp::Image {
                bytes,
                src,
                dst,
                alpha,
            } => {
                1_u8.hash(state);
                bytes.hash(state);
                src.hash(state);
                dst.hash(state);
                alpha.to_bits().hash(state);
            }
            CanvasOp::PutImage { image, dst } => {
                2_u8.hash(state);
                image.hash(state);
                dst.hash(state);
            }
            CanvasOp::SetLineDash { intervals, phase } => {
                3_u8.hash(state);
                intervals.iter().for_each(|v| v.to_bits().hash(state));
                phase.to_bits().hash(state);
            }
            CanvasOp::SetStyleLinearGradient {
                stroke,
                start,
                end,
                stops,
            } => {
                4_u8.hash(state);
                stroke.hash(state);
                start.map(f32::to_bits).hash(state);
                end.map(f32::to_bits).hash(state);
                stops.iter().for_each(|v| v.to_bits().hash(state));
            }
            CanvasOp::SetStyleRadialGradient {
                stroke,
                start,
                end,
                stops,
            } => {
                5_u8.hash(state);
                stroke.hash(state);
                start.map(f32::to_bits).hash(state);
                end.map(f32::to_bits).hash(state);
                stops.iter().for_each(|v| v.to_bits().hash(state));
            }
            CanvasOp::RuntimeEffect {
                sksl,
                uniforms_bytes,
                children,
                dst,
            } => {
                6_u8.hash(state);
                sksl.hash(state);
                uniforms_bytes.hash(state);
                children.hash(state);
                dst.hash(state);
            }
            CanvasOp::SetShadow {
                color,
                blur,
                dx,
                dy,
            } => {
                7_u8.hash(state);
                color.hash(state);
                blur.to_bits().hash(state);
                dx.to_bits().hash(state);
                dy.to_bits().hash(state);
            }
            CanvasOp::BeginShadowLayer => {
                8_u8.hash(state);
            }
            CanvasOp::SetCtxFilter { sigma } => {
                9_u8.hash(state);
                sigma.to_bits().hash(state);
            }
        }
    }
}
