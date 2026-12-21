//! macOS-specific window tweaks that GPUI doesn't expose directly.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use block2::RcBlock;
use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool};
use objc2_foundation::{NSArray, NSBundle, NSDate, NSDateFormatter, NSInteger, NSLocale, NSRect, NSString, NSURL};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

use super::{PanelStyle, Space, is_self_test};
use easydemo_engine::content::WindowInfo;
use easydemo_engine::preview::CameraPreview;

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
pub fn activate_app_of(w: &WindowInfo) {
    let pid = w.pid;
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

/// Run `f` on the window after the current event, because moving a window calls back into GPUI.
fn with_window_later(window: &gpui::Window, f: impl FnOnce(*mut AnyObject) + Send + 'static) {
    let Some(win) = ns_window(window) else { return };
    unsafe {
        let _: *mut AnyObject = msg_send![win, retain];
    }
    let ptr = win as usize;
    dispatch2::DispatchQueue::main().exec_async(move || {
        let win = ptr as *mut AnyObject;
        f(win);
        unsafe {
            let _: () = msg_send![win, release];
        }
    });
}

/// Fill a window with a layer, above everything GPUI draws in it.
fn cover_with_layer(window: &gpui::Window, layer: Retained<AnyObject>) {
    let layer = Retained::into_raw(layer) as usize;
    with_window_later(window, move |win| unsafe {
        let Some(layer) = Retained::from_raw(layer as *mut AnyObject) else { return };
        let content: *mut AnyObject = msg_send![win, contentView];
        let _: () = msg_send![content, setWantsLayer: Bool::YES];
        let bounds: NSRect = msg_send![content, bounds];
        let _: () = msg_send![&*layer, setFrame: bounds];
        let _: () = msg_send![&*layer, setZPosition: 1.0f64];
        let host: *mut AnyObject = msg_send![content, layer];
        let _: () = msg_send![host, addSublayer: &*layer];
    });
}

/// Stands in for the camera picture in self-tests.
fn test_picture() -> Retained<AnyObject> {
    unsafe {
        let layer: Retained<AnyObject> = msg_send![objc2::class!(CAGradientLayer), layer];
        let color = |r: f64, g: f64, b: f64| objc2_core_graphics::CGColor::new_generic_rgb(r, g, b, 1.0);
        let (a, b) = (color(0.2, 0.5, 1.0), color(1.0, 0.4, 0.3));
        let list: Retained<AnyObject> = msg_send![objc2::class!(NSMutableArray), array];
        for c in [&a, &b] {
            let c: *const objc2_core_graphics::CGColor = &**c;
            let _: () = msg_send![&*list, addObject: c.cast::<AnyObject>()];
        }
        let _: () = msg_send![&*layer, setColors: &*list];
        layer
    }
}

/// Move a window by some points, down and to the right.
pub fn move_window_by(window: &gpui::Window, dx: f64, dy: f64) {
    with_window_later(window, move |win| unsafe {
        let mut f: NSRect = msg_send![win, frame];
        f.origin.x += dx;
        f.origin.y -= dy;
        let _: () = msg_send![win, setFrameOrigin: f.origin];
    });
}

/// Change a window's height without moving its top edge.
fn set_height_below_top(window: &gpui::Window, height: f64) {
    with_window_later(window, move |win| unsafe {
        let mut f: NSRect = msg_send![win, frame];
        f.origin.y += f.size.height - height;
        f.size.height = height;
        let _: () = msg_send![win, setFrame: f, display: Bool::YES];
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

fn file_url(path: &std::path::Path) -> Retained<NSURL> {
    NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()))
}

fn workspace() -> *mut AnyObject {
    unsafe { msg_send![objc2::class!(NSWorkspace), sharedWorkspace] }
}

fn open_url(url: &NSURL) {
    let ok: Bool = unsafe { msg_send![workspace(), openURL: url] };
    if !ok.as_bool() {
        log::warn!("couldn't open {url:?}");
    }
}

/// The icon of a running app.
pub fn app_icon(pid: i32) -> Option<Arc<gpui::Image>> {
    thread_local! {
        static ICONS: RefCell<HashMap<i32, Option<Arc<gpui::Image>>>> = RefCell::default();
    }
    ICONS.with_borrow_mut(|icons| icons.entry(pid).or_insert_with(|| read_app_icon(pid)).clone())
}

fn read_app_icon(pid: i32) -> Option<Arc<gpui::Image>> {
    const PNG: usize = 4;
    unsafe {
        let app: Option<Retained<AnyObject>> =
            msg_send![objc2::class!(NSRunningApplication), runningApplicationWithProcessIdentifier: pid];
        let image: Option<Retained<AnyObject>> = msg_send![&*app?, icon];
        let mut size = NSRect::new(Default::default(), objc2_foundation::NSSize::new(256.0, 256.0));
        let none: *mut AnyObject = std::ptr::null_mut();
        let cg: *mut objc2_core_graphics::CGImage =
            msg_send![&*image?, CGImageForProposedRect: &mut size, context: none, hints: none];
        if cg.is_null() {
            return None;
        }
        let bitmap: Option<Retained<AnyObject>> =
            msg_send![msg_send![objc2::class!(NSBitmapImageRep), alloc], initWithCGImage: cg];
        let options = objc2_foundation::NSDictionary::<NSString, AnyObject>::new();
        let data: Option<Retained<objc2_foundation::NSData>> =
            msg_send![&*bitmap?, representationUsingType: PNG, properties: &*options];
        Some(Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Png, data?.to_vec())))
    }
}

