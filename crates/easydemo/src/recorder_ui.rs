//! Recorder windows: floating record bar, popovers, selection overlays, countdown and HUD.

use gpui::BorrowAppContext;
use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use easydemo_engine::camera::{camera_permission, microphone_permission};
use easydemo_engine::capture::RecordOptions;
use easydemo_engine::content::WindowInfo;
use easydemo_engine::preview::{CameraPreview, Level, MicMeter};
use gpui::{
    AnyWindowHandle, App, Bounds, Context, DisplayId, FontWeight, InteractiveElement, IntoElement, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, PlatformDisplay, Point, Render, StatefulInteractiveElement,
    Styled, Window, WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions, div, point, prelude::*, px,
    size,
};

use crate::icons::{Icon, icon};
use crate::platform::{self, CameraView, PanelStyle, Space, words};
use crate::state::{AppState, Mode, PopoverKind, RecCmd, Selection, spawn_recording};
use crate::settings::{PanelPosition, Settings};
use crate::theme::*;
use crate::widgets::{Handler, divider, segmented, switch, vdivider};

const BAR_W: f32 = 930.0;
const BAR_H: f32 = 68.0;
const BAR_BOTTOM: f32 = 36.0;

const LEVEL_OVERLAY: isize = 24; // above normal windows, below the bar
const LEVEL_BAR: isize = 26;

// Panels on blurred glass. Windows blurs the whole window rectangle, not only the rounded panel, which leaves a
// see-through box around it; there the window stays clear and the panel nearly solid.
#[cfg(target_os = "macos")]
const GLASS: WindowBackgroundAppearance = WindowBackgroundAppearance::Blurred;
#[cfg(target_os = "macos")]
const GLASS_ALPHA: f32 = 0.84;
#[cfg(target_os = "windows")]
const GLASS: WindowBackgroundAppearance = WindowBackgroundAppearance::Transparent;
#[cfg(target_os = "windows")]
const GLASS_ALPHA: f32 = 0.97;
const LEVEL_POPOVER: isize = 27;

/// Close a window. Deferred, because a window can't be updated while it is dispatching the
/// very event (e.g. a button click) that asked for it to close.
pub fn close_window(h: AnyWindowHandle, cx: &mut App) {
    cx.defer(move |cx| {
        let _ = h.update(cx, |_, window, _| window.remove_window());
    });
}

fn primary_bounds(cx: &App) -> Bounds<Pixels> {
    cx.primary_display().map(|d| d.bounds()).unwrap_or(Bounds { origin: point(px(0.), px(0.)), size: size(px(1512.), px(982.)) })
}

/// `bounds` count from the corner of the display.
fn panel_options(bounds: Bounds<Pixels>, display: Option<DisplayId>, bg: WindowBackgroundAppearance, focus: bool) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(platform::from_display(bounds, display))),
        titlebar: None,
        focus,
        show: true,
        kind: WindowKind::PopUp,
        is_movable: false,
        is_resizable: false,
        is_minimizable: false,
        display_id: display,
        window_background: bg,
        ..Default::default()
    }
}

// ───────────────────────────── record bar ─────────────────────────────

/// Where the record bar is, or will open. Bounds are relative to its display.
struct BarPlace {
    bar: Bounds<Pixels>,
    screen: gpui::Size<Pixels>,
    display: Option<DisplayId>,
}

fn bar_place(cx: &App) -> BarPlace {
    let bar = size(px(BAR_W), px(BAR_H));
    match saved_place(cx.global::<AppState>().settings.bar_position, bar, cx) {
        Some((origin, d)) => BarPlace { bar: Bounds { origin, size: bar }, screen: d.bounds().size, display: Some(d.id()) },
        None => {
            let screen = primary_bounds(cx).size;
            let origin = point((screen.width - bar.width) / 2.0, screen.height - bar.height - px(BAR_BOTTOM));
            BarPlace { bar: Bounds { origin, size: bar }, screen, display: None }
        }
    }
}

/// Where a panel was left, unless that display has been unplugged.
fn saved_place(p: Option<PanelPosition>, s: gpui::Size<Pixels>, cx: &App) -> Option<(Point<Pixels>, Rc<dyn PlatformDisplay>)> {
    let p = p?;
    let d = cx.displays().into_iter().find(|d| platform::display_key(d.as_ref()) == p.display)?;
    Some((keep_on_screen(point(px(p.x), px(p.y)), s, d.bounds().size), d))
}

fn keep_on_screen(p: Point<Pixels>, s: gpui::Size<Pixels>, screen: gpui::Size<Pixels>) -> Point<Pixels> {
    let fit = |v: Pixels, len: Pixels, max: Pixels| v.min(max - len - px(8.)).max(px(8.));
    point(fit(p.x, s.width, screen.width), fit(p.y, s.height, screen.height))
}

/// Place a panel above the bar, or below it when there is more room there.
/// Returns its top left corner and whether it is below.
fn beside_bar(place: &BarPlace, center_x: Pixels, s: gpui::Size<Pixels>, gap: Pixels) -> (Point<Pixels>, bool) {
    let above = place.bar.top();
    let under = place.screen.height - place.bar.bottom();
    let below = above < s.height + gap + px(30.) && under > above;
    let y = if below { place.bar.bottom() + gap } else { place.bar.top() - s.height - gap };
    (keep_on_screen(point(center_x - s.width / 2.0, y), s, place.screen), below)
}

pub fn open_bar(cx: &mut App) {
    if cx.global::<AppState>().windows.bar.is_some() {
        return;
    }
    let place = bar_place(cx);
    let mut opts = panel_options(place.bar, place.display, GLASS, true);
    opts.is_movable = true;
    cx.open_window(opts, |window, cx| {
        let handle = window.window_handle();
        cx.update_global::<AppState, _>(|s, _| s.windows.bar = Some(handle));
        cx.new(|cx| RecordBar::new(window, cx))
    })
    .detach_and_log_err(cx);
}

/// Open the bar, ready to pick a display, a window or an area.
pub fn open_bar_with(mode: Mode, cx: &mut App) {
    open_bar(cx);
    cx.activate(true);
    #[cfg(target_os = "windows")]
    crate::setup::ask_for_capture_access();
    if cx.global::<AppState>().mode != Some(mode) {
        select_mode(mode, cx);
    }
}

/// Open the bar with its settings or its list of recordings.
pub fn open_bar_menu(kind: PopoverKind, cx: &mut App) {
    open_bar(cx);
    cx.activate(true);
    #[cfg(target_os = "windows")]
    crate::setup::ask_for_capture_access();
    cx.spawn(async move |cx| {
        // After the bar, which would take the focus.
        cx.background_executor().timer(Duration::from_millis(200)).await;
        let _ = cx.update(|cx| {
            if cx.global::<AppState>().windows.popover.map(|p| p.0) != Some(kind) {
                let from_right = if kind == PopoverKind::Settings { 48. } else { 110. };
                let x = bar_place(cx).bar.right() - px(from_right);
                toggle_popover(kind, x, cx);
            }
        });
    })
    .detach();
}

pub fn close_bar(cx: &mut App) {
    close_popover(cx);
    close_camera_preview(cx);
    cx.global::<AppState>().settings.save();
    if let Some(h) = cx.update_global::<AppState, _>(|s, _| s.windows.bar.take()) {
        close_window(h, cx);
    }
}

pub struct RecordBar {
    styled: bool,
    focus: gpui::FocusHandle,
    grab: Rc<Cell<Grab>>,
    /// Microphone the meter was opened for, also when that failed.
    meter_for: Option<String>,
    meter: Option<gpui::Entity<Meter>>,
}

/// Dragging a floating panel with the mouse. It can start anywhere, also on a button, so a press only becomes
/// a drag after a few points.
#[derive(Clone, Copy, Default)]
enum Grab {
    #[default]
    None,
    Pressed(Point<Pixels>),
    Dragging(Point<Pixels>),
}

impl RecordBar {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe_global::<AppState>(|this, cx| {
            this.sync_meter(cx);
            sync_camera_preview(cx);
            cx.notify();
        })
        .detach();
        remember_position(window, cx, |s| &mut s.bar_position);
        let mut this = Self { styled: false, focus: cx.focus_handle(), grab: Rc::default(), meter_for: None, meter: None };
        this.sync_meter(cx);
        cx.defer(sync_camera_preview);
        this
    }

    /// Listen to the chosen microphone while the bar is open.
    fn sync_meter(&mut self, cx: &mut Context<Self>) {
        let wanted = cx.global::<AppState>().settings.mic.clone().filter(|id| may_preview(id, microphone_permission));
        if self.meter_for != wanted {
            self.meter = wanted.as_ref().and_then(|id| Meter::open(id, cx));
            self.meter_for = wanted;
        }
    }
}

