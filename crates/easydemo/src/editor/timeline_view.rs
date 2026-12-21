//! Timeline: transport controls, ruler, clip track, zoom track and playhead.

use std::rc::Rc;

use easydemo_core::style::SceneKind;
use easydemo_core::timeline::{Track, ZoomTarget};
use easydemo_engine::waveform::Waveform;
use gpui::{
    Context, FontWeight, InteractiveElement, IntoElement, MouseButton, MouseDownEvent, ParentElement, Pixels,
    PathBuilder, StatefulInteractiveElement, Styled, canvas, div, point, prelude::*, px, relative,
};

use super::{Editor, TimelineDrag, fmt_time};
use crate::icons::{Icon, icon};
use crate::theme::*;
use crate::widgets::{slider, tip};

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

    let zoom = ed.timeline_zoom();
    let max_zoom = ed.max_timeline_zoom();
    // Pixels per second, to know what fits into a block.
    let view = ed.timeline_scroll.bounds().size.width;
    let scale = (f32::from(view) * zoom - 2.0 * TRACK_PAD) as f64 / dur;

    let set_zoom = Editor::handler(cx, |this, v: f32, cx| {
        let z = this.max_timeline_zoom().powf(v);
        this.set_timeline_zoom(z, cx)
    });

    // ---- transport row
    let controls = div()
        .h(px(47.))
        .flex()
        .items_center()
        .px(px(TRACK_PAD))
        .child(
            div()
                .flex_1()
                .flex()
                .gap(px(8.))
                .child(tool_button("split", Icon::Scissors, "Split").on_click(cx.listener(|this, _, _, cx| this.split_at_playhead(cx)))),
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
                .items_center()
                .justify_end()
                .gap(px(18.))
                .text_size(px(12.5))
                .text_color(c(TEXT_DIM))
                .child(
                    div()
                        .flex()
                        .gap(px(4.))
                        .child(div().text_color(c(TEXT)).child(fmt_time(playhead)))
                        .child("/")
                        .child(fmt_time(total)),
                )
                .when(max_zoom > 1.5, |d| {
                    let step = |id, i, k: f32| {
                        round_button(id, i, false).on_click(cx.listener(move |this, _, _, cx| {
                            let z = this.timeline_zoom() * k;
                            this.set_timeline_zoom(z, cx)
                        }))
                    };
                    d.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .child(step("timeline-out", Icon::ZoomOut, 1.0 / 1.6).tooltip(tip("Show more of the timeline")))
                            .child(div().w(px(110.)).child(slider(
                                "timeline-zoom",
                                zoom.ln() / max_zoom.ln(),
                                set_zoom,
                            )))
                            .child(step("timeline-in", Icon::ZoomIn, 1.6).tooltip(tip("Zoom into the timeline"))),
                    )
                }),
        );

    // ---- ruler
    let step = tick_step(dur / f64::from(zoom));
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
    // Only the ticks around the visible part.
    let seen = dur / f64::from(zoom);
    let left = (f64::from(-ed.timeline_scroll.offset().x) / scale.max(1e-6)).max(0.0);
    let mut t = ((left - seen) / step).floor().max(0.0) * step;
    while t <= (left + 2.0 * seen).min(dur) + 1e-6 {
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
                this.clear_selection();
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
        let label = format!("{}  {}x", if len < 60.0 { format!("{len:.0}s") } else { fmt_short(len.round()) }, speed);
        let wide = len * scale > 80.0;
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
                        .bg(ca(CLIP_ORANGE, 0.9))
                        .border_1()
                        .border_color(if clip_selected { white(0.95) } else { ca(0xffd27a, 0.6) })
                        .children(ed.waveform.clone().map(|w| {
                            let style = &ed.project.style;
                            waveform(w, (clip_start, clip_end), style.system_volume, style.mic_volume)
                        }))
                        .child(edge_handle(("cs", clip_id as usize), true).on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                let t = time_at(this, ev.position.x);
                                this.clear_selection();
                                this.selected_clip = Some(clip_id);
                                this.begin_trim(TimelineDrag::ClipStart { id: clip_id, orig: clip_start, anchor: t });
                                cx.notify();
                            }),
                        ))
                        .child(edge_handle(("ce", clip_id as usize), false).on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                let t = time_at(this, ev.position.x);
                                this.clear_selection();
                                this.selected_clip = Some(clip_id);
                                this.begin_trim(TimelineDrag::ClipEnd { id: clip_id, orig: clip_end, anchor: t });
                                cx.notify();
                            }),
                        ))
                        .flex()
                        .items_center()
                        .justify_center()
                        .overflow_hidden()
                        .when(wide, |d| d.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .text_size(px(12.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(c(0x2b1d05))
                                .child(icon(Icon::Cursor).size(px(12.)).text_color(c(0x2b1d05)))
                                .child(label),
                        )),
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
        let target = if matches!(z.target, ZoomTarget::Auto) { "Auto" } else { "Manual" };
        let label = format!("{:.1}x {target}", z.level);
        zooms = zooms.children(block(ed, Track::Zoom, z.id, z.start, z.end, dur, Icon::ZoomIn, label, ACCENT, ACCENT_SOFT, cx));
    }

    // ---- camera layout track
    let layouts = ed.project.recording.has_camera.then(|| {
        let mut row = div()
            .id("layout-track")
            .relative()
            .h(px(36.))
            .rounded(px(10.))
            .bg(white(0.03))
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                    let t = time_at(this, ev.position.x);
                    let s = this.project.timeline.to_source(t).map(|(_, s)| s).unwrap_or(t);
                    // Something visibly different from the default.
                    let scene = match this.project.style.camera.default_scene() {
                        SceneKind::Split => SceneKind::Overlay,
                        _ => SceneKind::Split,
                    };
                    this.add_layout_at(s, scene, cx);
                }),
            );
        if tl.layouts.is_empty() {
            row = row.child(
                div()
                    .absolute()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(12.))
                    .text_color(c(TEXT_FAINT))
                    .child("Click to change the camera layout for a part"),
            );
        }
        for b in &tl.layouts {
            let label = b.scene.label().to_string();
            row = row.children(block(ed, Track::Layout, b.id, b.start, b.end, dur, scene_icon(b.scene), label, CORAL, CORAL_SOFT, cx));
        }
        row
    });
    let height = if layouts.is_some() { 256. } else { 214. };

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
        .children(layouts)
        .child(playhead_el);
    let tracks = div()
        .id("timeline-scroll")
        .w_full()
        .flex()
        .overflow_x_scroll()
        .track_scroll(&ed.timeline_scroll)
        .child(div().flex_none().w(relative(zoom)).px(px(TRACK_PAD)).pt(px(3.)).pb(px(14.)).child(tracks));

    div()
        .flex_none()
        .h(px(height))
        .flex()
        .flex_col()
        .bg(c(PANEL_BG))
        .border_t_1()
        .border_color(c(PANEL_BORDER))
        .child(controls)
        .child(tracks)
}

