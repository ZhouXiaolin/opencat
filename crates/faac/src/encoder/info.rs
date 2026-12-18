#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EncodeInfo {
    pub sample_rate: u32,
    pub channels: u32,
    pub samples_per_channel: u32,
    pub input_samples: u32,
    pub max_output_bytes: u32,
}

impl EncodeInfo {
    pub(super) fn from_open_info(
        sample_rate: u32,
        channels: u32,
        open_info: &crate::frame::OpenInfo,
    ) -> Self {
        Self {
            sample_rate,
            channels,
            samples_per_channel: open_info.input_samples / channels,
            input_samples: open_info.input_samples,
            max_output_bytes: open_info.max_output_bytes,
        }
    }
}
