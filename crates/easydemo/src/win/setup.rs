//! Installing, updating and removing EasyDemo on Windows. The app is its own installer: started as
//! `EasyDemo-…-Installer.exe` (or with `--install`) it shows a small window that copies it to
//! `AppData\Local\Programs\EasyDemo`, adds it to the Start menu and to Windows' list of apps. `--uninstall` removes it
//! again. Everything is for the current user only, so no administrator rights are needed. Add `--quiet` to do it
//! without a window.

use std::os::windows::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context as _, bail};
use gpui::prelude::*;
use gpui::{
    App, Bounds, Context, FontWeight, Image, ImageFormat, IntoElement, ParentElement, Render, Styled, TitlebarOptions, Window,
    WindowBounds, WindowControlArea, WindowOptions, div, img, linear_color_stop, linear_gradient, point, px, relative, size,
};
use windows::Win32::Foundation::{ERROR_SUCCESS, WAIT_OBJECT_0};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, IPersistFile};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_WRITE, REG_DWORD, REG_OPTION_NON_VOLATILE, REG_SZ, RRF_RT_REG_SZ, RegCloseKey, RegCreateKeyExW,
    RegDeleteTreeW, RegGetValueW, RegSetValueExW,
};
use windows::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject};
use windows::Win32::UI::Shell::{
    FOLDERID_Desktop, FOLDERID_LocalAppData, FOLDERID_Programs, FOLDERID_UserProgramFiles, IShellLinkW, SHCNE_ASSOCCHANGED, SHCNF_IDLIST,
    SHChangeNotify, ShellLink,
};
use windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;
use windows::core::{HSTRING, Interface as _};

use crate::platform::known_folder;
use crate::theme::*;
use crate::widgets::switch;

const VERSION: &str = env!("CARGO_PKG_VERSION");
const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\EasyDemo";
const ICON: &[u8] = include_bytes!("../../../../packaging/SetupIcon.png");
/// Processes started from here must not open a console window or stay tied to this one.
const DETACHED_PROCESS: u32 = 0x0000_0008;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Launch {
    Install,
    Uninstall,
}

/// Whether this start is about installing or removing, and whether without a window.
pub fn wanted(args: &[String]) -> Option<(Launch, bool)> {
    // The Store installs, updates and removes its own copy.
    if is_packaged() {
        return None;
    }
    let quiet = args.iter().any(|a| a == "--quiet");
    if args.iter().any(|a| a == "--uninstall") {
        return Some((Launch::Uninstall, quiet));
    }
    if args.iter().any(|a| a == "--install") {
        return Some((Launch::Install, quiet));
    }
    // The file people download is called EasyDemo-3.0.0-Installer.exe (3.0.0 was first EasyDemo-3.0.0-Setup.exe).
    let named_setup = std::env::current_exe()
        .ok()
        .and_then(|e| e.file_stem().map(|s| s.to_string_lossy().to_lowercase()))
        .is_some_and(|s| s.contains("installer") || s.contains("setup"));
    (args.is_empty() && named_setup).then_some((Launch::Install, false))
}

/// True when this copy came from the Microsoft Store (an MSIX package).
pub fn is_packaged() -> bool {
    let mut len = 0u32;
    // APPMODEL_ERROR_NO_PACKAGE (15700) when it runs on its own.
    let r = unsafe { windows::Win32::Storage::Packaging::Appx::GetCurrentPackageFullName(&mut len, None) };
    r.0 != 15700
}

/// The Microsoft Store copy asks Windows once for leave to record without the yellow frame, when it is in front.
pub fn ask_for_capture_access() {
    if is_packaged() {
        easydemo_engine::capture::ask_for_access();
    }
}

// ───────────────────────────── where things go ─────────────────────────────

