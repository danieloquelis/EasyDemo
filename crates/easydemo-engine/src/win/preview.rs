//! Camera picture and microphone level. Not written yet.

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

pub struct MicMeter {}

impl MicMeter {
    pub fn new(_device_id: &str) -> anyhow::Result<Self> {
        bail!("the microphone isn't supported on Windows yet")
    }

    pub fn start(&self) {}

    /// Loudest sample since the last call, 0..1.
    pub fn take_peak(&self) -> f32 {
        0.0
    }
}
