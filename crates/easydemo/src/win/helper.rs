//! A hidden window of our own: runs work outside of GPUI and receives the tray icon's and the
//! shortcuts' messages.

use std::cell::Cell;
use std::sync::Mutex;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, FindWindowW, PostMessageW, SendMessageW, WM_COPYDATA, RegisterClassW, RegisterWindowMessageW, WM_APP, WM_HOTKEY,
    WNDCLASSW, WS_EX_TOOLWINDOW, WS_POPUP,
};
use windows::core::{PCWSTR, w};

const CLASS: PCWSTR = w!("EasyDemoHelper");
const LATER: u32 = WM_APP + 1;
pub const TRAY: u32 = WM_APP + 2;
/// Another copy of the app was started.
const REOPEN: u32 = WM_APP + 3;
/// The installer asks a running copy to quit before it replaces or removes it.
const QUIT: u32 = WM_APP + 4;
/// Marks a project sent with WM_COPYDATA.
const PROJECT: usize = 0xED01;

type Work = Box<dyn FnOnce() + Send>;
static WORK: Mutex<Vec<Work>> = Mutex::new(Vec::new());
static WINDOW: Mutex<Option<usize>> = Mutex::new(None);

thread_local! {
    static TASKBAR_CREATED: Cell<u32> = const { Cell::new(0) };
}

/// The hidden window. The first call must come from the main thread.
pub fn window() -> HWND {
    let mut slot = WINDOW.lock().unwrap();
    let h = *slot.get_or_insert_with(|| unsafe {
        let instance = GetModuleHandleW(None).unwrap_or_default().into();
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(on_message), hInstance: instance, lpszClassName: CLASS, ..Default::default() });
        // Explorer tells every top-level window when it has restarted and lost all tray icons.
        TASKBAR_CREATED.set(RegisterWindowMessageW(w!("TaskbarCreated")));
        CreateWindowExW(WS_EX_TOOLWINDOW, CLASS, w!("EasyDemo"), WS_POPUP, 0, 0, 0, 0, None, None, Some(instance), None)
            .inspect_err(|e| log::error!("helper window: {e}"))
            .map_or(0, |h| h.0 as usize)
    });
    HWND(h as _)
}

/// Run `f` on the main thread, outside of GPUI.
pub fn later(f: impl FnOnce() + Send + 'static) {
    WORK.lock().unwrap().push(Box::new(f));
    let _ = unsafe { PostMessageW(Some(window()), LATER, WPARAM(0), LPARAM(0)) };
}

/// Hand a project to a copy of the app that is already running, or only ask it to show itself.
/// False when there is none.
pub fn send_to_running_app(project: Option<&str>) -> bool {
    let Ok(h) = (unsafe { FindWindowW(CLASS, None) }) else { return false };
    match project {
        None => unsafe { PostMessageW(Some(h), REOPEN, WPARAM(0), LPARAM(0)).is_ok() },
        Some(p) => {
            let text: Vec<u16> = p.encode_utf16().collect();
            let data = COPYDATASTRUCT { dwData: PROJECT, cbData: (text.len() * 2) as u32, lpData: text.as_ptr() as _ };
            // Waits until the other copy has read it.
            unsafe { SendMessageW(h, WM_COPYDATA, None, Some(LPARAM(&raw const data as isize))) }.0 != 0
        }
    }
}

/// Ask a running copy of the app to quit, and wait for it. True once none runs.
pub fn quit_running_app(timeout: std::time::Duration) -> bool {
    let Ok(h) = (unsafe { FindWindowW(CLASS, None) }) else { return true };
    let pid = crate::setup::pid_of(h);
    let _ = unsafe { PostMessageW(Some(h), QUIT, WPARAM(0), LPARAM(0)) };
    crate::setup::wait_for_exit(pid, timeout)
}

unsafe extern "system" fn on_message(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        LATER => {
            let work = std::mem::take(&mut *WORK.lock().unwrap());
            work.into_iter().for_each(|f| f());
        }
        TRAY => crate::menubar::on_tray(l.0 as u32 & 0xffff),
        WM_HOTKEY => crate::menubar::run_later(w.0 as isize),
        REOPEN => crate::menubar::with_app(crate::menubar::reopen),
        QUIT => crate::menubar::with_app(|cx| cx.quit()),
        WM_COPYDATA => {
            let data = unsafe { &*(l.0 as *const COPYDATASTRUCT) };
            if data.dwData != PROJECT {
                return LRESULT(0);
            }
            let text = unsafe { std::slice::from_raw_parts(data.lpData as *const u16, data.cbData as usize / 2) };
            crate::menubar::open_urls(vec![String::from_utf16_lossy(text)]);
            return LRESULT(1);
        }
        m if m != 0 && m == TASKBAR_CREATED.get() => crate::menubar::on_taskbar_created(),
        _ => return unsafe { DefWindowProcW(h, msg, w, l) },
    }
    LRESULT(0)
}
