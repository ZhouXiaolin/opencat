
pub use crate::time::{duration_secs_to_frames, frames_to_duration_secs};

#[derive(Debug, Clone, Copy)]
pub struct FrameCtx {
    pub frame: u32,
    pub fps: u32,
    pub width: i32,
    pub height: i32,
    pub frames: u32,
}

impl FrameCtx {
    pub fn time_secs(&self) -> f64 {
        frames_to_duration_secs(self.frame, self.fps)
    }

    pub fn duration_secs(&self) -> f64 {
        frames_to_duration_secs(self.frames, self.fps)
    }

    pub fn time_micros(&self) -> crate::time::TimestampMicros {
        crate::time::frames_to_timestamp_micros(
            crate::time::FrameIndex(self.frame),
            crate::time::RationalFrameRate::integer(self.fps),
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ScriptFrameCtx {
    pub frame: u32,
    pub fps: u32,
    pub total_frames: u32,
    pub current_frame: u32,
    pub scene_frames: u32,
    pub time_secs: f64,
    pub total_duration_secs: f64,
    pub current_time_secs: f64,
    pub scene_duration_secs: f64,
    pub width: i32,
    pub height: i32,
    pub scene_start_frame: u32,
    pub scene_start_secs: f64,
}

impl ScriptFrameCtx {
    pub fn global(frame_ctx: &FrameCtx) -> Self {
        Self {
            frame: frame_ctx.frame,
            fps: frame_ctx.fps,
            total_frames: frame_ctx.frames,
            current_frame: frame_ctx.frame,
            scene_frames: frame_ctx.frames,
            time_secs: frame_ctx.time_secs(),
            total_duration_secs: frame_ctx.duration_secs(),
            current_time_secs: frame_ctx.time_secs(),
            scene_duration_secs: frame_ctx.duration_secs(),
            width: frame_ctx.width,
            height: frame_ctx.height,
            scene_start_frame: 0,
            scene_start_secs: 0.0,
        }
    }

    pub fn for_window(
        frame_ctx: &FrameCtx,
        start_frame: u32,
        start_secs: f64,
        scene_frames: u32,
    ) -> Self {
        let max_local_frame = scene_frames.saturating_sub(1);
        let current_frame = frame_ctx
            .frame
            .saturating_sub(start_frame)
            .min(max_local_frame);
        Self {
            frame: frame_ctx.frame,
            fps: frame_ctx.fps,
            total_frames: frame_ctx.frames,
            current_frame,
            scene_frames,
            time_secs: frame_ctx.time_secs(),
            total_duration_secs: frame_ctx.duration_secs(),
            current_time_secs: (frame_ctx.time_secs() - start_secs).max(0.0),
            scene_duration_secs: frames_to_duration_secs(scene_frames, frame_ctx.fps),
            width: frame_ctx.width,
            height: frame_ctx.height,
            scene_start_frame: start_frame,
            scene_start_secs: start_secs,
        }
    }
}
