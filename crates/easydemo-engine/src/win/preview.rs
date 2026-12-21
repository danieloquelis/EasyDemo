//! Camera picture (not written yet) and microphone level.

use anyhow::bail;

/// The live camera picture for the camera window.
pub struct CameraPreview {
    id: String,
    running: std::sync::Mutex<Option<super::camera::Listening>>,
    latest: std::sync::Arc<parking_lot::Mutex<Option<image::RgbaImage>>>,
}

impl CameraPreview {
    pub fn new(device_id: &str) -> anyhow::Result<Self> {
        Ok(Self { id: device_id.into(), running: Default::default(), latest: Default::default() })
    }

    pub fn start(&self) {
        match super::camera::preview(&self.id, self.latest.clone()) {
            Ok(l) => *self.running.lock().unwrap() = Some(l),
            Err(e) => log::warn!("camera preview: {e:#}"),
        }
    }

    /// The newest picture as BGRA, if there is one since the last call.
    pub fn take_picture(&self) -> Option<image::RgbaImage> {
        self.latest.lock().take()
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
