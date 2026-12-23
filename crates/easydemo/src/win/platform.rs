//! What GPUI doesn't offer on Windows.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use easydemo_engine::content::WindowInfo;
use easydemo_engine::preview::CameraPreview;
use gpui::{AnyElement, App, Bounds, Context, DisplayId, IntoElement, Pixels, PlatformDisplay, Point, RenderImage, Styled, StyledImage as _, Window, px};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::Win32::Foundation::{CloseHandle, ERROR_CANCELLED, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDC, GetDIBits, GetMonitorInfoW, HMONITOR, MONITOR_DEFAULTTONEAREST,
    MONITORINFO, MonitorFromPoint, ReleaseDC,
};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize,
};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Threading::{OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, GetDpiForSystem, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture;
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    DefSubclassProc, FOLDERID_RoamingAppData, FOLDERID_Videos, FOS_FORCEFILESYSTEM, FOS_OVERWRITEPROMPT, FOS_PICKFOLDERS, FileOpenDialog,
    FileSaveDialog, IFileDialog, IFileOpenDialog, IFileSaveDialog, IShellItem, KF_FLAG_DEFAULT, SHCreateItemFromParsingName, SHDefExtractIconW,
    SHGetKnownFolderPath, SIGDN_FILESYSPATH, SetWindowSubclass, ShellExecuteW, ShellMessageBoxW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DestroyIcon, GWL_EXSTYLE, GetIconInfo, GetWindowLongPtrW, GetWindowRect, HICON, HTCAPTION, HWND_TOPMOST, ICONINFO, IsWindow,
    LWA_ALPHA, MB_ICONINFORMATION, MB_OK, PostMessageW, SC_MOVE, SW_SHOWNORMAL, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
    SetForegroundWindow, SetLayeredWindowAttributes, SetWindowDisplayAffinity, SetWindowLongPtrW, SetWindowPos, WDA_EXCLUDEFROMCAPTURE,
    WINDOWPOS, WM_NCDESTROY, WM_SYSCOMMAND, WM_WINDOWPOSCHANGING, WS_EX_LAYERED, WS_EX_TRANSPARENT,
};
use windows::core::{GUID, HSTRING, Interface, PCWSTR, PWSTR, w};

use super::{PanelStyle, Space, is_self_test};

#[path = "helper.rs"]
pub mod helper;
pub use helper::{later, quit_running_app, send_to_running_app};

/// Print commands' answers in the terminal they were typed in. The app has no console of its own.
pub fn attach_console() {
    use windows::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
    let _ = unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
}

fn hwnd(window: &Window) -> Option<HWND> {
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(HWND(h.hwnd.get() as _)),
        _ => None,
    }
}

/// Run `f` on the window after the current event, because changing a window calls back into GPUI.
fn with_window_later(window: &Window, f: impl FnOnce(HWND) + Send + 'static) {
    let Some(h) = hwnd(window) else { return };
    let h = h.0 as usize;
    later(move || {
        let h = HWND(h as _);
        if unsafe { IsWindow(Some(h)) }.as_bool() {
            f(h);
        }
    });
}

/// GPUI's windows are already sRGB on Windows.
pub fn use_srgb(_: &Window) {}

// ───────────────────────────── floating panels ─────────────────────────────

