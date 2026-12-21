//! Right-hand inspector: background, cursor, camera, audio and zoom settings.

use std::rc::Rc;

use easydemo_core::style::{Background, CameraShape, Corner, Rgba as CoreRgba, WALLPAPERS};
use easydemo_core::timeline::ZoomTarget;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement, IntoElement, MouseButton, MouseDownEvent, ParentElement,
    PathPromptOptions, StatefulInteractiveElement, Styled, canvas, div, linear_color_stop, linear_gradient,
    prelude::*, px, relative,
};

use super::{Editor, Tab};
use crate::icons::{Icon, icon};
use crate::theme::*;
use crate::widgets::{divider, labeled_slider, section_label, segmented, switch};

const GRADIENTS: [(u32, u32); 12] = [
    (0x6a5cff, 0xff6ec4),
    (0x00c6ff, 0x0072ff),
    (0xf7971e, 0xffd200),
    (0x11998e, 0x38ef7d),
    (0xfc466b, 0x3f5efb),
    (0x232526, 0x414345),
    (0xee0979, 0xff6a00),
    (0x8e2de2, 0x4a00e0),
    (0xe0eafc, 0xcfdef3),
    (0x0f2027, 0x2c5364),
    (0xffafbd, 0xffc3a0),
    (0x1d976c, 0x93f9b9),
];

const CLICK_COLORS: [u32; 6] = [0x3D8BFF, 0xFFC93D, 0xFF4D4D, 0x34C759, 0x8E5CFF, 0x8A8F98];
const COLORS: [u32; 12] = [
    0x0b0b0d, 0x1e1e24, 0x3a3a44, 0xf2f2f5, 0xffffff, 0x6a5cff, 0x2f7bf6, 0x10b981, 0xf59e0b, 0xef4444, 0xec4899,
    0x14b8a6,
];

fn hx(v: u32) -> gpui::Rgba {
    c(v)
}

fn core_to_gpui(c: CoreRgba) -> gpui::Rgba {
    gpui::Rgba { r: c.0[0], g: c.0[1], b: c.0[2], a: c.0[3] }
}

fn swatch(id: impl Into<gpui::ElementId>, selected: bool) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id.into())
        .h(px(52.))
        .flex_1()
        .min_w(px(0.))
        .rounded(px(9.))
        .cursor_pointer()
        .border_2()
        .border_color(if selected { white(0.95) } else { white(0.0) })
        .hover(|s| s.border_color(white(0.5)))
}

fn grid<E: IntoElement>(items: Vec<E>, cols: usize) -> impl IntoElement {
    let mut col = div().flex().flex_col().gap(px(8.));
    let mut it = items.into_iter().peekable();
    while it.peek().is_some() {
        let mut row = div().flex().gap(px(8.));
        let mut n = 0;
        for _ in 0..cols {
            if let Some(e) = it.next() {
                row = row.child(e);
                n += 1;
            }
        }
        for _ in n..cols {
            row = row.child(div().flex_1());
        }
        col = col.child(row);
    }
    col
}

fn tab_button(id: &'static str, i: Icon, label: &'static str, active: bool) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex_1()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(4.))
        .py(px(8.))
        .rounded(px(9.))
        .cursor_pointer()
        .when(active, |d| d.bg(white(0.08)))
        .hover(|s| s.bg(white(0.06)))
        .child(icon(i).size(px(18.)).text_color(if active { c(TEXT) } else { c(TEXT_DIM) }))
        .child(div().text_size(px(11.)).text_color(if active { c(TEXT) } else { c(TEXT_DIM) }).child(label))
}

fn toggle_line(id: &str, label: &str, on: bool, cb: crate::widgets::Handler<bool>) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .justify_between()
        .h(px(32.))
        .child(div().text_size(px(13.)).child(label.to_string()))
        .child(switch(gpui::ElementId::Name(id.to_string().into()), on, cb))
}