/// The path in a `file://` address.
pub fn path_from_url(url: &str) -> Option<std::path::PathBuf> {
    let url = NSURL::URLWithString(&NSString::from_str(url))?;
    if !url.isFileURL() {
        return None;
    }
    url.path().map(|p| p.to_string().into())
}

/// Show a file in Finder.
pub fn reveal(path: &std::path::Path) {
    if is_self_test() {
        return;
    }
    let urls = NSArray::from_retained_slice(&[file_url(path)]);
    unsafe {
        let _: () = msg_send![workspace(), activateFileViewerSelectingURLs: &*urls];
    }
}

pub fn open_path(path: &std::path::Path) {
    open_url(&file_url(path));
}

fn open_privacy_settings(pane: &str) {
    let link = format!("x-apple.systempreferences:com.apple.preference.security?Privacy_{pane}");
    if let Some(url) = NSURL::URLWithString(&NSString::from_str(&link)) {
        open_url(&url);
    }
}

/// Open System Settings at the Screen Recording privacy pane.
pub fn open_screen_recording_settings() {
    open_privacy_settings("ScreenCapture");
}

/// Open System Settings at the Microphone privacy pane.
pub fn open_microphone_settings() {
    open_privacy_settings("Microphone");
}

/// Open System Settings at the Speech Recognition privacy pane.
pub fn open_speech_settings() {
    open_privacy_settings("SpeechRecognition");
}

/// Open System Settings at the Camera privacy pane.
pub fn open_camera_settings() {
    open_privacy_settings("Camera");
}

/// The usual About window.
pub fn show_about() {
    unsafe {
        let app: *mut AnyObject = msg_send![objc2::class!(NSApplication), sharedApplication];
        let none: *mut AnyObject = std::ptr::null_mut();
        let _: () = msg_send![app, orderFrontStandardAboutPanel: none];
    }
}

/// Licenses of the libraries inside the app.
pub fn show_acknowledgements() {
    if let Some(p) = NSBundle::mainBundle().pathForResource_ofType(Some(&NSString::from_str("Acknowledgements")), Some(&NSString::from_str("txt"))) {
        open_path(std::path::Path::new(&p.to_string()));
    }
}

/// Ask where to save a video. The panel adds ".mp4" itself, because the sandbox only allows writing
/// to exactly the file it returns. `done` runs on the main thread.
pub fn ask_where_to_save(name: &str, _: &mut gpui::App, done: impl Fn(Option<std::path::PathBuf>) + 'static) {
    unsafe {
        let panel: *mut AnyObject = msg_send![objc2::class!(NSSavePanel), savePanel];
        if panel.is_null() {
            return done(None);
        }
        let types = NSArray::from_retained_slice(&[NSString::from_str("mp4")]);
        let _: () = msg_send![panel, setAllowedFileTypes: &*types];
        let _: () = msg_send![panel, setCanCreateDirectories: Bool::YES];
        let _: () = msg_send![panel, setExtensionHidden: Bool::NO];
        let _: () = msg_send![panel, setNameFieldStringValue: &*NSString::from_str(name)];
        let panel = Retained::retain(panel).expect("panel");
        let shown = panel.clone();
        let block = RcBlock::new(move |answer: NSInteger| {
            let url: Option<Retained<NSURL>> = if answer == 1 { msg_send![&*shown, URL] } else { None };
            done(url.and_then(|u| u.path()).map(|p| p.to_string().into()));
        });
        let _: () = msg_send![&*panel, beginWithCompletionHandler: &*block];
    }
}