/// Makes a floating panel draggable. Must be its first child, to listen before the buttons do.
/// Listens to the whole window, because a fast drag may leave the panel.
fn drag_area(grab: &Rc<Cell<Grab>>) -> impl IntoElement + use<> {
    let grab = grab.clone();
    gpui::canvas(
        |_, _, _| (),
        move |_, _, window, _| {
            let g = grab.clone();
            window.on_mouse_event(move |ev: &MouseDownEvent, phase, _, _| {
                if phase.capture() && ev.button == MouseButton::Left {
                    g.set(Grab::Pressed(ev.position));
                }
            });
            let g = grab.clone();
            window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, cx| {
                let (true, Grab::Pressed(from)) = (phase.capture(), g.get()) else { return };
                if ev.pressed_button != Some(MouseButton::Left) {
                    g.set(Grab::None);
                } else if (ev.position - from).magnitude() > 4.0 {
                    g.set(Grab::Dragging(from));
                    close_popover(cx);
                    if !platform::is_self_test() {
                        platform::start_window_move(window);
                    }
                }
            });
            let g = grab.clone();
            window.on_mouse_event(move |ev: &MouseUpEvent, phase, window, cx| {
                if !phase.capture() || ev.button != MouseButton::Left {
                    return;
                }
                if let Grab::Dragging(from) = g.replace(Grab::None) {
                    // Letting go over a button must not press it.
                    cx.stop_propagation();
                    if platform::is_self_test() {
                        // Simulated events can't start a real window drag.
                        let d = ev.position - from;
                        platform::move_window_by(window, f32::from(d.x) as f64, f32::from(d.y) as f64);
                    }
                }
            });
        },
    )
    .absolute()
    .size_0()
}

/// Remember where a panel is dragged to. Written to disk when it closes or the app quits.
fn remember_position<T: 'static>(window: &mut Window, cx: &mut Context<T>, slot: fn(&mut Settings) -> &mut Option<PanelPosition>) {
    let mut last = platform::on_display(window, cx);
    cx.observe_window_bounds(window, move |_, window, cx| {
        let at = platform::on_display(window, cx);
        let Some(display) = window.display(cx) else { return };
        if at != last {
            last = at;
            let p = PanelPosition { display: platform::display_key(display.as_ref()), x: at.x.into(), y: at.y.into() };
            cx.update_global::<AppState, _>(|s, _| *slot(&mut s.settings) = Some(p));
        }
    })
    .detach();
}

// ───────────────────────────── checking camera and microphone ─────────────────────────────

/// Id of the pretend camera and microphone in self-tests.
pub const TEST_DEVICE: &str = "test-device";

const CAMERA_SIZE: f32 = 240.0;
pub const CAMERA_RADIUS: f32 = 76.0;

/// Self-tests use pretend devices, unless `EASYDEMO_REAL_DEVICES` is set on a PC set aside for tests.
fn pretend_devices() -> bool {
    platform::is_self_test() && std::env::var_os("EASYDEMO_REAL_DEVICES").is_none()
}

/// Without permission nothing is opened: it is asked for when a device is picked.
fn may_preview(id: &str, permission: fn() -> Option<bool>) -> bool {
    if pretend_devices() { id == TEST_DEVICE } else { permission() == Some(true) }
}

/// The moving bar under the microphone's name.
struct Meter {
    /// None in self-tests.
    mic: Option<MicMeter>,
    level: Level,
}

impl Meter {
    fn open(id: &str, cx: &mut App) -> Option<gpui::Entity<Self>> {
        let mic = if pretend_devices() {
            None
        } else {
            match MicMeter::new(id) {
                Ok(m) => {
                    m.start();
                    Some(m)
                }
                Err(e) => {
                    log::warn!("microphone level: {e:#}");
                    return None;
                }
            }
        };
        Some(cx.new(|cx| {
            cx.spawn(async move |this: gpui::WeakEntity<Self>, cx| {
                let began = Instant::now();
                let mut last = began;
                loop {
                    cx.background_executor().timer(Duration::from_millis(33)).await;
                    let dt = last.elapsed().as_secs_f32();
                    last = Instant::now();
                    let alive = this.update(cx, |this, cx| {
                        let peak = match &this.mic {
                            Some(m) => m.take_peak(),
                            None => 0.1 * (began.elapsed().as_secs_f32() * 2.0).sin().max(0.0),
                        };
                        let before = this.level;
                        this.level.update(peak, dt);
                        // Redraw only when it moves.
                        if this.level != before {
                            cx.notify();
                        }
                    });
                    if alive.is_err() {
                        break;
                    }
                }
            })
            .detach();
            Self { mic, level: Level::default() }
        }))
    }
}

impl Render for Meter {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let part = |w: f32, alpha: f32| {
            div().absolute().left_0().top_0().h_full().w(gpui::relative(w)).rounded_full().bg(white(alpha))
        };
        div()
            .relative()
            .w_full()
            .h(px(3.))
            .rounded_full()
            .bg(white(0.1))
            .child(part(self.level.recent, 0.22))
            .child(part(self.level.now, 0.7))
    }
}

/// Live picture of the chosen camera, shown while the bar is open.
struct CameraWindow {
    styled: bool,
    grab: Rc<Cell<Grab>>,
    view: CameraView,
}

/// Open, change or close the camera preview to match the settings.
fn sync_camera_preview(cx: &mut App) {
    let s = cx.global::<AppState>();
    let open = s.windows.bar.is_some();
    let wanted = s.settings.camera.clone().filter(|id| open && may_preview(id, camera_permission));
    if s.windows.camera_for == wanted {
        return;
    }
    close_camera_preview(cx);
    if let Some(id) = wanted {
        cx.update_global::<AppState, _>(|s, _| s.windows.camera_for = Some(id.clone()));
        open_camera_preview(id, cx);
    }
}

fn open_camera_preview(id: String, cx: &mut App) {
    let camera = if pretend_devices() {
        None
    } else {
        match CameraPreview::new(&id) {
            Ok(c) => Some(c),
            Err(e) => {
                log::warn!("camera preview: {e:#}");
                return;
            }
        }
    };
    let panel = size(px(CAMERA_SIZE), px(CAMERA_SIZE));
    let (origin, display) = match saved_place(cx.global::<AppState>().settings.camera_position, panel, cx) {
        Some((origin, d)) => (origin, Some(d.id())),
        None => {
            let place = bar_place(cx);
            (beside_bar(&place, place.bar.center().x, panel, px(36.)).0, place.display)
        }
    };
    let mut opts = panel_options(Bounds { origin, size: panel }, display, WindowBackgroundAppearance::Transparent, false);
    opts.is_movable = true;
    cx.open_window(opts, move |window, cx| {
        let handle = window.window_handle();
        if cx.global::<AppState>().windows.camera_for.as_ref() == Some(&id) {
            cx.update_global::<AppState, _>(|s, _| s.windows.camera = Some(handle));
        } else {
            close_window(handle, cx); // changed while it was opening
        }
        cx.new(|cx| {
            remember_position(window, cx, |s| &mut s.camera_position);
            CameraWindow { styled: false, grab: Rc::default(), view: CameraView::new(window, camera, cx) }
        })
    })
    .detach_and_log_err(cx);
}

fn close_camera_preview(cx: &mut App) {
    let open = cx.update_global::<AppState, _>(|s, _| {
        s.windows.camera_for = None;
        s.windows.camera.take()
    });
    if let Some(h) = open {
        close_window(h, cx);
    }
}

impl Render for CameraWindow {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        if !self.styled {
            platform::style_panel(window, &PanelStyle { radius: CAMERA_RADIUS.into(), level: Some(LEVEL_BAR), ..Default::default() });
            self.styled = true;
        }
        // Seen until the first picture arrives.
        div()
            .size_full()
            .rounded(px(CAMERA_RADIUS))
            .bg(c(GLASS_TINT))
            .child(drag_area(&self.grab))
            .children(self.view.element(window))
    }
}

fn mode_button(id: &'static str, i: Icon, label: &'static str, active: bool, mode: Mode) -> impl IntoElement {
    div()
        .id(id)
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(3.))
        .w(px(66.))
        .h(px(56.))
        .rounded(px(12.))
        .cursor_pointer()
        .when(active, |d| d.bg(white(0.12)))
        .hover(|s| s.bg(white(0.08)))
        .child(icon(i).size(px(24.)).text_color(white(0.92)))
        .child(div().text_size(px(12.)).text_color(white(0.72)).child(label))
        .on_click(move |_, _, cx| select_mode(mode, cx))
}