pub fn render(ed: &mut Editor, cx: &mut Context<Editor>) -> impl IntoElement + use<> {
    let body: AnyElement = if ed.selected_zoom.is_some() {
        zoom_panel(ed, cx)
    } else if ed.selected_clip.is_some() {
        clip_panel(ed, cx)
    } else {
        match ed.tab {
            Tab::Background => background_panel(ed, cx),
            Tab::Cursor => cursor_panel(ed, cx),
            Tab::Camera => camera_panel(ed, cx),
            Tab::Audio => audio_panel(ed, cx),
        }
    };
    let tab = ed.tab;
    let zoom_open = ed.selected_zoom.is_some() || ed.selected_clip.is_some();
    div()
        .w(px(340.))
        .flex_none()
        .flex()
        .flex_col()
        .bg(c(PANEL_BG))
        .border_l_1()
        .border_color(c(PANEL_BORDER))
        .when(!zoom_open, |d| {
            d.child(
                div()
                    .flex()
                    .gap(px(4.))
                    .p(px(8.))
                    .border_b_1()
                    .border_color(c(PANEL_BORDER))
                    .child(tab_button("tab-bg", Icon::Background, "Background", tab == Tab::Background).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.tab = Tab::Background;
                            cx.notify();
                        }),
                    ))
                    .child(tab_button("tab-cursor", Icon::Cursor, "Cursor", tab == Tab::Cursor).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.tab = Tab::Cursor;
                            cx.notify();
                        },
                    )))
                    .child(tab_button("tab-camera", Icon::Camera, "Camera", tab == Tab::Camera).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.tab = Tab::Camera;
                            cx.notify();
                        },
                    )))
                    .child(tab_button("tab-audio", Icon::Speaker, "Audio", tab == Tab::Audio).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.tab = Tab::Audio;
                            cx.notify();
                        },
                    ))),
            )
        })
        .child(
            div()
                .id("inspector-scroll")
                .flex_1()
                .overflow_y_scroll()
                .p(px(18.))
                .child(body),
        )
}

