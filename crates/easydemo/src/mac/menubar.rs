//! The icon in the macOS menu bar, and the shortcuts that work in every app.

use std::cell::OnceCell;
use std::ffi::c_void;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool, NSObject, NSObjectProtocol};
use objc2::{AllocAnyThread, define_class, msg_send, sel};
use objc2_foundation::{NSData, NSInteger, NSSize, NSString};

use super::Command::{self, self as C};
use super::{Entry, SHOWN, entries, index_of, run_later};

// NSEventModifierFlags
const CTRL: usize = 1 << 18;
const ALT: usize = 1 << 19;
const CMD: usize = 1 << 20;

thread_local! {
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

/// Add the icon to the menu bar.
pub fn install_icon() {
    const SQUARE: f64 = -2.0;
    unsafe {
        let target: Retained<Target> = msg_send![Target::alloc(), init];
        let bar: Retained<AnyObject> = msg_send![objc2::class!(NSStatusBar), systemStatusBar];
        let item: Retained<AnyObject> = msg_send![&*bar, statusItemWithLength: SQUARE];
        let data = NSData::with_bytes(include_bytes!("../../../../assets/MenuBarIcon.png"));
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

/// Key, modifiers and symbol of a menu row.
fn look(cmd: Command, recording: bool) -> (&'static str, usize, &'static str) {
    match cmd {
        C::New => ("\r", CTRL | CMD, if recording { "stop.circle" } else { "record.circle" }),
        C::Display => ("3", ALT | CMD, "menubar.dock.rectangle"),
        C::Window => ("4", ALT | CMD, "macwindow"),
        C::Area => ("5", ALT | CMD, "rectangle.dashed"),
        C::Settings => (",", CMD, ""),
        C::ShowInDock => ("d", CMD, ""),
        C::Projects => ("", 0, ""),
        C::Open => ("o", CMD, ""),
        C::OpenLast => ("z", ALT | CMD, ""),
        C::Quit => ("q", CMD, ""),
    }
}

fn fill(menu: &AnyObject, target: &Target) {
    let recording = SHOWN.with(|s| s.borrow().recording);
    let _: () = unsafe { msg_send![menu, removeAllItems] };
    let add = |e: &Entry| unsafe {
        let (key, mods, symbol) = look(e.cmd, recording);
        let ns = NSString::from_str;
        let item: Retained<AnyObject> = msg_send![
            msg_send![objc2::class!(NSMenuItem), alloc],
            initWithTitle: &*ns(e.title), action: sel!(pick:), keyEquivalent: &*ns(key)
        ];
        let _: () = msg_send![&*item, setKeyEquivalentModifierMask: mods];
        let _: () = msg_send![&*item, setTarget: target];
        let _: () = msg_send![&*item, setTag: index_of(e.cmd) as NSInteger];
        let _: () = msg_send![&*item, setEnabled: Bool::new(e.enabled)];
        if e.cmd == C::ShowInDock {
            let _: () = msg_send![&*item, setState: e.checked as NSInteger];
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
    for (i, group) in entries().iter().enumerate() {
        if i > 0 {
            unsafe {
                let line: Retained<AnyObject> = msg_send![objc2::class!(NSMenuItem), separatorItem];
                let _: () = msg_send![menu, addItem: &*line];
            }
        }
        group.iter().for_each(&add);
    }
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
            let id = HotKeyId { signature: SIGNATURE, id: index_of(cmd) as u32 };
            let mut out = std::ptr::null_mut();
            // They stay for as long as the app runs.
            let st = RegisterEventHotKey(key, mods, id, target, 0, &mut out);
            if st != 0 {
                log::warn!("shortcut for {cmd:?} is taken: {st}");
            }
        }
    }
}

/// Self-tests: open or close the menu.
pub fn debug_menu(open: bool) {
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

/// Self-tests: the same event macOS sends for a real key press.
pub fn debug_key(n: u32) {
    unsafe {
        let mut ev = std::ptr::null_mut();
        CreateEvent(std::ptr::null_mut(), KEYBOARD, PRESSED, 0.0, 0, &mut ev);
        let id = HotKeyId { signature: SIGNATURE, id: n };
        SetEventParameter(ev, DIRECT, HOT_KEY_ID, size_of::<HotKeyId>(), (&raw const id).cast());
        let st = SendEventToEventTarget(ev, GetApplicationEventTarget());
        ReleaseEvent(ev);
        log::debug!("sent shortcut {n}: {st}");
    }
}
