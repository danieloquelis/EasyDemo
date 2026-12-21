//! Displays, windows, apps and microphones that can be recorded.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO};
use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
use windows::Win32::System::Threading::{OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, FindWindowExW, GWL_EXSTYLE, GetClassNameW, GetWindow, GetWindowLongW, GetWindowTextW, GetWindowThreadProcessId, GW_OWNER,
    IsIconic, IsWindowVisible, MONITORINFOF_PRIMARY, WS_EX_APPWINDOW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
};
use windows::core::{BOOL, PCWSTR, PWSTR, w};

use crate::content::{AppInfo, Content, DisplayInfo, MicInfo, WindowInfo, sort_front_to_back};

/// Window classes that are part of Windows itself.
const HIDDEN_CLASSES: &[&str] = &["Progman", "WorkerW", "Shell_TrayWnd", "Shell_SecondaryTrayWnd", "Windows.UI.Core.CoreWindow"];

fn displays() -> Vec<DisplayInfo> {
    unsafe extern "system" fn each(m: HMONITOR, _: HDC, _: *mut RECT, out: LPARAM) -> BOOL {
        let out = unsafe { &mut *(out.0 as *mut Vec<(HMONITOR, RECT, bool)>) };
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        if unsafe { GetMonitorInfoW(m, &mut info) }.as_bool() {
            out.push((m, info.rcMonitor, info.dwFlags & MONITORINFOF_PRIMARY != 0));
        }
        true.into()
    }
    let mut found: Vec<(HMONITOR, RECT, bool)> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(each), LPARAM(&raw mut found as isize));
    }
    // The main display first, then from left to right.
    found.sort_by_key(|(_, r, main)| (!main, r.left, r.top));
    found
        .iter()
        .enumerate()
        .map(|(i, (m, r, _))| DisplayInfo {
            id: m.0 as usize as u32,
            name: if i == 0 { "Main Display".into() } else { format!("Display {}", i + 1) },
            frame: (r.left.into(), r.top.into(), (r.right - r.left).into(), (r.bottom - r.top).into()),
        })
        .collect()
}

/// Top-level windows, front to back.
fn top_windows() -> Vec<HWND> {
    unsafe extern "system" fn each(h: HWND, out: LPARAM) -> BOOL {
        unsafe { (*(out.0 as *mut Vec<HWND>)).push(h) };
        true.into()
    }
    let mut all = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&raw mut all as isize));
    }
    all
}

fn text(f: impl FnOnce(&mut [u16]) -> i32) -> String {
    let mut buf = [0u16; 512];
    let n = f(&mut buf).clamp(0, 512) as usize;
    String::from_utf16_lossy(&buf[..n])
}

fn class_of(h: HWND) -> String {
    text(|b| unsafe { GetClassNameW(h, b) })
}

fn pid_of(h: HWND) -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    pid
}

/// The window's visible frame in pixels, without the invisible resize border.
pub fn frame_of(h: HWND) -> Option<RECT> {
    let mut r = RECT::default();
    unsafe { DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, (&raw mut r).cast(), size_of::<RECT>() as u32) }.ok()?;
    Some(r)
}

/// Windows that are there but not shown, for example on another virtual desktop.
fn cloaked(h: HWND) -> bool {
    let mut c = 0u32;
    unsafe { DwmGetWindowAttribute(h, DWMWA_CLOAKED, (&raw mut c).cast(), 4) }.is_ok() && c != 0
}

/// Whether the taskbar would show it.
fn is_app_window(h: HWND) -> bool {
    unsafe {
        if !IsWindowVisible(h).as_bool() || IsIconic(h).as_bool() || cloaked(h) {
            return false;
        }
        let ex = GetWindowLongW(h, GWL_EXSTYLE) as u32;
        if ex & WS_EX_APPWINDOW.0 == 0 && (ex & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) != 0 || GetWindow(h, GW_OWNER).is_ok()) {
            return false;
        }
    }
    !HIDDEN_CLASSES.contains(&class_of(h).as_str())
}

pub fn exe_of(pid: u32) -> Option<PathBuf> {
    unsafe {
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let (mut name, mut len) = ([0u16; 1024], 1024u32);
        let ok = QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(name.as_mut_ptr()), &mut len);
        let _ = CloseHandle(p);
        ok.ok()?;
        Some(PathBuf::from(String::from_utf16_lossy(&name[..len as usize])))
    }
}