fn background_panel(ed: &mut Editor, cx: &mut Context<Editor>) -> AnyElement {
    let st = &ed.project.style;
    let kind = match st.background {
        Background::Wallpaper { .. } => 0,
        Background::Gradient { .. } => 1,
        Background::Color { .. } => 2,
        Background::Image { .. } => 3,
    };
    let kinds = segmented(
        "bg-kind",
        &["Wallpaper", "Gradient", "Color", "Image"],
        kind,
        Editor::handler(cx, |this, i: usize, cx| {
            let cur = this.project.style.background.clone();
            let next = match i {
                0 => Background::Wallpaper { index: 0 },
                1 => {
                    let (a, b) = GRADIENTS[0];
                    Background::Gradient { from: CoreRgba::hex(a), to: CoreRgba::hex(b), angle_deg: 135.0 }
                }
                2 => Background::Color { color: CoreRgba::hex(COLORS[1]) },
                _ => match &cur {
                    Background::Image { path } => Background::Image { path: path.clone() },
                    _ => {
                        choose_image(this, cx);
                        return;
                    }
                },
            };
            if std::mem::discriminant(&cur) != std::mem::discriminant(&next) {
                this.edit("bg-kind", cx, |p| p.style.background = next);
            }
        }),
        false,
    );

    let picker: AnyElement = match &st.background {
        Background::Wallpaper { index } => {
            let sel = *index;
            let items: Vec<_> = WALLPAPERS
                .iter()
                .enumerate()
                .map(|(i, wp)| {
                    swatch(("wp", i), i == sel)
                        .bg(linear_gradient(
                            135.,
                            linear_color_stop(hx(wp.corners[0]), 0.0),
                            linear_color_stop(hx(wp.corners[3]), 1.0),
                        ))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.edit("wallpaper", cx, |p| p.style.background = Background::Wallpaper { index: i });
                        }))
                })
                .collect();
            div()
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(grid(items, 4))
                .child(
                    div()
                        .id("random-wp")
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(8.))
                        .h(px(34.))
                        .rounded(px(9.))
                        .bg(c(CONTROL_BG))
                        .hover(|s| s.bg(c(CONTROL_HOVER)))
                        .cursor_pointer()
                        .child(icon(Icon::Shuffle).size(px(15.)).text_color(c(TEXT_DIM)))
                        .child(div().text_size(px(13.)).child("Pick random wallpaper"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let n = WALLPAPERS.len();
                            let seed = std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .map(|d| d.subsec_nanos() as usize)
                                .unwrap_or(7);
                            let mut i = seed % n;
                            if i == sel {
                                i = (i + 1 + seed % (n - 1)) % n;
                            }
                            this.edit("wallpaper", cx, |p| p.style.background = Background::Wallpaper { index: i });
                        })),
                )
                .into_any_element()
        }
        Background::Gradient { from, to, angle_deg } => {
            let (f, t, angle) = (from.to_hex(), to.to_hex(), *angle_deg);
            let items: Vec<_> = GRADIENTS
                .iter()
                .enumerate()
                .map(|(i, (a, b))| {
                    let (a, b) = (*a, *b);
                    swatch(("grad", i), a == f && b == t)
                        .bg(linear_gradient(135., linear_color_stop(hx(a), 0.0), linear_color_stop(hx(b), 1.0)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.edit("gradient", cx, |p| {
                                p.style.background =
                                    Background::Gradient { from: CoreRgba::hex(a), to: CoreRgba::hex(b), angle_deg: angle }
                            });
                        }))
                })
                .collect();
            div()
                .flex()
                .flex_col()
                .gap(px(14.))
                .child(grid(items, 4))
                .child(labeled_slider(
                    "grad-angle",
                    "Angle",
                    angle,
                    0.0,
                    360.0,
                    135.0,
                    Editor::handler(cx, |this, v: f32, cx| {
                        this.edit("grad-angle", cx, |p| {
                            if let Background::Gradient { angle_deg, .. } = &mut p.style.background {
                                *angle_deg = v.round();
                            }
                        })
                    }),
                ))
                .into_any_element()
        }
        Background::Color { color } => {
            let cur = color.to_hex();
            let items: Vec<_> = COLORS
                .iter()
                .enumerate()
                .map(|(i, v)| {
                    let v = *v;
                    swatch(("col", i), v == cur).bg(hx(v)).on_click(cx.listener(move |this, _, _, cx| {
                        this.edit("color", cx, |p| p.style.background = Background::Color { color: CoreRgba::hex(v) });
                    }))
                })
                .collect();
            grid(items, 6).into_any_element()
        }
        Background::Image { path } => {
            let name = std::path::Path::new(path)
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| path.clone());
            div()
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(div().text_size(px(12.5)).text_color(c(TEXT_DIM)).overflow_hidden().child(name))
                .child(
                    div()
                        .id("choose-image")
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(8.))
                        .h(px(34.))
                        .rounded(px(9.))
                        .bg(c(CONTROL_BG))
                        .hover(|s| s.bg(c(CONTROL_HOVER)))
                        .cursor_pointer()
                        .child(icon(Icon::Image).size(px(15.)).text_color(c(TEXT_DIM)))
                        .child(div().text_size(px(13.)).child("Choose image…"))
                        .on_click(cx.listener(|this, _, _, cx| choose_image(this, cx))),
                )
                .into_any_element()
        }
    };

    let st = ed.project.style.clone();
    div()
        .flex()
        .flex_col()
        .gap(px(18.))
        .child(kinds)
        .child(picker)
        .child(divider())
        .child(labeled_slider(
            "bg-blur",
            "Background blur",
            st.background_blur,
            0.0,
            1.0,
            0.0,
            Editor::handler(cx, |this, v: f32, cx| this.edit("bg-blur", cx, |p| p.style.background_blur = v)),
        ))
        .child(labeled_slider(
            "padding",
            "Padding",
            st.padding,
            0.0,
            0.3,
            0.08,
            Editor::handler(cx, |this, v: f32, cx| this.edit("padding", cx, |p| p.style.padding = v)),
        ))
        .child(labeled_slider(
            "radius",
            "Rounded corners",
            st.corner_radius,
            0.0,
            48.0,
            14.0,
            Editor::handler(cx, |this, v: f32, cx| this.edit("radius", cx, |p| p.style.corner_radius = v)),
        ))
        .child(labeled_slider(
            "shadow",
            "Shadow",
            st.shadow,
            0.0,
            1.0,
            0.6,
            Editor::handler(cx, |this, v: f32, cx| this.edit("shadow", cx, |p| p.style.shadow = v)),
        ))
        .child(labeled_slider(
            "inset",
            "Inset",
            st.inset,
            0.0,
            1.0,
            0.0,
            Editor::handler(cx, |this, v: f32, cx| this.edit("inset", cx, |p| p.style.inset = v)),
        ))
        .into_any_element()
}

