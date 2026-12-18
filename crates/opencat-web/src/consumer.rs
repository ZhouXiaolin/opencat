use opencat_core::ir::RenderFrame;
use opencat_core::ir::draw_encoding::encode_ir_envelope;
use opencat_core::ir::draw_frame::DrawFrameScratch;

#[derive(Debug)]
pub struct WebConsumeError(pub String);

impl std::fmt::Display for WebConsumeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl std::error::Error for WebConsumeError {}

pub(crate) fn encode_render_frame_envelope(
    render_frame: &mut RenderFrame,
    scratch: &mut DrawFrameScratch,
) -> Result<Vec<u8>, WebConsumeError> {
    opencat_core::ir::draw_encoding::intern_image_strings(&mut render_frame.draw);
    encode_ir_envelope(render_frame, scratch).map_err(|e| WebConsumeError(e.0))
}
