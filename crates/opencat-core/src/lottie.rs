
use crate::probe::catalog::VideoInfoMeta;

#[derive(Debug, Clone, PartialEq)]
pub struct LottieMeta {
    pub width: u32,
    pub height: u32,
    pub fps: f32,
    pub in_frame: f32,
    pub out_frame: f32,
    pub dependencies: Vec<String>,
}

impl LottieMeta {
    pub fn duration_frames(&self) -> u32 {
        ((self.out_frame - self.in_frame).max(1.0)).round() as u32
    }

    pub fn duration_secs(&self) -> f64 {
        self.duration_frames() as f64 / self.fps.max(1.0) as f64
    }
}

pub fn resolve_lottie_frame(
    request: &crate::media::VideoFrameRequest,
    meta: &LottieMeta,
) -> Option<f32> {
    if !request.is_visible() {
        return None;
    }
    let info = VideoInfoMeta {
        width: meta.width,
        height: meta.height,
        duration_micros: crate::time::optional_secs_to_duration_micros(Some(meta.duration_secs())),
        color_matrix: None,
    };
    let time_secs = request.resolve_time_secs(&info);
    let frame = meta.in_frame + time_secs as f32 * meta.fps;
    Some(frame.clamp(meta.in_frame, (meta.out_frame - 1.0).max(meta.in_frame)))
}