thread_local! {
    /// Our panels that stay above everything, with their level.
    static PANELS: RefCell<Vec<(usize, isize)>> = const { RefCell::new(Vec::new()) };
    static STACKING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Apply panel styling to a GPUI window. Safe to call repeatedly.
/// GPUI draws the rounded corners itself, on a transparent window.
pub fn style_panel(window: &Window, style: &PanelStyle) {
    let style = *style;
    with_window_later(window, move |h| {
        // GPUI draws the panel; Windows 11 would add its own thin frame and small rounded corners around the window
        // rectangle, which show at the ends of a rounded panel.
        unsafe {
            use windows::Win32::Graphics::Dwm::*;
            let none = DWMWA_COLOR_NONE;
            let _ = DwmSetWindowAttribute(h, DWMWA_BORDER_COLOR, (&raw const none).cast(), 4);
            let square = DWMWCP_DONOTROUND;
            let _ = DwmSetWindowAttribute(h, DWMWA_WINDOW_CORNER_PREFERENCE, (&raw const square).cast(), 4);
        }
        if style.hide_from_capture && !is_self_test() {
            if let Err(e) = unsafe { SetWindowDisplayAffinity(h, WDA_EXCLUDEFROMCAPTURE) } {
                log::warn!("a panel may show up in recordings: {e}");
            }
        }
        if let Some(level) = style.level {
            PANELS.with_borrow_mut(|p| {
                p.retain(|(w, _)| *w != h.0 as usize);
                p.push((h.0 as usize, level));
                p.sort_by_key(|(_, l)| *l);
            });
            let _ = unsafe { SetWindowSubclass(h, Some(panel_proc), 1, 0) };
            restack();
        }
    });
}

/// Put the panels in order. Windows itself knows only "on top", without levels.
fn restack() {
    STACKING.set(true);
    let all = PANELS.with_borrow(|p| p.clone());
    for (h, _) in all {
        let _ = unsafe { SetWindowPos(HWND(h as _), Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) };
    }
    STACKING.set(false);
}

/// A click would raise the panel above the others.
unsafe extern "system" fn panel_proc(h: HWND, msg: u32, w: WPARAM, l: LPARAM, _: usize, _: usize) -> LRESULT {
    match msg {
        WM_WINDOWPOSCHANGING if !STACKING.get() => unsafe {
            if let Some(p) = (l.0 as *mut WINDOWPOS).as_mut() {
                p.flags |= SWP_NOZORDER;
            }
        },
        WM_NCDESTROY => {
            let _ = PANELS.try_with(|p| p.borrow_mut().retain(|(w, _)| *w != h.0 as usize));
        }
        _ => {}
    }
    unsafe { DefSubclassProc(h, msg, w, l) }
}

/// Let clicks pass through the window (for full-screen highlight overlays).
pub fn set_ignores_mouse(window: &Window, ignore: bool) {
    with_window_later(window, move |h| unsafe {
        let through = (WS_EX_TRANSPARENT | WS_EX_LAYERED).0 as isize;
        let now = GetWindowLongPtrW(h, GWL_EXSTYLE);
        let new = if ignore { now | through } else { now & !through };
        if new != now {
            SetWindowLongPtrW(h, GWL_EXSTYLE, new);
            if ignore {
                let _ = SetLayeredWindowAttributes(h, Default::default(), 255, LWA_ALPHA);
            }
        }
    });
}

pub fn start_window_move(window: &Window) {
    with_window_later(window, |h| unsafe {
        let _ = ReleaseCapture();
        let _ = PostMessageW(Some(h), WM_SYSCOMMAND, WPARAM((SC_MOVE | HTCAPTION) as usize), LPARAM(0));
    });
}

/// Move a window by some points, down and to the right.
pub fn move_window_by(window: &Window, dx: f64, dy: f64) {
    let scale = f64::from(window.scale_factor());
    with_window_later(window, move |h| unsafe {
        let mut r = RECT::default();
        if GetWindowRect(h, &mut r).is_ok() {
            let (x, y) = (r.left + (dx * scale) as i32, r.top + (dy * scale) as i32);
            let _ = SetWindowPos(h, None, x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        }
    });
}

/// Change a panel's height and keep its top or its bottom edge in place.
pub fn set_panel_height(window: &mut Window, height: f32, keep_top: bool) {
    let height = (height * window.scale_factor()).round() as i32;
    with_window_later(window, move |h| unsafe {
        let mut r = RECT::default();
        if GetWindowRect(h, &mut r).is_ok() {
            let y = if keep_top { r.top } else { r.bottom - height };
            let _ = SetWindowPos(h, None, r.left, y, r.right - r.left, height, SWP_NOZORDER | SWP_NOACTIVATE);
        }
    });
}

/// Bring the window that is recorded to the front.
pub fn activate_app_of(w: &WindowInfo) {
    let h = HWND(w.id as i32 as isize as _);
    if !unsafe { SetForegroundWindow(h) }.as_bool() {
        log::warn!("couldn't bring the recorded app to the front");
    }
}

/// The taskbar only shows normal windows, so there is nothing to hide.
pub fn set_dock_icon_visible(_: bool) {}

// ───────────────────────────── displays ─────────────────────────────

/// Bounds of a display in pixels, and pixels per point.
fn monitor(m: HMONITOR) -> Option<(RECT, f64)> {
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    let (mut dpi, mut same) = (96, 96);
    unsafe {
        GetMonitorInfoW(m, &mut info).ok().ok()?;
        let _ = GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut dpi, &mut same);
    }
    Some((info.rcMonitor, f64::from(dpi) / 96.0))
}

pub fn system_dpi() -> u32 {
    unsafe { GetDpiForSystem() }
}

fn handle(id: DisplayId) -> HMONITOR {
    HMONITOR(u64::from(id) as usize as _)
}

/// How a display's points relate to the positions of recordable things, which are pixels.
pub fn space(d: &dyn PlatformDisplay) -> Space {
    let (r, scale) = monitor(handle(d.id())).unwrap_or((RECT::default(), 1.0));
    Space { origin: (r.left.into(), r.top.into()), scale }
}

/// Where to open a window that covers `rect` (global pixels).
pub fn place(rect: (f64, f64, f64, f64), _: &App) -> (Bounds<Pixels>, Option<DisplayId>) {
    let (x, y, w, h) = rect;
    let center = POINT { x: (x + w / 2.0) as i32, y: (y + h / 2.0) as i32 };
    let m = unsafe { MonitorFromPoint(center, MONITOR_DEFAULTTONEAREST) };
    let (r, scale) = monitor(m).unwrap_or((RECT::default(), 1.0));
    let s = Space { origin: (r.left.into(), r.top.into()), scale };
    (Bounds { origin: s.to_local(x, y), size: s.local_size(w, h) }, Some(DisplayId::new(m.0 as u64)))
}

/// The corner of a display as GPUI counts it: pixels divided by that display's own scale.
fn gpui_origin(id: DisplayId) -> Point<Pixels> {
    let (r, scale) = monitor(handle(id)).unwrap_or((RECT::default(), 1.0));
    gpui::point(px((f64::from(r.left) / scale) as f32), px((f64::from(r.top) / scale) as f32))
}

/// Turn bounds that count from the corner of a display into what GPUI wants.
pub fn from_display(b: Bounds<Pixels>, id: Option<DisplayId>) -> Bounds<Pixels> {
    // The main display starts at 0, 0.
    id.map_or(b, |id| Bounds { origin: b.origin + gpui_origin(id), size: b.size })
}

/// The window's corner, counted from the corner of its display.
pub fn on_display(window: &Window, cx: &App) -> Point<Pixels> {
    let at = window.bounds().origin;
    window.display(cx).map_or(at, |d| at - gpui_origin(d.id()))
}

/// A number that stays with a display. Its id is another one after every start of the PC.
pub fn display_key(d: &dyn PlatformDisplay) -> u64 {
    d.uuid().map_or_else(|_| d.id().into(), |u| u.as_u64_pair().0)
}

// ───────────────────────────── camera picture ─────────────────────────────

/// The live camera picture in its own window.
pub struct CameraView {
    /// Switches the camera off when the window closes. None in self-tests.
    camera: Option<CameraPreview>,
    picture: Option<Arc<RenderImage>>,
}

impl CameraView {
    pub fn new<T: 'static>(_: &Window, camera: Option<CameraPreview>, cx: &mut Context<T>) -> Self {
        if let Some(c) = &camera {
            c.start();
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_millis(33)).await;
                    if this.update(cx, |_, cx| cx.notify()).is_err() {
                        break;
                    }
                }
            })
            .detach();
        }
        Self { camera, picture: None }
    }

    pub fn element(&mut self, window: &mut Window) -> Option<AnyElement> {
        let radius = px(crate::recorder_ui::CAMERA_RADIUS);
        let Some(camera) = &self.camera else {
            // Stands in for the camera in self-tests.
            let stop = |color, at| gpui::linear_color_stop(gpui::rgb(color), at);
            let colors = gpui::linear_gradient(180., stop(0x3380ff, 0.), stop(0xff664d, 1.));
            return Some(gpui::div().size_full().rounded(radius).bg(colors).into_any_element());
        };
        if let Some(new) = camera.take_picture() {
            let new = Arc::new(RenderImage::new(vec![image::Frame::new(new)]));
            if let Some(old) = self.picture.replace(new) {
                let _ = window.drop_image(old);
            }
        }
        let p = self.picture.clone()?;
        Some(gpui::img(p).absolute().size_full().rounded(radius).object_fit(gpui::ObjectFit::Cover).into_any_element())
    }
}