/// `AppData\Local\Programs\EasyDemo`. Windows only answers for the Programs folder once it exists.
fn install_dir() -> PathBuf {
    known_folder(&FOLDERID_UserProgramFiles)
        .or_else(|| known_folder(&FOLDERID_LocalAppData).map(|p| p.join("Programs")))
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default()).join("Programs"))
        .join("EasyDemo")
}

pub fn installed_exe() -> PathBuf {
    install_dir().join("EasyDemo.exe")
}

fn start_menu_link() -> Option<PathBuf> {
    known_folder(&FOLDERID_Programs).map(|p| p.join("EasyDemo.lnk"))
}

fn desktop_link() -> Option<PathBuf> {
    known_folder(&FOLDERID_Desktop).map(|p| p.join("EasyDemo.lnk"))
}

/// Settings, presets and the speech model; never the recordings.
fn data_dirs() -> Vec<PathBuf> {
    let mut dirs = vec![crate::platform::support_dir()];
    dirs.extend(known_folder(&FOLDERID_LocalAppData).map(|p| p.join("EasyDemo")));
    dirs
}

fn running_from_install_dir() -> bool {
    let here = std::env::current_exe().ok().and_then(|e| e.canonicalize().ok());
    here.is_some_and(|h| install_dir().canonicalize().is_ok_and(|d| h.starts_with(d)))
}

/// The installed version, from Windows' list of apps.
fn installed_version() -> Option<String> {
    let mut buf = [0u16; 64];
    let mut len = (buf.len() * 2) as u32;
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(UNINSTALL_KEY),
            &HSTRING::from("DisplayVersion"),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut len),
        )
    };
    (r == ERROR_SUCCESS).then(|| String::from_utf16_lossy(&buf[..(len as usize / 2).saturating_sub(1)]))
}

fn version_tuple(v: &str) -> Vec<u32> {
    v.split('.').map(|p| p.trim().parse().unwrap_or(0)).collect()
}

// ───────────────────────────── the work ─────────────────────────────

type Progress<'a> = &'a mut dyn FnMut(f32, &str);

fn install(desktop: bool, progress: Progress) -> anyhow::Result<()> {
    progress(0.1, "Closing EasyDemo…");
    if !crate::platform::quit_running_app(Duration::from_secs(10)) {
        bail!("EasyDemo is still open. Quit it from its icon beside the clock, then try again.");
    }
    progress(0.3, "Copying EasyDemo…");
    let me = std::env::current_exe()?;
    let dir = install_dir();
    std::fs::create_dir_all(&dir).with_context(|| format!("can't create {}", dir.display()))?;
    let exe = installed_exe();
    let new = exe.with_extension("new");
    std::fs::copy(&me, &new).context("copying the app")?;
    // A file that is in use can't be replaced, but it can be moved aside.
    let old = exe.with_extension("old");
    std::fs::remove_file(&old).ok();
    if exe.exists() {
        std::fs::rename(&exe, &old).context("EasyDemo is still in use")?;
    }
    std::fs::rename(&new, &exe)?;
    std::fs::remove_file(&old).ok();

    progress(0.6, "Adding it to the Start menu…");
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.ok().ok();
    if let Some(link) = start_menu_link() {
        shortcut(&link, &exe).context("adding EasyDemo to the Start menu")?;
    }
    if let Some(link) = desktop_link() {
        if desktop {
            shortcut(&link, &exe).context("adding the desktop shortcut")?;
        }
    }

    progress(0.85, "Adding it to Windows' list of apps…");
    register(&exe)?;
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
    progress(1.0, "Done");
    Ok(())
}

