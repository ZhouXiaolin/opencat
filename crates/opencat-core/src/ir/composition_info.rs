use crate::media::AudioPlan;

#[derive(Clone, Debug, Default)]
pub struct CompositionInfo {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub duration: f64,
    pub audio_plan: AudioPlan,
}
