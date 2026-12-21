//! Timeline: transport controls, ruler, clip track, zoom track and playhead.

use easydemo_core::timeline::ZoomTarget;
use gpui::{
    Context, FontWeight, InteractiveElement, IntoElement, MouseButton, MouseDownEvent, ParentElement, Pixels,
    StatefulInteractiveElement, Styled, canvas, div, prelude::*, px, relative,
};

use super::{Editor, TimelineDrag, fmt_time};
use crate::icons::{Icon, icon};
use crate::theme::*;

const TRACK_PAD: f32 = 20.0;

fn time_at(ed: &Editor, x: Pixels) -> f64 {
    let b = ed.timeline_bounds.get();
    if b.size.width <= px(1.) {
        return 0.0;
    }
    f64::from((x - b.origin.x) / b.size.width).clamp(0.0, 1.0) * ed.view_duration()
}

fn tick_step(dur: f64) -> f64 {
    for s in [0.5, 1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0, 600.0] {
        if dur / s <= 14.0 {
            return s;
        }
    }
    1200.0
}

fn tool_button(id: &'static str, i: Icon, label: &'static str) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(6.))
        .h(px(30.))
        .px(px(10.))
        .rounded(px(8.))
        .bg(c(CONTROL_BG))
        .hover(|s| s.bg(c(CONTROL_HOVER)))
        .cursor_pointer()
        .child(icon(i).size(px(15.)).text_color(c(TEXT_DIM)))
        .child(div().text_size(px(12.5)).child(label))
}

fn round_button(id: &'static str, i: Icon, big: bool) -> gpui::Stateful<gpui::Div> {
    let s = if big { 38. } else { 32. };
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .size(px(s))
        .rounded_full()
        .cursor_pointer()
        .when(big, |d| d.bg(white(0.95)))
        .when(!big, |d| d.hover(|s| s.bg(white(0.08))))
        .child(icon(i).size(px(if big { 17. } else { 16. })).text_color(if big { c(0x111114) } else { c(TEXT) }))
}

