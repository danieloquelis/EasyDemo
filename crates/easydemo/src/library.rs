//! Recordings library (projects folder).

use gpui::BorrowAppContext;
use gpui::App;

use crate::state::AppState;

pub fn open_library(cx: &mut App) {
    let dir = cx.global::<AppState>().settings.library_dir();
    std::fs::create_dir_all(&dir).ok();
    crate::platform::open_path(&dir);
}