fn source_button(
    id: &'static str,
    i: Icon,
    label: String,
    enabled: bool,
    kind: PopoverKind,
    open: bool,
) -> impl IntoElement {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(9.))
        .h(px(56.))
        .px(px(12.))
        .rounded(px(12.))
        .cursor_pointer()
        .when(open, |d| d.bg(white(0.12)))
        .hover(|s| s.bg(white(0.08)))
        .child(icon(i).size(px(22.)).text_color(if enabled { white(0.95) } else { white(0.5) }))
        .child(
            div()
                .text_size(px(15.))
                .text_color(if enabled { white(0.95) } else { white(0.55) })
                .whitespace_nowrap()
                .child(label),
        )
        .on_click(move |ev, window, cx| {
            let x = platform::on_display(window, cx).x + ev.position().x;
            toggle_popover(kind, x, cx);
        })
}

impl Render for RecordBar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.styled {
            platform::style_panel(window, &PanelStyle { radius: 22.0, level: Some(LEVEL_BAR), ..Default::default() });
            self.focus.focus(window, cx);
            self.styled = true;
        }
        let s = cx.global::<AppState>();
        let mode = s.mode;
        let open = s.windows.popover.map(|p| p.0);
        let cam_on = s.settings.camera.is_some();
        let mic_on = s.settings.mic.is_some();
        let sound_on = s.settings.system_audio;
        let (cam_label, mic_label, sound_label) = (s.camera_label(), s.mic_label(), s.sound_label());

        div()
            .id("record-bar")
            .track_focus(&self.focus)
            .on_key_down(|ev, _, cx| {
                if ev.keystroke.key == "escape" {
                    cancel_selection(cx);
                }
            })
            .size_full()
            .flex()
            .items_center()
            .px(px(14.))
            .gap(px(6.))
            .bg(ca(GLASS_TINT, GLASS_ALPHA))
            .rounded(px(22.))
            .border_1()
            .border_color(white(0.16))
            .text_color(white(0.95))
            .child(drag_area(&self.grab))
            .child(
                div()
                    .id("close")
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(30.))
                    .mx(px(8.))
                    .rounded_full()
                    .bg(white(0.95))
                    .cursor_pointer()
                    .child(icon(Icon::Close).size(px(14.)).text_color(c(0x1c1c1e)))
                    .on_click(|_, _, cx| {
                        // The app stays in the menu bar or beside the clock.
                        cancel_selection(cx);
                        close_bar(cx);
                    }),
            )
            .child(vdivider(px(40.)))
            .child(
                div()
                    .flex()
                    .gap(px(4.))
                    .px(px(4.))
                    .child(mode_button("m-display", Icon::Display, "Display", mode == Some(Mode::Display), Mode::Display))
                    .child(mode_button("m-window", Icon::Window, "Window", mode == Some(Mode::Window), Mode::Window))
                    .child(mode_button("m-area", Icon::Area, "Area", mode == Some(Mode::Area), Mode::Area)),
            )
            .child(vdivider(px(40.)))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .justify_center()
                    .gap(px(2.))
                    .child(source_button(
                        "camera",
                        if cam_on { Icon::Camera } else { Icon::CameraOff },
                        cam_label,
                        cam_on,
                        PopoverKind::Camera,
                        open == Some(PopoverKind::Camera),
                    ))
                    .child(
                        div()
                            .relative()
                            .child(source_button(
                                "mic",
                                if mic_on { Icon::Mic } else { Icon::MicOff },
                                mic_label,
                                mic_on,
                                PopoverKind::Mic,
                                open == Some(PopoverKind::Mic),
                            ))
                            .children(
                                self.meter.clone().map(|m| div().absolute().left(px(12.)).right(px(12.)).bottom(px(5.)).child(m)),
                            ),
                    )
                    .child(source_button(
                        "sound",
                        if sound_on { Icon::ScreenAudio } else { Icon::ScreenAudioOff },
                        sound_label,
                        sound_on,
                        PopoverKind::Sound,
                        open == Some(PopoverKind::Sound),
                    )),
            )
            .child(vdivider(px(40.)))
            .child(
                div()
                    .id("folder")
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(48.))
                    .rounded(px(12.))
                    .cursor_pointer()
                    .hover(|s| s.bg(white(0.08)))
                    .child(icon(Icon::Folder).size(px(24.)).text_color(white(0.85)))
                    .when(open == Some(PopoverKind::Library), |d| d.bg(white(0.12)))
                    .on_click(|ev, window, cx| {
                        let x = platform::on_display(window, cx).x + ev.position().x;
                        toggle_popover(PopoverKind::Library, x, cx);
                    }),
            )
            .child(
                div()
                    .id("settings")
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .h(px(48.))
                    .px(px(10.))
                    .rounded(px(12.))
                    .cursor_pointer()
                    .when(open == Some(PopoverKind::Settings), |d| d.bg(white(0.12)))
                    .hover(|s| s.bg(white(0.08)))
                    .child(icon(Icon::Settings).size(px(24.)).text_color(white(0.85)))
                    .child(icon(Icon::ChevronDown).size(px(16.)).text_color(white(0.75)))
                    .on_click(|ev, window, cx| {
                        let x = platform::on_display(window, cx).x + ev.position().x;
                        toggle_popover(PopoverKind::Settings, x, cx);
                    }),
            )
    }
}

/// Escape: close popovers and leave selection mode.
fn cancel_selection(cx: &mut App) {
    close_popover(cx);
    hide_overlays(cx);
    cx.update_global::<AppState, _>(|s, _| {
        s.mode = None;
        s.selection = Selection::None;
    });
}

fn select_mode(mode: Mode, cx: &mut App) {
    // While the bar is in front, so that the user has answered before the recording starts.
    #[cfg(target_os = "windows")]
    crate::setup::ask_for_capture_access();
    close_popover(cx);
    let same = cx.global::<AppState>().mode == Some(mode);
    cx.update_global::<AppState, _>(|s, _| {
        s.refresh();
        if same {
            s.mode = None;
            s.selection = Selection::None;
            return;
        }
        s.mode = Some(mode);
        s.selection = match mode {
            Mode::Display => s.main_display_id().map(Selection::Display).unwrap_or(Selection::None),
            _ => Selection::None,
        };
    });
    if !same && cx.global::<AppState>().permission_error.is_some() {
        show_notice(
            "EasyDemo needs Screen Recording permission. Allow it in System Settings, then reopen EasyDemo.",
            Some(NoticeAction::ScreenSettings),
            cx,
        );
        cx.update_global::<AppState, _>(|s, _| s.mode = None);
        return;
    }
    hide_overlays(cx);
    if !same {
        show_overlays(cx);
    }
}

// ───────────────────────────── popovers ─────────────────────────────

fn popover_size(kind: PopoverKind, s: &AppState) -> (f32, f32) {
    match kind {
        PopoverKind::Camera => (300.0, 20.0 + 40.0 * (s.cameras.len() as f32 + 1.0) + 14.0),
        PopoverKind::Mic => (340.0, 20.0 + 44.0 * (s.mics.len() as f32 + 1.0) + 14.0),
        PopoverKind::Sound => {
            let apps = if s.settings.system_audio && !s.settings.system_audio_all { s.audio_apps().len() } else { 0 };
            (270.0, 22.0 + 44.0 * 2.0 + if apps > 0 { 50.0 + 44.0 * apps as f32 } else { 0.0 } + 10.0)
        }
        PopoverKind::Library => {
            (360.0, 20.0 + 26.0 + 40.0 * (crate::library::recent(s, 8).len().max(1) as f32 + 1.0) + 14.0)
        }
        PopoverKind::Settings => (310.0, if platform::HAS_DOCK { 420.0 } else { 376.0 }),
    }
}

pub fn close_popover(cx: &mut App) {
    if let Some((_, h)) = cx.update_global::<AppState, _>(|s, _| s.windows.popover.take()) {
        close_window(h, cx);
    }
}

fn toggle_popover(kind: PopoverKind, anchor_x: Pixels, cx: &mut App) {
    let current = cx.global::<AppState>().windows.popover.map(|p| p.0);
    close_popover(cx);
    if current == Some(kind) {
        return;
    }
    cx.update_global::<AppState, _>(|s, _| s.refresh());
    open_popover(kind, anchor_x, cx);
}

fn open_popover(kind: PopoverKind, anchor_x: Pixels, cx: &mut App) {
    let place = bar_place(cx);
    let (w, h) = popover_size(kind, cx.global::<AppState>());
    let panel = size(px(w), px(h));
    let (origin, below) = beside_bar(&place, anchor_x, panel, px(8.));
    let opts = panel_options(Bounds { origin, size: panel }, place.display, GLASS, true);
    cx.open_window(opts, move |window, cx| {
        let handle = window.window_handle();
        cx.update_global::<AppState, _>(|s, _| s.windows.popover = Some((kind, handle)));
        cx.new(|cx| Popover::new(kind, below, cx))
    })
    .detach_and_log_err(cx);
}