pub fn render(ed: &mut Editor, cx: &mut Context<Editor>) -> impl IntoElement + use<> {
    let total = ed.duration();
    let dur = ed.view_duration().max(0.001);
    let playhead = ed.playhead;
    let playing = ed.is_playing();
    let tl = &ed.project.timeline;

    // ---- transport row
    let controls = div()
        .h(px(50.))
        .flex()
        .items_center()
        .px(px(TRACK_PAD))
        .child(
            div()
                .flex_1()
                .flex()
                .gap(px(8.))
                .child(tool_button("split", Icon::Scissors, "Split").on_click(cx.listener(|this, _, _, cx| this.split_at_playhead(cx))))
                .child(tool_button("add-zoom", Icon::ZoomIn, "Add zoom").on_click(cx.listener(|this, _, _, cx| {
                    let s = this.source_time();
                    this.add_zoom_at(s, cx);
                }))),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .child(round_button("skip-back", Icon::SkipBack, false).on_click(cx.listener(|this, _, _, cx| this.seek(0.0, cx))))
                .child(
                    round_button("play", if playing { Icon::Pause } else { Icon::Play }, true)
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_play(cx))),
                )
                .child(round_button("skip-fwd", Icon::SkipForward, false).on_click(cx.listener(|this, _, _, cx| {
                    let d = this.duration();
                    this.seek(d, cx)
                }))),
        )
        .child(
            div()
                .flex_1()
                .flex()
                .justify_end()
                .text_size(px(12.5))
                .text_color(c(TEXT_DIM))
                .child(
                    div()
                        .flex()
                        .gap(px(4.))
                        .child(div().text_color(c(TEXT)).child(fmt_time(playhead)))
                        .child("/")
                        .child(fmt_time(total)),
                ),
        );

    // ---- ruler
    let step = tick_step(dur);
    let mut ruler = div()
        .id("ruler")
        .relative()
        .h(px(22.))
        .cursor_pointer()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                let t = time_at(this, ev.position.x);
                this.seek(t, cx);
                this.drag = Some(TimelineDrag::Playhead);
            }),
        );
    let mut t = 0.0;
    while t <= dur + 1e-6 {
        let frac = (t / dur) as f32;
        ruler = ruler.child(
            div()
                .absolute()
                .left(relative(frac))
                .top(px(4.))
                .flex()
                .flex_col()
                .child(div().w(px(1.)).h(px(5.)).bg(white(0.25)))
                .child(div().ml(px(-8.)).text_size(px(10.5)).text_color(c(TEXT_FAINT)).child(fmt_short(t))),
        );
        t += step;
    }

    // ---- clip track (output time)
    let mut clips = div()
        .id("clip-track")
        .relative()
        .h(px(54.))
        .rounded(px(10.))
        .bg(white(0.03))
        .cursor_pointer()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                let t = time_at(this, ev.position.x);
                this.selected_zoom = None;
                this.selected_clip =
                    this.project.timeline.to_source(t).map(|(i, _)| this.project.timeline.clips[i].id);
                this.seek(t, cx);
                this.drag = Some(TimelineDrag::Playhead);
            }),
        );
    for (i, clip) in tl.clips.iter().enumerate() {
        let mut start = tl.clip_output_start(i);
        if let Some(TimelineDrag::ClipStart { id, orig, .. }) = ed.drag {
            // Keep the dragged edge under the pointer until the drag ends.
            if let Some(d) = tl.clips.iter().position(|c| c.id == id).filter(|d| *d <= i) {
                start += (tl.clips[d].start - orig) / tl.clips[d].speed;
            }
        }
        let len = clip.output_len();
        let clip_id = clip.id;
        let (clip_start, clip_end) = (clip.start, clip.end);
        let clip_selected = ed.selected_clip == Some(clip_id);
        let speed = format!("{:.2}", clip.speed);
        let speed = speed.trim_end_matches('0').trim_end_matches('.');
        let label = format!("{:.0}s  {}x", len, speed);
        clips = clips.child(
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(relative((start / dur) as f32))
                .w(relative((len / dur) as f32))
                .p(px(1.5))
                .child(
                    div()
                        .relative()
                        .size_full()
                        .rounded(px(9.))
                        .bg(ca(CLIP_YELLOW, 0.9))
                        .border_1()
                        .border_color(if clip_selected { white(0.95) } else { ca(0xffd27a, 0.6) })
                        .child(edge_handle(("cs", clip_id as usize), true).on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                let t = time_at(this, ev.position.x);
                                this.selected_clip = Some(clip_id);
                                this.selected_zoom = None;
                                this.begin_trim(TimelineDrag::ClipStart { id: clip_id, orig: clip_start, anchor: t });
                                cx.notify();
                            }),
                        ))
                        .child(edge_handle(("ce", clip_id as usize), false).on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                let t = time_at(this, ev.position.x);
                                this.selected_clip = Some(clip_id);
                                this.selected_zoom = None;
                                this.begin_trim(TimelineDrag::ClipEnd { id: clip_id, orig: clip_end, anchor: t });
                                cx.notify();
                            }),
                        ))
                        .flex()
                        .items_center()
                        .justify_center()
                        .overflow_hidden()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .text_size(px(12.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(c(0x2b1d05))
                                .child(icon(Icon::Cursor).size(px(12.)).text_color(c(0x2b1d05)))
                                .child(label),
                        ),
                ),
        );
    }

    // ---- zoom track (segments in source time, displayed in output time)
    let mut zooms = div()
        .id("zoom-track")
        .relative()
        .h(px(40.))
        .rounded(px(10.))
        .bg(white(0.03))
        .cursor_pointer()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                let t = time_at(this, ev.position.x);
                let s = this.project.timeline.to_source(t).map(|(_, s)| s).unwrap_or(t);
                this.add_zoom_at(s, cx);
            }),
        );
    if tl.zooms.is_empty() {
        zooms = zooms.child(
            div()
                .absolute()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(12.))
                .text_color(c(TEXT_FAINT))
                .child("Click to add a zoom"),
        );
    }
    for z in tl.zooms.iter() {
        let (Some(a), Some(b)) = (tl.to_output(z.start), tl.to_output(z.end - 1e-6)) else { continue };
        if b <= a {
            continue;
        }
        let id = z.id;
        let selected = ed.selected_zoom == Some(id);
        let label = format!(
            "{:.1}x {}",
            z.level,
            match z.target {
                ZoomTarget::Auto => "Auto",
                ZoomTarget::Manual { .. } => "Manual",
            }
        );
        let zstart = z.start;
        zooms = zooms.child(
            div()
                .id(("zoom", id as usize))
                .absolute()
                .top_0()
                .bottom_0()
                .left(relative((a / dur) as f32))
                .w(relative(((b - a) / dur) as f32))
                .p(px(1.5))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        let t = time_at(this, ev.position.x);
                        let s = this.project.timeline.to_source(t).map(|(_, s)| s).unwrap_or(t);
                        this.selected_zoom = Some(id);
                        this.selected_clip = None;
                        this.drag = Some(TimelineDrag::ZoomMove { id, grab: s - zstart });
                        cx.notify();
                    }),
                )
                .child(
                    div()
                        .relative()
                        .size_full()
                        .rounded(px(8.))
                        .bg(if selected { c(PURPLE) } else { ca(PURPLE, 0.75) })
                        .border_1()
                        .border_color(if selected { white(0.9) } else { ca(PURPLE_SOFT, 0.5) })
                        .flex()
                        .items_center()
                        .justify_center()
                        .overflow_hidden()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(5.))
                                .text_size(px(11.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(icon(Icon::ZoomIn).size(px(12.)).text_color(white(0.95)))
                                .child(label),
                        )
                        .child(edge_handle(("zs", id as usize), true).on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                this.selected_zoom = Some(id);
                        this.selected_clip = None;
                                this.drag = Some(TimelineDrag::ZoomStart { id });
                                cx.notify();
                            }),
                        ))
                        .child(edge_handle(("ze", id as usize), false).on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                this.selected_zoom = Some(id);
                        this.selected_clip = None;
                                this.drag = Some(TimelineDrag::ZoomEnd { id });
                                cx.notify();
                            }),
                        )),
                ),
        );
    }

    // ---- playhead overlay
    let frac = (playhead / dur).clamp(0.0, 1.0) as f32;
    let playhead_el = div()
        .absolute()
        .top_0()
        .bottom_0()
        .left(relative(frac))
        .w(px(0.))
        .child(div().absolute().top_0().bottom_0().ml(px(-1.)).w(px(2.)).bg(white(0.95)))
        .child(div().absolute().top(px(-2.)).ml(px(-6.)).size(px(12.)).rounded(px(3.)).bg(white(0.95)));

    let bounds = ed.timeline_bounds.clone();
    let tracks = div()
        .relative()
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(canvas(move |b, _, _| bounds.set(b), |_, _, _, _| ()).absolute().top_0().left_0().size_full())
        .child(ruler)
        .child(clips)
        .child(zooms)
        .child(playhead_el);

    div()
        .flex_none()
        .h(px(214.))
        .flex()
        .flex_col()
        .bg(c(PANEL_BG))
        .border_t_1()
        .border_color(c(PANEL_BORDER))
        .child(controls)
        .child(div().px(px(TRACK_PAD)).pb(px(14.)).child(tracks))
}

fn edge_handle(id: (&'static str, usize), left: bool) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .absolute()
        .top_0()
        .bottom_0()
        .when(left, |d| d.left_0())
        .when(!left, |d| d.right_0())
        .w(px(8.))
        .cursor_col_resize()
        .flex()
        .items_center()
        .justify_center()
        .child(div().w(px(2.)).h(px(14.)).rounded(px(1.)).bg(white(0.7)))
}

fn fmt_short(t: f64) -> String {
    let t = t.max(0.0);
    if t < 60.0 {
        if t.fract().abs() > 1e-6 { format!("{t:.1}s") } else { format!("{}s", t as u32) }
    } else {
        format!("{}:{:02}", (t / 60.0) as u32, (t % 60.0) as u32)
    }
}
