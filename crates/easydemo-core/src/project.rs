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

use anyhow::Context as _;
use serde::{Deserialize, Serialize};

use crate::cursor::CursorTrack;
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
}

impl Project {
    pub fn new(name: String, recording: RecordingMeta) -> Self {
        let timeline = Timeline::new(recording.duration);
        Self { version: 1, name, recording, style: EditStyle::default(), timeline }
    }

    pub fn load(dir: &Path) -> anyhow::Result<Self> {
        let path = dir.join(PROJECT_FILE);
        let data = std::fs::read(&path).with_context(|| format!("reading {}", path.display()))?;
        Ok(serde_json::from_slice(&data)?)
    }

    pub fn save(&self, dir: &Path) -> anyhow::Result<()> {
        std::fs::create_dir_all(dir)?;
        let tmp = dir.join(".project.json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
        std::fs::rename(&tmp, dir.join(PROJECT_FILE))?;
        Ok(())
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
    home.join("Movies").join("EasyDemo")
}