fn uninstall(remove_data: bool, progress: Progress) -> anyhow::Result<()> {
    progress(0.1, "Closing EasyDemo…");
    if !crate::platform::quit_running_app(Duration::from_secs(10)) {
        bail!("EasyDemo is still open. Quit it from its icon beside the clock, then try again.");
    }
    progress(0.4, "Removing the Start menu entry…");
    for link in [start_menu_link(), desktop_link()].into_iter().flatten() {
        std::fs::remove_file(link).ok();
    }
    // Already gone is fine.
    let _ = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(UNINSTALL_KEY)) };
    progress(0.7, "Removing the app…");
    let dir = install_dir();
    if dir.exists() {
        std::fs::remove_dir_all(&dir).with_context(|| format!("can't remove {}", dir.display()))?;
    }
    if remove_data {
        progress(0.9, "Removing settings and the speech model…");
        for d in data_dirs() {
            std::fs::remove_dir_all(d).ok();
        }
    }
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
    progress(1.0, "Done");
    Ok(())
}

fn shortcut(link: &Path, target: &Path) -> anyhow::Result<()> {
    unsafe {
        let l: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        l.SetPath(&HSTRING::from(target.as_os_str()))?;
        if let Some(dir) = target.parent() {
            l.SetWorkingDirectory(&HSTRING::from(dir.as_os_str()))?;
        }
        l.SetDescription(&HSTRING::from("Record your screen with automatic zooms, camera and captions"))?;
        l.SetIconLocation(&HSTRING::from(target.as_os_str()), 0)?;
        l.cast::<IPersistFile>()?.Save(&HSTRING::from(link.as_os_str()), true)?;
    }
    Ok(())
}

/// The entry in Settings › Apps, with which EasyDemo can be removed again.
fn register(exe: &Path) -> anyhow::Result<()> {
    let mut key = HKEY::default();
    let r = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            &HSTRING::from(UNINSTALL_KEY),
            None,
            None,
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &mut key,
            None,
        )
    };
    if r != ERROR_SUCCESS {
        bail!("can't add EasyDemo to the list of apps ({r:?})");
    }
    let exe_text = exe.display().to_string();
    let size_kb = std::fs::metadata(exe).map_or(0, |m| (m.len() / 1024) as u32);
    let text = |name: &str, value: &str| {
        let v: Vec<u16> = value.encode_utf16().chain([0]).collect();
        let bytes = unsafe { std::slice::from_raw_parts(v.as_ptr().cast::<u8>(), v.len() * 2) };
        unsafe { RegSetValueExW(key, &HSTRING::from(name), None, REG_SZ, Some(bytes)) }
    };
    let number = |name: &str, value: u32| unsafe {
        RegSetValueExW(key, &HSTRING::from(name), None, REG_DWORD, Some(&value.to_le_bytes()))
    };
    let results = [
        text("DisplayName", "EasyDemo"),
        text("DisplayVersion", VERSION),
        text("Publisher", "EasyDemo"),
        text("DisplayIcon", &format!("{exe_text},0")),
        text("InstallLocation", &install_dir().display().to_string()),
        text("UninstallString", &format!("\"{exe_text}\" --uninstall")),
        text("QuietUninstallString", &format!("\"{exe_text}\" --uninstall --quiet")),
        text("URLInfoAbout", "https://github.com/danieloquelis/EasyDemo"),
        number("EstimatedSize", size_kb),
        number("NoModify", 1),
        number("NoRepair", 1),
    ];
    unsafe { RegCloseKey(key) }.ok().ok();
    if let Some(e) = results.iter().find(|r| **r != ERROR_SUCCESS) {
        bail!("can't add EasyDemo to the list of apps ({e:?})");
    }
    Ok(())
}

/// Start the installed app on its own, so it keeps running after this window closes.
fn open_installed() {
    let exe = installed_exe();
    if let Err(e) = std::process::Command::new(&exe).current_dir(install_dir()).creation_flags(DETACHED_PROCESS).spawn() {
        log::warn!("can't open {}: {e}", exe.display());
    }
}

/// A program can't delete its own file while it runs, so removal runs from a copy in the temporary folder, which
/// is deleted once it ends.
fn run_from_temp_copy(args: &[String]) -> anyhow::Result<()> {
    let copy = std::env::temp_dir().join(format!("EasyDemo-uninstall-{}.exe", std::process::id()));
    std::fs::copy(std::env::current_exe()?, &copy)?;
    std::process::Command::new(&copy).args(args).current_dir(std::env::temp_dir()).creation_flags(DETACHED_PROCESS).spawn()?;
    Ok(())
}

