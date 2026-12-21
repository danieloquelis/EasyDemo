//! A self-contained animated window used to exercise real screen capture in self-tests
//! without recording anything personal on screen.

use std::fs::File;
use std::io::Write as _;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gpui::{
    App, Bounds, Context, FontWeight, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    ParentElement, Pixels, Point, Render, ScrollHandle, Styled, TitlebarOptions, Window,
    WindowBounds, WindowOptions, div, point, prelude::*, px, relative, size,
};

pub const TITLE: &str = "EasyDemo Test Pattern";

/// Self-test guard: when set, only the test pattern window can be listed or recorded.
pub fn only() -> bool {
    std::env::var_os("EASYDEMO_ONLY_TESTPATTERN").is_some()
}

struct Pattern {
    started: Instant,
    log: Option<File>,
    clicks: u32,
    pads: [f32; 12],
    knob: f32,
    dragging: bool,
    scroll: ScrollHandle,
}

fn epoch_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

impl Pattern {
    /// What really reached the window, to compare with what was recorded.
    fn note(&mut self, kind: &str, p: Point<Pixels>) {
        if let Some(f) = &mut self.log {
            let _ = writeln!(f, "{} {kind} {:.1} {:.1}", epoch_ms(), f32::from(p.x), f32::from(p.y));
        }
    }

    /// The time as 24 black or white cells, so a script can read it back from the video.
    fn clock(&self) -> impl IntoElement + use<> {
        let ms = epoch_ms();
        let cells = (0..24).map(|i| div().w(px(14.)).h(px(16.)).bg(gpui::rgb(if ms >> (23 - i) & 1 == 1 { 0xffffff } else { 0 })));
        div().absolute().left(px(560.)).top(px(30.)).flex().children(cells.collect::<Vec<_>>())
    }

    fn pads(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let pads: Vec<_> = (0..12)
            .map(|i| {
                let lit = self.pads[i];
                div()
                    .id(("pad", i))
                    .absolute()
                    .left(px(520. + (i % 4) as f32 * 102.))
                    .top(px(90. + (i / 4) as f32 * 82.))
                    .w(px(90.))
                    .h(px(70.))
                    .rounded(px(12.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(20.))
                    .bg(gpui::rgb(0xd9deea))
                    .child(div().absolute().size_full().rounded(px(12.)).bg(gpui::rgb(0x3380ff)).opacity(lit))
                    .child(div().relative().child(format!("{}", i + 1)))
                    .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                        this.pads[i] = 1.0;
                        cx.notify();
                    }))
            })
            .collect();
        div().absolute().size_full().top_0().left_0().children(pads)
    }

    fn list(&self) -> impl IntoElement + use<> {
        let rows: Vec<_> = (1..=200)
            .map(|i| div().h(px(30.)).px(px(12.)).flex_none().flex().items_center().text_size(px(14.)).child(format!("Row {i}")))
            .collect();
        div()
            .id("list")
            .absolute()
            .left(px(520.))
            .top(px(350.))
            .w(px(396.))
            .h(px(210.))
            .rounded(px(12.))
            .bg(gpui::white())
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .flex()
            .flex_col()
            .children(rows)
    }

    fn slider(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        div()
            .absolute()
            .left(px(40.))
            .top(px(530.))
            .w(px(420.))
            .h(px(30.))
            .rounded(px(15.))
            .bg(gpui::rgb(0xd9deea))
            .child(div().absolute().left(px(self.knob * 390.)).top_0().size(px(30.)).rounded_full().bg(gpui::rgb(0xff664d)))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, _| this.dragging = true))
    }
}

impl Render for Pattern {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        for p in &mut self.pads {
            *p = (*p - 0.06).max(0.0);
        }
        let t = self.started.elapsed().as_secs_f32();
        let x = (t * 0.6).sin() * 0.5 + 0.5;
        let y = (t * 0.9).cos() * 0.5 + 0.5;
        let colors = [0x6a5cff, 0x2f7bf6, 0x10b981, 0xf59e0b, 0xef4444, 0xec4899];
        let mut bars = div().flex().gap(px(10.)).h(px(120.)).items_end();
        for (i, c) in colors.iter().enumerate() {
            let h = ((t * 2.0 + i as f32).sin() * 0.5 + 0.5) * 0.8 + 0.2;
            bars = bars.child(div().w(px(40.)).h(relative(h)).rounded(px(6.)).bg(gpui::rgb(*c)));
        }
        div()
            .size_full()
            .relative()
            .bg(gpui::rgb(0xf4f4f7))
            .text_color(gpui::rgb(0x1c1c22))
            .p(px(40.))
            .flex()
            .flex_col()
            .gap(px(20.))
            .child(div().text_size(px(34.)).font_weight(FontWeight::BOLD).child(TITLE))
            .child(div().text_size(px(20.)).child(format!("t = {t:.2}s   clicks {}", self.clicks)))
            .child(bars)
            .child(
                div()
                    .absolute()
                    .left(relative(0.04 + x * 0.3))
                    .top(relative(0.45 + y * 0.25))
                    .size(px(90.))
                    .rounded(px(20.))
                    .bg(gpui::rgb(0xff6b4a)),
            )
            .child(self.clock())
            .child(self.pads(cx))
            .child(self.list())
            .child(self.slider(cx))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, ev: &MouseDownEvent, _, _| {
                this.clicks += 1;
                this.note("down", ev.position);
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, ev: &MouseUpEvent, _, _| {
                this.dragging = false;
                this.note("up", ev.position);
            }))
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, _| {
                if this.dragging {
                    this.knob = ((f32::from(ev.position.x) - 55.) / 390.).clamp(0., 1.);
                }
            }))
    }
}

pub fn run(seconds: f64, log: Option<PathBuf>) {
    gpui_platform::application().run(move |cx: &mut App| {
        let opts = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: point(px(120.), px(120.)),
                size: size(px(960.), px(600.)),
            })),
            titlebar: Some(TitlebarOptions { title: Some(TITLE.into()), ..Default::default() }),
            focus: false,
            ..Default::default()
        };
        cx.open_window(opts, |window, cx| {
            window.set_window_title(TITLE);
            cx.new(|cx| {
                cx.spawn(async move |this, cx| loop {
                    cx.background_executor().timer(Duration::from_millis(33)).await;
                    if this.update(cx, |_, cx| cx.notify()).is_err() {
                        break;
                    }
                })
                .detach();
                Pattern {
                    started: Instant::now(),
                    log: log.and_then(|p| File::create(p).ok()),
                    clicks: 0,
                    pads: [0.0; 12],
                    knob: 0.0,
                    dragging: false,
                    scroll: ScrollHandle::new(),
                }
            })
        })
        .detach_and_log_err(cx);
        cx.spawn(async move |cx| {
            cx.background_executor().timer(Duration::from_secs_f64(seconds)).await;
            let _ = cx.update(|cx| cx.quit());
        })
        .detach();
    });
}
