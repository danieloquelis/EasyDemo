//! Hiding the desktop icons while a display or an area is recorded.
//!
//! Windows can't leave another program's windows out of a recording, so the icons are hidden on the screen too,
//! and shown again when the recording ends. If the app ends without that, the next start shows them again.

use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, FindWindowExW, IsWindowVisible, SW_HIDE, SW_SHOWNA, ShowWindow,
};
use windows::core::{BOOL, w};

/// The window that shows the icons: "FolderView" inside "SHELLDLL_DefView", whose parent is Progman or, with some
/// wallpapers, one of the WorkerW windows.
fn icons() -> Option<HWND> {
    unsafe extern "system" fn each(top: HWND, found: LPARAM) -> BOOL {
        unsafe {
            if let Ok(view) = FindWindowExW(Some(top), None, w!("SHELLDLL_DefView"), None) {
                if let Ok(list) = FindWindowExW(Some(view), None, w!("SysListView32"), None) {
                    *(found.0 as *mut Option<HWND>) = Some(list);
                    return false.into();
                }
            }
        }
        true.into()
    }
    let mut found = None;
    let _ = unsafe { EnumWindows(Some(each), LPARAM(&mut found as *mut _ as isize)) };
    found
}

/// Remembers, across a crash, that the icons were hidden by us and not by the user.
fn marker() -> std::path::PathBuf {
    std::env::temp_dir().join("EasyDemo hid the desktop icons")
}

/// Hides the icons for as long as it exists.
pub struct HiddenIcons(Option<HWND>);

unsafe impl Send for HiddenIcons {}

impl HiddenIcons {
    pub fn new() -> Self {
        match icons() {
            // Someone who hid their icons themselves keeps them hidden afterwards.
            Some(list) if unsafe { IsWindowVisible(list) }.as_bool() => {
                std::fs::write(marker(), b"").ok();
                let _ = unsafe { ShowWindow(list, SW_HIDE) };
                Self(Some(list))
            }
            Some(_) => Self(None),
            None => {
                log::warn!("desktop icons not found");
                Self(None)
            }
        }
    }
}

impl Drop for HiddenIcons {
    fn drop(&mut self) {
        if let Some(list) = self.0.take() {
            let _ = unsafe { ShowWindow(list, SW_SHOWNA) };
            std::fs::remove_file(marker()).ok();
        }
    }
}

/// Show the icons again if an earlier run hid them and ended without doing that.
pub fn show_icons_left_hidden() {
    if marker().exists() {
        if let Some(list) = icons() {
            let _ = unsafe { ShowWindow(list, SW_SHOWNA) };
            log::info!("showed the desktop icons that an earlier run left hidden");
        }
        std::fs::remove_file(marker()).ok();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Needs a signed-in desktop: run it in the test account's session, not over SSH.
    #[test]
    #[ignore]
    fn hides_and_shows_the_icons() {
        let list = icons().expect("desktop icons");
        assert!(unsafe { IsWindowVisible(list) }.as_bool(), "icons are shown to begin with");
        let hidden = HiddenIcons::new();
        assert!(!unsafe { IsWindowVisible(list) }.as_bool());
        assert!(marker().exists());
        drop(hidden);
        assert!(unsafe { IsWindowVisible(list) }.as_bool());
        // After a crash the next start shows them.
        std::mem::forget(HiddenIcons::new());
        show_icons_left_hidden();
        assert!(unsafe { IsWindowVisible(list) }.as_bool());
        assert!(!marker().exists());
    }
}
