//! Enumerate capturable displays, windows, apps and audio inputs.

use screencapturekit::audio_devices::AudioInputDevice;
use screencapturekit::prelude::*;

#[derive(Clone, Debug, PartialEq)]
pub struct DisplayInfo {
    pub id: u32,
    pub name: String,
    /// Global frame in points (top-left origin).
    pub frame: (f64, f64, f64, f64),
}

#[derive(Clone, Debug, PartialEq)]
pub struct WindowInfo {
    pub id: u32,
    pub title: String,
    pub app: String,
    pub bundle_id: String,
    pub pid: i32,
    pub frame: (f64, f64, f64, f64),
}

#[derive(Clone, Debug, PartialEq)]
pub struct AppInfo {
    pub pid: i32,
    pub name: String,
    pub bundle_id: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MicInfo {
    pub id: String,
    pub name: String,
    pub is_default: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Content {
    pub displays: Vec<DisplayInfo>,
    pub windows: Vec<WindowInfo>,
    pub apps: Vec<AppInfo>,
}

fn rect(r: screencapturekit::cg::CGRect) -> (f64, f64, f64, f64) {
    (r.origin.x, r.origin.y, r.size.width, r.size.height)
}

/// Bundle ids that never make sense as capture/audio sources.
const HIDDEN_BUNDLES: &[&str] = &[
    "com.apple.dock",
    "com.apple.WindowManager",
    "com.apple.controlcenter",
    "com.apple.notificationcenterui",
    "com.apple.systemuiserver",
    "com.apple.wallpaper.agent",
    "com.apple.Spotlight",
    "com.apple.TextInputMenuAgent",
    "com.apple.loginwindow",
];

pub fn list_content() -> anyhow::Result<Content> {
    let sc = SCShareableContent::create()
        .with_on_screen_windows_only(true)
        .with_exclude_desktop_windows(true)
        .get()
        .map_err(|e| anyhow::anyhow!("screen recording permission needed ({e})"))?;
    let own_pid = std::process::id() as i32;

    let mut displays: Vec<DisplayInfo> = sc
        .displays()
        .iter()
        .enumerate()
        .map(|(i, d)| DisplayInfo {
            id: d.display_id(),
            name: if i == 0 { "Main Display".into() } else { format!("Display {}", i + 1) },
            frame: rect(d.frame()),
        })
        .collect();
    displays.sort_by_key(|d| (d.frame.0 != 0.0 || d.frame.1 != 0.0) as u8);

    let mut windows = Vec::new();
    for w in sc.windows() {
        if w.window_layer() != 0 || !w.is_on_screen() {
            continue;
        }
        let Some(app) = w.owning_application() else { continue };
        if app.process_id() == own_pid {
            continue;
        }
        let bundle = app.bundle_identifier();
        if HIDDEN_BUNDLES.contains(&bundle.as_str()) {
            continue;
        }
        let f = rect(w.frame());
        if f.2 < 80.0 || f.3 < 60.0 {
            continue;
        }
        windows.push(WindowInfo {
            id: w.window_id(),
            title: w.title().unwrap_or_default(),
            app: app.application_name(),
            bundle_id: bundle,
            pid: app.process_id(),
            frame: f,
        });
    }

    let mut apps: Vec<AppInfo> = sc
        .applications()
        .iter()
        .filter(|a| a.process_id() != own_pid)
        .filter(|a| !a.application_name().is_empty() && !a.bundle_identifier().is_empty())
        .filter(|a| !HIDDEN_BUNDLES.contains(&a.bundle_identifier().as_str()))
        .map(|a| AppInfo { pid: a.process_id(), name: a.application_name(), bundle_id: a.bundle_identifier() })
        .collect();
    apps.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    apps.dedup_by(|a, b| a.bundle_id == b.bundle_id);

    Ok(Content { displays, windows, apps })
}

/// Apps that own at least one regular on-screen window (good candidates for audio capture).
pub fn apps_with_windows(content: &Content) -> Vec<AppInfo> {
    let mut out: Vec<AppInfo> = Vec::new();
    for w in &content.windows {
        if !out.iter().any(|a| a.bundle_id == w.bundle_id) {
            out.push(AppInfo { pid: w.pid, name: w.app.clone(), bundle_id: w.bundle_id.clone() });
        }
    }
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    out
}

pub fn list_microphones() -> Vec<MicInfo> {
    AudioInputDevice::list()
        .into_iter()
        .map(|d| MicInfo { id: d.id, name: d.name, is_default: d.is_default })
        .collect()
}

/// Whether we can currently capture the screen.
pub fn has_screen_permission() -> bool {
    SCShareableContent::get().is_ok()
}