pub fn scene_icon(k: SceneKind) -> Icon {
    match k {
        SceneKind::Overlay => Icon::CameraLayout,
        SceneKind::Split => Icon::SplitView,
        SceneKind::Cutout => Icon::PersonCut,
        SceneKind::Camera => Icon::PersonFull,
        SceneKind::Screen => Icon::PersonOff,
    }
}

/// Floating bar on the left: adds zooms and camera layouts at the playhead.
pub fn toolbar(ed: &Editor, cx: &mut Context<Editor>) -> impl IntoElement + use<> {
    let button = |id: &'static str, i: Icon, text: &'static str| {
        div()
            .id(id)
            .flex()
            .items_center()
            .justify_center()
            .size(px(36.))
            .rounded(px(9.))
            .cursor_pointer()
            .hover(|s| s.bg(white(0.1)))
            .child(icon(i).size(px(18.)).text_color(white(0.88)))
            .tooltip(tip(text))
    };
    let zoom = |manual: bool| {
        cx.listener(move |this: &mut Editor, _: &gpui::ClickEvent, _, cx| {
            let s = this.source_time();
            this.add_zoom_at(s, cx);
            if let (true, Some(id)) = (manual, this.selected_zoom) {
                this.edit("add-zoom", cx, |p| {
                    if let Some(z) = p.timeline.zooms.iter_mut().find(|z| z.id == id) {
                        z.target = ZoomTarget::Manual { x: 0.5, y: 0.5 };
                    }
                });
            }
        })
    };
    let mut bar = div()
        .p(px(5.))
        .rounded(px(13.))
        .bg(c(PANEL_BG))
        .border_1()
        .border_color(c(PANEL_BORDER))
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(button("tool-zoom", Icon::ZoomIn, "Add a zoom that follows the pointer").on_click(zoom(false)))
        .child(button("tool-zoom-manual", Icon::Target, "Add a zoom to a fixed spot").on_click(zoom(true)));
    if ed.project.recording.has_camera {
        bar = bar.child(div().h(px(1.)).mx(px(6.)).my(px(3.)).bg(white(0.1)));
        for (n, scene) in SceneKind::ALL.into_iter().enumerate() {
            let text = [
                "Camera overlay from here",
                "Split screen from here",
                "Camera cutout from here",
                "Camera only from here",
                "No camera from here",
            ][n];
            let id = ["tool-overlay", "tool-split", "tool-cutout", "tool-camera", "tool-screen"][n];
            bar = bar.child(button(id, scene_icon(scene), text).on_click(cx.listener(move |this, _, _, cx| {
                let s = this.source_time();
                this.add_layout_at(s, scene, cx);
            })));
        }
    }
    div().flex_none().pl(px(12.)).flex().items_center().child(bar)
}

