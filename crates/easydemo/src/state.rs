//! Global application state shared by the recorder windows.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Instant;

use easydemo_core::project::Project;
use easydemo_engine::camera::{CameraInfo, list_cameras};
use easydemo_engine::capture::{CaptureTarget, RecordOptions, Recorder, SystemAudio};
use easydemo_engine::content::{AppInfo, Content, MicInfo, WindowInfo, apps_with_windows, list_content, list_microphones};
use gpui::{AnyWindowHandle, Global};

use crate::settings::Settings;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Display,
    Window,
    Area,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PopoverKind {
    Camera,
    Mic,
    Sound,
    Settings,
    Library,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Selection {
    None,
    Display(u32),
    Window(WindowInfo),
    /// Global points.
    Area { display_id: u32, x: f64, y: f64, w: f64, h: f64 },
}

pub enum RecCmd {
    Stop(Sender<anyhow::Result<Project>>),
    Cancel,
}

pub struct RecordingHandle {
    pub tx: Sender<RecCmd>,
    /// None while the camera and microphone are still starting.
    pub started: Option<Instant>,
    #[allow(dead_code)]
    pub paused_total: f64,
    pub project_dir: PathBuf,
    pub target: CaptureTarget,
}

#[derive(Default)]
pub struct WindowHandles {
    pub bar: Option<AnyWindowHandle>,
    /// Live camera picture.
    pub camera: Option<AnyWindowHandle>,
    /// Camera the preview was opened for, also when that failed.
    pub camera_for: Option<String>,
    pub popover: Option<(PopoverKind, AnyWindowHandle)>,
    pub overlays: Vec<AnyWindowHandle>,
    pub hud: Option<AnyWindowHandle>,
    pub highlight: Option<AnyWindowHandle>,
    pub countdown: Option<AnyWindowHandle>,
}

pub struct AppState {
    pub settings: Settings,
    pub content: Content,
    pub mics: Vec<MicInfo>,
    pub cameras: Vec<CameraInfo>,
    pub mode: Option<Mode>,
    pub selection: Selection,
    pub recording: Option<RecordingHandle>,
    pub windows: WindowHandles,
    pub permission_error: Option<String>,
}

impl Global for AppState {}

impl AppState {
    pub fn new() -> Self {
        let mut s = Self {
            settings: Settings::load(),
            content: Content::default(),
            mics: Vec::new(),
            cameras: Vec::new(),
            mode: None,
            selection: Selection::None,
            recording: None,
            windows: WindowHandles::default(),
            permission_error: None,
        };
        s.refresh();
        s
    }

    pub fn refresh(&mut self) {
        // Asking for content without access makes macOS prompt, so check quietly first.
        let content = if crate::platform::screen_access_granted() {
            list_content()
        } else {
            Err(anyhow::anyhow!("screen recording permission not granted"))
        };
        match content {
            Ok(mut c) => {
                if crate::testpattern::only() {
                    c.windows.retain(|w| w.title.contains(crate::testpattern::TITLE));
                }
                // Self-test guard: only windows of this app can be listed or recorded.
                if let Ok(app) = std::env::var("EASYDEMO_ONLY_APP") {
                    c.windows.retain(|w| w.app == app);
                }
                // Same guard by title, for apps with several windows (a browser, for example).
                if let Ok(title) = std::env::var("EASYDEMO_ONLY_TITLE") {
                    c.windows.retain(|w| w.title.contains(&title));
                }
                self.content = c;
                self.permission_error = None;
            }
            Err(e) => self.permission_error = Some(e.to_string()),
        }
        self.mics = list_microphones();
        self.cameras = list_cameras();
    }

    /// The window in front at the middle of an area, or the first one on a display.
    pub fn frontmost_in(&self, target: &CaptureTarget) -> Option<&WindowInfo> {
        let inside = |r: (f64, f64, f64, f64), x: f64, y: f64| x >= r.0 && y >= r.1 && x < r.0 + r.2 && y < r.1 + r.3;
        // `windows` is sorted front to back.
        self.content.windows.iter().find(|w| match target {
            CaptureTarget::Window { window_id } => w.id == *window_id,
            CaptureTarget::Area { x, y, width, height, .. } => inside(w.frame, x + width / 2.0, y + height / 2.0),
            CaptureTarget::Display { display_id } => self.content.displays.iter().any(|d| {
                d.id == *display_id && inside(d.frame, w.frame.0 + w.frame.2 / 2.0, w.frame.1 + w.frame.3 / 2.0)
            }),
        })
    }

    pub fn audio_apps(&self) -> Vec<AppInfo> {
        apps_with_windows(&self.content)
    }

    pub fn mic_label(&self) -> String {
        match &self.settings.mic {
            None => "No microphone".into(),
            Some(id) => self
                .mics
                .iter()
                .find(|m| &m.id == id)
                .map(|m| short_name(&m.name))
                .unwrap_or_else(|| "Microphone".into()),
        }
    }

    pub fn camera_label(&self) -> String {
        match &self.settings.camera {
            None => "No camera".into(),
            Some(id) => self.cameras.iter().find(|c| &c.id == id).map(|c| short_name(&c.name)).unwrap_or_else(|| "Camera".into()),
        }
    }

    pub fn sound_label(&self) -> String {
        let s = &self.settings;
        if !s.system_audio {
            return "No system audio".into();
        }
        if s.system_audio_all {
            return "System audio".into();
        }
        match s.system_audio_apps.len() {
            0 => "No apps selected".into(),
            1 => "Sound from 1 app".into(),
            n => format!("Sound from {n} apps"),
        }
    }

    pub fn system_audio_mode(&self) -> SystemAudio {
        let s = &self.settings;
        if !s.system_audio {
            SystemAudio::Off
        } else if s.system_audio_all {
            SystemAudio::All
        } else if s.system_audio_apps.is_empty() {
            SystemAudio::Off
        } else {
            SystemAudio::Apps(s.system_audio_apps.clone())
        }
    }

    pub fn main_display_id(&self) -> Option<u32> {
        self.content.displays.first().map(|d| d.id)
    }

    /// Target for the current selection, if complete.
    pub fn target(&self) -> Option<CaptureTarget> {
        match &self.selection {
            Selection::None => None,
            Selection::Display(id) => Some(CaptureTarget::Display { display_id: *id }),
            Selection::Window(w) => Some(CaptureTarget::Window { window_id: w.id }),
            Selection::Area { display_id, x, y, w, h } => {
                Some(CaptureTarget::Area { display_id: *display_id, x: *x, y: *y, width: *w, height: *h })
            }
        }
    }

    pub fn new_project_dir(&self, label: &str) -> PathBuf {
        let dir = self.settings.library_dir();
        let now = crate::platform::date_for_file_name();
        let base = format!("{} {}", sanitize(label), now);
        let mut p = dir.join(format!("{base}.{}", easydemo_core::project::PROJECT_EXT));
        let mut i = 2;
        while p.exists() {
            p = dir.join(format!("{base} {i}.{}", easydemo_core::project::PROJECT_EXT));
            i += 1;
        }
        p
    }
}

fn short_name(s: &str) -> String {
    let s = s.replace(" Microphone", "").replace(" Camera", "");
    if s.chars().count() > 22 { format!("{}…", s.chars().take(21).collect::<String>()) } else { s }
}

fn sanitize(s: &str) -> String {
    // Windows allows fewer characters than macOS. Keep projects usable on both.
    let s: String = s.chars().map(|c| if c.is_control() || r#"/\:*?"<>|"#.contains(c) { '-' } else { c }).collect();
    s.trim_end_matches(['.', ' ']).to_string()
}

/// Start a recording on a dedicated thread that owns the [`Recorder`].
/// Start recording on its own thread. The receiver reports when it is running or failed.
pub fn spawn_recording(opts: RecordOptions) -> anyhow::Result<(RecordingHandle, Receiver<anyhow::Result<()>>)> {
    let (ready_tx, ready_rx) = channel::<anyhow::Result<()>>();
    let (tx, rx): (Sender<RecCmd>, Receiver<RecCmd>) = channel();
    let project_dir = opts.project_dir.clone();
    let target = opts.target.clone();
    if std::env::var_os("EASYDEMO_FAKE_RECORD").is_some() {
        // Test hook: no screen capture; stopping produces a synthetic project.
        let dir = project_dir.clone();
        let started = Instant::now();
        std::thread::Builder::new().name("recorder".into()).spawn(move || {
            if let Ok(RecCmd::Stop(reply)) = rx.recv() {
                let secs = started.elapsed().as_secs_f64().max(3.0);
                let _ = reply.send(easydemo_engine::synth::make_synthetic_project(&dir, secs, true));
            }
        })?;
        let _ = ready_tx.send(Ok(()));
        return Ok((RecordingHandle { tx, started: None, paused_total: 0.0, project_dir, target }, ready_rx));
    }
    std::thread::Builder::new().name("recorder".into()).spawn(move || match Recorder::start(opts) {
        Ok(rec) => {
            let _ = ready_tx.send(Ok(()));
            match rx.recv() {
                Ok(RecCmd::Stop(reply)) => {
                    let _ = reply.send(rec.stop());
                }
                Ok(RecCmd::Cancel) | Err(_) => rec.cancel(),
            }
        }
        Err(e) => {
            let _ = ready_tx.send(Err(e));
        }
    })?;
    Ok((RecordingHandle { tx, started: None, paused_total: 0.0, project_dir, target }, ready_rx))
}

#[cfg(test)]
mod tests {
    #[test]
    fn names_work_on_both_systems() {
        assert_eq!(super::sanitize("Demo: what's new?"), "Demo- what's new-");
        assert_eq!(super::sanitize("a/b\\c*d\"e<f>g|h. "), "a-b-c-d-e-f-g-h");
        assert_eq!(super::sanitize("Résumé 2026"), "Résumé 2026");
    }
}
