//! Editor window (milestone 3).

use std::path::PathBuf;

use gpui::App;

pub fn open_editor(dir: PathBuf, cx: &mut App) {
    crate::platform::reveal_in_finder(&dir);
    crate::recorder_ui::open_bar(cx);
}