fn delete_this_copy_later() {
    let Ok(me) = std::env::current_exe() else { return };
    if !me.starts_with(std::env::temp_dir()) {
        return;
    }
    // Waits for this process to end, however long the window stays open.
    let script = format!(
        "Wait-Process -Id {} -ErrorAction SilentlyContinue; Remove-Item -LiteralPath '{}' -Force",
        std::process::id(),
        me.display().to_string().replace('\'', "''")
    );
    let _ = std::process::Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
}

/// Entry point for `wanted`'s answer.
pub fn run(launch: Launch, quiet: bool, args: &[String]) {
    if launch == Launch::Uninstall && running_from_install_dir() {
        if let Err(e) = run_from_temp_copy(args) {
            eprintln!("error: {e:#}");
            std::process::exit(1);
        }
        return;
    }
    delete_this_copy_later();
    if quiet {
        let mut say = |_: f32, what: &str| eprintln!("{what}");
        let result = match launch {
            Launch::Install => install(args.iter().any(|a| a == "--desktop-shortcut"), &mut say),
            Launch::Uninstall => uninstall(args.iter().any(|a| a == "--remove-data"), &mut say),
        };
        if let Err(e) = result {
            eprintln!("error: {e:#}");
            std::process::exit(1);
        }
        return;
    }
    run_window(launch);
}

// ───────────────────────────── the window ─────────────────────────────

#[derive(Clone, PartialEq)]
enum Stage {
    Ready,
    Working { progress: f32, label: String },
    Done,
    Failed(String),
}

struct Setup {
    launch: Launch,
    stage: Stage,
    installed: Option<String>,
    desktop: bool,
    remove_data: bool,
    icon: Arc<Image>,
    /// Self-tests show the window without changing anything.
    pretend: bool,
}

fn run_window(launch: Launch) {
    let app = gpui_platform::application().with_assets(crate::icons::Assets).with_quit_mode(gpui::QuitMode::Explicit);
    app.run(move |cx: &mut App| {
        let size = size(px(680.), px(420.));
        let bounds = match cx.primary_display() {
            Some(d) => Bounds::centered_at(d.bounds().center(), size),
            None => Bounds { origin: point(px(200.), px(160.)), size },
        };
        let opts = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions { title: Some("EasyDemo Setup".into()), appears_transparent: true, traffic_light_position: None }),
            focus: true,
            show: true,
            is_resizable: false,
            is_minimizable: true,
            ..Default::default()
        };
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        let pretend = crate::platform::is_self_test();
        cx.open_window(opts, move |window, cx| {
            window.set_window_title("EasyDemo Setup");
            cx.new(|_| Setup::new(launch, pretend))
        })
        .detach_and_log_err(cx);
        if let Ok(dir) = std::env::var("EASYDEMO_SNAPSHOT") {
            crate::schedule_snapshot(dir, cx);
        }
        cx.activate(true);
    });
}

