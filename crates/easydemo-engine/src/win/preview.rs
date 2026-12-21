//! Camera picture (not written yet) and microphone level.

use anyhow::bail;

pub struct CameraPreview {}

impl CameraPreview {
    pub fn new(_device_id: &str) -> anyhow::Result<Self> {
        bail!("the camera isn't supported on Windows yet")
    }

    pub fn start(&self) {}

    /// The newest picture as BGRA, if there is one since the last call.
    pub fn take_picture(&self) -> Option<image::RgbaImage> {
        None
    }
}

/// How loud the microphone is, for the meter in the record bar.
pub struct MicMeter {
    id: String,
    peak: std::sync::Arc<std::sync::atomic::AtomicU32>,
    capture: std::sync::Mutex<Option<super::wasapi::AudioCapture>>,
}

impl MicMeter {
    pub fn new(device_id: &str) -> anyhow::Result<Self> {
        Ok(Self { id: device_id.into(), peak: Default::default(), capture: Default::default() })
    }

    pub fn start(&self) {
        use std::sync::atomic::Ordering;
        let peak = self.peak.clone();
        let started = super::wasapi::AudioCapture::start(
            super::wasapi::Source::Mic(self.id.clone()),
            Box::new(move |samples, _, _| {
                let loudest = samples.iter().fold(0f32, |m, s| m.max(s.abs()));
                // Bits of positive floats sort like the numbers.
                peak.fetch_max(loudest.to_bits(), Ordering::Relaxed);
            }),
        );
        match started {
            Ok(c) => *self.capture.lock().unwrap() = Some(c),
            Err(e) => log::warn!("microphone meter: {e:#}"),
        }
    }

    /// The loudest sample since the last call, 0 to 1.
    pub fn take_peak(&self) -> f32 {
        f32::from_bits(self.peak.swap(0, std::sync::atomic::Ordering::Relaxed))
    }
}