/// The name a program gives itself, such as "Google Chrome" for chrome.exe.
fn app_name(exe: &Path) -> String {
    let fallback = || exe.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let wide = super::util::wide_path(exe);
    unsafe {
        let size = GetFileVersionInfoSizeW(PCWSTR(wide.as_ptr()), None);
        if size == 0 {
            return fallback();
        }
        let mut data = vec![0u8; size as usize];
        if GetFileVersionInfoW(PCWSTR(wide.as_ptr()), None, size, data.as_mut_ptr().cast()).is_err() {
            return fallback();
        }
        let (mut lang, mut len) = (std::ptr::null_mut(), 0u32);
        if !VerQueryValueW(data.as_ptr().cast(), w!("\\VarFileInfo\\Translation"), &mut lang, &mut len).as_bool() || len < 4 {
            return fallback();
        }
        let l = *(lang as *const [u16; 2]);
        let key = super::util::wide(&format!("\\StringFileInfo\\{:04x}{:04x}\\FileDescription", l[0], l[1]));
        let (mut value, mut len) = (std::ptr::null_mut(), 0u32);
        if VerQueryValueW(data.as_ptr().cast(), PCWSTR(key.as_ptr()), &mut value, &mut len).as_bool() && len > 1 {
            let s = String::from_utf16_lossy(std::slice::from_raw_parts(value as *const u16, len as usize - 1));
            if !s.trim().is_empty() {
                return s.trim().to_string();
            }
        }
    }
    fallback()
}

/// Store apps live in a frame window of another process.
fn real_pid(h: HWND) -> u32 {
    let pid = pid_of(h);
    if class_of(h) == "ApplicationFrameWindow" {
        if let Ok(inner) = unsafe { FindWindowExW(Some(h), None, w!("Windows.UI.Core.CoreWindow"), PCWSTR::null()) } {
            return pid_of(inner);
        }
    }
    pid
}

pub fn list_content() -> anyhow::Result<Content> {
    let me = std::process::id();
    let mut names: HashMap<u32, Option<(String, String)>> = HashMap::new();
    let mut windows = Vec::new();
    for h in top_windows() {
        if !is_app_window(h) {
            continue;
        }
        let pid = real_pid(h);
        if pid == me {
            continue;
        }
        let Some(r) = frame_of(h) else { continue };
        let (w, hh) = (r.right - r.left, r.bottom - r.top);
        if w < 80 || hh < 60 {
            continue;
        }
        let title = text(|b| unsafe { GetWindowTextW(h, b) });
        if title.is_empty() {
            continue;
        }
        // The program file stands in for the bundle id.
        let Some((app, bundle_id)) = names
            .entry(pid)
            .or_insert_with(|| exe_of(pid).map(|e| (app_name(&e), e.file_name().unwrap_or_default().to_string_lossy().to_lowercase())))
            .clone()
        else {
            continue;
        };
        windows.push(WindowInfo {
            id: h.0 as usize as u32,
            title,
            app,
            bundle_id,
            pid: pid as i32,
            frame: (r.left.into(), r.top.into(), w.into(), hh.into()),
        });
    }
    let mut apps: Vec<AppInfo> = Vec::new();
    for w in &windows {
        if !apps.iter().any(|a| a.bundle_id == w.bundle_id) {
            apps.push(AppInfo { pid: w.pid, name: w.app.clone(), bundle_id: w.bundle_id.clone() });
        }
    }
    apps.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    sort_front_to_back(&mut windows);
    Ok(Content { displays: displays(), windows, apps })
}

/// Microphones with the one Windows uses first.
pub fn list_microphones() -> Vec<MicInfo> {
    let mut mics: Vec<MicInfo> =
        super::wasapi::microphones().into_iter().map(|(id, name, is_default)| MicInfo { id, name, is_default }).collect();
    mics.sort_by_key(|m| !m.is_default);
    mics
}

/// Every desktop app may record the screen. False where there is no screen, such as over SSH.
pub fn has_screen_permission() -> bool {
    super::wgc::supported()
}

/// Window ids ordered front to back (for hit testing).
pub fn window_order() -> Vec<u32> {
    top_windows().into_iter().filter(|h| unsafe { IsWindowVisible(*h) }.as_bool()).map(|h| h.0 as usize as u32).collect()
}

/// Save a PNG of every visible window of this process (self-tests).
pub fn snapshot_own_windows(dir: &Path, prefix: &str) -> anyhow::Result<Vec<PathBuf>> {
    std::fs::create_dir_all(dir)?;
    let me = std::process::id();
    let mut own: Vec<HWND> =
        top_windows()
        .into_iter()
        .filter(|h| pid_of(*h) == me && unsafe { IsWindowVisible(*h) }.as_bool())
        // Such as the hidden console window of a test build.
        .filter(|h| frame_of(*h).is_some_and(|r| r.right > r.left && r.bottom > r.top))
        .collect();
    own.sort_by_key(|h| h.0 as usize);
    let mut out = Vec::new();
    for (i, h) in own.iter().enumerate() {
        let picture = super::wgc::window_item(h.0 as usize as u32).and_then(|item| super::wgc::grab(&item));
        let picture = match picture {
            Ok(p) => p,
            Err(e) => {
                // Keep the pictures of the others.
                log::warn!("no picture of window {:?} ({}, {:?}): {e:#}", h.0, class_of(*h), frame_of(*h));
                continue;
            }
        };
        let image = super::renderer::pixel_buffer_to_rgba(&picture)?;
        let p = dir.join(format!("{prefix}-{i}-{}x{}.png", image.width(), image.height()));
        image.save(&p)?;
        out.push(p);
    }
    Ok(out)
}
