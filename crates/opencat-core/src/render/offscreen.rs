
use crate::render::builder::DrawOpBuilder;
use crate::render::{LocalPaintState, lower_canvas_op};
use crate::script::mutations::CanvasMutations;

pub fn compile_offscreen_commands(
    canvas: &CanvasMutations,
    width: f32,
    height: f32,
) -> Result<crate::ir::draw_frame::DrawOpFrame, crate::render::RenderError> {
    let mut builder = DrawOpBuilder::default();
    let mut state = LocalPaintState::default();

    builder.push(crate::ir::draw_op::DrawOp::Save);
    builder.push(crate::ir::draw_op::DrawOp::BeginPath);
    builder.push(crate::ir::draw_op::DrawOp::Path(
        crate::ir::draw_types::PathOp::AddRect {
            x: 0.0,
            y: 0.0,
            width,
            height,
        },
    ));
    builder.push(crate::ir::draw_op::DrawOp::ClipPath {
        anti_alias: true,
        fill_type: Default::default(),
    });

    for command in canvas.commands.iter() {
        match command {
            crate::script::canvas_op::CanvasOp::Op(
                crate::ir::draw_op::DrawOp::DrawSubtreePicture { .. },
            )
            | crate::script::canvas_op::CanvasOp::RuntimeEffect { .. } => {}
            other => lower_canvas_op(&mut builder, other, &mut state)?,
        }
    }

    builder.push(crate::ir::draw_op::DrawOp::RestoreToCount { count: 1 });
    Ok(builder.finish())
}