// ───────────────────────────── files and folders ─────────────────────────────

pub(crate) fn known_folder(id: &GUID) -> Option<PathBuf> {
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let path = p.to_string().ok().map(PathBuf::from);
        CoTaskMemFree(Some(p.0.cast()));
        path
    }
}

/// `Videos\EasyDemo`, wherever the user keeps the Videos folder.
pub fn default_library_dir() -> PathBuf {
    known_folder(&FOLDERID_Videos).map_or_else(easydemo_core::project::default_library_dir, |v| v.join("EasyDemo"))
}

/// Where settings, presets and background pictures live.
pub fn support_dir() -> PathBuf {
    known_folder(&FOLDERID_RoamingAppData).unwrap_or_default().join("EasyDemo")
}

/// On its own thread: ShellExecute handles window messages while it starts Explorer or an app, and on the main thread
/// they would reach a GPUI window that is still handling the click, which stops the app.
fn open(target: &str, args: Option<&str>) {
    let (target, args) = (HSTRING::from(target), args.map(HSTRING::from));
    std::thread::spawn(move || unsafe {
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
        let a = args.as_ref().map_or(PCWSTR::null(), |a| PCWSTR(a.as_ptr()));
        let r = ShellExecuteW(None, w!("open"), &target, a, None, SW_SHOWNORMAL);
        if r.0 as usize <= 32 {
            log::warn!("couldn't open {target}");
        }
        if com.is_ok() {
            CoUninitialize();
        }
    });
}

