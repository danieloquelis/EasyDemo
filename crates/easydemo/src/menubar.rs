//! The icon in the macOS menu bar with its menu, and the shortcuts that work in every app.

use std::cell::{OnceCell, RefCell};
use std::ffi::c_void;
use std::path::PathBuf;

use gpui::{App, AsyncApp, BorrowAppContext};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool, NSObject, NSObjectProtocol};
use objc2::{AllocAnyThread, define_class, msg_send, sel};
use objc2_foundation::{NSData, NSInteger, NSSize, NSString};

use crate::platform;
use crate::recorder_ui;
use crate::state::{AppState, Mode, PopoverKind};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Command {
    /// Opens the record bar, or stops the recording.
    New,
    Display,
    Window,
    Area,
    Settings,
    ShowInDock,
    Projects,
    Open,
    OpenLast,
    Quit,
}

use Command as C;
const ALL: [Command; 10] =
    [C::New, C::Display, C::Window, C::Area, C::Settings, C::ShowInDock, C::Projects, C::Open, C::OpenLast, C::Quit];

// NSEventModifierFlags
const CTRL: usize = 1 << 18;
const ALT: usize = 1 << 19;
const CMD: usize = 1 << 20;

/// What the menu shows, copied here because it may open while GPUI is busy.
#[derive(Default)]
struct Shown {
    recording: bool,
    in_dock: bool,
    library: PathBuf,
}

thread_local! {
    static APP: OnceCell<AsyncApp> = const { OnceCell::new() };
    static WAITING: RefCell<Vec<PathBuf>> = const { RefCell::new(Vec::new()) };
    static SHOWN: RefCell<Shown> = RefCell::default();
    static ITEM: OnceCell<(Retained<AnyObject>, Retained<Target>)> = const { OnceCell::new() };
}

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "EasyDemoMenuBarTarget"]
    struct Target;

    unsafe impl NSObjectProtocol for Target {}

    impl Target {
        #[unsafe(method(pick:))]
        fn pick(&self, item: &AnyObject) {
            let tag: NSInteger = unsafe { msg_send![item, tag] };
            run_later(tag);
        }

        #[unsafe(method(menuNeedsUpdate:))]
        fn needs_update(&self, menu: &AnyObject) {
            fill(menu, self);
        }
    }
);

/// Run a command once macOS is done with the menu or key press.
fn run_later(index: isize) {
    let Some(cmd) = usize::try_from(index).ok().and_then(|i| ALL.get(i).copied()) else { return };
    dispatch2::DispatchQueue::main().exec_async(move || {
        APP.with(|a| {
            if let Some(app) = a.get() {
                let _ = app.update(|cx| run(cmd, cx));
            }
        });
    });
}

pub fn run(cmd: Command, cx: &mut App) {
    log::debug!("command {cmd:?}");
    let s = cx.global::<AppState>();
    let recording = s.recording.is_some();
    let busy = recording || s.windows.countdown.is_some();
    match cmd {
        C::New if recording => recorder_ui::stop_recording(cx),
        C::Quit => cx.quit(),
        C::ShowInDock => {
            let on = !s.settings.show_in_dock;
            cx.update_global::<AppState, _>(|s, _| {
                s.settings.show_in_dock = on;
                s.settings.save();
            });
            if !recording {
                platform::set_dock_icon_visible(on);
                // Leaving the Dock also puts the app in the background.
                cx.activate(true);
            }
        }
        // Everything else would get in the way of the recording.
        _ if busy => {}
        C::New => {
            recorder_ui::open_bar(cx);
            cx.activate(true);
        }
        C::Display => recorder_ui::open_bar_with(Mode::Display, cx),
        C::Window => recorder_ui::open_bar_with(Mode::Window, cx),
        C::Area => recorder_ui::open_bar_with(Mode::Area, cx),
        C::Settings => recorder_ui::open_bar_menu(PopoverKind::Settings, cx),
        C::Projects => recorder_ui::open_bar_menu(PopoverKind::Library, cx),
        C::Open => {
            let app = cx.to_async();
            platform::ask_for_project(&s.settings.library_dir(), move |dir| {
                let Some(dir) = dir else { return };
                app.spawn(async move |cx| {
                    let _ = cx.update(|cx| open_project(dir, cx));
                })
                .detach();
            });
        }
        C::OpenLast => {
            if let Some((_, dir)) = crate::library::recent(s, 1).pop() {
                open_project(dir, cx);
            }
        }
    }
}

