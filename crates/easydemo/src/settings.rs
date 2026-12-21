//! Persistent user settings (~/Library/Application Support/EasyDemo/settings.json).

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub countdown: u32,
    pub hide_desktop_icons: bool,
    pub hide_dock_icon: bool,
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
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            countdown: 0,
            hide_desktop_icons: false,
            hide_dock_icon: true,
            highlight_area: true,
            open_editor_after: true,
            mic: None,
            camera: None,
            system_audio: true,
            system_audio_all: true,
            system_audio_apps: Vec::new(),
            output_dir: None,
            fps: 60,
        }
    }
}

fn path() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    home.join("Library/Application Support/EasyDemo/settings.json")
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