/// Resize the open popover to fit its content (e.g. after toggling "From all apps").
fn refit_popover(cx: &mut App) {
    let Some((kind, h)) = cx.global::<AppState>().windows.popover else { return };
    let (_, hh) = popover_size(kind, cx.global::<AppState>());
    cx.defer(move |cx| {
        let _ = h.update(cx, |view, window, cx| {
            let below = view.downcast::<Popover>().is_ok_and(|p| p.read(cx).below);
            if (window.bounds().size.height - px(hh)).abs() <= px(1.0) {
                return;
            }
            // Keep the edge next to the bar in place.
            platform::set_panel_height(window, hh, below);
        });
    });
}

pub struct Popover {
    kind: PopoverKind,
    /// Opened below the bar instead of above it.
    below: bool,
    styled: bool,
}

impl Popover {
    fn new(kind: PopoverKind, below: bool, cx: &mut Context<Self>) -> Self {
        cx.observe_global::<AppState>(|_, cx| cx.notify()).detach();
        Self { kind, below, styled: false }
    }
}

fn update_settings(cx: &mut App, f: impl FnOnce(&mut crate::settings::Settings)) {
    cx.update_global::<AppState, _>(|s, _| {
        f(&mut s.settings);
        s.settings.save();
    });
}

fn menu_row(id: impl Into<gpui::ElementId>, label: String, checked: bool) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id.into())
        .flex()
        .items_center()
        .gap(px(8.))
        .h(px(40.))
        .px(px(10.))
        .rounded(px(8.))
        .cursor_pointer()
        .hover(|s| s.bg(white(0.08)))
        .child(div().w(px(16.)).child(if checked {
            icon(Icon::Check).size(px(15.)).text_color(white(0.95)).into_any_element()
        } else {
            div().into_any_element()
        }))
        .child(div().flex_1().text_size(px(15.)).text_color(white(0.95)).whitespace_nowrap().overflow_hidden().child(label))
}

fn toggle_row(id: &str, label: &str, on: bool, cb: Handler<bool>) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .justify_between()
        .h(px(44.))
        .child(div().text_size(px(15.)).text_color(white(0.95)).child(label.to_string()))
        .child(switch(gpui::ElementId::Name(id.to_string().into()), on, cb))
}

fn header(text: &str) -> impl IntoElement {
    div().text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).text_color(white(0.45)).pt(px(4.)).pb(px(2.)).child(text.to_string())
}

impl Render for Popover {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.styled {
            platform::style_panel(window, &PanelStyle { radius: 16.0, level: Some(LEVEL_POPOVER), ..Default::default() });
            self.styled = true;
        }
        let s = cx.global::<AppState>();
        let body = match self.kind {
            PopoverKind::Mic => {
                let mut col = div().flex().flex_col();
                for (i, m) in s.mics.iter().enumerate() {
                    let id = m.id.clone();
                    let checked = s.settings.mic.as_deref() == Some(m.id.as_str());
                    let mut row = menu_row(("mic", i), m.name.clone(), checked)
                        .on_click(move |_, _, cx| {
                            let id = id.clone();
                            update_settings(cx, |st| st.mic = Some(id));
                            close_popover(cx);
                            ensure_microphone_permission(cx);
                        });
                    if m.is_default {
                        row = row.child(
                            div().px(px(8.)).py(px(2.)).rounded(px(6.)).bg(white(0.14)).text_size(px(12.)).child("Default"),
                        );
                    }
                    col = col.child(row);
                }
                col.child(div().py(px(4.)).child(divider())).child(
                    menu_row("mic-none", "Don't record microphone".into(), s.settings.mic.is_none()).on_click(|_, _, cx| {
                        update_settings(cx, |st| st.mic = None);
                        close_popover(cx);
                    }),
                )
            }
            PopoverKind::Camera => {
                let mut col = div().flex().flex_col();
                for (i, c) in s.cameras.iter().enumerate() {
                    let id = c.id.clone();
                    let checked = s.settings.camera.as_deref() == Some(c.id.as_str());
                    col = col.child(menu_row(("cam", i), c.name.clone(), checked).on_click(move |_, _, cx| {
                        let id = id.clone();
                        update_settings(cx, |st| st.camera = Some(id));
                        close_popover(cx);
                        ensure_camera_permission(cx);
                    }));
                }
                col.child(menu_row("cam-none", "No camera".into(), s.settings.camera.is_none()).on_click(|_, _, cx| {
                    update_settings(cx, |st| st.camera = None);
                    close_popover(cx);
                }))
            }
            PopoverKind::Sound => {
                let st = &s.settings;
                let mut col = div()
                    .flex()
                    .flex_col()
                    .child(toggle_row(
                        "sys-audio",
                        "Record system audio",
                        st.system_audio,
                        Rc::new(|v, _, cx| {
                            update_settings(cx, |st| st.system_audio = v);
                            refit_popover(cx);
                        }),
                    ))
                    .child(toggle_row(
                        "all-apps",
                        "From all apps",
                        st.system_audio_all,
                        Rc::new(|v, _, cx| {
                            update_settings(cx, |st| st.system_audio_all = v);
                            refit_popover(cx);
                        }),
                    ));
                if st.system_audio && !st.system_audio_all {
                    col = col.child(div().py(px(6.)).child(divider())).child(header("Apps"));
                    for (i, app) in s.audio_apps().into_iter().enumerate() {
                        let on = st.system_audio_apps.contains(&app.bundle_id);
                        let bundle = app.bundle_id.clone();
                        let letter = app.name.chars().next().unwrap_or('?').to_string();
                        col = col.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(10.))
                                .h(px(44.))
                                .child(
                                    div()
                                        .size(px(22.))
                                        .rounded(px(6.))
                                        .bg(white(0.18))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_size(px(12.))
                                        .font_weight(FontWeight::BOLD)
                                        .child(letter),
                                )
                                .child(div().flex_1().text_size(px(15.)).child(app.name.clone()))
                                .child(switch(
                                    ("app", i),
                                    on,
                                    Rc::new(move |v, _, cx| {
                                        let b = bundle.clone();
                                        update_settings(cx, |st| {
                                            st.system_audio_apps.retain(|x| x != &b);
                                            if v {
                                                st.system_audio_apps.push(b);
                                            }
                                        });
                                    }),
                                )),
                        );
                    }
                }
                col
            }
            PopoverKind::Library => {
                let items = crate::library::recent(s, 8);
                let mut col = div().flex().flex_col().child(header("Recent recordings"));
                if items.is_empty() {
                    col = col.child(
                        div().h(px(40.)).flex().items_center().px(px(10.)).text_size(px(14.)).text_color(white(0.55)).child("No recordings yet"),
                    );
                }
                for (i, (name, path)) in items.into_iter().enumerate() {
                    col = col.child(menu_row(("recent", i), name, false).on_click(move |_, _, cx| {
                        close_bar(cx);
                        crate::editor::open_editor(path.clone(), cx);
                    }));
                }
                col.child(div().py(px(4.)).child(divider())).child(
                    menu_row("library-finder", words::REVEAL.into(), false).on_click(|_, _, cx| {
                        close_popover(cx);
                        crate::library::open_library(cx);
                    }),
                )
            }
            PopoverKind::Settings => {
                let st = &s.settings;
                let cd_idx = match st.countdown {
                    3 => 1,
                    5 => 2,
                    10 => 3,
                    _ => 0,
                };
                div()
                    .flex()
                    .flex_col()
                    .child(header("Before Recording"))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .h(px(44.))
                            .child(div().text_size(px(15.)).child("Countdown"))
                            .child(div().w(px(176.)).child(segmented(
                                "countdown",
                                &["Off", "3s", "5s", "10s"],
                                cd_idx,
                                Rc::new(|i, _, cx| update_settings(cx, |st| st.countdown = [0, 3, 5, 10][i])),
                                true,
                            ))),
                    )
                    .child(div().py(px(6.)).child(divider()))
                    .child(header("While Recording"))
                    .child(toggle_row(
                        "hide-icons",
                        "Hide Desktop Icons",
                        st.hide_desktop_icons,
                        Rc::new(|v, _, cx| update_settings(cx, |st| st.hide_desktop_icons = v)),
                    ))
                    .children(platform::HAS_DOCK.then(|| {
                        toggle_row(
                            "hide-dock",
                            "Hide Dock Icon",
                            st.hide_dock_icon,
                            Rc::new(|v, _, cx| update_settings(cx, |st| st.hide_dock_icon = v)),
                        )
                    }))
                    .child(toggle_row(
                        "highlight",
                        "Highlight Recorded Area",
                        st.highlight_area,
                        Rc::new(|v, _, cx| update_settings(cx, |st| st.highlight_area = v)),
                    ))
                    .child(div().py(px(6.)).child(divider()))
                    .child(header("After Recording"))
                    .child(toggle_row(
                        "open-editor",
                        "Open Editor",
                        st.open_editor_after,
                        Rc::new(|v, _, cx| update_settings(cx, |st| st.open_editor_after = v)),
                    ))
                    .child(div().py(px(6.)).child(divider()))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .h(px(40.))
                            .child(div().text_size(px(15.)).child("Frame rate"))
                            .child(div().w(px(120.)).child(segmented(
                                "fps",
                                &["30", "60"],
                                if st.fps == 30 { 0 } else { 1 },
                                Rc::new(|i, _, cx| update_settings(cx, |st| st.fps = [30, 60][i])),
                                true,
                            ))),
                    )
            }
        };
        div()
            .size_full()
            .p(px(10.))
            .px(px(14.))
            .bg(ca(GLASS_TINT, GLASS_ALPHA))
            .rounded(px(16.))
            .border_1()
            .border_color(white(0.16))
            .text_color(white(0.95))
            .child(body)
    }
}