fn open_project(dir: PathBuf, cx: &mut App) {
    if easydemo_core::project::Project::load(&dir).is_err() {
        recorder_ui::show_notice("This isn't a complete EasyDemo project.", None, cx);
        return;
    }
    recorder_ui::close_bar(cx);
    crate::editor::open_editor(dir, cx);
    cx.activate(true);
}

/// Projects opened from Finder. They can arrive before the app is ready.
pub fn open_urls(urls: Vec<String>) {
    WAITING.with(|w| w.borrow_mut().extend(urls.iter().filter_map(|u| platform::path_from_url(u))));
    dispatch2::DispatchQueue::main().exec_async(|| {
        APP.with(|a| {
            if let Some(app) = a.get() {
                let _ = app.update(open_waiting);
            }
        });
    });
}

/// Open the projects chosen in Finder. False when there are none.
pub fn open_waiting(cx: &mut App) -> bool {
    let dirs = WAITING.with(|w| std::mem::take(&mut *w.borrow_mut()));
    let any = !dirs.is_empty();
    let s = cx.global::<AppState>();
    if any && (s.recording.is_some() || s.windows.countdown.is_some()) {
        recorder_ui::show_notice("Stop the recording first, then open the project.", None, cx);
        return true;
    }
    for dir in dirs {
        open_project(dir, cx);
    }
    any
}

/// Add the icon to the menu bar.
pub fn install(cx: &mut App) {
    let _ = APP.with(|a| a.set(cx.to_async()));
    let copy = |cx: &mut App| {
        let s = cx.global::<AppState>();
        let shown =
            Shown { recording: s.recording.is_some(), in_dock: s.settings.show_in_dock, library: s.settings.library_dir() };
        SHOWN.with(|c| *c.borrow_mut() = shown);
    };
    copy(cx);
    cx.observe_global::<AppState>(copy).detach();

    const SQUARE: f64 = -2.0;
    unsafe {
        let target: Retained<Target> = msg_send![Target::alloc(), init];
        let bar: Retained<AnyObject> = msg_send![objc2::class!(NSStatusBar), systemStatusBar];
        let item: Retained<AnyObject> = msg_send![&*bar, statusItemWithLength: SQUARE];
        let data = NSData::with_bytes(include_bytes!("../../../assets/MenuBarIcon.png"));
        let image: Option<Retained<AnyObject>> = msg_send![msg_send![objc2::class!(NSImage), alloc], initWithData: &*data];
        if let Some(image) = image {
            let _: () = msg_send![&*image, setSize: NSSize::new(18.0, 18.0)];
            // Black or white, to suit the menu bar.
            let _: () = msg_send![&*image, setTemplate: Bool::YES];
            let _: () = msg_send![&*image, setAccessibilityDescription: &*NSString::from_str("EasyDemo")];
            let button: Retained<AnyObject> = msg_send![&*item, button];
            let _: () = msg_send![&*button, setImage: &*image];
        }
        let menu: Retained<AnyObject> = msg_send![objc2::class!(NSMenu), new];
        let _: () = msg_send![&*menu, setAutoenablesItems: Bool::NO];
        let _: () = msg_send![&*menu, setDelegate: &*target];
        let _: () = msg_send![&*item, setMenu: &*menu];
        let _ = ITEM.with(|i| i.set((item, target)));
    }
}