fn choose_image(_ed: &mut Editor, cx: &mut Context<Editor>) {
    let rx = cx.prompt_for_paths(PathPromptOptions {
        files: true,
        directories: false,
        multiple: false,
        prompt: Some("Use as Background".into()),
    });
    cx.spawn(async move |this, cx| {
        if let Ok(Ok(Some(paths))) = rx.await {
            if let Some(p) = paths.into_iter().next() {
                let path = p.to_string_lossy().to_string();
                let _ = this.update(cx, |this, cx| {
                    this.edit("bg-image", cx, |pr| pr.style.background = Background::Image { path });
                });
            }
        }
    })
    .detach();
}

fn cursor_panel(ed: &mut Editor, cx: &mut Context<Editor>) -> AnyElement {
    let cs = ed.project.style.cursor.clone();
    div()
        .flex()
        .flex_col()
        .gap(px(14.))
        .child(toggle_line(
            "cur-visible",
            "Show cursor",
            cs.visible,
            Editor::handler(cx, |this, v: bool, cx| this.edit("cur-visible", cx, |p| p.style.cursor.visible = v)),
        ))
        .child(labeled_slider(
            "cur-size",
            "Size",
            cs.size,
            0.5,
            4.0,
            1.6,
            Editor::handler(cx, |this, v: f32, cx| this.edit("cur-size", cx, |p| p.style.cursor.size = v)),
        ))
        .child(labeled_slider(
            "cur-smooth",
            "Smoothing",
            cs.smoothing,
            0.0,
            1.0,
            0.5,
            Editor::handler(cx, |this, v: f32, cx| this.edit("cur-smooth", cx, |p| p.style.cursor.smoothing = v)),
        ))
        .child(divider())
        .child(toggle_line(
            "cur-idle",
            "Hide when idle",
            cs.hide_when_idle,
            Editor::handler(cx, |this, v: bool, cx| this.edit("cur-idle", cx, |p| p.style.cursor.hide_when_idle = v)),
        ))
        .child(toggle_line(
            "cur-click",
            "Click highlight",
            cs.click_effect,
            Editor::handler(cx, |this, v: bool, cx| this.edit("cur-click", cx, |p| p.style.cursor.click_effect = v)),
        ))
        .when(cs.click_effect, |d| {
            let cur = cs.click_color.to_hex();
            let items: Vec<_> = CLICK_COLORS
                .iter()
                .enumerate()
                .map(|(i, v)| {
                    let v = *v;
                    swatch(("click-col", i), v == cur).bg(hx(v)).on_click(cx.listener(move |this, _, _, cx| {
                        this.edit("click-color", cx, |p| p.style.cursor.click_color = CoreRgba::hex(v));
                    }))
                })
                .collect();
            d.child(grid(items, 6))
        })
        .child(toggle_line(
            "cur-bounce",
            "Click bounce",
            cs.click_bounce,
            Editor::handler(cx, |this, v: bool, cx| this.edit("cur-bounce", cx, |p| p.style.cursor.click_bounce = v)),
        ))
        .child(divider())
        .child(labeled_slider(
            "motion-blur",
            "Motion blur",
            ed.project.style.motion_blur,
            0.0,
            1.0,
            0.35,
            Editor::handler(cx, |this, v: f32, cx| this.edit("motion-blur", cx, |p| p.style.motion_blur = v)),
        ))
        .into_any_element()
}

