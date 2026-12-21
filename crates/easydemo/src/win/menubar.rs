//! The icon beside the clock, and the shortcuts that work in every app.

use std::cell::Cell;

use windows::Win32::Foundation::{POINT, WPARAM, LPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetSystemMetricsForDpi;
use windows::Win32::UI::Input::KeyboardAndMouse::{HOT_KEY_MODIFIERS, MOD_ALT, MOD_NOREPEAT, MOD_SHIFT, RegisterHotKey, VK_RETURN};
use windows::Win32::UI::Shell::{NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, EndMenu, GetCursorPos, HICON, IMAGE_ICON, LR_DEFAULTCOLOR, LoadImageW, MF_CHECKED,
    MF_GRAYED, MF_SEPARATOR, MF_STRING, PostMessageW, SM_CXSMICON, SetForegroundWindow, SetMenuDefaultItem, TPM_NONOTIFY,
    TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu, WM_HOTKEY, WM_LBUTTONUP, WM_NULL, WM_RBUTTONUP,
};
use windows::core::{HSTRING, PCWSTR};

use super::Command::{self, self as C};
use super::{entries, index_of, run_later};
use crate::platform::helper;

/// Number of the app's icon inside the program file, see `build.rs`.
const APP_ICON: usize = 1;

thread_local! {
    static SHOWN: Cell<bool> = const { Cell::new(false) };
}

fn tray_data() -> NOTIFYICONDATAW {
    let mut d = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: helper::window(),
        uID: 1,
        uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
        uCallbackMessage: helper::TRAY,
        ..Default::default()
    };
    for (to, from) in d.szTip.iter_mut().zip("EasyDemo".encode_utf16()) {
        *to = from;
    }
    unsafe {
        let size = GetSystemMetricsForDpi(SM_CXSMICON, crate::platform::system_dpi());
        let module = GetModuleHandleW(None).unwrap_or_default();
        let icon = LoadImageW(Some(module.into()), PCWSTR(APP_ICON as *const u16), IMAGE_ICON, size, size, LR_DEFAULTCOLOR);
        d.hIcon = icon.map(|h| HICON(h.0)).unwrap_or_default();
    }
    d
}

/// Add the icon beside the clock.
pub fn install_icon() {
    let ok = unsafe { Shell_NotifyIconW(NIM_ADD, &tray_data()) }.as_bool();
    if !ok {
        log::warn!("no icon beside the clock");
    }
    SHOWN.set(true);
}

/// Windows keeps a dead icon until the pointer moves over it, so take it away when quitting.
pub fn remove_icon() {
    let _ = unsafe { Shell_NotifyIconW(NIM_DELETE, &tray_data()) };
}

pub fn on_taskbar_created() {
    if SHOWN.get() {
        install_icon();
    }
}

pub fn on_tray(event: u32) {
    log::trace!("tray event {event:#x}");
    match event {
        WM_LBUTTONUP | WM_RBUTTONUP => open_menu(),
        _ => {}
    }
}

/// Alt+Shift, because Ctrl+Alt is the AltGr key that types characters on many keyboards.
fn keys(cmd: Command) -> (&'static str, Option<u32>) {
    match cmd {
        C::New => ("Alt+Shift+Enter", Some(VK_RETURN.0.into())),
        C::Display => ("Alt+Shift+3", Some(b'3'.into())),
        C::Window => ("Alt+Shift+4", Some(b'4'.into())),
        C::Area => ("Alt+Shift+5", Some(b'5'.into())),
        _ => ("", None),
    }
}

fn open_menu() {
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        for (i, group) in entries().iter().enumerate() {
            if i > 0 {
                let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
            }
            for e in group {
                let key = keys(e.cmd).0;
                let text = if key.is_empty() { e.title.to_string() } else { format!("{}\t{key}", e.title) };
                let mut flags = MF_STRING;
                if !e.enabled {
                    flags |= MF_GRAYED;
                }
                if e.checked {
                    flags |= MF_CHECKED;
                }
                // 0 means that nothing was chosen.
                let _ = AppendMenuW(menu, flags, index_of(e.cmd) + 1, &HSTRING::from(text));
            }
        }
        let _ = SetMenuDefaultItem(menu, index_of(C::New) as u32 + 1, 0);
        let mut at = POINT::default();
        let _ = GetCursorPos(&mut at);
        // Without this the menu doesn't close when clicking elsewhere.
        let owner = helper::window();
        let _ = SetForegroundWindow(owner);
        let picked = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON, at.x, at.y, None, owner, None).0;
        let _ = PostMessageW(Some(owner), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
        if picked > 0 {
            run_later(picked as isize - 1);
        }
    }
}

pub fn install_hot_keys() {
    for cmd in [C::New, C::Display, C::Window, C::Area] {
        let (name, Some(key)) = keys(cmd) else { continue };
        let mods: HOT_KEY_MODIFIERS = MOD_ALT | MOD_SHIFT | MOD_NOREPEAT;
        // They stay for as long as the app runs.
        if let Err(e) = unsafe { RegisterHotKey(Some(helper::window()), index_of(cmd) as i32, mods, key) } {
            log::warn!("{name} is taken by another app: {e}");
        }
    }
}

/// Self-tests: open or close the menu.
pub fn debug_menu(open: bool) {
    if open {
        crate::platform::later(open_menu);
    } else {
        let _ = unsafe { EndMenu() };
    }
}

/// Self-tests: the same message Windows sends for a real key press.
pub fn debug_key(n: u32) {
    let _ = unsafe { PostMessageW(Some(helper::window()), WM_HOTKEY, WPARAM(n as usize), LPARAM(0)) };
}
