//! Small custom widgets: switch, segmented control, slider, menu rows, icon buttons.

use std::rc::Rc;

use gpui::{
    AnyElement, App, Context, Div, ElementId, FontWeight, IntoElement, ParentElement, Pixels, Render,
    SharedString, Stateful, Styled, Window, div, prelude::*, px,
};

use crate::icons::{Icon, icon};
use crate::theme::*;

pub type Handler<T> = Rc<dyn Fn(T, &mut Window, &mut App)>;

/// iOS-style switch.
pub fn switch(id: impl Into<ElementId>, on: bool, on_change: Handler<bool>) -> Stateful<Div> {
    div()
        .id(id.into())
        .flex_none()
        .w(px(46.))
        .h(px(28.))
        .rounded(px(14.))
        .p(px(3.))
        .bg(if on { c(ACCENT_BLUE) } else { white(0.16) })
        .cursor_pointer()
        .flex()
        .when(on, |d| d.justify_end())
        .child(div().size(px(22.)).rounded_full().bg(c(0xffffff)).shadow_sm())
        .on_click(move |_, w, cx| on_change(!on, w, cx))
}

/// Segmented control. `items` are labels; `selected` the active index.
pub fn segmented(
    id: impl Into<SharedString>,
    items: &[&str],
    selected: usize,
    on_select: Handler<usize>,
    accent: bool,
) -> Div {
    let id: SharedString = id.into();
    let mut row = div().flex().flex_row().p(px(2.)).gap(px(2.)).rounded(px(9.)).bg(white(0.07));
    for (i, label) in items.iter().enumerate() {
        let active = i == selected;
        let cb = on_select.clone();
        row = row.child(
            div()
                .id(ElementId::Name(format!("{id}-{i}").into()))
                .flex_1()
                .px(px(8.))
                .py(px(5.))
                .rounded(px(7.))
                .text_size(px(13.))
                .flex()
                .justify_center()
                .cursor_pointer()
                .text_color(if active { white(1.0) } else { white(0.75) })
                .when(active, |d| if accent { d.bg(c(ACCENT_BLUE)) } else { d.bg(white(0.14)) })
                .when(!active, |d| d.hover(|s| s.bg(white(0.06))))
                .child(label.to_string())
                .on_click(move |_, w, cx| cb(i, w, cx)),
        );
    }
    row
}

/// Marker type for slider drags.
#[derive(Clone)]
pub struct SliderDrag {
    pub id: SharedString,
}

pub struct EmptyView;
impl Render for EmptyView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// Horizontal slider with a value in 0..1.
pub fn slider(id: impl Into<SharedString>, value: f32, on_change: Handler<f32>) -> Stateful<Div> {
    let id: SharedString = id.into();
    let v = value.clamp(0.0, 1.0);
    let drag = SliderDrag { id: id.clone() };
    let cb_down = on_change.clone();
    let cb_move = on_change;
    let id_move = id.clone();
    let track = Rc::new(std::cell::Cell::new(gpui::Bounds::<Pixels>::default()));
    let track_set = track.clone();
    div()
        .id(ElementId::Name(format!("slider-{id}").into()))
        .relative()
        .h(px(22.))
        .w_full()
        .flex()
        .items_center()
        .cursor_pointer()
        .child(
            div()
                .relative()
                .w_full()
                .h(px(4.))
                .rounded(px(2.))
                .bg(white(0.12))
                .child(div().absolute().left_0().top_0().h_full().rounded(px(2.)).bg(c(PURPLE)).w(gpui::relative(v))),
        )
        .child(
            div()
                .absolute()
                .top(px(2.))
                .left(gpui::relative(v))
                .ml(px(-9.))
                .size(px(18.))
                .rounded_full()
                .bg(c(PURPLE_SOFT))
                .border_2()
                .border_color(c(PURPLE)),
        )
        .child(gpui::canvas(move |b, _, _| track_set.set(b), |_, _, _, _| ()).absolute().top_0().left_0().size_full())
        .on_mouse_down(gpui::MouseButton::Left, move |ev, w, cx| {
            let b = track.get();
            if b.size.width > px(1.) {
                cb_down(((ev.position.x - b.origin.x) / b.size.width).clamp(0.0, 1.0), w, cx);
            }
        })
        .on_drag(drag, |_, _, _, cx| cx.new(|_| EmptyView))
        .on_drag_move::<SliderDrag>(move |ev, w, cx| {
            if ev.drag(cx).id != id_move {
                return;
            }
            let b = ev.bounds;
            let x = (ev.event.position.x - b.origin.x) / b.size.width;
            cb_move(x.clamp(0.0, 1.0), w, cx);
        })
}