fn camera_panel(ed: &mut Editor, cx: &mut Context<Editor>) -> AnyElement {
    if !ed.project.recording.has_camera {
        return div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(section_label("Camera"))
            .child(
                div()
                    .text_size(px(13.))
                    .text_color(c(TEXT_DIM))
                    .child("This recording has no camera. Pick a camera in the record bar before recording."),
            )
            .into_any_element();
    }
    let cam = ed.project.style.camera.clone();
    let shape_idx = match cam.shape {
        CameraShape::Circle => 0,
        CameraShape::RoundedRect => 1,
        CameraShape::Square => 2,
    };
    let corner_idx = match cam.corner {
        Corner::TopLeft => 0,
        Corner::TopRight => 1,
        Corner::BottomLeft => 2,
        Corner::BottomRight => 3,
    };
    div()
        .flex()
        .flex_col()
        .gap(px(14.))
        .child(toggle_line(
            "cam-visible",
            "Show camera",
            cam.visible,
            Editor::handler(cx, |this, v: bool, cx| this.edit("cam-visible", cx, |p| p.style.camera.visible = v)),
        ))
        .child(section_label("Shape"))
        .child(segmented(
            "cam-shape",
            &["Circle", "Rounded", "Square"],
            shape_idx,
            Editor::handler(cx, |this, i: usize, cx| {
                let s = [CameraShape::Circle, CameraShape::RoundedRect, CameraShape::Square][i];
                this.edit("cam-shape", cx, |p| p.style.camera.shape = s)
            }),
            false,
        ))
        .child(section_label("Position"))
        .child(segmented(
            "cam-corner",
            &["Top L", "Top R", "Bottom L", "Bottom R"],
            corner_idx,
            Editor::handler(cx, |this, i: usize, cx| {
                let s = [Corner::TopLeft, Corner::TopRight, Corner::BottomLeft, Corner::BottomRight][i];
                this.edit("cam-corner", cx, |p| p.style.camera.corner = s)
            }),
            false,
        ))
        .child(labeled_slider(
            "cam-size",
            "Size",
            cam.size,
            0.08,
            0.5,
            0.22,
            Editor::handler(cx, |this, v: f32, cx| this.edit("cam-size", cx, |p| p.style.camera.size = v)),
        ))
        .child(labeled_slider(
            "cam-shadow",
            "Shadow",
            cam.shadow,
            0.0,
            1.0,
            0.5,
            Editor::handler(cx, |this, v: f32, cx| this.edit("cam-shadow", cx, |p| p.style.camera.shadow = v)),
        ))
        .child(toggle_line(
            "cam-mirror",
            "Mirror",
            cam.mirror,
            Editor::handler(cx, |this, v: bool, cx| this.edit("cam-mirror", cx, |p| p.style.camera.mirror = v)),
        ))
        .into_any_element()
}

fn audio_panel(ed: &mut Editor, cx: &mut Context<Editor>) -> AnyElement {
    let r = &ed.project.recording;
    let st = &ed.project.style;
    let mut col = div().flex().flex_col().gap(px(16.));
    if !r.has_system_audio && !r.has_mic {
        col = col.child(div().text_size(px(13.)).text_color(c(TEXT_DIM)).child("This recording has no audio."));
    }
    if r.has_system_audio {
        col = col.child(labeled_slider(
            "sys-vol",
            "System audio volume",
            st.system_volume,
            0.0,
            2.0,
            1.0,
            Editor::handler(cx, |this, v: f32, cx| this.edit("sys-vol", cx, |p| p.style.system_volume = v)),
        ));
    }
    if r.has_mic {
        col = col.child(labeled_slider(
            "mic-vol",
            "Microphone volume",
            st.mic_volume,
            0.0,
            2.0,
            1.0,
            Editor::handler(cx, |this, v: f32, cx| this.edit("mic-vol", cx, |p| p.style.mic_volume = v)),
        ));
    }
    col.into_any_element()
}

const SPEEDS: [f64; 7] = [0.5, 0.75, 1.0, 1.5, 2.0, 3.0, 4.0];

fn panel_header(i: Icon, title: &str, cx: &mut Context<Editor>) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .justify_between()
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(icon(i).size(px(17.)).text_color(c(PURPLE_SOFT)))
                .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(title.to_string())),
        )
        .child(
            div()
                .id("panel-done")
                .px(px(12.))
                .py(px(5.))
                .rounded(px(7.))
                .bg(c(CONTROL_BG))
                .hover(|s| s.bg(c(CONTROL_HOVER)))
                .cursor_pointer()
                .text_size(px(12.5))
                .child("Done")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.selected_zoom = None;
                    this.selected_clip = None;
                    cx.notify();
                })),
        )
}