fn fill(menu: &AnyObject, target: &Target) {
    SHOWN.with(|s| {
        let s = s.borrow();
        let idle = !s.recording;
        let any = idle && crate::library::any(&s.library);
        let _: () = unsafe { msg_send![menu, removeAllItems] };
        let add = |c: Command, title: &str, key: &str, mods: usize, symbol: &str, on: bool| unsafe {
            let ns = NSString::from_str;
            let item: Retained<AnyObject> = msg_send![
                msg_send![objc2::class!(NSMenuItem), alloc],
                initWithTitle: &*ns(title), action: sel!(pick:), keyEquivalent: &*ns(key)
            ];
            let _: () = msg_send![&*item, setKeyEquivalentModifierMask: mods];
            let _: () = msg_send![&*item, setTarget: target];
            let _: () = msg_send![&*item, setTag: ALL.iter().position(|a| *a == c).unwrap_or(0) as NSInteger];
            let _: () = msg_send![&*item, setEnabled: Bool::new(on)];
            if c == C::ShowInDock {
                let _: () = msg_send![&*item, setState: s.in_dock as NSInteger];
            }
            if !symbol.is_empty() {
                let none: *mut AnyObject = std::ptr::null_mut();
                let image: Option<Retained<AnyObject>> = msg_send![
                    objc2::class!(NSImage), imageWithSystemSymbolName: &*ns(symbol), accessibilityDescription: none
                ];
                if let Some(image) = image {
                    let _: () = msg_send![&*item, setImage: &*image];
                    // macOS 27 hides menu icons unless told otherwise.
                    const VISIBLE: NSInteger = 1;
                    let known: Bool = msg_send![&*item, respondsToSelector: sel!(setPreferredImageVisibility:)];
                    if known.as_bool() {
                        let _: () = msg_send![&*item, setPreferredImageVisibility: VISIBLE];
                    }
                }
            }
            let _: () = msg_send![menu, addItem: &*item];
        };
        let line = || unsafe {
            let item: Retained<AnyObject> = msg_send![objc2::class!(NSMenuItem), separatorItem];
            let _: () = msg_send![menu, addItem: &*item];
        };
        if s.recording {
            add(C::New, "Stop recording", "\r", CTRL | CMD, "stop.circle", true);
        } else {
            add(C::New, "New recording…", "\r", CTRL | CMD, "record.circle", true);
        }
        line();
        add(C::Display, "Record display", "3", ALT | CMD, "menubar.dock.rectangle", idle);
        add(C::Window, "Record window", "4", ALT | CMD, "macwindow", idle);
        add(C::Area, "Record area", "5", ALT | CMD, "rectangle.dashed", idle);
        line();
        add(C::Settings, "Show settings", ",", CMD, "", idle);
        add(C::ShowInDock, "Show EasyDemo in Dock", "d", CMD, "", true);
        line();
        add(C::Projects, "Show previous projects", "", 0, "", idle);
        line();
        add(C::Open, "Open project…", "o", CMD, "", idle);
        line();
        add(C::OpenLast, "Open last project", "z", ALT | CMD, "", any);
        line();
        add(C::Quit, "Quit EasyDemo", "q", CMD, "", true);
    });
}

// ───────────────────────────── shortcuts that work in every app ─────────────────────────────

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct HotKeyId {
    signature: u32,
    id: u32,
}

#[repr(C)]
struct EventType {
    class: u32,
    kind: u32,
}

type Handler = extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> i32;

// The only public way to have a shortcut without asking to watch the whole keyboard.
#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    fn GetApplicationEventTarget() -> *mut c_void;
    fn InstallEventHandler(
        target: *mut c_void,
        handler: Handler,
        count: usize,
        types: *const EventType,
        data: *mut c_void,
        out: *mut *mut c_void,
    ) -> i32;
    fn RegisterEventHotKey(code: u32, mods: u32, id: HotKeyId, target: *mut c_void, options: u32, out: *mut *mut c_void)
    -> i32;
    fn GetEventParameter(
        event: *mut c_void,
        name: u32,
        kind: u32,
        out_kind: *mut u32,
        size: usize,
        out_size: *mut usize,
        out: *mut c_void,
    ) -> i32;
    fn CreateEvent(alloc: *mut c_void, class: u32, kind: u32, when: f64, flags: u32, out: *mut *mut c_void) -> i32;
    fn SetEventParameter(event: *mut c_void, name: u32, kind: u32, size: usize, data: *const c_void) -> i32;
    fn SendEventToEventTarget(event: *mut c_void, target: *mut c_void) -> i32;
    fn ReleaseEvent(event: *mut c_void);
}