impl Setup {
    fn new(launch: Launch, pretend: bool) -> Self {
        let mut s = Self {
            launch,
            stage: Stage::Ready,
            installed: installed_version(),
            desktop: false,
            remove_data: false,
            icon: Arc::new(Image::from_bytes(ImageFormat::Png, ICON.to_vec())),
            pretend,
        };
        // Self-tests: EASYDEMO_SETUP_STATE picks what the window shows.
        if pretend {
            let state = std::env::var("EASYDEMO_SETUP_STATE").unwrap_or_default();
            s.installed = match state.as_str() {
                "update" => Some("2.9.0".into()),
                "same" => Some(VERSION.into()),
                _ => None,
            };
            s.stage = match state.as_str() {
                "working" | "removing" => Stage::Working { progress: 0.6, label: "Adding it to the Start menu…".into() },
                "done" | "removed" => Stage::Done,
                "failed" => Stage::Failed("EasyDemo is still open. Quit it from its icon beside the clock, then try again.".into()),
                _ => Stage::Ready,
            };
            s.desktop = state == "ready";
        }
        s
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        if matches!(self.stage, Stage::Working { .. }) {
            return;
        }
        self.stage = Stage::Working { progress: 0.02, label: "Starting…".into() };
        cx.notify();
        if self.pretend {
            return;
        }
        let (launch, desktop, remove_data) = (self.launch, self.desktop, self.remove_data);
        let shown = Arc::new(std::sync::Mutex::new((0.02f32, "Starting…".to_string())));
        let said = shown.clone();
        let work = cx.background_executor().spawn(async move {
            let mut say = |p: f32, what: &str| {
                *said.lock().unwrap() = (p, what.to_string());
                // Long enough to read each step.
                std::thread::sleep(Duration::from_millis(250));
            };
            match launch {
                Launch::Install => install(desktop, &mut say),
                Launch::Uninstall => uninstall(remove_data, &mut say),
            }
        });
        // Move the progress bar while the work runs.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(60)).await;
                let (progress, label) = shown.lock().unwrap().clone();
                let still = this.update(cx, |this, cx| {
                    let working = matches!(this.stage, Stage::Working { .. });
                    if working {
                        this.stage = Stage::Working { progress, label };
                        cx.notify();
                    }
                    working
                });
                if !still.unwrap_or(false) {
                    break;
                }
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.stage = match result {
                    Ok(()) => Stage::Done,
                    Err(e) => {
                        log::warn!("setup: {e:#}");
                        Stage::Failed(format!("{e:#}"))
                    }
                };
                cx.notify();
            });
        })
        .detach();
    }

    fn open_and_quit(&mut self, cx: &mut Context<Self>) {
        if !self.pretend {
            open_installed();
        }
        cx.quit();
    }
}

fn button(id: &'static str, label: &str, kind: Kind) -> gpui::Stateful<gpui::Div> {
    let (bg, hover) = match kind {
        Kind::Main => (c(ACCENT), c(ACCENT_DARK)),
        Kind::Plain => (c(CONTROL_BG), c(CONTROL_HOVER)),
        Kind::Danger => (c(CORAL), ca(CORAL, 0.85)),
    };
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .h(px(36.))
        .px(px(20.))
        .min_w(px(104.))
        .rounded(px(9.))
        .cursor_pointer()
        .text_size(px(13.))
        .font_weight(if kind == Kind::Plain { FontWeight::NORMAL } else { FontWeight::SEMIBOLD })
        .bg(bg)
        .hover(move |s| s.bg(hover))
        .child(label.to_string())
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Main,
    Plain,
    Danger,
}

fn title(text: impl Into<gpui::SharedString>) -> gpui::Div {
    div().text_size(px(22.)).font_weight(FontWeight::SEMIBOLD).text_color(c(TEXT)).child(text.into())
}

fn body(text: impl Into<gpui::SharedString>) -> gpui::Div {
    div().w_full().text_size(px(13.5)).line_height(px(21.)).text_color(c(TEXT_DIM)).child(text.into())
}

impl Render for Setup {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let uninstalling = self.launch == Launch::Uninstall;
        let newer = |old: &String| version_tuple(VERSION) > version_tuple(old);
        let same = self.installed.as_ref().is_some_and(|v| version_tuple(v) == version_tuple(VERSION));