fn clip_panel(ed: &mut Editor, cx: &mut Context<Editor>) -> AnyElement {
    let Some(id) = ed.selected_clip else { return div().into_any_element() };
    let tl = &ed.project.timeline;
    let Some(clip) = tl.clips.iter().find(|c| c.id == id).copied() else { return div().into_any_element() };
    let can_delete = tl.clips.len() > 1;
    let speed_idx = SPEEDS.iter().position(|s| (s - clip.speed).abs() < 1e-3).unwrap_or(usize::MAX);
    let labels: Vec<String> = SPEEDS.iter().map(|s| format!("{s}x")).collect();
    let label_refs: Vec<&str> = labels.iter().map(String::as_str).collect();
    div()
        .flex()
        .flex_col()
        .gap(px(16.))
        .child(panel_header(Icon::Scissors, "Clip", cx))
        .child(
            div()
                .text_size(px(12.5))
                .text_color(c(TEXT_DIM))
                .child(format!(
                    "Source {} – {} · plays for {}",
                    super::fmt_time(clip.start),
                    super::fmt_time(clip.end),
                    super::fmt_time(clip.output_len())
                )),
        )
        .child(section_label("Speed"))
        .child(segmented(
            "clip-speed",
            &label_refs,
            speed_idx,
            Editor::handler(cx, move |this, i: usize, cx| this.set_clip_speed(id, SPEEDS[i], cx)),
            false,
        ))
        .child(
            div()
                .text_size(px(12.))
                .text_color(c(TEXT_DIM))
                .child("Drag the clip's edges on the timeline to trim it. Press S to split at the playhead."),
        )
        .child(divider())
        .child(
            div()
                .id("clip-delete")
                .flex()
                .items_center()
                .justify_center()
                .gap(px(8.))
                .h(px(34.))
                .rounded(px(9.))
                .when(can_delete, |d| {
                    d.bg(ca(RECORD_RED, 0.14)).hover(|s| s.bg(ca(RECORD_RED, 0.24))).cursor_pointer()
                })
                .when(!can_delete, |d| d.bg(white(0.04)))
                .text_color(if can_delete { c(0xff8a80) } else { c(TEXT_FAINT) })
                .child(icon(Icon::Trash).size(px(15.)).text_color(if can_delete { c(0xff8a80) } else { c(TEXT_FAINT) }))
                .child(div().text_size(px(13.)).child(if can_delete { "Delete clip" } else { "Split first to remove a part" }))
                .on_click(cx.listener(|this, _, _, cx| this.delete_selected(cx))),
        )
        .into_any_element()
}