/// A draggable block on the zoom or layout track.
#[allow(clippy::too_many_arguments)]
fn block(
    ed: &Editor,
    track: Track,
    id: u64,
    start: f64,
    end: f64,
    dur: f64,
    i: Icon,
    label: String,
    color: u32,
    border: u32,
    cx: &mut Context<Editor>,
) -> Option<gpui::Stateful<gpui::Div>> {
    let tl = &ed.project.timeline;
    let (a, b) = (tl.to_output(start)?, tl.to_output(end - 1e-6)?);
    if b <= a {
        return None;
    }
    let selected = match track {
        Track::Zoom => ed.selected_zoom == Some(id),
        Track::Layout => ed.selected_layout == Some(id),
    };
    // Tiny blocks have no room for a label or handles; zoom in to edit them.
    let width = (b - a) / dur * f64::from(f32::from(ed.timeline_scroll.bounds().size.width) * ed.timeline_zoom());
    let name = ["zoom", "layout"][(track == Track::Layout) as usize];
    let edge = |left: bool, cx: &mut Context<Editor>| {
        edge_handle((if left { "bs" } else { "be" }, id as usize), left).on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                this.select_block(track, id);
                this.drag = Some(if left { TimelineDrag::BlockStart { track, id } } else { TimelineDrag::BlockEnd { track, id } });
                cx.notify();
            }),
        )
    };
    Some(
        div()
            .id((name, id as usize))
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
                    this.select_block(track, id);
                    this.drag = Some(TimelineDrag::BlockMove { track, id, grab: s - start });
                    cx.notify();
                }),
            )
            .child(
                div()
                    .relative()
                    .size_full()
                    .rounded(px(8.))
                    .bg(if selected { c(color) } else { ca(color, 0.75) })
                    .border_1()
                    .border_color(if selected { white(0.9) } else { ca(border, 0.5) })
                    .flex()
                    .items_center()
                    .justify_center()
                    .overflow_hidden()
                    .when(width > 34.0, |d| d.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .text_size(px(11.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(icon(i).size(px(13.)).text_color(white(0.95)))
                            .when(width > 104.0, |d| d.child(label)),
                    ))
                    .when(width > 22.0, |d| d.child(edge(true, cx)).child(edge(false, cx))),
            ),
    )
}

/// The sound of a clip, drawn as hills rising from its bottom edge.
fn waveform(wave: Rc<Waveform>, (from, to): (f64, f64), system: f32, mic: f32) -> impl IntoElement {
    const STEP: f32 = 2.0;
    const RADIUS: f32 = 8.0;
    canvas(
        |_, _, _| (),
        move |b, _, window, _| {
            let (left, width, bottom) = (f32::from(b.left()), f32::from(b.size.width), f32::from(b.bottom()));
            // Only the part on screen: a zoomed timeline can be very wide.
            let seen = window.content_mask().bounds.intersect(&b);
            if width < STEP || seen.size.width <= px(0.) {
                return;
            }
            let first = ((f32::from(seen.left()) - left) / STEP).floor() as i64;
            let last = ((f32::from(seen.right()) - left) / STEP).ceil() as i64;
            let per_step = (to - from) * f64::from(STEP / width);
            let level = |i: i64| {
                let t = from + i as f64 * per_step;
                wave.level(t.clamp(from, to), (t + per_step).clamp(from, to), system, mic)
            };
            // Follows the clip's rounded corners.
            let floor = |x: f32| {
                let d = (RADIUS - x.min(width - x)).clamp(0.0, RADIUS);
                bottom - (RADIUS - (RADIUS * RADIUS - d * d).sqrt())
            };
            let x_of = |i: i64| (i as f32 * STEP).clamp(0.0, width);
            let room = f32::from(b.size.height) * 0.84;
            let mut path = PathBuilder::fill();
            path.move_to(point(px(left + x_of(first)), px(floor(x_of(first)))));
            let (mut before, mut now) = (level(first - 1), level(first));
            for i in first..=last {
                let next = level(i + 1);
                let h = (before + 2.0 * now + next) / 4.0;
                let x = x_of(i);
                path.line_to(point(px(left + x), px(floor(x).min(bottom - h * room))));
                (before, now) = (now, next);
            }
            for i in (first..=last).rev() {
                let x = x_of(i);
                if x < RADIUS || x > width - RADIUS || i == last || (x - RADIUS).abs() < STEP {
                    path.line_to(point(px(left + x), px(floor(x))));
                }
            }
            path.close();
            if let Ok(path) = path.build() {
                window.paint_path(path, ca(0xffe6c2, 0.5));
            }
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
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
        let (m, s) = ((t / 60.0) as u32, t % 60.0);
        if t.fract().abs() > 1e-6 { format!("{m}:{s:04.1}") } else { format!("{m}:{:02}", s as u32) }
    }
}
