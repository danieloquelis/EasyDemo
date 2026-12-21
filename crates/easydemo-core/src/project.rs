//! On-disk project model.
//!
//! A project is a directory (`<name>.easydemo/`) containing:
//! - `project.json`  — this model (recording metadata + edit state)
//! - `screen.mov`    — raw screen capture, no cursor baked in
//! - `cursor.json`   — cursor samples ([`crate::cursor::CursorTrack`])
//! - `system.m4a`    — optional system audio
//! - `mic.m4a`       — optional microphone
//! - `camera.mov`    — optional webcam

use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::Context as _;
use serde::{Deserialize, Serialize};

use crate::cursor::CursorTrack;
use crate::captions::Transcript;
use crate::style::EditStyle;
use crate::timeline::Timeline;

pub const PROJECT_FILE: &str = "project.json";
pub const SCREEN_FILE: &str = "screen.mov";
pub const CURSOR_FILE: &str = "cursor.json";
pub const SYSTEM_AUDIO_FILE: &str = "system.m4a";
pub const MIC_FILE: &str = "mic.m4a";
pub const CAMERA_FILE: &str = "camera.mov";
pub const PROJECT_EXT: &str = "easydemo";

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CaptureSource {
    Display { display_id: u32, name: String },
    Window { window_id: u32, app: String, title: String },
    Area { display_id: u32, x: f64, y: f64, width: f64, height: f64 },
}

impl CaptureSource {
    pub fn label(&self) -> String {
        match self {
            CaptureSource::Display { name, .. } => name.clone(),
            CaptureSource::Window { app, .. } => app.clone(),
            CaptureSource::Area { .. } => "Area".into(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct RecordingMeta {
    pub source: CaptureSource,
    /// Pixel size of `screen.mov`.
    pub width: u32,
    pub height: u32,
    /// Seconds.
    pub duration: f64,
    pub fps: u32,
    /// Captured region in global screen points (top-left origin), used to map cursor samples.
    pub region: Rect,
    pub has_system_audio: bool,
    pub has_mic: bool,
    pub has_camera: bool,
    /// Camera start offset relative to screen start (seconds).
    #[serde(default)]
    pub camera_offset: f64,
    /// Radius of the recorded window's own rounded corners, in `screen.mov` pixels. The video has
    /// no alpha, so those corners are black and must always be masked.
    #[serde(default)]
    pub corner_px: f64,
    /// Unix timestamp (seconds) the recording was made.
    pub created_at: i64,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Rect {
    pub fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self { x, y, width, height }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Project {
    pub version: u32,
    pub name: String,
    pub recording: RecordingMeta,
    #[serde(default)]
    pub style: EditStyle,
    #[serde(default)]
    pub timeline: Timeline,
    /// What was said, once captions were made.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transcript: Option<Arc<Transcript>>,
}

impl Project {
    pub fn new(name: String, recording: RecordingMeta) -> Self {
        let timeline = Timeline::new(recording.duration);
        Self { version: 1, name, recording, style: EditStyle::default(), timeline, transcript: None }
    }

    pub fn load(dir: &Path) -> anyhow::Result<Self> {
        let path = dir.join(PROJECT_FILE);
        let data = std::fs::read(&path).with_context(|| format!("reading {}", path.display()))?;
        let mut v: serde_json::Value = serde_json::from_slice(&data)?;
        upgrade_camera(&mut v);
        Ok(serde_json::from_value(v)?)
    }

    /// Only the name of the project in `dir`, without reading its style and timeline.
    pub fn name_in(dir: &Path) -> Option<String> {
        #[derive(Deserialize)]
        struct Named {
            name: String,
        }
        let data = std::fs::read(dir.join(PROJECT_FILE)).ok()?;
        serde_json::from_slice::<Named>(&data).ok().map(|n| n.name).filter(|n| !n.trim().is_empty())
    }

    pub fn save(&self, dir: &Path) -> anyhow::Result<()> {
        std::fs::create_dir_all(dir)?;
        let tmp = dir.join(".project.json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
        std::fs::rename(&tmp, dir.join(PROJECT_FILE))?;
        Ok(())
    }
}

/// Early projects stored the camera as a corner and a shape name.
fn upgrade_camera(v: &mut serde_json::Value) {
    let Some(cam) = v.pointer_mut("/style/camera").and_then(|c| c.as_object_mut()) else { return };
    if let Some(corner) = cam.remove("corner") {
        let corner = corner.as_str().unwrap_or("bottom_right");
        cam.entry("x").or_insert((corner.ends_with("right") as u8 as f64).into());
        cam.entry("y").or_insert((corner.starts_with("bottom") as u8 as f64).into());
    }
    if let Some(shape) = cam.remove("shape") {
        let r = match shape.as_str() {
            Some("circle") => 1.0,
            Some("square") => 0.0,
            _ => 0.36,
        };
        cam.entry("roundness").or_insert(r.into());
    }
}

/// Helper to resolve the files of a project directory.
#[derive(Clone, Debug)]
pub struct ProjectPaths {
    pub dir: PathBuf,
}

impl ProjectPaths {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }
    pub fn project(&self) -> PathBuf {
        self.dir.join(PROJECT_FILE)
    }
    pub fn screen(&self) -> PathBuf {
        self.dir.join(SCREEN_FILE)
    }
    pub fn cursor(&self) -> PathBuf {
        self.dir.join(CURSOR_FILE)
    }
    pub fn system_audio(&self) -> PathBuf {
        self.dir.join(SYSTEM_AUDIO_FILE)
    }
    pub fn mic(&self) -> PathBuf {
        self.dir.join(MIC_FILE)
    }
    pub fn camera(&self) -> PathBuf {
        self.dir.join(CAMERA_FILE)
    }
    pub fn load_cursor(&self) -> anyhow::Result<CursorTrack> {
        let p = self.cursor();
        if !p.exists() {
            return Ok(CursorTrack::default());
        }
        Ok(serde_json::from_slice(&std::fs::read(p)?)?)
    }
}

/// Default location for new recordings: `~/Movies/EasyDemo`.
pub fn default_library_dir() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    let movies = home.join("Movies");
    // Inside the sandbox this is a link to the real folder.
    movies.canonicalize().unwrap_or(movies).join("EasyDemo")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upgrades_old_camera_fields() {
        let mut v = serde_json::json!({"style": {"camera": {"corner": "top_right", "shape": "circle", "size": 0.2}}});
        upgrade_camera(&mut v);
        let cam: crate::style::CameraStyle = serde_json::from_value(v["style"]["camera"].clone()).unwrap();
        assert_eq!((cam.x, cam.y, cam.roundness, cam.size), (1.0, 0.0, 1.0, 0.2));
    }
}