fn zoom_panel(ed: &mut Editor, cx: &mut Context<Editor>) -> AnyElement {
    let Some(id) = ed.selected_zoom else { return div().into_any_element() };
    let Some(z) = ed.project.timeline.zooms.iter().find(|z| z.id == id).copied() else {
        return div().into_any_element();
    };
    let manual = matches!(z.target, ZoomTarget::Manual { .. });
    let (mx, my) = match z.target {
        ZoomTarget::Manual { x, y } => (x, y),
        ZoomTarget::Auto => (0.5, 0.5),
    };
    let rec = &ed.project.recording;
    let aspect = rec.width.max(1) as f32 / rec.height.max(1) as f32;
    let dot_bounds = ed.manual_dot_bounds.clone();
    let dot_bounds2 = ed.manual_dot_bounds.clone();

    let picker = div()
        .id("zoom-target-pick")
        .relative()
        .w_full()
        .h(px(300. / aspect))
        .rounded(px(8.))
        .bg(linear_gradient(160., linear_color_stop(c(0x2a2a33), 0.0), linear_color_stop(c(0x15151a), 1.0)))
        .border_1()
        .border_color(white(0.1))
        .cursor_crosshair()
        .child(
            canvas(move |b, _, _| dot_bounds.set(b), |_, _, _, _| ())
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
        )
        .child(
            div()
                .absolute()
                .left(relative(mx as f32))
                .top(relative(my as f32))
                .ml(px(-9.))
                .mt(px(-9.))
                .size(px(18.))
                .rounded_full()
                .bg(c(PURPLE))
                .border_2()
                .border_color(white(1.0)),
        )
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                let b = dot_bounds2.get();
                if b.size.width <= px(1.) {
                    return;
                }
                let x = f64::from((ev.position.x - b.origin.x) / b.size.width).clamp(0.0, 1.0);
                let y = f64::from((ev.position.y - b.origin.y) / b.size.height).clamp(0.0, 1.0);
                this.edit("zoom-target", cx, |p| {
                    if let Some(z) = p.timeline.zooms.iter_mut().find(|z| z.id == id) {
                        z.target = ZoomTarget::Manual { x, y };
                    }
                });
            }),
        );

    div()
        .flex()
        .flex_col()
        .gap(px(16.))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(icon(Icon::ZoomIn).size(px(17.)).text_color(c(PURPLE_SOFT)))
                        .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child("Zoom")),
                )
                .child(
                    div()
                        .id("zoom-done")
                        .px(px(12.))
                        .py(px(5.))
                        .rounded(px(7.))
                        .bg(c(CONTROL_BG))
                        .hover(|s| s.bg(c(CONTROL_HOVER)))
                        .cursor_pointer()
                        .text_size(px(12.5))
                        .child("Done")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.selected_zoom = None;
                            cx.notify();
                        })),
                ),
        )
        .child(labeled_slider(
            "zoom-level",
            &format!("Zoom level · {:.1}x", z.level),
            z.level as f32,
            1.0,
            4.0,
            2.0,
            Editor::handler(cx, move |this, v: f32, cx| {
                this.edit("zoom-level", cx, |p| {
                    if let Some(z) = p.timeline.zooms.iter_mut().find(|z| z.id == id) {
                        z.level = ((v as f64) * 10.0).round() / 10.0;
                    }
                })
            }),
        ))
        .child(section_label("Follow"))
        .child(segmented(
            "zoom-mode",
            &["Auto", "Manual"],
            if manual { 1 } else { 0 },
            Editor::handler(cx, move |this, i: usize, cx| {
                this.edit("zoom-mode", cx, |p| {
                    if let Some(z) = p.timeline.zooms.iter_mut().find(|z| z.id == id) {
                        z.target = if i == 0 { ZoomTarget::Auto } else { ZoomTarget::Manual { x: 0.5, y: 0.5 } };
                    }
                })
            }),
            false,
        ))
        .child(if manual {
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(picker)
                .child(div().text_size(px(12.)).text_color(c(TEXT_DIM)).child("Click to choose where to zoom."))
                .into_any_element()
        } else {
            div()
                .text_size(px(12.))
                .text_color(c(TEXT_DIM))
                .child("The camera follows your cursor while zoomed in.")
                .into_any_element()
        })
        .child(toggle_line(
            "zoom-instant",
            "Instant animation",
            z.instant,
            Editor::handler(cx, move |this, v: bool, cx| {
                this.edit("zoom-instant", cx, |p| {
                    if let Some(z) = p.timeline.zooms.iter_mut().find(|z| z.id == id) {
                        z.instant = v;
                    }
                })
            }),
        ))
        .child(divider())
        .child(
            div()
                .id("zoom-delete")
                .flex()
                .items_center()
                .justify_center()
                .gap(px(8.))
                .h(px(34.))
                .rounded(px(9.))
                .bg(ca(RECORD_RED, 0.14))
                .hover(|s| s.bg(ca(RECORD_RED, 0.24)))
                .cursor_pointer()
                .text_color(c(0xff8a80))
                .child(icon(Icon::Trash).size(px(15.)).text_color(c(0xff8a80)))
                .child(div().text_size(px(13.)).child("Delete zoom"))
                .on_click(cx.listener(|this, _, _, cx| this.delete_selected(cx))),
        )
        .into_any_element()
}

#[allow(dead_code)]
fn _keep(_: Rc<()>, c: CoreRgba) -> gpui::Rgba {
    core_to_gpui(c)
}