// ───────────────────────────── selection overlays ─────────────────────────────

pub fn show_overlays(cx: &mut App) {
    let displays = cx.displays();
    for d in displays {
        let b = d.bounds();
        let did = d.id();
        let bounds = Bounds { origin: point(px(0.), px(0.)), size: b.size };
        let opts = panel_options(bounds, Some(did), WindowBackgroundAppearance::Transparent, false);
        let space = platform::space(d.as_ref());
        let cg_id = u64::from(did) as u32;
        cx.open_window(opts, move |window, cx| {
            let handle = window.window_handle();
            cx.update_global::<AppState, _>(|s, _| s.windows.overlays.push(handle));
            cx.new(|cx| Overlay::new(cg_id, space, cx))
        })
        .detach_and_log_err(cx);
    }
}

pub fn hide_overlays(cx: &mut App) {
    let hs = cx.update_global::<AppState, _>(|s, _| std::mem::take(&mut s.windows.overlays));
    for h in hs {
        close_window(h, cx);
    }
}

pub struct Overlay {
    display_id: u32,
    space: Space,
    hover: Option<WindowInfo>,
    drag_start: Option<Point<Pixels>>,
    drag_now: Option<Point<Pixels>>,
    styled: bool,
}

impl Overlay {
    fn new(display_id: u32, space: Space, cx: &mut Context<Self>) -> Self {
        cx.observe_global::<AppState>(|_, cx| cx.notify()).detach();
        Self { display_id, space, hover: None, drag_start: None, drag_now: None, styled: false }
    }
}

/// Dim everything except `hole` (local coordinates).
fn dim_around(hole: Option<Bounds<Pixels>>, full: gpui::Size<Pixels>, alpha: f32) -> Vec<gpui::AnyElement> {
    let dim = black(alpha);
    match hole {
        None => vec![div().absolute().top_0().left_0().size_full().bg(dim).into_any_element()],
        Some(h) => {
            let r = |x: Pixels, y: Pixels, w: Pixels, hh: Pixels| {
                div().absolute().left(x).top(y).w(w.max(px(0.))).h(hh.max(px(0.))).bg(dim).into_any_element()
            };
            let x0 = h.origin.x;
            let y0 = h.origin.y;
            let x1 = h.origin.x + h.size.width;
            let y1 = h.origin.y + h.size.height;
            vec![
                r(px(0.), px(0.), full.width, y0),
                r(px(0.), y1, full.width, full.height - y1),
                r(px(0.), y0, x0, y1 - y0),
                r(x1, y0, full.width - x1, y1 - y0),
                div()
                    .absolute()
                    .left(x0 - px(2.))
                    .top(y0 - px(2.))
                    .w(h.size.width + px(4.))
                    .h(h.size.height + px(4.))
                    .border_2()
                    .border_color(white(0.9))
                    .rounded(px(10.))
                    .into_any_element(),
            ]
        }
    }
}

/// Big icon, name, size and the button to start.
fn start_card(title: String, subtitle: String, i: Icon) -> gpui::Div {
    let picture = div()
        .size(px(86.))
        .rounded(px(22.))
        .bg(ca(0x1c1c22, 0.92))
        .border_1()
        .border_color(white(0.15))
        .flex()
        .items_center()
        .justify_center()
        .child(icon(i).size(px(44.)).text_color(white(0.95)));
    let text = card_text(title, subtitle).px(px(16.)).py(px(6.)).rounded(px(12.)).bg(black(0.45));
    card(picture, text, start_button(None))
}

/// The same for a window, with the icon of its app. The window behind is tinted, so the text needs no box.
fn window_card(w: &WindowInfo, space: Space, factor: f32) -> gpui::Div {
    let size = format!("{} × {}", space.pixels(w.frame.2, factor), space.pixels(w.frame.3, factor));
    let picture = match platform::app_icon(w.pid) {
        Some(i) => gpui::img(i).size(px(96.)).into_any_element(),
        None => icon(Icon::Window).size(px(64.)).text_color(white(0.95)).into_any_element(),
    };
    card(picture, card_text(w.app.clone(), size), start_button(Some(w.clone())))
}

fn card(picture: impl IntoElement, text: gpui::Div, button: impl IntoElement) -> gpui::Div {
    div().flex_none().flex().flex_col().items_center().gap(px(10.)).child(picture).child(text).child(button)
}

fn card_text(title: String, subtitle: String) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .items_center()
        .whitespace_nowrap()
        .child(div().text_size(px(28.)).font_weight(FontWeight::BOLD).text_color(white(1.0)).child(title))
        .child(div().text_size(px(14.)).text_color(white(0.9)).child(subtitle))
}

/// `window` is selected first, when it is only pointed at so far.
fn start_button(window: Option<WindowInfo>) -> impl IntoElement {
    div()
        .id("start-recording")
        .mt(px(10.))
        .flex()
        .items_center()
        .gap(px(10.))
        .px(px(26.))
        .py(px(14.))
        .rounded(px(12.))
        .bg(c(ACCENT))
        .hover(|s| s.bg(c(ACCENT_DARK)))
        .cursor_pointer()
        .shadow_lg()
        .whitespace_nowrap()
        .child(icon(Icon::Record).size(px(20.)).text_color(white(1.0)))
        .child(div().text_size(px(17.)).font_weight(FontWeight::MEDIUM).child("Start recording"))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(move |_, _, cx| {
            if let Some(w) = window.clone() {
                cx.update_global::<AppState, _>(|s, _| s.selection = Selection::Window(w));
            }
            start_recording(cx)
        })
}

impl Render for Overlay {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.styled {
            platform::style_panel(
                window,
                &PanelStyle { radius: 0.0, level: Some(LEVEL_OVERLAY), shadow: false, ..Default::default() },
            );
            // Explicitly opt in to mouse events: macOS otherwise lets clicks fall through
            // the fully transparent hole around the highlighted window.
            platform::set_ignores_mouse(window, false);
            self.styled = true;
        }
        let full = window.viewport_size();
        let s = cx.global::<AppState>();
        let mode = s.mode;
        let mut root = div().id("overlay").size_full().relative().text_color(white(1.0));