/// A slider with label, reset and value; maps 0..1 slider to [min,max].
pub fn labeled_slider(
    id: &str,
    label: &str,
    value: f32,
    min: f32,
    max: f32,
    default: f32,
    on_change: Handler<f32>,
) -> Div {
    let norm = ((value - min) / (max - min)).clamp(0.0, 1.0);
    let cb = on_change.clone();
    let cb_reset = on_change;
    div()
        .flex()
        .flex_col()
        .gap(px(10.))
        .child(section_label(label))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(14.))
                .child(div().flex_1().child(slider(SharedString::from(id.to_string()), norm, Rc::new(move |n, w, cx| {
                    cb(min + n * (max - min), w, cx)
                }))))
                .child(
                    div()
                        .id(ElementId::Name(format!("{id}-reset").into()))
                        .text_size(px(12.5))
                        .text_color(if (value - default).abs() > 1e-3 { c(TEXT_DIM) } else { c(TEXT_FAINT) })
                        .cursor_pointer()
                        .hover(|s| s.text_color(c(TEXT)))
                        .child("Reset")
                        .on_click(move |_, w, cx| cb_reset(default, w, cx)),
                ),
        )
}

pub fn section_label(text: &str) -> Div {
    div().text_size(px(13.5)).font_weight(FontWeight::MEDIUM).text_color(c(TEXT)).child(text.to_string())
}

pub fn hint(text: &str) -> Div {
    div().text_size(px(12.)).text_color(c(TEXT_DIM)).child(text.to_string())
}

/// Square icon button used in toolbars.
pub fn icon_button(id: impl Into<ElementId>, i: Icon, size: Pixels, active: bool) -> Stateful<Div> {
    div()
        .id(id.into())
        .flex()
        .items_center()
        .justify_center()
        .size(size + px(14.))
        .rounded(px(8.))
        .cursor_pointer()
        .text_color(if active { white(1.0) } else { white(0.75) })
        .when(active, |d| d.bg(white(0.1)))
        .hover(|s| s.bg(white(0.08)).text_color(white(1.0)))
        .child(icon(i).size(size).text_color(if active { white(1.0) } else { white(0.75) }))
}

/// Choice button (e.g. "Wallpaper", "Gradient") in the inspector.
pub fn chip(id: impl Into<ElementId>, label: impl Into<SharedString>, active: bool) -> Stateful<Div> {
    div()
        .id(id.into())
        .px(px(14.))
        .py(px(8.))
        .rounded(px(9.))
        .text_size(px(13.5))
        .cursor_pointer()
        .border_1()
        .border_color(if active { white(0.22) } else { black(0.0) })
        .bg(if active { white(0.07) } else { black(0.0) })
        .text_color(if active { c(TEXT) } else { c(TEXT_DIM) })
        .hover(|s| s.text_color(c(TEXT)))
        .child(label.into())
}

pub fn divider() -> Div {
    div().h(px(1.)).w_full().bg(white(0.08))
}

pub fn vdivider(h: Pixels) -> Div {
    div().w(px(1.)).h(h).bg(white(0.12))
}

pub fn any(e: impl IntoElement) -> AnyElement {
    e.into_any_element()
}

struct Tip(SharedString);
impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(9.))
            .py(px(5.))
            .rounded(px(7.))
            .bg(c(0x2c2c32))
            .border_1()
            .border_color(white(0.12))
            .text_size(px(12.))
            .text_color(c(TEXT))
            .child(self.0.clone())
    }
}

/// For `.tooltip(tip("…"))`.
pub fn tip(text: &'static str) -> impl Fn(&mut Window, &mut App) -> gpui::AnyView + 'static {
    move |_, cx| cx.new(|_| Tip(text.into())).into()
}
