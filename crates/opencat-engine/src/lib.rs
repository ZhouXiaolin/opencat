
#![feature(portable_simd)]

pub mod fonts;
pub mod gpu;
pub mod media;
pub mod pipeline;
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
pub mod present;
pub mod probe;
pub mod render;
pub mod resource;
pub mod script;

pub use crate::render::frame::{ConsumerError, MediaError, execute_render_frame};
pub use crate::resource::loader::{EngineAssetHandle, EngineLoader};

pub type EnginePipeline = crate::pipeline::EnginePipelineHost;