        match mode {
            Some(Mode::Display) => {
                let selected = matches!(s.selection, Selection::Display(id) if id == self.display_id);
                let scale = window.scale_factor();
                let label = if selected { "Selected display" } else { "Click to select" };
                root = root.children(dim_around(None, full, if selected { 0.35 } else { 0.5 })).child(
                    div().absolute().size_full().flex().items_center().justify_center().child(if selected {
                        start_card(
                            "Display".into(),
                            format!("{} × {}", (f32::from(full.width) * scale) as u32, (f32::from(full.height) * scale) as u32),
                            Icon::Display,
                        )
                        .into_any_element()
                    } else {
                        div().text_size(px(20.)).child(label).into_any_element()
                    }),
                );
                let did = self.display_id;
                root = root.on_click(move |_, _, cx| {
                    cx.update_global::<AppState, _>(|s, _| s.selection = Selection::Display(did));
                });
            }
            Some(Mode::Window) => {
                let sel = match &s.selection {
                    Selection::Window(w) => Some(w.clone()),
                    _ => None,
                };
                let target = sel.clone().or_else(|| self.hover.clone());
                let hole = target.as_ref().map(|w| Bounds {
                    origin: self.space.to_local(w.frame.0, w.frame.1),
                    size: self.space.local_size(w.frame.2, w.frame.3),
                });
                root = root.children(dim_around(None, full, 0.4));
                if let (Some(w), Some(h)) = (&target, hole) {
                    root = root.child(
                        div()
                            .absolute()
                            .left(h.origin.x)
                            .top(h.origin.y)
                            .w(h.size.width)
                            .h(h.size.height)
                            .rounded(px(16.))
                            .bg(ca(WINDOW_TINT, 0.55))
                            .border_1()
                            .border_color(ca(ACCENT_SOFT, 0.7))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(window_card(w, self.space, window.scale_factor())),
                    );
                } else {
                    root = root.child(
                        div()
                            .absolute()
                            .size_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(div().text_size(px(20.)).child("Hover a window and click to select it")),
                    );
                }
                root = root
                    .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                        let (gx, gy) = this.space.to_global(ev.position);
                        let s = cx.global::<AppState>();
                        let hit = s
                            .content
                            .windows
                            .iter()
                            .find(|w| gx >= w.frame.0 && gx <= w.frame.0 + w.frame.2 && gy >= w.frame.1 && gy <= w.frame.1 + w.frame.3)
                            .cloned();
                        if hit != this.hover {
                            this.hover = hit;
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(|this, _, _, cx| {
                        log::debug!("overlay click, hover {:?}", this.hover.as_ref().map(|w| w.id));
                        if let Some(w) = this.hover.clone() {
                            cx.update_global::<AppState, _>(|s, _| s.selection = Selection::Window(w));
                        }
                    }));
            }
            Some(Mode::Area) => {
                let rect = match (&self.drag_start, &self.drag_now) {
                    (Some(a), Some(b)) => Some(Bounds::from_corners(
                        point(a.x.min(b.x), a.y.min(b.y)),
                        point(a.x.max(b.x), a.y.max(b.y)),
                    )),
                    _ => match &s.selection {
                        Selection::Area { display_id, x, y, w, h } if *display_id == self.display_id => {
                            Some(Bounds { origin: self.space.to_local(*x, *y), size: self.space.local_size(*w, *h) })
                        }
                        _ => None,
                    },
                };
                root = root.children(dim_around(rect, full, 0.5));
                let selected = self.drag_start.is_none() && matches!(s.selection, Selection::Area { display_id, .. } if display_id == self.display_id);
                if let Some(r) = rect {
                    let scale = window.scale_factor();
                    let dims = format!("{} × {}", (f32::from(r.size.width) * scale) as u32, (f32::from(r.size.height) * scale) as u32);
                    root = root.child(
                        div()
                            .absolute()
                            .left(r.origin.x)
                            .top(r.origin.y + r.size.height + px(10.))
                            .px(px(8.))
                            .py(px(3.))
                            .rounded(px(6.))
                            .bg(black(0.7))
                            .text_size(px(12.))
                            .child(dims.clone()),
                    );
                    if selected && r.size.width > px(120.) && r.size.height > px(120.) {
                        root = root.child(
                            div()
                                .absolute()
                                .left(r.origin.x)
                                .top(r.origin.y)
                                .w(r.size.width)
                                .h(r.size.height)
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(start_card("Area".into(), dims, Icon::Area)),
                        );
                    }
                } else {
                    root = root.child(
                        div()
                            .absolute()
                            .size_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(div().text_size(px(20.)).child("Drag to select an area")),
                    );
                }
                root = root
                    .cursor_crosshair()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                            this.drag_start = Some(ev.position);
                            this.drag_now = Some(ev.position);
                            cx.notify();
                        }),
                    )
                    .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                        if this.drag_start.is_some() && ev.dragging() {
                            this.drag_now = Some(ev.position);
                            cx.notify();
                        }
                    }))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, ev: &MouseUpEvent, _, cx| {
                            if let Some(a) = this.drag_start.take() {
                                let b = ev.position;
                                this.drag_now = None;
                                let (x0, y0) = this.space.to_global(point(a.x.min(b.x), a.y.min(b.y)));
                                let (x1, y1) = this.space.to_global(point(a.x.max(b.x), a.y.max(b.y)));
                                let (w, h) = (x1 - x0, y1 - y0);
                                if w > 40.0 && h > 40.0 {
                                    let did = this.display_id;
                                    cx.update_global::<AppState, _>(|s, _| {
                                        s.selection = Selection::Area { display_id: did, x: x0, y: y0, w, h }
                                    });
                                }
                                cx.notify();
                            }
                        }),
                    );
            }
            _ => {}
        }
        root
    }
}

// ───────────────────────────── recording flow ─────────────────────────────

pub fn start_recording(cx: &mut App) {
    #[cfg(target_os = "windows")]
    crate::setup::ask_for_capture_access();
    log::debug!("start_recording: mode {:?}, target {:?}", cx.global::<AppState>().mode, cx.global::<AppState>().target());
    let Some(target) = cx.global::<AppState>().target() else { return };
    let countdown = cx.global::<AppState>().settings.countdown;
    hide_overlays(cx);
    close_bar(cx);
    if countdown > 0 {
        show_countdown(countdown, cx);
        cx.spawn(async move |cx| {
            for n in (1..=countdown).rev() {
                let _ = cx.update(|cx| set_countdown(n, cx));
                cx.background_executor().timer(Duration::from_secs(1)).await;
            }
            let _ = cx.update(|cx| {
                hide_countdown(cx);
                begin(target, cx);
            });
        })
        .detach();
    } else {
        begin(target, cx);
    }
}

fn begin(target: easydemo_engine::capture::CaptureTarget, cx: &mut App) {
    if crate::testpattern::only() && !matches!(target, easydemo_engine::capture::CaptureTarget::Window { .. }) {
        log::error!("self-test mode only records the test pattern window");
        return;
    }
    let s = cx.global::<AppState>();
    let label = match &s.selection {
        Selection::Window(w) => w.app.clone(),
        Selection::Area { .. } => "Area".into(),
        _ => "Display".into(),
    };
    let opts = RecordOptions {
        target: target.clone(),
        system_audio: s.system_audio_mode(),
        mic: s.settings.mic.clone(),
        camera: s.settings.camera.clone(),
        fps: s.settings.fps,
        hide_desktop_icons: s.settings.hide_desktop_icons,
        project_dir: s.new_project_dir(&label),
    };
    // macOS draws inactive windows gray, so give the focus back to the app being recorded.
    let front = match &s.selection {
        Selection::Window(w) => Some(w),
        _ => s.frontmost_in(&target),
    };
    if let Some(w) = front {
        platform::activate_app_of(w);
    }
    let hide_dock = s.settings.hide_dock_icon;
    let highlight = s.settings.highlight_area;
    match spawn_recording(opts) {
        Ok((handle, ready)) => {
            let dir = handle.project_dir.clone();
            cx.spawn(async move |cx| {
                let result = cx
                    .background_executor()
                    .spawn(async move { ready.recv().map_err(anyhow::Error::from).and_then(|r| r) })
                    .await;
                let _ = cx.update(|cx| recording_ready(&dir, result, cx));
            })
            .detach();
            if hide_dock {
                platform::set_dock_icon_visible(false);
            }
            cx.update_global::<AppState, _>(|s, _| s.recording = Some(handle));
            open_hud(cx);
            if highlight {
                show_highlight(&target, cx);
            }
        }
        Err(e) => {
            log::error!("failed to start recording: {e:#}");
            open_bar(cx);
            show_notice(&format!("Couldn't start recording: {e}"), None, cx);
        }
    }
}

/// The recorder is running (start the clock) or couldn't start (go back to the bar).
fn recording_ready(dir: &std::path::Path, result: anyhow::Result<()>, cx: &mut App) {
    // Stopped, cancelled or restarted in the meantime.
    if cx.global::<AppState>().recording.as_ref().is_none_or(|r| r.project_dir != dir) {
        return;
    }
    match result {
        Ok(()) => cx.update_global::<AppState, _>(|s, _| {
            if let Some(r) = s.recording.as_mut() {
                r.started = Some(std::time::Instant::now());
            }
        }),
        Err(e) => {
            log::error!("failed to start recording: {e:#}");
            cancel_recording(cx);
            show_notice(&format!("Couldn't start recording: {e}"), None, cx);
        }
    }
}

