use super::EncoderError;

pub(super) trait PcmSample: Copy {
    fn to_faac_word(self) -> i32;
}

impl PcmSample for f32 {
    fn to_faac_word(self) -> i32 {
        self.to_bits() as i32
    }
}

impl PcmSample for i16 {
    fn to_faac_word(self) -> i32 {
        (self as f32).to_bits() as i32
    }
}

pub(super) struct SampleWords {
    words: Vec<i32>,
}

impl SampleWords {
    pub(super) fn with_capacity(capacity: usize) -> Self {
        Self {
            words: Vec::with_capacity(capacity),
        }
    }

    pub(super) fn clear(&mut self) {
        self.words.clear();
    }

    pub(super) fn fill_from_interleaved<T: PcmSample>(&mut self, input: &[T]) {
        self.words.clear();
        self.words
            .extend(input.iter().copied().map(PcmSample::to_faac_word));
    }

    pub(super) fn fill_validated<T: PcmSample>(
        &mut self,
        input: &[T],
        channels: u32,
    ) -> Result<(), EncoderError> {
        validate_interleaved_len(input.len(), channels)?;
        self.fill_from_interleaved(input);
        Ok(())
    }

    pub(super) fn as_slice(&self) -> &[i32] {
        &self.words
    }
}

pub(super) fn validate_interleaved_len(samples: usize, channels: u32) -> Result<(), EncoderError> {
    if samples == 0 {
        return Err(EncoderError::EmptyInput);
    }
    if samples.is_multiple_of(channels as usize) {
        return Ok(());
    }

    Err(EncoderError::InvalidInputLength { samples, channels })
}
