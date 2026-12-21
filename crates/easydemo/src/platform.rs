//! macOS-specific window tweaks that GPUI doesn't expose directly.

use objc2::msg_send;
use objc2::runtime::{AnyObject, Bool};
use objc2_foundation::NSInteger;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

fn ns_view(window: &gpui::Window) -> Option<*mut AnyObject> {
    let handle = HasWindowHandle::window_handle(window).ok()?;
    match handle.as_raw() {
        RawWindowHandle::AppKit(h) => Some(h.ns_view.as_ptr() as *mut AnyObject),
        _ => None,
    }
}

fn ns_window(window: &gpui::Window) -> Option<*mut AnyObject> {
    let view = ns_view(window)?;
    let win: *mut AnyObject = unsafe { msg_send![view, window] };
    (!win.is_null()).then_some(win)
}

/// Show this window's colors as sRGB, like the exported video, instead of the display's native range.
pub fn use_srgb(window: &gpui::Window) {
    let Some(win) = ns_window(window) else { return };
    unsafe {
        let space: *mut AnyObject = msg_send![objc2::class!(NSColorSpace), sRGBColorSpace];
        let _: () = msg_send![win, setColorSpace: space];
    }
}

/// Bring another app to the front. Inactive windows are drawn gray, so the recorded app needs focus.
pub fn activate_app(pid: i32) {
    unsafe {
        let app: *mut AnyObject =
            msg_send![objc2::class!(NSRunningApplication), runningApplicationWithProcessIdentifier: pid];
        if app.is_null() {
            return;
        }
        let ns_app: *mut AnyObject = msg_send![objc2::class!(NSApplication), sharedApplication];
        let _: () = msg_send![ns_app, yieldActivationToApplication: app];
        // NSApplicationActivateAllWindows would shuffle the user's windows; the default is enough.
        let ok: Bool = msg_send![app, activateWithOptions: 0usize];
        if !ok.as_bool() {
            log::warn!("couldn't bring the recorded app to the front");
        }
    }
}

#[derive(Clone, Copy)]
pub struct PanelStyle {
    /// Corner radius for the window content (and its blur), in points. 0 = square.
    pub radius: f64,
    /// NSWindow level (e.g. 25 = status bar level, 101 = pop-up menu).
    pub level: Option<NSInteger>,
    /// Keep the window out of screen captures.
    pub hide_from_capture: bool,
    pub all_spaces: bool,
    pub shadow: bool,
    /// Hide the traffic-light buttons.
    pub hide_buttons: bool,
}

impl Default for PanelStyle {
    fn default() -> Self {
        Self { radius: 0.0, level: None, hide_from_capture: true, all_spaces: true, shadow: true, hide_buttons: true }
    }
}

/// Apply panel styling to a GPUI window. Safe to call repeatedly.
///
/// The work is deferred to the next main-queue turn: changing the style mask makes AppKit
/// send resize callbacks synchronously, which would re-enter GPUI while it is rendering.
pub fn style_panel(window: &gpui::Window, style: &PanelStyle) {
    let Some(win) = ns_window(window) else { return };
    let style = PanelStyle { ..*style };
    unsafe {
        let _: *mut AnyObject = msg_send![win, retain];
    }
    let ptr = win as usize;
    dispatch2::DispatchQueue::main().exec_async(move || {
        let win = ptr as *mut AnyObject;
        apply_style(win, &style);
        unsafe {
            let _: () = msg_send![win, release];
        }
    });
}