pub fn stop_recording(cx: &mut App) {
    let Some(rec) = cx.update_global::<AppState, _>(|s, _| s.recording.take()) else { return };
    close_hud(cx);
    hide_highlight(cx);
    platform::set_dock_icon_visible(cx.global::<AppState>().settings.show_in_dock);
    let (tx, rx) = std::sync::mpsc::channel();
    let _ = rec.tx.send(RecCmd::Stop(tx));
    let dir = rec.project_dir.clone();
    cx.spawn(async move |cx| {
        let result = cx.background_executor().spawn(async move { rx.recv().map_err(anyhow::Error::from).and_then(|r| r) }).await;
        let _ = cx.update(|cx| {
            match result {
                Ok(_project) => {
                    let open_editor = cx.global::<AppState>().settings.open_editor_after;
                    cx.update_global::<AppState, _>(|s, _| {
                        s.mode = None;
                        s.selection = Selection::None;
                    });
                    if open_editor {
                        crate::editor::open_editor(dir.clone(), cx);
                    } else {
                        platform::reveal(&dir);
                        open_bar(cx);
                    }
                }
                Err(e) => {
                    log::error!("recording failed: {e:#}");
                    open_bar(cx);
                    show_notice(&format!("Recording failed: {e}"), None, cx);
                }
            }
        });
    })
    .detach();
}

pub fn cancel_recording(cx: &mut App) {
    if let Some(rec) = cx.update_global::<AppState, _>(|s, _| s.recording.take()) {
        let _ = rec.tx.send(RecCmd::Cancel);
    }
    close_hud(cx);
    hide_highlight(cx);
    platform::set_dock_icon_visible(cx.global::<AppState>().settings.show_in_dock);
    open_bar(cx);
}

pub fn restart_recording(cx: &mut App) {
    let target = cx.global::<AppState>().recording.as_ref().map(|r| r.target.clone());
    if let Some(rec) = cx.update_global::<AppState, _>(|s, _| s.recording.take()) {
        let _ = rec.tx.send(RecCmd::Cancel);
    }
    close_hud(cx);
    hide_highlight(cx);
    if let Some(t) = target {
        // give the old stream a moment to stop
        cx.spawn(async move |cx| {
            cx.background_executor().timer(Duration::from_millis(400)).await;
            let _ = cx.update(|cx| begin(t, cx));
        })
        .detach();
    }
}

// ───────────────────────────── countdown ─────────────────────────────

pub struct Countdown {
    n: u32,
    styled: bool,
}

fn show_countdown(n: u32, cx: &mut App) {
    let pb = primary_bounds(cx);
    let s = px(220.);
    let bounds = Bounds { origin: point((pb.size.width - s) / 2.0, (pb.size.height - s) / 2.0), size: size(s, s) };
    let opts = panel_options(bounds, None, GLASS, false);
    cx.open_window(opts, move |window, cx| {
        let handle = window.window_handle();
        cx.update_global::<AppState, _>(|s, _| s.windows.countdown = Some(handle));
        cx.new(|_| Countdown { n, styled: false })
    })
    .detach_and_log_err(cx);
}

fn set_countdown(n: u32, cx: &mut App) {
    if let Some(h) = cx.global::<AppState>().windows.countdown {
        let _ = h.update(cx, |view, _, cx| {
            if let Ok(v) = view.downcast::<Countdown>() {
                v.update(cx, |c, cx| {
                    c.n = n;
                    cx.notify();
                });
            }
        });
    }
}

fn hide_countdown(cx: &mut App) {
    if let Some(h) = cx.update_global::<AppState, _>(|s, _| s.windows.countdown.take()) {
        close_window(h, cx);
    }
}

impl Render for Countdown {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        if !self.styled {
            platform::style_panel(window, &PanelStyle { radius: 48.0, level: Some(LEVEL_POPOVER), ..Default::default() });
            self.styled = true;
        }
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(ca(GLASS_TINT, GLASS_ALPHA))
            .text_color(white(1.0))
            .text_size(px(120.))
            .font_weight(FontWeight::BOLD)
            .child(self.n.to_string())
    }
}

// ───────────────────────────── recording HUD ─────────────────────────────

pub struct Hud {
    styled: bool,
    grab: Rc<Cell<Grab>>,
}

fn open_hud(cx: &mut App) {
    let panel = size(px(300.), px(52.));
    let (origin, display) = match saved_place(cx.global::<AppState>().settings.controls_position, panel, cx) {
        Some((origin, d)) => (origin, Some(d.id())),
        // Until it is dragged somewhere, it takes the place of the bar.
        None => {
            let place = bar_place(cx);
            (point(place.bar.center().x - panel.width / 2.0, place.bar.bottom() - panel.height), place.display)
        }
    };
    let mut opts = panel_options(Bounds { origin, size: panel }, display, GLASS, false);
    opts.is_movable = true;
    cx.open_window(opts, |window, cx| {
        let handle = window.window_handle();
        cx.update_global::<AppState, _>(|s, _| s.windows.hud = Some(handle));
        cx.new(|cx| {
            // tick the timer
            cx.spawn(async move |this, cx| loop {
                cx.background_executor().timer(Duration::from_millis(250)).await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            })
            .detach();
            remember_position(window, cx, |s| &mut s.controls_position);
            Hud { styled: false, grab: Rc::default() }
        })
    })
    .detach_and_log_err(cx);
}

fn close_hud(cx: &mut App) {
    if let Some(h) = cx.update_global::<AppState, _>(|s, _| s.windows.hud.take()) {
        cx.global::<AppState>().settings.save();
        close_window(h, cx);
    }
}

fn hud_button(id: &'static str, i: Icon, f: fn(&mut App)) -> impl IntoElement {
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .size(px(36.))
        .rounded(px(10.))
        .cursor_pointer()
        .hover(|s| s.bg(white(0.12)))
        .child(icon(i).size(px(18.)).text_color(white(0.92)))
        .on_click(move |_, _, cx| f(cx))
}

impl Render for Hud {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.styled {
            platform::style_panel(window, &PanelStyle { radius: 26.0, level: Some(LEVEL_BAR), ..Default::default() });
            self.styled = true;
        }
        let time = match cx.global::<AppState>().recording.as_ref().map(|r| r.started) {
            Some(None) => "Starting…".to_string(),
            started => {
                let elapsed = started.flatten().map(|t| t.elapsed().as_secs()).unwrap_or(0);
                format!("{}:{:02}", elapsed / 60, elapsed % 60)
            }
        };
        div()
            .size_full()
            .flex()
            .items_center()
            .gap(px(6.))
            .px(px(10.))
            .bg(ca(GLASS_TINT, GLASS_ALPHA))
            .rounded(px(26.))
            .border_1()
            .border_color(white(0.16))
            .text_color(white(0.95))
            .child(drag_area(&self.grab))
            .child(
                div()
                    .id("stop")
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .h(px(36.))
                    .px(px(12.))
                    .rounded(px(10.))
                    .bg(c(RECORD_RED))
                    .cursor_pointer()
                    .hover(|s| s.opacity(0.9))
                    .child(icon(Icon::Stop).size(px(14.)).text_color(white(1.0)))
                    .child(div().text_size(px(14.)).font_weight(FontWeight::MEDIUM).child("Stop"))
                    .on_click(|_, _, cx| stop_recording(cx)),
            )
            .child(
                div()
                    .flex_1()
                    .flex()
                    .justify_center()
                    .items_center()
                    .gap(px(7.))
                    .child(div().size(px(8.)).rounded_full().bg(c(RECORD_RED)))
                    .child(div().text_size(px(16.)).font_weight(FontWeight::MEDIUM).child(time)),
            )
            .child(hud_button("restart", Icon::Restart, restart_recording))
            .child(hud_button("cancel", Icon::Trash, cancel_recording))
    }
}

// ───────────────────────────── recorded-area highlight ─────────────────────────────

pub struct Highlight {
    styled: bool,
}

fn show_highlight(target: &easydemo_engine::capture::CaptureTarget, cx: &mut App) {
    use easydemo_engine::capture::CaptureTarget;
    let s = cx.global::<AppState>();
    let rect = match target {
        CaptureTarget::Area { x, y, width, height, .. } => Some((*x, *y, *width, *height)),
        CaptureTarget::Window { window_id } => s.content.windows.iter().find(|w| w.id == *window_id).map(|w| w.frame),
        CaptureTarget::Display { .. } => None,
    };
    let Some((x, y, w, h)) = rect else { return };
    let pad = 4.0;
    let (bounds, display) = platform::place((x - pad, y - pad, w + 2.0 * pad, h + 2.0 * pad), cx);
    let opts = panel_options(bounds, display, WindowBackgroundAppearance::Transparent, false);
    cx.open_window(opts, |window, cx| {
        let handle = window.window_handle();
        cx.update_global::<AppState, _>(|s, _| s.windows.highlight = Some(handle));
        cx.new(|_| Highlight { styled: false })
    })
    .detach_and_log_err(cx);
}

fn hide_highlight(cx: &mut App) {
    if let Some(h) = cx.update_global::<AppState, _>(|s, _| s.windows.highlight.take()) {
        close_window(h, cx);
    }
}

impl Render for Highlight {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        if !self.styled {
            platform::style_panel(window, &PanelStyle { level: Some(LEVEL_OVERLAY), shadow: false, ..Default::default() });
            platform::set_ignores_mouse(window, true);
            self.styled = true;
        }
        div().size_full().border_2().border_color(ca(RECORD_RED, 0.85)).rounded(px(8.))
    }
}