/// Ask for a project. `done` runs on the main thread.
pub fn ask_for_project(start: &std::path::Path, _: &mut gpui::App, done: impl Fn(Option<std::path::PathBuf>) + 'static) {
    unsafe {
        let panel: *mut AnyObject = msg_send![objc2::class!(NSOpenPanel), openPanel];
        let Some(panel) = Retained::retain(panel) else { return done(None) };
        // Projects are packages: folders that count as one file.
        let _: () = msg_send![&*panel, setCanChooseFiles: Bool::YES];
        let _: () = msg_send![&*panel, setCanChooseDirectories: Bool::NO];
        let types = NSArray::from_retained_slice(&[NSString::from_str(easydemo_core::project::PROJECT_EXT)]);
        let _: () = msg_send![&*panel, setAllowedFileTypes: &*types];
        let _: () = msg_send![&*panel, setDirectoryURL: &*file_url(start)];
        let _: () = msg_send![&*panel, setPrompt: &*NSString::from_str("Open")];
        let _: () = msg_send![&*panel, setMessage: &*NSString::from_str("Choose an EasyDemo project")];
        let shown = panel.clone();
        let block = RcBlock::new(move |answer: NSInteger| {
            let url: Option<Retained<NSURL>> = if answer == 1 { msg_send![&*shown, URL] } else { None };
            done(url.and_then(|u| u.path()).map(|p| p.to_string().into()));
        });
        let _: () = msg_send![&*panel, beginWithCompletionHandler: &*block];
    }
}

/// Local date and time for file names, e.g. "2026-12-21 14.05.09".
pub fn date_for_file_name() -> String {
    let f = NSDateFormatter::new();
    f.setLocale(Some(&NSLocale::localeWithLocaleIdentifier(&NSString::from_str("en_US_POSIX"))));
    f.setDateFormat(Some(&NSString::from_str("yyyy-MM-dd HH.mm.ss")));
    f.stringFromDate(&NSDate::now()).to_string()
}

/// How a display's points relate to the positions of recordable things: they are the same points.
pub fn space(d: &dyn gpui::PlatformDisplay) -> Space {
    let o = d.bounds().origin;
    Space { origin: (f32::from(o.x).into(), f32::from(o.y).into()), scale: 1.0 }
}

/// Where to open a window that covers `rect` (global points).
pub fn place(rect: (f64, f64, f64, f64), _: &gpui::App) -> (gpui::Bounds<gpui::Pixels>, Option<gpui::DisplayId>) {
    let (x, y, w, h) = rect;
    (gpui::bounds(gpui::point(gpui::px(x as f32), gpui::px(y as f32)), gpui::size(gpui::px(w as f32), gpui::px(h as f32))), None)
}

/// GPUI already counts from the corner of the window's display.
pub fn from_display(b: gpui::Bounds<gpui::Pixels>, _: Option<gpui::DisplayId>) -> gpui::Bounds<gpui::Pixels> {
    b
}

/// The window's corner, counted from the corner of its display.
pub fn on_display(window: &gpui::Window, _: &gpui::App) -> gpui::Point<gpui::Pixels> {
    window.bounds().origin
}

/// A number that stays with a display.
pub fn display_key(d: &dyn gpui::PlatformDisplay) -> u64 {
    d.id().into()
}

pub fn start_window_move(window: &gpui::Window) {
    window.start_window_move();
}

/// Change a panel's height and keep its top or its bottom edge in place.
pub fn set_panel_height(window: &mut gpui::Window, height: f32, keep_top: bool) {
    if keep_top {
        set_height_below_top(window, height.into());
    } else {
        window.resize(gpui::size(window.bounds().size.width, gpui::px(height)));
    }
}

/// Run `f` on the main thread, outside of GPUI.
pub fn later(f: impl FnOnce() + Send + 'static) {
    dispatch2::DispatchQueue::main().exec_async(f);
}

/// The live camera picture in its own window. It is a system layer above everything GPUI draws.
pub struct CameraView {
    /// Switches the camera off when the window closes. None in self-tests.
    _camera: Option<CameraPreview>,
}

impl CameraView {
    pub fn new<T: 'static>(window: &gpui::Window, camera: Option<CameraPreview>, _: &mut gpui::Context<T>) -> Self {
        cover_with_layer(window, camera.as_ref().map(|c| c.layer()).unwrap_or_else(test_picture));
        if let Some(c) = &camera {
            c.start();
        }
        Self { _camera: camera }
    }

    pub fn element(&mut self, _: &mut gpui::Window) -> Option<gpui::AnyElement> {
        None
    }
}

pub use easydemo_core::project::default_library_dir;

/// Where settings, presets and background pictures live.
pub fn support_dir() -> std::path::PathBuf {
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from).unwrap_or_default();
    home.join("Library/Application Support/EasyDemo")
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
