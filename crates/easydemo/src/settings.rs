//! Persistent user settings (~/Library/Application Support/EasyDemo/settings.json).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub countdown: u32,
    pub hide_desktop_icons: bool,
    pub hide_dock_icon: bool,
    /// Whether the app is in the Dock while not recording. It is always in the menu bar.
    pub show_in_dock: bool,
    pub highlight_area: bool,
    pub open_editor_after: bool,
    /// Microphone device id; None = don't record.
    pub mic: Option<String>,
    /// Camera unique id; None = no camera.
    pub camera: Option<String>,
    pub system_audio: bool,
    pub system_audio_all: bool,
    /// Bundle ids when not recording all apps.
    pub system_audio_apps: Vec<String>,
    pub output_dir: Option<PathBuf>,
    pub fps: u32,
    /// Where the record bar was dragged to; None = bottom center of the main display.
    pub bar_position: Option<PanelPosition>,
    /// Where the controls shown while recording were dragged to; None = in place of the bar.
    pub controls_position: Option<PanelPosition>,
    /// Where the camera preview was dragged to; None = next to the bar.
    pub camera_position: Option<PanelPosition>,
}

/// Top left corner of a floating panel, relative to its display.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub struct PanelPosition {
    pub display: u64,
    pub x: f32,
    pub y: f32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            countdown: 0,
            hide_desktop_icons: false,
            hide_dock_icon: true,
            show_in_dock: true,
            highlight_area: true,
            open_editor_after: true,
            mic: None,
            camera: None,
            system_audio: true,
            system_audio_all: true,
            system_audio_apps: Vec::new(),
            output_dir: None,
            fps: 60,
            bar_position: None,
            controls_position: None,
            camera_position: None,
        }
    }
}

/// Where settings, presets and background pictures live.
pub fn support_dir() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    home.join("Library/Application Support/EasyDemo")
}

fn path() -> PathBuf {
    support_dir().join("settings.json")
}

/// Copy a chosen picture into the app's own folder. The original can't be read after a restart, and
/// may be moved or deleted.
pub fn keep_background(from: &Path) -> std::io::Result<PathBuf> {
    keep_in(&support_dir().join("Backgrounds"), from)
}

fn keep_in(dir: &Path, from: &Path) -> std::io::Result<PathBuf> {
    use std::hash::{Hash, Hasher};
    let data = std::fs::read(from)?;
    let mut h = std::hash::DefaultHasher::new();
    data.hash(&mut h);
    let mut to = dir.join(format!("{:016x}", h.finish()));
    if let Some(e) = from.extension() {
        to.set_extension(e);
    }
    if !to.exists() {
        std::fs::create_dir_all(dir)?;
        std::fs::write(&to, data)?;
    }
    Ok(to)
}

impl Settings {
    pub fn load() -> Self {
        std::fs::read(path()).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default()
    }

    pub fn save(&self) {
        if std::env::var_os("EASYDEMO_SNAPSHOT").is_some() {
            return; // self-tests never touch the user's settings
        }
        let p = path();
        if let Some(dir) = p.parent() {
            std::fs::create_dir_all(dir).ok();
        }
        if let Ok(data) = serde_json::to_vec_pretty(self) {
            std::fs::write(p, data).ok();
        }
    }

    pub fn library_dir(&self) -> PathBuf {
        if let Some(dir) = std::env::var_os("EASYDEMO_LIBRARY") {
            return dir.into();
        }
        self.output_dir.clone().unwrap_or_else(easydemo_core::project::default_library_dir)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backgrounds_are_copied_once() {
        let dir = std::env::temp_dir().join(format!("easydemo-bg-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let from = dir.join("Beach.jpg");
        std::fs::write(&from, b"picture").unwrap();
        let kept = keep_in(&dir.join("kept"), &from).unwrap();
        assert_eq!(kept, keep_in(&dir.join("kept"), &from).unwrap());
        std::fs::remove_file(&from).unwrap();
        assert_eq!((std::fs::read(&kept).unwrap().as_slice(), kept.extension().unwrap()), (&b"picture"[..], "jpg".as_ref()));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
