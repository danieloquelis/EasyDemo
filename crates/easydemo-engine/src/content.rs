//! Displays, windows, apps and microphones that can be recorded.

pub use crate::sys::content::{has_screen_permission, list_content, list_microphones, snapshot_own_windows, window_order};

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

pub(crate) fn is_phone(name: &str) -> bool {
    name.contains("iPhone") || name.contains("iPad")
}

/// Sort windows front-to-back using the window server's ordering.
pub fn sort_front_to_back(windows: &mut [WindowInfo]) {
    let order = window_order();
    windows.sort_by_key(|w| order.iter().position(|id| *id == w.id).unwrap_or(usize::MAX));
}
