use anyhow::Result;

use crate::ir::{CompositionInfo, RenderFrame};
use crate::script::js_context::JsContext;

pub mod default;
pub mod frame;
pub mod inspect;
pub use default::DefaultPipeline;
pub use inspect::FrameElementRect;

pub trait Pipeline {
    type Scripts: JsContext;

    fn info(&self) -> &CompositionInfo;
    fn render_frame(&mut self, idx: u32) -> Result<RenderFrame>;
}
