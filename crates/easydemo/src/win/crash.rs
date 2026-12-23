//! A note in `%LOCALAPPDATA%\EasyDemo\crash.log` when the app crashes, since a window app has no console to print to.
//! It holds the Rust panic message and its place in the code, or for a crash outside Rust (inside whisper.cpp, a
//! driver or Windows) the exception code and the module it happened in. Nothing leaves the PC.

use std::io::Write as _;
use std::path::PathBuf;

use windows::Win32::Foundation::HMODULE;
use windows::Win32::System::Diagnostics::Debug::{EXCEPTION_POINTERS, SetUnhandledExceptionFilter};
use windows::Win32::System::LibraryLoader::{
    GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, GetModuleFileNameW, GetModuleHandleExW,
};
use windows::core::PCWSTR;

/// The file, made once at start so that writing it during a crash allocates as little as possible.
static FILE: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

pub fn record_crashes() {
    let Some(dir) = crate::platform::known_folder(&windows::Win32::UI::Shell::FOLDERID_LocalAppData).map(|p| p.join("EasyDemo"))
    else {
        return;
    };
    let _ = std::fs::create_dir_all(&dir);
    let _ = FILE.set(dir.join("crash.log"));
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current().name().unwrap_or("unnamed").to_string();
        let trace = std::backtrace::Backtrace::force_capture();
        write(&format!("panic on thread {thread}: {info}\n{trace}"));
        previous(info);
    }));
    unsafe { SetUnhandledExceptionFilter(Some(exception)) };
}

unsafe extern "system" fn exception(info: *const EXCEPTION_POINTERS) -> i32 {
    if let Some(record) = unsafe { info.as_ref().and_then(|i| i.ExceptionRecord.as_ref()) } {
        let at = record.ExceptionAddress;
        let (module, offset) = module_of(at);
        let what = match record.ExceptionCode.0 as u32 {
            0xC000_001D => " (an instruction this processor doesn't have)",
            0xC000_0005 => " (access violation)",
            0xC000_00FD => " (stack overflow)",
            0xC000_0409 => " (stopped on purpose by a security check)",
            _ => "",
        };
        write(&format!("exception {:#010x}{what} at {module}+{offset:#x}", record.ExceptionCode.0 as u32));
    }
    // EXCEPTION_CONTINUE_SEARCH: Windows still ends the app and records the crash as usual.
    0
}

fn module_of(at: *const core::ffi::c_void) -> (String, usize) {
    let mut module = HMODULE::default();
    let flags = GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT;
    if unsafe { GetModuleHandleExW(flags, PCWSTR(at as *const u16), &mut module) }.is_err() {
        return ("unknown".into(), at as usize);
    }
    let mut name = [0u16; 260];
    let len = unsafe { GetModuleFileNameW(Some(module), &mut name) } as usize;
    let path = String::from_utf16_lossy(&name[..len]);
    let file = path.rsplit('\\').next().unwrap_or(&path).to_string();
    (file, at as usize - module.0 as usize)
}

fn write(text: &str) {
    let Some(path) = FILE.get() else { return };
    let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) else { return };
    let when = crate::platform::date_for_file_name();
    let _ = writeln!(f, "== {when} EasyDemo {}\n{text}\n", env!("CARGO_PKG_VERSION"));
}
