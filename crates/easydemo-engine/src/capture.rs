//! Recording: what to record and with which devices, and the project made from it.

use std::path::{Path, PathBuf};

use easydemo_core::cursor::{CursorSample, CursorShape, CursorTrack};
use easydemo_core::project::{Project, ProjectPaths, RecordingMeta};

pub use crate::sys::capture::Recorder;
#[cfg(target_os = "windows")]
pub use crate::sys::desktop::show_icons_left_hidden;
#[cfg(target_os = "windows")]
pub use crate::sys::wgc::ask_for_access;

#[derive(Clone, Debug, PartialEq)]
pub enum CaptureTarget {
    Display { display_id: u32 },
    Window { window_id: u32 },
    /// Area in global points (top-left origin) on a given display.
    Area { display_id: u32, x: f64, y: f64, width: f64, height: f64 },
}

#[derive(Clone, Debug, PartialEq, Default)]
pub enum SystemAudio {
    #[default]
    Off,
    All,
    /// Only these apps (bundle identifiers).
    Apps(Vec<String>),
}

#[derive(Clone, Debug)]
pub struct RecordOptions {
    pub target: CaptureTarget,
    pub system_audio: SystemAudio,
    /// Microphone device id (see [`crate::content::list_microphones`]).
    pub mic: Option<String>,
    /// Camera device unique id.
    pub camera: Option<String>,
    pub fps: u32,
    /// Exclude Finder's desktop icon windows from display/area captures.
    pub hide_desktop_icons: bool,
    /// Project directory to create (e.g. `~/Movies/EasyDemo/Recording 1.easydemo`).
    pub project_dir: PathBuf,
}

/// Start without a camera or microphone that hasn't delivered anything by then.
pub(crate) const DEVICE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(6);

/// What happened to the microphone samples, to notice lost audio.
#[derive(Default, Debug)]
pub(crate) struct MicStats {
    /// Seconds after the start of the video.
    pub first: Option<f64>,
    pub last: f64,
    pub written: u64,
    pub dropped: u64,
}

impl MicStats {
    pub fn add(&mut self, written: bool, t: f64) {
        if written {
            self.first.get_or_insert(t);
            self.last = t;
            self.written += 1;
        } else {
            self.dropped += 1;
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct RawCursor {
    pub host: f64,
    pub x: f64,
    pub y: f64,
    pub down: bool,
    pub shape: CursorShape,
}

/// Write the pointer and the project once all files are complete. `t0` is the time of the first
/// video frame and `camera_start` the time of the first camera frame, on the same clock.
pub(crate) fn save_project(
    dir: &Path,
    meta: RecordingMeta,
    pointer: &[RawCursor],
    t0: f64,
    camera_start: Option<anyhow::Result<f64>>,
) -> anyhow::Result<Project> {
    let paths = ProjectPaths::new(dir);
    let track = CursorTrack {
        samples: pointer
            .iter()
            .filter(|c| c.host >= t0 - 0.05)
            .map(|c| CursorSample { t: (c.host - t0).max(0.0), x: c.x, y: c.y, down: c.down, shape: c.shape })
            .collect(),
    };
    std::fs::write(paths.cursor(), serde_json::to_vec(&track)?)?;

    let (has_camera, camera_offset) = match camera_start {
        Some(Ok(start)) if paths.camera().exists() => (true, start - t0),
        Some(Err(e)) => {
            log::warn!("camera: {e:#}");
            (false, 0.0)
        }
        _ => (false, 0.0),
    };
    let name = dir.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "Recording".into());
    let created_at =
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    let mut project = Project::new(name, RecordingMeta { has_camera, camera_offset, created_at, ..meta });
    project.timeline.auto_zooms(&track.clicks());
    project.save(dir)?;
    Ok(project)
}
