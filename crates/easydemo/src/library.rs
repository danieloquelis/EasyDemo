//! Recordings library (projects folder).

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use easydemo_core::project::PROJECT_EXT;
use gpui::App;

use crate::state::AppState;

pub fn open_library(cx: &mut App) {
    let dir = cx.global::<AppState>().settings.library_dir();
    std::fs::create_dir_all(&dir).ok();
    crate::platform::open_path(&dir);
}

/// The name given in the editor, or else the name of the folder.
fn name_of(dir: &Path) -> String {
    easydemo_core::project::Project::name_in(dir)
        .unwrap_or_else(|| dir.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default())
}

/// Whether there is any project to open.
pub fn any(library: &Path) -> bool {
    std::fs::read_dir(library)
        .is_ok_and(|d| d.flatten().any(|e| e.path().extension().is_some_and(|e| e == PROJECT_EXT) && e.path().join("screen.mov").exists()))
}

/// Most recent projects, newest first, as (name, path).
pub fn recent(state: &AppState, max: usize) -> Vec<(String, PathBuf)> {
    let Ok(entries) = std::fs::read_dir(state.settings.library_dir()) else { return Vec::new() };
    let mut all: Vec<(SystemTime, PathBuf)> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == PROJECT_EXT))
        .filter_map(|p| {
            // screen.mov is written once, so its date is the recording date.
            let t = p.join("screen.mov").metadata().and_then(|m| m.modified()).ok()?;
            Some((t, p))
        })
        .collect();
    all.sort_by(|a, b| b.0.cmp(&a.0));
    all.into_iter()
        .take(max)
        .map(|(_, p)| (name_of(&p), p))
        .collect()
}