fn apply_style(win: *mut AnyObject, style: &PanelStyle) {
    unsafe {
        if let Some(level) = style.level {
            let _: () = msg_send![win, setLevel: level];
        }
        if style.hide_from_capture && std::env::var_os("EASYDEMO_SNAPSHOT").is_none() {
            // NSWindowSharingNone
            let _: () = msg_send![win, setSharingType: 0 as NSInteger];
        }
        if style.all_spaces {
            // canJoinAllSpaces (1) | fullScreenAuxiliary (256) | stationary (16)
            let _: () = msg_send![win, setCollectionBehavior: (1usize | 256 | 16)];
        }
        let _: () = msg_send![win, setHasShadow: Bool::new(style.shadow)];
        // Dark vibrant appearance so blurred panels read as dark glass.
        let name = objc2_foundation::NSString::from_str("NSAppearanceNameDarkAqua");
        let appearance: *mut AnyObject = msg_send![objc2::class!(NSAppearance), appearanceNamed: &*name];
        if !appearance.is_null() {
            let _: () = msg_send![win, setAppearance: appearance];
        }
        if style.hide_buttons {
            // Borderless, non-activating panel with full-size content.
            let mask: usize = (1 << 7) | (1 << 15);
            let _: () = msg_send![win, setStyleMask: mask];
            for kind in 0..3usize {
                let b: *mut AnyObject = msg_send![win, standardWindowButton: kind];
                if !b.is_null() {
                    let _: () = msg_send![b, setHidden: Bool::YES];
                }
            }
        }
        if style.radius > 0.0 {
            let content: *mut AnyObject = msg_send![win, contentView];
            if !content.is_null() {
                let _: () = msg_send![content, setWantsLayer: Bool::YES];
                let layer: *mut AnyObject = msg_send![content, layer];
                if !layer.is_null() {
                    let _: () = msg_send![layer, setCornerRadius: style.radius];
                    let _: () = msg_send![layer, setMasksToBounds: Bool::YES];
                    // continuous corners
                    let curve = objc2_foundation::NSString::from_str("continuous");
                    let _: () = msg_send![layer, setCornerCurve: &*curve];
                }
                let subviews: *mut AnyObject = msg_send![content, subviews];
                let count: usize = msg_send![subviews, count];
                for i in 0..count {
                    let v: *mut AnyObject = msg_send![subviews, objectAtIndex: i];
                    let _: () = msg_send![v, setWantsLayer: Bool::YES];
                    let l: *mut AnyObject = msg_send![v, layer];
                    if !l.is_null() {
                        let _: () = msg_send![l, setCornerRadius: style.radius];
                        let _: () = msg_send![l, setMasksToBounds: Bool::YES];
                    }
                }
            }
            let _: () = msg_send![win, invalidateShadow];
        }
    }
}

/// Let clicks pass through the window (for full-screen highlight overlays).
pub fn set_ignores_mouse(window: &gpui::Window, ignore: bool) {
    if let Some(win) = ns_window(window) {
        unsafe {
            let _: () = msg_send![win, setIgnoresMouseEvents: Bool::new(ignore)];
        }
    }
}

/// Show or hide the app's Dock icon (regular vs accessory activation policy).
pub fn set_dock_icon_visible(visible: bool) {
    unsafe {
        let app: *mut AnyObject = msg_send![objc2::class!(NSApplication), sharedApplication];
        let policy: NSInteger = if visible { 0 } else { 1 };
        let _: Bool = msg_send![app, setActivationPolicy: policy];
    }
}

/// Reveal a file in Finder.
pub fn reveal_in_finder(path: &std::path::Path) {
    if std::env::var_os("EASYDEMO_SNAPSHOT").is_some() {
        return;
    }
    let _ = std::process::Command::new("open").arg("-R").arg(path).spawn();
}

pub fn open_path(path: &std::path::Path) {
    let _ = std::process::Command::new("open").arg(path).spawn();
}

/// Open System Settings at the Screen Recording privacy pane.
pub fn open_screen_recording_settings() {
    let _ = std::process::Command::new("open")
        .arg("x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture")
        .spawn();
}

/// Hide the traffic-light buttons (GPUI may re-show them after layout).
pub fn hide_window_buttons(window: &gpui::Window) {
    let Some(win) = ns_window(window) else { return };
    unsafe {
        for kind in 0..3usize {
            let b: *mut AnyObject = msg_send![win, standardWindowButton: kind];
            if !b.is_null() {
                let _: () = msg_send![b, setHidden: Bool::YES];
            }
        }
    }
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGPreflightScreenCaptureAccess() -> bool;
    fn CGRequestScreenCaptureAccess() -> bool;
}

/// Whether this process may capture the screen (no prompt).
pub fn screen_access_granted() -> bool {
    unsafe { CGPreflightScreenCaptureAccess() }
}

/// Ask macOS for screen capture access (shows the system prompt the first time).
pub fn request_screen_access() -> bool {
    unsafe { CGRequestScreenCaptureAccess() }
}

/// Open System Settings at the Microphone privacy pane.
pub fn open_microphone_settings() {
    let _ = std::process::Command::new("open")
        .arg("x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone")
        .spawn();
}

/// Open System Settings at the Speech Recognition privacy pane.
pub fn open_speech_settings() {
    let _ = std::process::Command::new("open")
        .arg("x-apple.systempreferences:com.apple.preference.security?Privacy_SpeechRecognition")
        .spawn();
}

/// Open System Settings at the Camera privacy pane.
pub fn open_camera_settings() {
    let _ = std::process::Command::new("open")
        .arg("x-apple.systempreferences:com.apple.preference.security?Privacy_Camera")
        .spawn();
}
