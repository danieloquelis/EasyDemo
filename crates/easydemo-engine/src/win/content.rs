//! Displays, windows and microphones. Not written yet.

use std::path::{Path, PathBuf};

use crate::content::{Content, MicInfo};

pub fn list_content() -> anyhow::Result<Content> {
    Ok(Content::default())
}

pub fn list_microphones() -> Vec<MicInfo> {
    Vec::new()
}

/// Windows lets every app record the screen.
pub fn has_screen_permission() -> bool {
    true
}

/// Window ids, front to back.
pub fn window_order() -> Vec<u32> {
    Vec::new()
}

/// Save a PNG of every on-screen window of our own (for self-tests).
pub fn snapshot_own_windows(_dir: &Path, _prefix: &str) -> anyhow::Result<Vec<PathBuf>> {
    Ok(Vec::new())
}
