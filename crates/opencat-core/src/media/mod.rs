//! Pure timeline-to-media-time semantics.

pub mod audio_plan;
pub mod types;

pub use audio_plan::{AudioPlan, AudioSegment, collect_audio_plan};
pub use types::{
    TARGET_SIZE_ALIGN, VideoColorMatrix, VideoFrameRequest, VideoFrameTiming, quantize_bucket,
    quantize_pts_from_micros, quantize_target_size,
};