// ───────────────────────────── debug hooks ─────────────────────────────

pub fn debug_open_popover(kind: PopoverKind, x: Pixels, cx: &mut App) {
    close_popover(cx);
    open_popover(kind, x, cx);
}

pub fn debug_select_mode(mode: Mode, cx: &mut App) {
    select_mode(mode, cx);
}

pub fn debug_open_hud(cx: &mut App) {
    open_hud(cx);
}

// ───────────────────────────── notices ─────────────────────────────

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum NoticeAction {
    ScreenSettings,
    CameraSettings,
    MicrophoneSettings,
}

thread_local! {
    static NOTICE: std::cell::Cell<Option<AnyWindowHandle>> = const { std::cell::Cell::new(None) };
}

pub struct Notice {
    text: String,
    action: Option<NoticeAction>,
    styled: bool,
}

/// Show a short message above the record bar (replaces any previous one, hides after a while).
pub fn show_notice(text: &str, action: Option<NoticeAction>, cx: &mut App) {
    if let Some(h) = NOTICE.with(|n| n.take()) {
        close_window(h, cx);
    }
    let place = bar_place(cx);
    let panel = size(px(520.), px(if action.is_some() { 96. } else { 64. }));
    let (origin, _) = beside_bar(&place, place.bar.center().x, panel, px(10.));
    let opts = panel_options(Bounds { origin, size: panel }, place.display, GLASS, false);
    let text = text.to_string();
    cx.open_window(opts, move |window, cx| {
        NOTICE.with(|n| n.set(Some(window.window_handle())));
        cx.new(|cx| {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_secs(9)).await;
                let _ = this.update(cx, |_, cx| {
                    if let Some(h) = NOTICE.with(|n| n.take()) {
                        cx.defer(move |cx| close_window(h, cx));
                    }
                });
            })
            .detach();
            Notice { text, action, styled: false }
        })
    })
    .detach_and_log_err(cx);
}

impl Render for Notice {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        if !self.styled {
            platform::style_panel(window, &PanelStyle { radius: 16.0, level: Some(LEVEL_POPOVER), ..Default::default() });
            self.styled = true;
        }
        let action = self.action;
        div()
            .size_full()
            .flex()
            .flex_col()
            .justify_center()
            .gap(px(8.))
            .px(px(16.))
            .bg(ca(GLASS_TINT, GLASS_ALPHA))
            .rounded(px(16.))
            .border_1()
            .border_color(white(0.16))
            .text_color(white(0.95))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(icon(Icon::Sparkles).size(px(18.)).text_color(c(ACCENT_SOFT)))
                    .child(div().flex_1().text_size(px(14.)).child(self.text.clone()))
                    .child(
                        div()
                            .id("notice-close")
                            .cursor_pointer()
                            .child(icon(Icon::Close).size(px(14.)).text_color(white(0.6)))
                            .on_click(|_, window, _| window.remove_window()),
                    ),
            )
            .when_some(action, |d, a| {
                d.child(
                    div().flex().justify_end().child(
                        div()
                            .id("notice-action")
                            .px(px(12.))
                            .py(px(6.))
                            .rounded(px(8.))
                            .bg(c(ACCENT))
                            .cursor_pointer()
                            .text_size(px(13.))
                            .child(words::OPEN_SETTINGS)
                            .on_click(move |_, _, _| match a {
                                NoticeAction::ScreenSettings => platform::open_screen_recording_settings(),
                                NoticeAction::CameraSettings => platform::open_camera_settings(),
                                NoticeAction::MicrophoneSettings => platform::open_microphone_settings(),
                            }),
                    ),
                )
            })
    }
}

/// Ask for camera access when a camera is picked; explain if it was denied.
fn ensure_camera_permission(cx: &mut App) {
    use easydemo_engine::camera::request_camera_permission;
    match camera_permission() {
        Some(true) => {}
        Some(false) => show_notice(
            "Camera access is turned off for EasyDemo.",
            Some(NoticeAction::CameraSettings),
            cx,
        ),
        None => {
            cx.spawn(async move |cx| {
                let granted = cx.background_executor().spawn(async move { request_camera_permission() }).await;
                let _ = cx.update(|cx| {
                    if !granted {
                        show_notice("Camera access was denied.", Some(NoticeAction::CameraSettings), cx);
                    }
                    // Also starts the preview when it was granted.
                    cx.update_global::<AppState, _>(|s, _| if !granted { s.settings.camera = None });
                });
            })
            .detach();
        }
    }
}

/// Ask for microphone access when one is picked; explain if it was denied.
fn ensure_microphone_permission(cx: &mut App) {
    use easydemo_engine::camera::request_microphone_permission;
    match microphone_permission() {
        Some(true) => {}
        Some(false) => show_notice(
            "Microphone access is turned off for EasyDemo.",
            Some(NoticeAction::MicrophoneSettings),
            cx,
        ),
        None => {
            cx.spawn(async move |cx| {
                let granted = cx.background_executor().spawn(async move { request_microphone_permission() }).await;
                let _ = cx.update(|cx| {
                    if !granted {
                        show_notice("Microphone access was denied.", Some(NoticeAction::MicrophoneSettings), cx);
                    }
                    // Also starts the preview when it was granted.
                    cx.update_global::<AppState, _>(|s, _| if !granted { s.settings.mic = None });
                });
            })
            .detach();
        }
    }
}

/// Scene step `permissions`: show every system prompt and log the answers.
pub fn debug_permissions(cx: &mut App) {
    use easydemo_engine::camera::{request_camera_permission, request_microphone_permission};
    check_screen_permission(cx);
    log::info!("permission screen: {}", platform::screen_access_granted());
    cx.background_executor()
        .spawn(async move {
            log::info!("permission camera: {}", request_camera_permission());
            log::info!("permission microphone: {}", request_microphone_permission());
        })
        .detach();
}

/// On launch: make sure we can capture the screen, prompting if needed.
pub fn check_screen_permission(cx: &mut App) {
    if platform::screen_access_granted() {
        return;
    }
    platform::request_screen_access();
    show_notice(
        "Allow EasyDemo to record your screen in System Settings › Privacy & Security › Screen Recording.",
        Some(NoticeAction::ScreenSettings),
        cx,
    );
}

pub fn debug_notice(cx: &mut App) {
    show_notice("This is a test notice.", Some(NoticeAction::ScreenSettings), cx);
}

/// Window handle by name, for debug input steps.
pub fn debug_window(name: &str, cx: &App) -> Option<AnyWindowHandle> {
    let w = &cx.global::<AppState>().windows;
    match name {
        "bar" => w.bar,
        "popover" => w.popover.map(|p| p.1),
        "overlay" => w.overlays.first().copied(),
        "hud" => w.hud,
        "camera" => w.camera,
        _ => None,
    }
}

/// Finish an active recording before the app exits so it isn't lost.
pub fn finish_recording_on_quit(cx: &mut App) {
    if let Some(rec) = cx.update_global::<AppState, _>(|s, _| s.recording.take()) {
        let (tx, rx) = std::sync::mpsc::channel();
        let _ = rec.tx.send(RecCmd::Stop(tx));
        if let Ok(Err(e)) = rx.recv_timeout(Duration::from_secs(10)) {
            log::error!("saving recording on quit: {e:#}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(x: f32, y: f32) -> BarPlace {
        let bar = Bounds { origin: point(px(x), px(y)), size: size(px(BAR_W), px(BAR_H)) };
        BarPlace { bar, screen: size(px(1512.), px(982.)), display: None }
    }

    #[test]
    fn menus_open_where_there_is_room() {
        let menu = size(px(300.), px(400.));
        let (p, below) = beside_bar(&place(291., 878.), px(700.), menu, px(8.));
        assert_eq!((p, below), (point(px(550.), px(470.)), false));
        let (p, below) = beside_bar(&place(291., 40.), px(700.), menu, px(8.));
        assert_eq!((p, below), (point(px(550.), px(116.)), true));
        // Never past the edge of the screen.
        assert_eq!(beside_bar(&place(574., 40.), px(1500.), menu, px(8.)).0.x, px(1204.));
    }

    #[test]
    fn bar_stays_on_a_smaller_screen() {
        let bar = size(px(BAR_W), px(BAR_H));
        let screen = size(px(1280.), px(800.));
        assert_eq!(keep_on_screen(point(px(900.), px(1200.)), bar, screen), point(px(342.), px(724.)));
        assert_eq!(keep_on_screen(point(px(-50.), px(-9.)), bar, screen), point(px(8.), px(8.)));
    }
}
