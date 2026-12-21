//! A self-contained animated window used to exercise real screen capture in self-tests
//! without recording anything personal on screen.

use std::time::{Duration, Instant};

use gpui::{
    App, Bounds, Context, FontWeight, IntoElement, ParentElement, Render, Styled, TitlebarOptions, Window,
    WindowBounds, WindowOptions, div, point, prelude::*, px, relative, size,
};

pub const TITLE: &str = "EasyDemo Test Pattern";

/// Self-test guard: when set, only the test pattern window can be listed or recorded.
pub fn only() -> bool {
    std::env::var_os("EASYDEMO_ONLY_TESTPATTERN").is_some()
}

struct Pattern {
    started: Instant,
}

impl Render for Pattern {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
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
            .child(div().text_size(px(20.)).child(format!("t = {t:.2}s")))
            .child(bars)
            .child(
                div()
                    .absolute()
                    .left(relative(x * 0.8))
                    .top(relative(0.35 + y * 0.45))
                    .size(px(90.))
                    .rounded(px(20.))
                    .bg(gpui::rgb(0xff6b4a)),
            )
    }
}

pub fn run(seconds: f64) {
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
                Pattern { started: Instant::now() }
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