/// Show a file in Explorer.
pub fn reveal(path: &Path) {
    if !is_self_test() {
        open("explorer.exe", Some(&format!("/select,\"{}\"", path.display())));
    }
}

pub fn open_path(path: &Path) {
    open(&path.to_string_lossy(), None);
}

/// Projects are given to the app as a path.
pub fn path_from_url(url: &str) -> Option<PathBuf> {
    Some(PathBuf::from(url)).filter(|p| p.is_dir())
}

/// Every desktop app may record the screen, so this only opens the general page.
pub fn open_screen_recording_settings() {
    open("ms-settings:privacy", None);
}

pub fn open_microphone_settings() {
    open("ms-settings:privacy-microphone", None);
}

pub fn open_speech_settings() {
    open("ms-settings:privacy-speech", None);
}

pub fn open_camera_settings() {
    open("ms-settings:privacy-webcam", None);
}

pub fn show_about() {
    // The message waits for an answer, so it gets its own thread.
    std::thread::spawn(|| unsafe {
        let text = HSTRING::from(format!("EasyDemo {}\nRecords your screen. Works offline.", env!("CARGO_PKG_VERSION")));
        ShellMessageBoxW(None, None, &text, w!("EasyDemo"), MB_OK | MB_ICONINFORMATION);
    });
}

/// Licenses of the libraries inside the app.
pub fn show_acknowledgements() {
    if let Some(p) = std::env::current_exe().ok().map(|e| e.with_file_name("Acknowledgements.txt")).filter(|p| p.exists()) {
        open_path(&p);
    }
}

/// Show a file dialog on its own thread and hand the answer to `done` on the main thread.
fn ask(
    cx: &mut App,
    dialog: impl FnOnce() -> windows::core::Result<IFileDialog> + Send + 'static,
    done: impl Fn(Option<PathBuf>) + 'static,
) {
    let owner = cx.active_window().and_then(|w| w.update(cx, |_, w, _| hwnd(w)).ok().flatten()).map(|h| h.0 as usize);
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || unsafe {
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
        let answer = (|| -> windows::core::Result<PathBuf> {
            let d = dialog()?;
            d.Show(owner.map(|h| HWND(h as _)))?;
            let name = d.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
            let path = PathBuf::from(name.to_string().unwrap_or_default());
            CoTaskMemFree(Some(name.0.cast()));
            Ok(path)
        })();
        if let Err(e) = &answer {
            if e.code() != ERROR_CANCELLED.to_hresult() {
                log::warn!("file dialog: {e}");
            }
        }
        let _ = tx.send(answer.ok());
        if com.is_ok() {
            CoUninitialize();
        }
    });
    cx.spawn(async move |cx| {
        let answer = cx.background_executor().spawn(async move { rx.recv().ok().flatten() }).await;
        done(answer);
    })
    .detach();
}

