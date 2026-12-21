//! The icon in the menu bar (macOS) or beside the clock (Windows) with its menu, and the shortcuts
//! that work in every app.

use std::cell::{OnceCell, RefCell};
use std::path::PathBuf;

use gpui::{App, AsyncApp, BorrowAppContext};

use crate::platform;
use crate::recorder_ui;
use crate::state::{AppState, Mode, PopoverKind};

#[cfg(target_os = "macos")]
#[path = "mac/menubar.rs"]
mod sys;
#[cfg(target_os = "windows")]
#[path = "win/menubar.rs"]
mod sys;

pub use sys::install_hot_keys;
#[cfg(target_os = "windows")]
pub use sys::{on_taskbar_created, on_tray, remove_icon};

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
}

/// Run a command once the system is done with the menu or key press.
pub fn run_later(index: isize) {
    let Some(cmd) = usize::try_from(index).ok().and_then(|i| ALL.get(i).copied()) else { return };
    platform::later(move || {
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
            let start = s.settings.library_dir();
            platform::ask_for_project(&start, cx, move |dir| {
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

/// Projects opened from Finder or Explorer. They can arrive before the app is ready.
pub fn open_urls(urls: Vec<String>) {
    WAITING.with(|w| w.borrow_mut().extend(urls.iter().filter_map(|u| platform::path_from_url(u))));
    platform::later(|| {
        APP.with(|a| {
            if let Some(app) = a.get() {
                let _ = app.update(open_waiting);
            }
        });
    });
}

/// Open the projects opened that way. False when there are none.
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

/// Add the icon.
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
    sys::install_icon();
}

/// The app was started again while it runs, for example with the Dock icon.
pub fn reopen(cx: &mut App) {
    if cx.global::<AppState>().recording.is_none() {
        recorder_ui::open_bar(cx);
    }
}

/// Run `f` with the app, from outside of GPUI.
#[cfg(target_os = "windows")]
pub fn with_app(f: impl FnOnce(&mut App) + Send + 'static) {
    platform::later(move || {
        APP.with(|a| {
            if let Some(app) = a.get() {
                let _ = app.update(f);
            }
        })
    });
}

/// One row of the menu.
struct Entry {
    cmd: Command,
    title: &'static str,
    enabled: bool,
    checked: bool,
}

/// The rows of the menu, in groups.
fn entries() -> Vec<Vec<Entry>> {
    SHOWN.with(|s| {
        let s = s.borrow();
        let idle = !s.recording;
        let any = idle && crate::library::any(&s.library);
        let row = |cmd, title, enabled| Entry { cmd, title, enabled, checked: cmd == C::ShowInDock && s.in_dock };
        let mut settings = vec![row(C::Settings, "Show settings", idle)];
        if platform::HAS_DOCK {
            settings.push(row(C::ShowInDock, "Show EasyDemo in Dock", true));
        }
        vec![
            vec![row(C::New, if s.recording { "Stop recording" } else { "New recording…" }, true)],
            vec![
                row(C::Display, "Record display", idle),
                row(C::Window, "Record window", idle),
                row(C::Area, "Record area", idle),
            ],
            settings,
            vec![row(C::Projects, "Show previous projects", idle)],
            vec![row(C::Open, "Open project…", idle)],
            vec![row(C::OpenLast, "Open last project", any)],
            vec![row(C::Quit, "Quit EasyDemo", true)],
        ]
    })
}

fn index_of(cmd: Command) -> usize {
    ALL.iter().position(|a| *a == cmd).unwrap_or(0)
}

/// Self-tests: `menubar:open`, `menubar:close`, `menubar:key:N` and `menubar:N` for the Nth command.
pub fn debug(arg: &str, cx: &mut App) {
    match arg {
        "open" | "close" => sys::debug_menu(arg == "open"),
        _ => match arg.strip_prefix("key:").map(str::parse::<u32>) {
            Some(Ok(n)) => sys::debug_key(n),
            _ => {
                if let Some(c) = arg.parse::<usize>().ok().and_then(|i| ALL.get(i)) {
                    run(*c, cx);
                }
            }
        },
    }
}
