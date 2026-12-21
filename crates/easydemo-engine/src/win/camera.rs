//! Cameras. Not written yet.

use std::path::Path;

use anyhow::bail;

#[derive(Clone, Debug, PartialEq)]
pub struct CameraInfo {
    pub id: String,
    pub name: String,
}

pub fn list_cameras() -> Vec<CameraInfo> {
    Vec::new()
}

/// Windows doesn't ask desktop apps one by one: there is one switch for all of them.
pub fn camera_permission() -> Option<bool> {
    Some(true)
}

pub fn microphone_permission() -> Option<bool> {
    Some(true)
}

pub fn request_camera_permission() -> bool {
    true
}

pub fn request_microphone_permission() -> bool {
    true
}

pub struct CameraRecorder {}

impl CameraRecorder {
    pub fn start(_device_id: &str, _path: &Path) -> anyhow::Result<Self> {
        bail!("the camera isn't supported on Windows yet")
    }

    pub fn warmed_up(&self) -> bool {
        true
    }

    /// Time of the first picture.
    pub fn stop(self) -> anyhow::Result<f64> {
        bail!("no camera")
    }
}