/// Ask where to save a video. `done` runs on the main thread.
pub fn ask_where_to_save(name: &str, cx: &mut App, done: impl Fn(Option<PathBuf>) + 'static) {
    let name = HSTRING::from(name);
    ask(
        cx,
        move || unsafe {
            let d: IFileSaveDialog = CoCreateInstance(&FileSaveDialog, None, CLSCTX_ALL)?;
            d.SetFileTypes(&[COMDLG_FILTERSPEC { pszName: w!("Video"), pszSpec: w!("*.mp4") }])?;
            d.SetDefaultExtension(w!("mp4"))?;
            d.SetFileName(&name)?;
            d.SetOptions(d.GetOptions()? | FOS_FORCEFILESYSTEM | FOS_OVERWRITEPROMPT)?;
            d.cast()
        },
        done,
    );
}

/// Ask for a project, which is a folder. `done` runs on the main thread.
pub fn ask_for_project(start: &Path, cx: &mut App, done: impl Fn(Option<PathBuf>) + 'static) {
    let start = HSTRING::from(start);
    ask(
        cx,
        move || unsafe {
            let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_ALL)?;
            d.SetOptions(d.GetOptions()? | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM)?;
            d.SetTitle(w!("Choose an EasyDemo project"))?;
            d.SetOkButtonLabel(w!("Open"))?;
            if let Ok(folder) = SHCreateItemFromParsingName::<_, _, IShellItem>(&start, None) {
                let _ = d.SetFolder(&folder);
            }
            d.cast()
        },
        done,
    );
}

/// Local date and time for file names, e.g. "2026-12-21 14.05.09".
pub fn date_for_file_name() -> String {
    let t = unsafe { GetLocalTime() };
    format!("{:04}-{:02}-{:02} {:02}.{:02}.{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond)
}

/// Windows lets every desktop app record the screen.
pub fn screen_access_granted() -> bool {
    true
}

pub fn request_screen_access() -> bool {
    true
}

// ───────────────────────────── app icons ─────────────────────────────

/// The icon of a running app.
pub fn app_icon(pid: i32) -> Option<Arc<RenderImage>> {
    thread_local! {
        static ICONS: RefCell<HashMap<i32, Option<Arc<RenderImage>>>> = RefCell::default();
    }
    ICONS.with_borrow_mut(|icons| {
        icons.entry(pid).or_insert_with(|| read_app_icon(pid).map(|i| Arc::new(RenderImage::new(vec![image::Frame::new(i)])))).clone()
    })
}

fn read_app_icon(pid: i32) -> Option<image::RgbaImage> {
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid as u32).ok()?;
        let (mut name, mut len) = ([0u16; 1024], 1024);
        let found = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(name.as_mut_ptr()), &mut len);
        let _ = CloseHandle(process);
        found.ok()?;
        let mut icon = HICON::default();
        SHDefExtractIconW(PCWSTR(name.as_ptr()), 0, 0, Some(&mut icon), None, 256).ok().ok()?;
        let picture = icon_pixels(icon);
        let _ = DestroyIcon(icon);
        picture
    }
}

/// The pixels of an icon as BGRA, as GPUI wants them.
unsafe fn icon_pixels(icon: HICON) -> Option<image::RgbaImage> {
    unsafe {
        let mut info = ICONINFO::default();
        GetIconInfo(icon, &mut info).ok()?;
        let dc = GetDC(None);
        let mut head = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, ..Default::default() },
            ..Default::default()
        };
        // First only ask for the size.
        let mut pixels = None;
        if GetDIBits(dc, info.hbmColor, 0, 0, None, &mut head, DIB_RGB_COLORS) != 0 {
            let (w, h) = (head.bmiHeader.biWidth, head.bmiHeader.biHeight.abs());
            head.bmiHeader = BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h, // from the top
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            };
            let mut data = vec![0u8; (w * h * 4) as usize];
            if GetDIBits(dc, info.hbmColor, 0, h as u32, Some(data.as_mut_ptr().cast()), &mut head, DIB_RGB_COLORS) != 0 {
                pixels = image::RgbaImage::from_raw(w as u32, h as u32, data);
            }
        }
        ReleaseDC(None, dc);
        let _ = DeleteObject(info.hbmColor.into());
        let _ = DeleteObject(info.hbmMask.into());
        pixels
    }
}