        // Brand side: the icon on a blue-to-coral gradient.
        let hero = div()
            .relative()
            .flex_none()
            .w(px(250.))
            .h_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(14.))
            .bg(linear_gradient(165., linear_color_stop(c(0x2459d8), 0.), linear_color_stop(c(0xff7a59), 1.)))
            .child(div().absolute().inset_0().bg(black(0.08)))
            .child(img(self.icon.clone()).size(px(112.)).rounded(px(26.)).shadow_lg())
            .child(div().text_size(px(24.)).font_weight(FontWeight::BOLD).text_color(c(0xffffff)).child("EasyDemo"))
            .child(div().text_size(px(12.)).text_color(white(0.8)).child(format!("Version {VERSION}")));

        let mut content = div().flex_1().min_w(px(0.)).h_full().flex().flex_col().px(px(36.)).pt(px(52.)).pb(px(28.)).gap(px(14.));
        let mut buttons = div().flex().justify_end().gap(px(10.));

        match (&self.stage, uninstalling) {
            (Stage::Ready, false) => {
                let (head, text, action) = match &self.installed {
                    Some(_) if same => (
                        "EasyDemo is already installed".to_string(),
                        format!("Version {VERSION} is on this PC. Open it, or install it again if something seems wrong."),
                        "Install again",
                    ),
                    Some(old) if newer(old) => (
                        format!("Update EasyDemo to {VERSION}"),
                        format!("Version {old} is installed. Updating keeps your settings and recordings."),
                        "Update",
                    ),
                    _ => (
                        "Install EasyDemo".to_string(),
                        "Record your screen with automatic zooms, a camera bubble and captions. Everything happens on this \
                         PC, without an account."
                            .to_string(),
                        "Install",
                    ),
                };
                content = content.child(title(head)).child(body(text)).child(div().flex_1());
                if !same {
                    let on = self.desktop;
                    let me = cx.entity().downgrade();
                    content = content.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(12.))
                            .child(switch(
                                "desktop",
                                on,
                                std::rc::Rc::new(move |v, _, cx| {
                                    let _ = me.update(cx, |s, cx| {
                                        s.desktop = v;
                                        cx.notify();
                                    });
                                }),
                            ))
                            .child(div().text_size(px(13.)).text_color(c(TEXT)).child("Add a shortcut to the desktop")),
                    );
                }
                content = content.child(
                    div()
                        .text_size(px(11.5))
                        .line_height(px(17.))
                        .text_color(c(TEXT_FAINT))
                        .child("Installs for you only, in AppData\\Local\\Programs\\EasyDemo. No administrator rights needed."),
                );
                buttons = buttons.child(button("cancel", "Cancel", Kind::Plain).on_click(|_, _, cx| cx.quit()));
                if same {
                    buttons = buttons
                        .child(button("again", action, Kind::Plain).on_click(cx.listener(|s, _, _, cx| s.start(cx))))
                        .child(button("open", "Open EasyDemo", Kind::Main).on_click(cx.listener(|s, _, _, cx| s.open_and_quit(cx))));
                } else {
                    buttons = buttons.child(button("install", action, Kind::Main).on_click(cx.listener(|s, _, _, cx| s.start(cx))));
                }
            }
            (Stage::Ready, true) => {
                let on = self.remove_data;
                let me = cx.entity().downgrade();
                content = content
                    .child(title("Remove EasyDemo"))
                    .child(body("This removes the app and its Start menu entry. Your recordings in Videos\\EasyDemo stay where they are."))
                    .child(div().flex_1())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(12.))
                            .child(switch(
                                "remove-data",
                                on,
                                std::rc::Rc::new(move |v, _, cx| {
                                    let _ = me.update(cx, |s, cx| {
                                        s.remove_data = v;
                                        cx.notify();
                                    });
                                }),
                            ))
                            .child(div().text_size(px(13.)).text_color(c(TEXT)).child("Also remove settings and the speech model")),
                    );
                buttons = buttons
                    .child(button("cancel", "Cancel", Kind::Plain).on_click(|_, _, cx| cx.quit()))
                    .child(button("remove", "Remove", Kind::Danger).on_click(cx.listener(|s, _, _, cx| s.start(cx))));
            }
            (Stage::Working { progress, label }, _) => {
                let head = if uninstalling { "Removing EasyDemo…" } else { "Installing EasyDemo…" };
                content = content.child(title(head)).child(div().flex_1()).child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(10.))
                        .child(div().text_size(px(13.)).text_color(c(TEXT_DIM)).child(label.clone()))
                        .child(
                            div()
                                .w_full()
                                .h(px(6.))
                                .rounded(px(3.))
                                .bg(white(0.1))
                                .child(div().h_full().rounded(px(3.)).bg(c(ACCENT)).w(relative(progress.clamp(0.02, 1.0)))),
                        ),
                );
                buttons = buttons.child(div().h(px(36.)));
            }
            (Stage::Done, false) => {
                content = content
                    .child(check())
                    .child(title("EasyDemo is ready"))
                    .child(body(
                        "Find it in the Start menu, or open it now. While it runs, its icon sits beside the clock (under ^ at \
                         first). Alt+Shift+Enter starts a new recording.",
                    ))
                    .child(div().flex_1());
                buttons = buttons
                    .child(button("close", "Close", Kind::Plain).on_click(|_, _, cx| cx.quit()))
                    .child(button("open", "Open EasyDemo", Kind::Main).on_click(cx.listener(|s, _, _, cx| s.open_and_quit(cx))));
            }
            (Stage::Done, true) => {
                content = content
                    .child(check())
                    .child(title("EasyDemo was removed"))
                    .child(body("Thanks for trying it. Your recordings are still in Videos\\EasyDemo."))
                    .child(div().flex_1());
                buttons = buttons.child(button("close", "Close", Kind::Main).on_click(|_, _, cx| cx.quit()));
            }
            (Stage::Failed(e), _) => {
                let head = if uninstalling { "Couldn't remove EasyDemo" } else { "Couldn't install EasyDemo" };
                content = content.child(title(head)).child(body(e.clone())).child(div().flex_1());
                buttons = buttons
                    .child(button("close", "Close", Kind::Plain).on_click(|_, _, cx| cx.quit()))
                    .child(button("retry", "Try again", Kind::Main).on_click(cx.listener(|s, _, _, cx| s.start(cx))));
            }
        }

        div()
            .relative()
            .size_full()
            .flex()
            .bg(c(PANEL_BG))
            .text_color(c(TEXT))
            .font_family("Segoe UI")
            .child(hero)
            .child(content.child(buttons))
            // The top edge moves the window; the cross closes it.
            .child(div().absolute().top_0().left_0().right(px(46.)).h(px(40.)).window_control_area(WindowControlArea::Drag))
            .child(
                div()
                    .id("window-close")
                    .absolute()
                    .top_0()
                    .right_0()
                    .w(px(46.))
                    .h(px(34.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(10.))
                    .font_family("Segoe MDL2 Assets")
                    .text_color(c(TEXT_DIM))
                    .hover(|s| s.bg(c(0xc42b1c)).text_color(c(0xffffff)))
                    .window_control_area(WindowControlArea::Close)
                    .child("\u{e8bb}"),
            )
    }
}

fn check() -> gpui::Div {
    div()
        .size(px(44.))
        .rounded_full()
        .bg(ca(ACCENT, 0.18))
        .flex()
        .items_center()
        .justify_center()
        .child(crate::icons::icon(crate::icons::Icon::Check).size(px(22.)).text_color(c(ACCENT_SOFT)))
}

/// Ask a running EasyDemo to quit and wait for it. True once none runs.
pub fn wait_for_exit(pid: u32, timeout: Duration) -> bool {
    unsafe {
        let Ok(p) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) else { return true };
        let r = WaitForSingleObject(p, timeout.as_millis() as u32);
        let _ = windows::Win32::Foundation::CloseHandle(p);
        r == WAIT_OBJECT_0
    }
}

pub fn pid_of(h: windows::Win32::Foundation::HWND) -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    pid
}
