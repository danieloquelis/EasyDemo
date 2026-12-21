//! Small helpers around COM, clocks and power.

use std::sync::Once;

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Media::MediaFoundation::{MF_VERSION, MFSTARTUP_FULL, MFStartup};
use windows::Win32::System::Com::CoIncrementMTAUsage;
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::Power::{PowerClearRequest, PowerCreateRequest, PowerRequestDisplayRequired, PowerRequestSystemRequired, PowerSetRequest};
use windows::Win32::System::SystemServices::POWER_REQUEST_CONTEXT_VERSION;
use windows::Win32::System::Threading::{POWER_REQUEST_CONTEXT_SIMPLE_STRING, REASON_CONTEXT, REASON_CONTEXT_0};
use windows::core::PWSTR;

/// Call before using COM or Media Foundation. Cheap after the first time, and right for any thread.
pub fn init() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| unsafe {
        // Threads that never set up COM themselves share one apartment that lives as long as the app.
        if let Err(e) = CoIncrementMTAUsage() {
            log::error!("COM: {e}");
        }
        if let Err(e) = MFStartup(MF_VERSION, MFSTARTUP_FULL) {
            log::error!("Media Foundation: {e}");
        }
    });
}

/// Times for media files are plain seconds here.
pub fn cmtime_seconds(seconds: f64) -> f64 {
    seconds
}

/// Media Foundation counts in steps of 100 ns.
pub fn ticks(seconds: f64) -> i64 {
    (seconds * 1e7).round() as i64
}

/// Current time in seconds, on the clock that capture, sound and camera use for their samples.
pub fn host_seconds() -> f64 {
    let (mut now, mut per_second) = (0i64, 0i64);
    unsafe {
        let _ = QueryPerformanceCounter(&mut now);
        let _ = QueryPerformanceFrequency(&mut per_second);
    }
    now as f64 / per_second.max(1) as f64
}

/// Run `f`. (macOS frees temporary system objects here.)
pub fn pooled<T>(f: impl FnOnce() -> T) -> T {
    f()
}

/// Zero-terminated UTF-16.
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

pub fn wide_path(p: &std::path::Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    p.as_os_str().encode_wide().chain([0]).collect()
}

/// Keeps the PC and, if wanted, its display awake until dropped.
pub struct KeepAwake {
    request: Option<HANDLE>,
    display: bool,
}

unsafe impl Send for KeepAwake {}

impl KeepAwake {
    pub fn new(reason: &str, display: bool) -> Self {
        let mut text = wide(reason);
        let context = REASON_CONTEXT {
            Version: POWER_REQUEST_CONTEXT_VERSION,
            Flags: POWER_REQUEST_CONTEXT_SIMPLE_STRING,
            Reason: REASON_CONTEXT_0 { SimpleReasonString: PWSTR(text.as_mut_ptr()) },
        };
        let request = unsafe { PowerCreateRequest(&context) }.inspect_err(|e| log::warn!("can't keep the PC awake: {e}")).ok();
        if let Some(r) = request {
            unsafe {
                let _ = PowerSetRequest(r, PowerRequestSystemRequired);
                if display {
                    let _ = PowerSetRequest(r, PowerRequestDisplayRequired);
                }
            }
        }
        Self { request, display }
    }
}

impl Drop for KeepAwake {
    fn drop(&mut self) {
        let Some(r) = self.request else { return };
        unsafe {
            if self.display {
                let _ = PowerClearRequest(r, PowerRequestDisplayRequired);
            }
            let _ = PowerClearRequest(r, PowerRequestSystemRequired);
            let _ = CloseHandle(r);
        }
    }
}