const fn code(s: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*s)
}
const KEYBOARD: u32 = code(b"keyb");
const PRESSED: u32 = 5;
const DIRECT: u32 = code(b"----");
const HOT_KEY_ID: u32 = code(b"hkid");
const SIGNATURE: u32 = code(b"EDmo");

extern "C" fn on_hot_key(_: *mut c_void, event: *mut c_void, _: *mut c_void) -> i32 {
    const NOT_HANDLED: i32 = -9874;
    let mut id = HotKeyId::default();
    let st = unsafe {
        GetEventParameter(
            event,
            DIRECT,
            HOT_KEY_ID,
            std::ptr::null_mut(),
            size_of::<HotKeyId>(),
            std::ptr::null_mut(),
            (&raw mut id).cast(),
        )
    };
    if st != 0 || id.signature != SIGNATURE {
        return NOT_HANDLED;
    }
    run_later(id.id as isize);
    0
}

pub fn install_hot_keys() {
    const CMD: u32 = 0x100;
    const ALT: u32 = 0x800;
    const CTRL: u32 = 0x1000;
    // Key codes of Return, 3, 4 and 5.
    let keys = [(C::New, 36, CTRL | CMD), (C::Display, 20, ALT | CMD), (C::Window, 21, ALT | CMD), (C::Area, 23, ALT | CMD)];
    unsafe {
        let target = GetApplicationEventTarget();
        let types = EventType { class: KEYBOARD, kind: PRESSED };
        let st = InstallEventHandler(target, on_hot_key, 1, &types, std::ptr::null_mut(), std::ptr::null_mut());
        if st != 0 {
            log::warn!("shortcuts: {st}");
            return;
        }
        for (cmd, key, mods) in keys {
            let id = HotKeyId { signature: SIGNATURE, id: ALL.iter().position(|a| *a == cmd).unwrap_or(0) as u32 };
            let mut out = std::ptr::null_mut();
            // They stay for as long as the app runs.
            let st = RegisterEventHotKey(key, mods, id, target, 0, &mut out);
            if st != 0 {
                log::warn!("shortcut for {cmd:?} is taken: {st}");
            }
        }
    }
}

/// Self-tests: `menubar:open`, `menubar:close`, `menubar:key:N` and `menubar:N` for the Nth command.
pub fn debug(arg: &str, cx: &mut App) {
    match arg {
        "open" | "close" => {
            let open = arg == "open";
            ITEM.with(|i| unsafe {
                let Some((item, _)) = i.get() else { return };
                let none: *mut AnyObject = std::ptr::null_mut();
                if open {
                    let button: Retained<AnyObject> = msg_send![&**item, button];
                    // From the run loop like a real click: the call lasts until the menu closes.
                    let _: () = msg_send![&*button, performSelector: sel!(performClick:), withObject: none, afterDelay: 0.0f64];
                } else {
                    let menu: Retained<AnyObject> = msg_send![&**item, menu];
                    let _: () = msg_send![&*menu, cancelTracking];
                }
            });
        }
        _ => match arg.strip_prefix("key:").map(str::parse::<u32>) {
            // The same event macOS sends for a real key press.
            Some(Ok(n)) => unsafe {
                let mut ev = std::ptr::null_mut();
                CreateEvent(std::ptr::null_mut(), KEYBOARD, PRESSED, 0.0, 0, &mut ev);
                let id = HotKeyId { signature: SIGNATURE, id: n };
                SetEventParameter(ev, DIRECT, HOT_KEY_ID, size_of::<HotKeyId>(), (&raw const id).cast());
                let st = SendEventToEventTarget(ev, GetApplicationEventTarget());
                ReleaseEvent(ev);
                log::debug!("sent shortcut {n}: {st}");
            },
            _ => {
                if let Some(c) = arg.parse::<usize>().ok().and_then(|i| ALL.get(i)) {
                    run(*c, cx);
                }
            }
        },
    }
}
