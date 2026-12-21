//! Pieces of interleaved stereo f32 sound (48 kHz) with their time.

use crate::media::CHANNELS;

pub struct PcmFormat;

pub struct PcmChunk {
    pub(crate) samples: Vec<f32>,
    pub(crate) channels: u32,
    /// Seconds.
    pub(crate) pts: f64,
}

impl PcmFormat {
    pub fn stereo_f32() -> anyhow::Result<Self> {
        Ok(Self)
    }

    /// `samples` is interleaved stereo; `pts` is the time of the first frame.
    pub fn sample_buffer(&self, samples: &[f32], pts: f64) -> anyhow::Result<PcmChunk> {
        Ok(PcmChunk { samples: samples.to_vec(), channels: CHANNELS as u32, pts })
    }
}
