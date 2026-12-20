//! Webcam recording (AVCaptureSession → camera.mov). Implemented in a later milestone.

use std::path::Path;

pub struct CameraRecorder;

impl CameraRecorder {
    pub fn start(_device_id: &str, _path: &Path) -> anyhow::Result<Self> {
        anyhow::bail!("camera capture not implemented yet")
    }
    /// Stop recording. Returns the host time (seconds) of the first camera frame.
    pub fn stop(self) -> anyhow::Result<f64> {
        anyhow::bail!("camera capture not implemented yet")
    }
}
