
use crate::probe::catalog::VideoInfoMeta;
use crate::time::{DurationMicros, TimestampMicros, secs_to_micros, timestamp_micros_to_secs};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum VideoColorMatrix {
    Bt601,
    Bt709,
}

impl VideoColorMatrix {
    pub fn parse_token(value: &str) -> Option<Option<Self>> {
        match value {
            "auto" | "" => Some(None),
            "bt601" => Some(Some(Self::Bt601)),
            "bt709" => Some(Some(Self::Bt709)),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoFrameTiming {
    pub timeline_start_secs: f64,
    pub timeline_duration_secs: Option<f64>,
    pub media_start_secs: f64,
    pub playback_rate: f64,
    pub looping: bool,
    pub color_matrix: Option<VideoColorMatrix>,
    #[serde(default)]
    pub hide_after_end: bool,
}

impl std::hash::Hash for VideoFrameTiming {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.timeline_start_secs.to_bits().hash(state);
        self.timeline_duration_secs.map(f64::to_bits).hash(state);
        self.media_start_secs.to_bits().hash(state);
        self.playback_rate.to_bits().hash(state);
        self.looping.hash(state);
        self.color_matrix.hash(state);
        self.hide_after_end.hash(state);
    }
}

impl Default for VideoFrameTiming {
    fn default() -> Self {
        Self {
            timeline_start_secs: 0.0,
            timeline_duration_secs: None,
            media_start_secs: 0.0,
            playback_rate: 1.0,
            looping: false,
            color_matrix: None,
            hide_after_end: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoFrameRequest {
    pub composition_time_secs: f64,
    pub timing: VideoFrameTiming,
}

impl VideoFrameRequest {
    pub fn resolve_time_secs(&self, info: &VideoInfoMeta) -> f64 {
        timestamp_micros_to_secs(self.resolve_time_micros(info).0)
    }

    pub fn resolve_time_micros(&self, info: &VideoInfoMeta) -> TimestampMicros {
        let elapsed_secs = self.timeline_elapsed_secs();
        let media_start = self.timing.media_start_secs.max(0.0);
        let rate = if self.timing.playback_rate.is_finite() && self.timing.playback_rate > 0.0 {
            self.timing.playback_rate
        } else {
            1.0
        };

        if !self.timing.looping {
            let raw = media_start + elapsed_secs * rate;
            return clamp_video_time_micros(raw, info.duration_micros);
        }

        match info.duration_micros {
            Some(DurationMicros(duration_us)) if duration_us > 0 => {
                let duration_secs = timestamp_micros_to_secs(duration_us);
                if duration_secs > media_start {
                    let playable = duration_secs - media_start;
                    let wrapped = (elapsed_secs * rate) % playable;
                    TimestampMicros(secs_to_micros(media_start + wrapped))
                } else {
                    clamp_video_time_micros(media_start + elapsed_secs * rate, info.duration_micros)
                }
            }
            _ => clamp_video_time_micros(media_start + elapsed_secs * rate, info.duration_micros),
        }
    }

    pub fn is_visible(&self) -> bool {
        let t = self.composition_time_secs + 1e-9;
        if t < self.timing.timeline_start_secs {
            return false;
        }
        match self.timing.timeline_duration_secs {
            Some(duration_secs) if duration_secs > 0.0 && self.timing.hide_after_end => {
                t < self.timing.timeline_start_secs + duration_secs
            }
            _ => true,
        }
    }

    fn timeline_elapsed_secs(&self) -> f64 {
        let raw_elapsed = (self.composition_time_secs - self.timing.timeline_start_secs).max(0.0);
        match self.timing.timeline_duration_secs {
            Some(duration_secs) if duration_secs > 0.0 => raw_elapsed.min(duration_secs),
            _ => raw_elapsed,
        }
    }
}

fn clamp_video_time_micros(time_secs: f64, duration: Option<DurationMicros>) -> TimestampMicros {
    let clamped_secs = time_secs.max(0.0);
    let micros = secs_to_micros(clamped_secs);
    match duration {
        Some(DurationMicros(d)) if d > 0 => TimestampMicros(micros.min(d)),
        _ => TimestampMicros(micros),
    }
}

pub const TARGET_SIZE_ALIGN: u32 = 16;

pub fn quantize_bucket(tw: u32, th: u32, max_w: u32, max_h: u32) -> Option<(u32, u32)> {
    if tw >= max_w && th >= max_h {
        return None;
    }
    let bucket = |v: u32, max: u32| -> u32 {
        if max <= TARGET_SIZE_ALIGN {
            return max;
        }
        let aligned = v.div_ceil(TARGET_SIZE_ALIGN) * TARGET_SIZE_ALIGN;
        aligned.clamp(TARGET_SIZE_ALIGN, max)
    };
    let qw = bucket(tw, max_w);
    let qh = bucket(th, max_h);
    if qw >= max_w && qh >= max_h {
        None
    } else {
        Some((qw, qh))
    }
}

pub fn quantize_target_size(requested: Option<(u32, u32)>, src: (u32, u32)) -> Option<(u32, u32)> {
    let (tw, th) = requested?;
    quantize_bucket(tw, th, src.0, src.1)
}

pub fn quantize_pts_from_micros(time_micros: u64) -> u64 {
    ((time_micros as f64 / 1_000_000.0).max(0.0) * 10_000.0).round() as u64
}
