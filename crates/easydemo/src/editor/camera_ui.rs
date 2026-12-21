//! Everything about the camera in the editor: dragging it in the preview, and its panels.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use easydemo_core::layout::{FloatingCamera, OutputLayout, RectF, camera_uv, caption_position, floating_camera};
use easydemo_core::style::{CameraAspect, CameraLayout, CameraStyle, LOOKS, SceneKind, ScreenMotion, SplitRatio};
use easydemo_engine::vision::FaceTrack;
use gpui::{
    AnyElement, BorderStyle, Bounds, Context, CursorStyle, FontWeight, InteractiveElement, IntoElement, MouseButton,
    MouseDownEvent, MouseMoveEvent, ParentElement, Pixels, Point, RenderImage, StatefulInteractiveElement, Styled,
    canvas, div, fill, img, linear_color_stop, linear_gradient, outline, point, prelude::*, px, relative, size,
};

use super::inspector::{grid, panel_header, toggle_line};
use super::{Editor, Tab};
use crate::icons::{Icon, icon};
use crate::theme::*;
use crate::widgets::{chip, divider, hint, labeled_slider, section_label};

/// Size of the corner handles, in points.
const HANDLE: f32 = 12.0;
/// How close the camera must be to snap, in points.
const SNAP: f32 = 9.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CamDrag {
    /// Pointer offset from the picture's top-left corner, in output pixels.
    Move { grab: (f32, f32) },
    /// The opposite corner stays in place.
    Resize { anchor: (f32, f32), left: bool, top: bool },
    /// Dragging the camera of the split layout to the other side.
    Split,
    /// Pointer offset from the caption's top-left corner, in output pixels.
    Caption { grab: (f32, f32) },
    CropMove { what: Crop, grab: (f32, f32) },
    CropEdge { what: Crop, x: Option<bool>, y: Option<bool> },
}

/// Which picture a crop box belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Crop {
    Camera,
    Screen,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CamHit {
    Body,
    Corner { left: bool, top: bool },
    Caption,
}

#[derive(Default)]
pub struct CameraUi {
    pub drag: Option<CamDrag>,
    pub hover: Option<CamHit>,
    /// Snap lines (x, y) in output pixels.
    guides: (Option<f32>, Option<f32>),
    pub preview: Rc<Cell<Bounds<Pixels>>>,
    crop_box: [Rc<Cell<Bounds<Pixels>>>; 2],
    /// The screen crop sheet is open.
    pub screen_crop: bool,
    screen: Option<Arc<RenderImage>>,
    screen_key: Option<i64>,
    pub crop_open: bool,
    looks: Vec<Arc<RenderImage>>,
    full: Option<Arc<RenderImage>>,
    images_key: Option<(i64, [u32; 4], bool, bool)>,
    /// Replaced images, to be freed by the window.
    pub stale: Vec<Arc<RenderImage>>,
    faces_loading: bool,
    faces_empty: bool,
}

/// Maps between the preview in the window and output pixels.
#[derive(Clone, Copy)]
struct Map {
    origin: Point<Pixels>,
    /// Points per output pixel.
    scale: f32,
}

impl Map {
    fn new(b: Bounds<Pixels>, l: &OutputLayout) -> Option<Self> {
        let (bw, bh) = (f32::from(b.size.width), f32::from(b.size.height));
        if bw < 2.0 || bh < 2.0 {
            return None;
        }
        let scale = (bw / l.width as f32).min(bh / l.height as f32);
        let origin = point(
            b.origin.x + px((bw - l.width as f32 * scale) / 2.0),
            b.origin.y + px((bh - l.height as f32 * scale) / 2.0),
        );
        Some(Self { origin, scale })
    }
    fn to_output(self, p: Point<Pixels>) -> (f32, f32) {
        (f32::from(p.x - self.origin.x) / self.scale, f32::from(p.y - self.origin.y) / self.scale)
    }
    fn rect(self, r: RectF) -> Bounds<Pixels> {
        Bounds {
            origin: point(self.origin.x + px(r.0 * self.scale), self.origin.y + px(r.1 * self.scale)),
            size: size(px(r.2 * self.scale), px(r.3 * self.scale)),
        }
    }
}

impl Editor {
    pub fn output_layout(&self) -> Option<OutputLayout> {
        Some(self.composer.as_ref()?.layout(self.quality.height()))
    }

    fn preview_map(&self) -> Option<(Map, OutputLayout)> {
        let l = self.output_layout()?;
        Some((Map::new(self.camera_ui.preview.get(), &l)?, l))
    }

    /// Scene under the playhead.
    fn scene(&self) -> SceneKind {
        self.composer.as_ref().map_or(SceneKind::Screen, |c| c.scene_at(self.source_time()).to)
    }

    /// Where the floating camera is right now, for the given style.
    fn floating(&self, cam: &CameraStyle, l: &OutputLayout) -> Option<FloatingCamera> {
        let comp = self.composer.as_ref()?;
        let (cw, ch) = comp.camera_size()?;
        let aspect = (cam.crop[2] - cam.crop[0]) * cw as f32 / ((cam.crop[3] - cam.crop[1]) * ch as f32).max(1.0);
        Some(floating_camera(cam, self.scene() == SceneKind::Cutout, l.width as f32, l.height as f32, aspect, comp.zoom_at(self.source_time()) as f32))
    }

    fn split_camera(&self, l: &OutputLayout) -> Option<RectF> {
        l.place(&self.project.style, self.scene()).split_camera
    }

    fn camera_rect(&self, l: &OutputLayout) -> Option<RectF> {
        match self.scene() {
            SceneKind::Overlay | SceneKind::Cutout => Some(self.floating(&self.project.style.camera, l)?.rect),
            SceneKind::Split => self.split_camera(l),
            SceneKind::Camera | SceneKind::Screen => None,
        }
    }

    fn caption_rect(&self) -> Option<RectF> {
        self.composer.as_ref()?.caption_rect()
    }

    fn camera_hit(&self, p: Point<Pixels>) -> Option<CamHit> {
        let (map, l) = self.preview_map()?;
        let (x, y) = map.to_output(p);
        // Captions lie above the camera.
        if self.caption_rect().is_some_and(|r| x >= r.0 && y >= r.1 && x <= r.0 + r.2 && y <= r.1 + r.3) {
            return Some(CamHit::Caption);
        }
        let r = self.camera_rect(&l)?;
        let reach = HANDLE / map.scale;
        let frame = x > -reach && y > -reach && x < l.width as f32 + reach && y < l.height as f32 + reach;
        if !frame {
            return None;
        }
        if self.split_camera(&l).is_none() {
            for left in [true, false] {
                for top in [true, false] {
                    let cx = if left { r.0 } else { r.0 + r.2 };
                    let cy = if top { r.1 } else { r.1 + r.3 };
                    if (x - cx).abs() < reach && (y - cy).abs() < reach {
                        return Some(CamHit::Corner { left, top });
                    }
                }
            }
        }
        (x >= r.0 && y >= r.1 && x <= r.0 + r.2 && y <= r.1 + r.3).then_some(CamHit::Body)
    }

    fn preview_mouse_down(&mut self, ev: &MouseDownEvent, cx: &mut Context<Self>) {
        let Some(hit) = self.camera_hit(ev.position) else { return };
        let Some((map, l)) = self.preview_map() else { return };
        let caption = hit == CamHit::Caption;
        let Some(r) = (if caption { self.caption_rect() } else { self.camera_rect(&l) }) else { return };
        let (x, y) = map.to_output(ev.position);
        self.pause();
        self.last_edit = None;
        self.camera_ui.drag = Some(match hit {
            CamHit::Caption => CamDrag::Caption { grab: (x - r.0, y - r.1) },
            _ if self.split_camera(&l).is_some() => CamDrag::Split,
            CamHit::Body => CamDrag::Move { grab: (x - r.0, y - r.1) },
            CamHit::Corner { left, top } => CamDrag::Resize {
                anchor: (if left { r.0 + r.2 } else { r.0 }, if top { r.1 + r.3 } else { r.1 }),
                left,
                top,
            },
        });
        self.tab = if caption { Tab::Captions } else { Tab::Layout };
        self.clear_selection();
        cx.stop_propagation();
        cx.notify();
    }

    fn preview_hover(&mut self, ev: &MouseMoveEvent, cx: &mut Context<Self>) {
        if self.camera_ui.drag.is_some() {
            return;
        }
        let hit = self.camera_hit(ev.position);
        if hit != self.camera_ui.hover {
            self.camera_ui.hover = hit;
            cx.notify();
        }
    }

    /// Continue a camera drag. Returns false when there is none.
    pub fn camera_drag_move(&mut self, ev: &MouseMoveEvent, cx: &mut Context<Self>) -> bool {
        let Some(drag) = self.camera_ui.drag else { return false };
        if !ev.dragging() {
            self.end_camera_drag(cx);
            return true;
        }
        match drag {
            CamDrag::CropMove { .. } | CamDrag::CropEdge { .. } => self.crop_drag(drag, ev.position, cx),
            CamDrag::Move { grab } => {
                let Some((map, l)) = self.preview_map() else { return true };
                let cam = self.project.style.camera.clone();
                let Some(f) = self.floating(&cam, &l) else { return true };
                let (px_, py_) = map.to_output(ev.position);
                let (x, y) = (px_ - grab.0, py_ - grab.1);
                // Hold ⌘ or Ctrl to place it without snapping.
                let (sx, sy) = if ev.modifiers.secondary(cx) { (x, y) } else { f.snap(x, y, SNAP / map.scale) };
                let line = |snapped: f32, raw: f32, len: f32, c: f32| {
                    if snapped == raw {
                        None
                    } else if (snapped + c / 2.0 - len / 2.0).abs() < 1.0 {
                        Some(len / 2.0)
                    } else if snapped + c / 2.0 < len / 2.0 {
                        Some(snapped.max(0.0))
                    } else {
                        Some((snapped + c).min(len))
                    }
                };
                self.camera_ui.guides =
                    (line(sx, x, l.width as f32, f.rect.2), line(sy, y, l.height as f32, f.rect.3));
                self.edit("cam-move", cx, |p| f.move_to(&mut p.style.camera, sx, sy));
            }
            CamDrag::Resize { anchor, left, top } => {
                let Some((map, l)) = self.preview_map() else { return true };
                let mut cam = self.project.style.camera.clone();
                let Some(f) = self.floating(&cam, &l) else { return true };
                let (x, y) = map.to_output(ev.position);
                let w = if left { anchor.0 - x } else { x - anchor.0 };
                let h = if top { anchor.1 - y } else { y - anchor.1 };
                let want = ((w + h * f.rect.2 / f.rect.3) / 2.0).max(8.0);
                f.resize(&mut cam, want / f.rect.2);
                if let Some(g) = self.floating(&cam, &l) {
                    let (_, _, gw, gh) = g.rect;
                    let nx = if left { anchor.0 - gw } else { anchor.0 };
                    let ny = if top { anchor.1 - gh } else { anchor.1 };
                    g.move_to(&mut cam, nx, ny);
                }
                self.edit("cam-resize", cx, |p| p.style.camera = cam);
            }
            CamDrag::Caption { grab } => {
                let (Some((map, l)), Some(r)) = (self.preview_map(), self.caption_rect()) else { return true };
                let (w, h) = (l.width as f32, l.height as f32);
                let (px_, py_) = map.to_output(ev.position);
                let (x, y) = (px_ - grab.0, py_ - grab.1);
                let (mut cx_, cy) = caption_position(w, h, (r.2, r.3), x, y);
                // Snap to the middle; hold ⌘ or Ctrl to place it freely.
                let snap = !ev.modifiers.secondary(cx) && (cx_ - 0.5).abs() * w * map.scale < SNAP;
                if snap {
                    cx_ = 0.5;
                }
                self.camera_ui.guides = (snap.then_some(w / 2.0), None);
                self.edit("caption-move", cx, |p| (p.style.captions.x, p.style.captions.y) = (cx_, cy));
            }
            CamDrag::Split => {
                let Some((map, l)) = self.preview_map() else { return true };
                let place = l.place(&self.project.style, SceneKind::Split);
                let Some(r) = place.split_camera else { return true };
                let (x, y) = map.to_output(ev.position);
                let s = place.screen;
                let side_by_side = r.0 >= s.0 + s.2 - 1.0 || r.0 + r.2 <= s.0 + 1.0;
                let flip = if side_by_side { x < l.width as f32 / 2.0 } else { y < l.height as f32 / 2.0 };
                if flip != self.project.style.camera.flip {
                    self.edit("cam-flip", cx, |p| p.style.camera.flip = flip);
                }
            }
        }
        true
    }

    pub fn end_camera_drag(&mut self, cx: &mut Context<Self>) {
        if self.camera_ui.drag.take().is_some() {
            self.camera_ui.guides = (None, None);
            self.last_edit = None;
            cx.notify();
        }
    }

    /// The preview picture with the camera handles on top.
    pub fn camera_overlay(&mut self, content: AnyElement, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let bounds = self.camera_ui.preview.clone();
        let layout = self.output_layout();
        let on_caption = matches!((self.camera_ui.drag, self.camera_ui.hover), (Some(CamDrag::Caption { .. }), _) | (None, Some(CamHit::Caption)));
        let rect = if on_caption { self.caption_rect() } else { layout.as_ref().and_then(|l| self.camera_rect(l)) };
        let active = self.camera_ui.hover.is_some() || matches!(self.camera_ui.drag, Some(CamDrag::Move { .. } | CamDrag::Resize { .. } | CamDrag::Split | CamDrag::Caption { .. }));
        let floating = !on_caption && self.scene() != SceneKind::Split;
        let guides = self.camera_ui.guides;
        let cursor = match (self.camera_ui.drag, self.camera_ui.hover) {
            (Some(CamDrag::Move { .. } | CamDrag::Split | CamDrag::Caption { .. }), _) => CursorStyle::ClosedHand,
            (Some(CamDrag::Resize { left, top, .. }), _) | (None, Some(CamHit::Corner { left, top })) => {
                if left == top { CursorStyle::ResizeUpLeftDownRight } else { CursorStyle::ResizeUpRightDownLeft }
            }
            (None, Some(CamHit::Body | CamHit::Caption)) => CursorStyle::OpenHand,
            _ => CursorStyle::Arrow,
        };
        let me = cx.entity().downgrade();
        div()
            .id("preview")
            .relative()
            .size_full()
            .cursor(cursor)
            .child(content)
            .child(
                canvas(
                    move |b, _, cx| {
                        if bounds.get() != b {
                            bounds.set(b);
                            // The handles use these bounds, so draw again once they are known.
                            let me = me.clone();
                            cx.defer(move |cx| {
                                let _ = me.update(cx, |_, cx| cx.notify());
                            });
                        }
                    },
                    move |b, _, window, _| {
                        let Some(l) = layout else { return };
                        let Some(map) = Map::new(b, &l) else { return };
                        let line = c(ACCENT_SOFT);
                        if let Some(x) = guides.0 {
                            let mut r = map.rect((x, 0.0, 0.0, l.height as f32));
                            r.origin.x -= px(0.5);
                            r.size.width = px(1.);
                            window.paint_quad(fill(r, line));
                        }
                        if let Some(y) = guides.1 {
                            let mut r = map.rect((0.0, y, l.width as f32, 0.0));
                            r.origin.y -= px(0.5);
                            r.size.height = px(1.);
                            window.paint_quad(fill(r, line));
                        }
                        let Some(r) = rect.filter(|_| active) else { return };
                        // Show only the part inside the frame.
                        let frame = map.rect((0.0, 0.0, l.width as f32, l.height as f32));
                        let r = map.rect(r).intersect(&frame);
                        let mut q = outline(r, line, BorderStyle::Solid);
                        q.border_widths = px(1.5).into();
                        window.paint_quad(q);
                        if floating {
                            let h = px(HANDLE * 0.75);
                            for corner in [r.origin, r.top_right(), r.bottom_left(), r.bottom_right()] {
                                let b = Bounds { origin: point(corner.x - h / 2.0, corner.y - h / 2.0), size: size(h, h) };
                                let mut q = fill(b, white(1.0));
                                q.corner_radii = (h / 2.0).into();
                                q.border_widths = px(1.5).into();
                                q.border_color = line.into();
                                window.paint_quad(q);
                            }
                        }
                    },
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
            .on_mouse_down(MouseButton::Left, cx.listener(|this, ev: &MouseDownEvent, _, cx| this.preview_mouse_down(ev, cx)))
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| this.preview_hover(ev, cx)))
            .on_hover(cx.listener(|this, over: &bool, _, cx| {
                if !over && this.camera_ui.drag.is_none() && this.camera_ui.hover.take().is_some() {
                    cx.notify();
                }
            }))
    }

    /// Analyze the camera video in the background when face tracking needs it.
    pub fn load_faces(&mut self, cx: &mut Context<Self>) {
        if self.camera_ui.faces_loading || !self.composer.as_ref().is_some_and(|c| c.needs_faces()) {
            return;
        }
        self.camera_ui.faces_loading = true;
        let path = easydemo_core::project::ProjectPaths::new(&self.dir).camera();
        let work = cx.background_executor().spawn(async move { FaceTrack::load_or_analyze(&path) });
        cx.spawn(async move |this, cx| {
            let track = work.await;
            let _ = this.update(cx, |this, cx| {
                this.camera_ui.faces_loading = false;
                let track = track.unwrap_or_else(|e| {
                    log::warn!("face tracking: {e:#}");
                    FaceTrack::default()
                });
                this.camera_ui.faces_empty = track.is_empty();
                if let Some(c) = this.composer.as_mut() {
                    c.set_faces(track);
                }
                this.frame_dirty = true;
                cx.notify();
            });
        })
        .detach();
    }

    /// Camera pictures for the look buttons and the crop box, from the frame under the playhead.
    fn ensure_camera_images(&mut self) {
        if self.is_playing() || self.drag.is_some() || (self.camera_ui.drag.is_some() && !self.camera_ui.looks.is_empty()) {
            return;
        }
        let cam = self.project.style.camera.clone();
        let s = self.source_time();
        let key = ((s * 30.0) as i64, cam.crop.map(f32::to_bits), cam.mirror, self.camera_ui.crop_open);
        if self.camera_ui.images_key == Some(key) {
            return;
        }
        let Some(comp) = self.composer.as_mut() else { return };
        let Some((cw, ch)) = comp.camera_size() else { return };
        self.camera_ui.images_key = Some(key);
        let looks: Vec<Option<usize>> = std::iter::once(None).chain((0..LOOKS.len()).map(Some)).collect();
        let uv = camera_uv(cam.crop, cw as f32, ch as f32, 4.0 / 3.0, None);
        let small = comp.camera_thumbs(s, &looks, uv, 144, 108);
        let full = self.camera_ui.crop_open.then(|| {
            comp.camera_thumbs(s, &[None], [0.0, 0.0, 1.0, 1.0], 640, (640 * ch / cw.max(1)).max(2))
        });
        match small {
            Ok(v) => {
                let new = v.into_iter().map(to_render_image).collect();
                self.camera_ui.stale.extend(std::mem::replace(&mut self.camera_ui.looks, new));
            }
            Err(e) => log::warn!("camera pictures: {e:#}"),
        }
        let full = full.and_then(|r| r.ok()).and_then(|mut v| v.pop()).map(to_render_image);
        self.camera_ui.stale.extend(std::mem::replace(&mut self.camera_ui.full, full));
    }

    fn crop_rect(&self, what: Crop) -> [f32; 4] {
        match what {
            Crop::Camera => self.project.style.camera.crop,
            Crop::Screen => self.project.style.screen_crop,
        }
    }

    /// Position in the crop box, in picture coordinates (not clamped).
    fn crop_pos(&self, what: Crop, p: Point<Pixels>) -> Option<(f32, f32)> {
        let b = self.camera_ui.crop_box[what as usize].get();
        if b.size.width < px(2.) {
            return None;
        }
        let x = (p.x - b.origin.x) / b.size.width;
        let y = (p.y - b.origin.y) / b.size.height;
        Some((if what == Crop::Camera && self.project.style.camera.mirror { 1.0 - x } else { x }, y))
    }

    fn crop_down(&mut self, what: Crop, p: Point<Pixels>, cx: &mut Context<Self>) {
        let Some((x, y)) = self.crop_pos(what, p) else { return };
        let r = self.crop_rect(what);
        let b = self.camera_ui.crop_box[what as usize].get();
        // Edges can be grabbed within 12 points.
        let (nx, ny) = (12.0 / f32::from(b.size.width), 12.0 / f32::from(b.size.height));
        let edge = |v: f32, lo: f32, hi: f32, near: f32| {
            let (a, b) = ((v - lo).abs(), (v - hi).abs());
            (a.min(b) < near).then_some(b < a)
        };
        let inside = x > r[0] - nx && x < r[2] + nx && y > r[1] - ny && y < r[3] + ny;
        self.pause();
        self.last_edit = None;
        self.camera_ui.drag = match (edge(x, r[0], r[2], nx), edge(y, r[1], r[3], ny)) {
            _ if !inside => None,
            (None, None) => Some(CamDrag::CropMove { what, grab: (x - r[0], y - r[1]) }),
            (ex, ey) => Some(CamDrag::CropEdge { what, x: ex, y: ey }),
        };
        cx.stop_propagation();
        cx.notify();
    }

    fn crop_drag(&mut self, drag: CamDrag, p: Point<Pixels>, cx: &mut Context<Self>) {
        const MIN: f32 = 0.1;
        let what = match drag {
            CamDrag::CropMove { what, .. } | CamDrag::CropEdge { what, .. } => what,
            _ => return,
        };
        let Some((x, y)) = self.crop_pos(what, p) else { return };
        self.edit("crop", cx, |p| {
            let r = match what {
                Crop::Camera => &mut p.style.camera.crop,
                Crop::Screen => &mut p.style.screen_crop,
            };
            match drag {
                CamDrag::CropMove { grab, .. } => {
                    let (w, h) = (r[2] - r[0], r[3] - r[1]);
                    let l = (x - grab.0).clamp(0.0, 1.0 - w);
                    let t = (y - grab.1).clamp(0.0, 1.0 - h);
                    *r = [l, t, l + w, t + h];
                }
                CamDrag::CropEdge { x: ex, y: ey, .. } => {
                    match ex {
                        Some(true) => r[2] = x.clamp(r[0] + MIN, 1.0),
                        Some(false) => r[0] = x.clamp(0.0, r[2] - MIN),
                        None => {}
                    }
                    match ey {
                        Some(true) => r[3] = y.clamp(r[1] + MIN, 1.0),
                        Some(false) => r[1] = y.clamp(0.0, r[3] - MIN),
                        None => {}
                    }
                }
                _ => {}
            }
        });
    }

    /// The whole recorded picture under the playhead, for the crop sheet.
    fn ensure_screen_image(&mut self, w: u32, h: u32) {
        let s = self.source_time();
        let key = (s * 30.0) as i64;
        if self.camera_ui.screen_key == Some(key) {
            return;
        }
        let Some(comp) = self.composer.as_mut() else { return };
        self.camera_ui.screen_key = Some(key);
        match comp.screen_thumb(s, w, h) {
            Ok(im) => {
                let old = self.camera_ui.screen.replace(to_render_image(im));
                self.camera_ui.stale.extend(old);
            }
            Err(e) => log::warn!("screen picture: {e:#}"),
        }
    }
}

fn to_render_image(mut im: image::RgbaImage) -> Arc<RenderImage> {
    // GPUI wants BGRA.
    for p in im.pixels_mut() {
        p.0.swap(0, 2);
    }
    Arc::new(RenderImage::new(vec![image::Frame::new(im)]))
}

fn no_camera() -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(section_label("Camera"))
        .child(hint("This recording has no camera. Pick a camera in the record bar before recording."))
        .into_any_element()
}

/// Small drawing of a layout.
fn layout_card(l: CameraLayout, active: bool) -> gpui::Stateful<gpui::Div> {
    let wall = || linear_gradient(135., linear_color_stop(c(0x1a64d6), 0.0), linear_color_stop(c(0x0b1f4d), 1.0));
    let screen = |d: gpui::Div| d.absolute().bg(white(0.92)).rounded(px(5.));
    let person = |color: gpui::Rgba| {
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(1.5))
            .child(div().size(px(9.)).rounded_full().bg(color))
            .child(div().w(px(18.)).h(px(8.)).rounded_t(px(8.)).bg(color))
    };
    let art = div().relative().h(px(64.)).w_full().rounded(px(9.)).overflow_hidden();
    let art = match l {
        CameraLayout::Overlay => art
            .bg(wall())
            .child(screen(div()).left(relative(0.16)).top(px(9.)).w(relative(0.68)).h(px(44.)))
            .child(
                div()
                    .absolute()
                    .right(px(7.))
                    .bottom(px(6.))
                    .size(px(28.))
                    .rounded(px(9.))
                    .bg(c(0x1c1c22))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(person(white(0.9))),
            ),
        CameraLayout::Split => art
            .bg(c(0x101014))
            .child(div().absolute().left_0().top_0().h_full().w(relative(0.62)).rounded_l(px(9.)).bg(white(0.92)))
            .child(
                div().absolute().right_0().top_0().h_full().w(relative(0.38)).flex().items_center().justify_center().child(person(white(0.9))),
            ),
        CameraLayout::Cutout => art
            .bg(wall())
            .child(screen(div()).left(relative(0.16)).top(px(9.)).w(relative(0.68)).h(px(44.)))
            .child(
                div()
                    .absolute()
                    .right(px(5.))
                    .bottom_0()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(1.))
                    .child(div().size(px(15.)).rounded_full().bg(c(ACCENT)))
                    .child(div().w(px(32.)).h(px(14.)).rounded_t(px(13.)).bg(c(ACCENT))),
            ),
    };
    let label = match l {
        CameraLayout::Overlay => "Overlay",
        CameraLayout::Split => "Split screen",
        CameraLayout::Cutout => "Cutout",
    };
    div()
        .id(label)
        .flex_1()
        .min_w(px(0.))
        .flex()
        .flex_col()
        .gap(px(6.))
        .cursor_pointer()
        .child(
            div()
                .p(px(2.))
                .rounded(px(12.))
                .border_2()
                .border_color(if active { white(0.75) } else { white(0.0) })
                .hover(|s| s.border_color(white(0.4)))
                .child(art),
        )
        .child(div().text_size(px(12.)).text_center().text_color(if active { c(TEXT) } else { c(TEXT_DIM) }).child(label))
}

fn wrap_chips(items: Vec<AnyElement>) -> gpui::Div {
    div().flex().gap(px(4.)).children(items)
}

/// A choice with an icon above its name.
fn icon_card(id: &'static str, i: Icon, label: &'static str, active: bool) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex_1()
        .min_w(px(0.))
        .px(px(6.))
        .py(px(11.))
        .rounded(px(10.))
        .cursor_pointer()
        .border_1()
        .border_color(if active { ca(ACCENT_SOFT, 0.6) } else { white(0.0) })
        .hover(|s| s.border_color(white(0.25)))
        .text_color(if active { c(TEXT) } else { c(TEXT_DIM) })
        .flex()
        .flex_col()
        .items_center()
        .gap(px(6.))
        .bg(if active { white(0.09) } else { white(0.03) })
        .child(icon(i).size(px(18.)).text_color(if active { c(TEXT) } else { c(TEXT_DIM) }))
        .child(div().text_size(px(12.5)).child(label))
}

fn plain_button(id: &'static str, label: &'static str) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .h(px(34.))
        .rounded(px(9.))
        .bg(c(CONTROL_BG))
        .hover(|s| s.bg(c(CONTROL_HOVER)))
        .cursor_pointer()
        .text_size(px(13.))
        .child(label)
}

pub fn layout_panel(ed: &mut Editor, cx: &mut Context<Editor>) -> AnyElement {
    if !ed.project.recording.has_camera {
        return no_camera();
    }
    let cam = ed.project.style.camera.clone();
    let mut col = div().flex().flex_col().gap(px(18.)).child(toggle_line(
        "cam-hide",
        "Hide camera",
        !cam.visible,
        Editor::handler(cx, |this, v: bool, cx| this.edit("cam-hide", cx, |p| p.style.camera.visible = !v)),
    ));
    if !cam.visible {
        return col.into_any_element();
    }
    let cards = [CameraLayout::Overlay, CameraLayout::Split, CameraLayout::Cutout].map(|l| {
        layout_card(l, cam.layout == l)
            .on_click(cx.listener(move |this, _, _, cx| this.edit("cam-layout", cx, |p| p.style.camera.layout = l)))
    });
    col = col.child(divider()).child(section_label("Layout")).child(div().flex().gap(px(6.)).children(cards)).child(divider());
    match cam.layout {
        CameraLayout::Split => {
            let ratios = [(SplitRatio::Auto, "Auto"), (SplitRatio::Half, "½  ½"), (SplitRatio::TwoThirds, "⅔  ⅓")];
            col = col
                .child(section_label("Split ratio"))
                .child(wrap_chips(
                    ratios
                        .into_iter()
                        .map(|(r, label)| {
                            chip(label, label, cam.split == r)
                                .flex_1()
                                .text_center()
                                .on_click(cx.listener(move |this, _, _, cx| this.edit("cam-ratio", cx, |p| p.style.camera.split = r)))
                                .into_any_element()
                        })
                        .collect(),
                ))
                .child(toggle_line(
                    "cam-flip",
                    "Flip",
                    cam.flip,
                    Editor::handler(cx, |this, v: bool, cx| this.edit("cam-flip", cx, |p| p.style.camera.flip = v)),
                ))
                .child(hint("You can also drag the camera to the other side in the preview."))
                .child(section_label("Fill"))
                .child(wrap_chips(
                    [(false, "Full screen"), (true, "Padded")]
                        .into_iter()
                        .map(|(v, label)| {
                            chip(label, label, cam.padded == v)
                                .flex_1()
                                .text_center()
                                .on_click(cx.listener(move |this, _, _, cx| this.edit("cam-fill", cx, |p| p.style.camera.padded = v)))
                                .into_any_element()
                        })
                        .collect(),
                ));
            if cam.padded {
                col = col
                    .child(labeled_slider(
                        "cam-padding",
                        "Padding",
                        ed.project.style.padding,
                        0.0,
                        0.3,
                        0.08,
                        Editor::handler(cx, |this, v: f32, cx| this.edit("padding", cx, |p| p.style.padding = v)),
                    ))
                    .child(roundness_slider(&cam, cx));
            }
        }
        CameraLayout::Overlay => {
            col = col
                .child(section_label("Position"))
                .child(hint(&format!(
                    "Drag the camera anywhere in the preview, or pull a corner to resize it. Hold {} to turn off snapping.",
                    crate::platform::words::COMMAND_KEY
                )))
                .child(section_label("Aspect ratio"))
                .child(wrap_chips(
                    CameraAspect::ALL
                        .into_iter()
                        .map(|a| {
                            chip(a.label(), a.label(), cam.aspect == a)
                                .flex_1()
                                .px(px(4.))
                                .text_center()
                                .on_click(cx.listener(move |this, _, _, cx| this.edit("cam-aspect", cx, |p| p.style.camera.aspect = a)))
                                .into_any_element()
                        })
                        .collect(),
                ))
                .child(labeled_slider(
                    "cam-size",
                    "Size",
                    cam.size,
                    0.08,
                    1.0,
                    0.3,
                    Editor::handler(cx, |this, v: f32, cx| this.edit("cam-size", cx, |p| p.style.camera.size = v)),
                ))
                .child(roundness_slider(&cam, cx))
                .child(zoom_size_slider(&cam, cx))
                .child(labeled_slider(
                    "cam-shadow",
                    "Shadow",
                    cam.shadow,
                    0.0,
                    1.0,
                    0.5,
                    Editor::handler(cx, |this, v: f32, cx| this.edit("cam-shadow", cx, |p| p.style.camera.shadow = v)),
                ));
        }
        CameraLayout::Cutout => {
            col = col
                .child(section_label("Position"))
                .child(hint("Shows only you, without the room. Drag yourself anywhere in the preview, or pull a corner to resize."))
                .child(labeled_slider(
                    "cut-size",
                    "Size",
                    cam.cutout_size,
                    0.08,
                    1.0,
                    0.6,
                    Editor::handler(cx, |this, v: f32, cx| this.edit("cut-size", cx, |p| p.style.camera.cutout_size = v)),
                ))
                .child(zoom_size_slider(&cam, cx))
                .child(labeled_slider(
                    "cut-soft",
                    "Edge softness",
                    cam.edge_softness,
                    0.0,
                    1.0,
                    0.3,
                    Editor::handler(cx, |this, v: f32, cx| this.edit("cut-soft", cx, |p| p.style.camera.edge_softness = v)),
                ));
        }
    }
    if ed.project.recording.has_mic {
        col = col
            .child(divider())
            .child(toggle_line(
                "cam-silence",
                "Hide during silence",
                cam.hide_in_silence,
                Editor::handler(cx, |this, v: bool, cx| this.edit("cam-silence", cx, |p| p.style.camera.hide_in_silence = v)),
            ))
            .child(hint("The camera fades out while nobody is talking."));
    }
    col.into_any_element()
}

fn roundness_slider(cam: &CameraStyle, cx: &mut Context<Editor>) -> gpui::Div {
    labeled_slider(
        "cam-round",
        "Rounded corners",
        cam.roundness,
        0.0,
        1.0,
        0.55,
        Editor::handler(cx, |this, v: f32, cx| this.edit("cam-round", cx, |p| p.style.camera.roundness = v)),
    )
}

fn zoom_size_slider(cam: &CameraStyle, cx: &mut Context<Editor>) -> gpui::Div {
    labeled_slider(
        "cam-zoom-size",
        &format!("Size during zoom · {:.0}%", cam.zoom_size * 100.0),
        cam.zoom_size,
        0.3,
        1.0,
        0.75,
        Editor::handler(cx, |this, v: f32, cx| this.edit("cam-zoom-size", cx, |p| p.style.camera.zoom_size = v)),
    )
}

pub fn camera_panel(ed: &mut Editor, cx: &mut Context<Editor>) -> AnyElement {
    if !ed.project.recording.has_camera {
        return no_camera();
    }
    ed.ensure_camera_images();
    let cam = ed.project.style.camera.clone();
    let looks: Vec<_> = std::iter::once((None, "None"))
        .chain(LOOKS.iter().enumerate().map(|(i, l)| (Some(i), l.name)))
        .enumerate()
        .map(|(n, (look, name))| {
            let active = cam.look == look;
            let picture = ed.camera_ui.looks.get(n).cloned();
            div()
                .id(("look", n))
                .flex_1()
                .min_w(px(0.))
                .flex()
                .flex_col()
                .gap(px(4.))
                .cursor_pointer()
                .child(
                    div()
                        .p(px(2.))
                        .rounded(px(10.))
                        .border_2()
                        .border_color(if active { c(ACCENT_SOFT) } else { white(0.0) })
                        .hover(|s| s.border_color(white(0.4)))
                        .child(match picture {
                            Some(p) => img(p).w_full().h(px(48.)).rounded(px(7.)).object_fit(gpui::ObjectFit::Cover).into_any_element(),
                            None => div().w_full().h(px(48.)).rounded(px(7.)).bg(c(CONTROL_BG)).into_any_element(),
                        }),
                )
                .child(div().text_size(px(11.)).text_center().text_color(if active { c(TEXT) } else { c(TEXT_DIM) }).child(name))
                .on_click(cx.listener(move |this, _, _, cx| this.edit("cam-look", cx, |p| p.style.camera.look = look)))
        })
        .collect();
    div()
        .flex()
        .flex_col()
        .gap(px(18.))
        .child(section_label("Color look"))
        .child(grid(looks, 4))
        .when(cam.look.is_some(), |d| {
            d.child(labeled_slider(
                "cam-look-strength",
                "Look strength",
                cam.look_strength,
                0.0,
                1.0,
                1.0,
                Editor::handler(cx, |this, v: f32, cx| this.edit("cam-look-strength", cx, |p| p.style.camera.look_strength = v)),
            ))
        })
        .child(divider())
        .child(labeled_slider(
            "cam-sharpen",
            "Sharpen",
            cam.sharpen,
            0.0,
            1.0,
            0.0,
            Editor::handler(cx, |this, v: f32, cx| this.edit("cam-sharpen", cx, |p| p.style.camera.sharpen = v)),
        ))
        .child(divider())
        .child(toggle_line(
            "cam-crop",
            "Crop camera",
            ed.camera_ui.crop_open,
            Editor::handler(cx, |this, v: bool, cx| {
                this.camera_ui.crop_open = v;
                cx.notify();
            }),
        ))
        .when(ed.camera_ui.crop_open, |d| d.child(crop_box(ed, cx)))
        .child(divider())
        .child(toggle_line(
            "cam-mirror",
            "Mirror",
            cam.mirror,
            Editor::handler(cx, |this, v: bool, cx| this.edit("cam-mirror", cx, |p| p.style.camera.mirror = v)),
        ))
        .child(toggle_line(
            "cam-face",
            "Face tracking",
            cam.face_tracking,
            Editor::handler(cx, |this, v: bool, cx| {
                this.edit("cam-face", cx, |p| p.style.camera.face_tracking = v);
                this.load_faces(cx);
            }),
        ))
        .child(hint(if !cam.face_tracking {
            "Keeps your face in the middle. This runs only on your Mac."
        } else if ed.camera_ui.faces_loading {
            "Looking for your face in the video…"
        } else if ed.camera_ui.faces_empty {
            "No face was found in this recording."
        } else if cam.layout == CameraLayout::Cutout {
            "Face tracking works with the Overlay and Split screen layouts."
        } else {
            "The camera follows your face. This runs only on your Mac."
        }))
        .into_any_element()
}

/// A picture with a draggable crop frame.
fn crop_picture(
    ed: &Editor,
    what: Crop,
    picture: Option<Arc<RenderImage>>,
    w: f32,
    h: f32,
    cx: &mut Context<Editor>,
) -> impl IntoElement + use<> {
    let bounds = ed.camera_ui.crop_box[what as usize].clone();
    let [mut l, t, mut r, b] = ed.crop_rect(what);
    if what == Crop::Camera && ed.project.style.camera.mirror {
        (l, r) = (1.0 - r, 1.0 - l);
    }
    let shade = |x: f32, y: f32, w: f32, h: f32| {
        div().absolute().left(relative(x)).top(relative(y)).w(relative(w)).h(relative(h)).bg(black(0.6))
    };
    let dot = |x: f32, y: f32| {
        div()
            .absolute()
            .left(relative(x))
            .top(relative(y))
            .ml(px(-6.))
            .mt(px(-6.))
            .size(px(12.))
            .rounded_full()
            .bg(white(1.0))
            .border_2()
            .border_color(c(ACCENT))
    };
    div()
        .id(if what == Crop::Camera { "crop-camera" } else { "crop-screen" })
        .relative()
        .w(px(w))
        .h(px(h))
        .cursor_crosshair()
        .children(picture.map(|p| img(p).absolute().top_0().left_0().size_full()))
        .child(canvas(move |b, _, _| bounds.set(b), |_, _, _, _| ()).absolute().top_0().left_0().size_full())
        .child(shade(0.0, 0.0, 1.0, t))
        .child(shade(0.0, b, 1.0, 1.0 - b))
        .child(shade(0.0, t, l, b - t))
        .child(shade(r, t, 1.0 - r, b - t))
        .child(
            div()
                .absolute()
                .left(relative(l))
                .top(relative(t))
                .w(relative(r - l))
                .h(relative(b - t))
                .border_1()
                .border_color(white(0.9)),
        )
        .child(dot(l, t))
        .child(dot(r, t))
        .child(dot(l, b))
        .child(dot(r, b))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, ev: &MouseDownEvent, _, cx| this.crop_down(what, ev.position, cx)),
        )
}

fn crop_box(ed: &mut Editor, cx: &mut Context<Editor>) -> impl IntoElement + use<> {
    let (cw, ch) = ed.composer.as_ref().and_then(|c| c.camera_size()).unwrap_or((16, 9));
    let full = ed.camera_ui.full.clone();
    let picture = crop_picture(ed, Crop::Camera, full, 300.0, 300.0 * ch as f32 / cw.max(1) as f32, cx);
    div().flex().flex_col().gap(px(10.)).child(picture).child(
        plain_button("crop-reset", "Use the whole picture")
            .on_click(cx.listener(|this, _, _, cx| this.edit("cam-crop-reset", cx, |p| p.style.camera.crop = [0.0, 0.0, 1.0, 1.0]))),
    )
}

/// Sheet for choosing which part of the recording is used.
pub fn screen_crop_sheet(ed: &mut Editor, cx: &mut Context<Editor>) -> Option<AnyElement> {
    if !ed.camera_ui.screen_crop {
        return None;
    }
    let (rw, rh) = (ed.project.recording.width.max(1) as f32, ed.project.recording.height.max(1) as f32);
    let k = (860.0 / rw).min(520.0 / rh);
    let (w, h) = ((rw * k).round(), (rh * k).round());
    ed.ensure_screen_image((w * 2.0) as u32, (h * 2.0) as u32);
    let r = ed.project.style.screen_crop;
    let size_note = format!("{:.0} × {:.0}", (r[2] - r[0]) * rw, (r[3] - r[1]) * rh);
    let picture = crop_picture(ed, Crop::Screen, ed.camera_ui.screen.clone(), w, h, cx);
    Some(
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .bg(black(0.6))
            .occlude()
            // The sheet covers the editor, so it has to follow the drag itself.
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                this.camera_drag_move(ev, cx);
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _: &gpui::MouseUpEvent, _, cx| this.end_camera_drag(cx)))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .p(px(22.))
                    .rounded(px(16.))
                    .bg(c(PANEL_BG))
                    .border_1()
                    .border_color(white(0.1))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(18.))
                    .child(
                        div()
                            .w_full()
                            .min_w(px(420.))
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(panel_title("Crop"))
                            .child(div().text_size(px(12.5)).text_color(c(TEXT_DIM)).child(size_note)),
                    )
                    .child(picture)
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .justify_end()
                            .gap(px(10.))
                            .child(plain_button("screen-crop-reset", "Reset").px(px(18.)).on_click(cx.listener(|this, _, _, cx| {
                                this.edit("screen-crop-reset", cx, |p| p.style.screen_crop = [0.0, 0.0, 1.0, 1.0])
                            })))
                            .child(
                                plain_button("screen-crop-done", "Done")
                                    .px(px(18.))
                                    .bg(c(ACCENT))
                                    .hover(|s| s.bg(c(ACCENT_DARK)))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.camera_ui.screen_crop = false;
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .into_any_element(),
    )
}

/// Panel for a camera layout block on the timeline.
pub fn block_panel(ed: &mut Editor, cx: &mut Context<Editor>) -> AnyElement {
    let Some(b) = ed.selected_layout.and_then(|id| ed.project.timeline.layouts.iter().find(|b| b.id == id).copied()) else {
        return div().into_any_element();
    };
    let rows = SceneKind::ALL.map(|scene| {
        let active = b.scene == scene;
        div()
            .id(scene.label())
            .flex()
            .items_center()
            .gap(px(10.))
            .h(px(40.))
            .px(px(12.))
            .rounded(px(10.))
            .cursor_pointer()
            .border_1()
            .border_color(if active { ca(ACCENT_SOFT, 0.6) } else { white(0.0) })
            .bg(if active { white(0.09) } else { white(0.03) })
            .hover(|s| s.border_color(white(0.25)))
            .child(icon(super::timeline_view::scene_icon(scene)).size(px(17.)).text_color(c(if active { TEXT } else { TEXT_DIM })))
            .child(div().text_size(px(13.)).text_color(c(if active { TEXT } else { TEXT_DIM })).child(scene.label()))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.edit("block-scene", cx, |p| {
                    if let Some(l) = p.timeline.layouts.iter_mut().find(|l| l.id == b.id) {
                        l.scene = scene;
                    }
                })
            }))
    });
    div()
        .flex()
        .flex_col()
        .gap(px(16.))
        .child(panel_header(Icon::CameraLayout, "Layout for this part", cx))
        .child(div().flex().flex_col().gap(px(6.)).children(rows))
        .child(hint("Drag the block or its edges on the timeline to choose when it shows. Size and position come from the Camera layout tab."))
        .child(divider())
        .child(
            plain_button("block-delete", "Delete block")
                .bg(ca(RECORD_RED, 0.14))
                .hover(|s| s.bg(ca(RECORD_RED, 0.24)))
                .text_color(c(0xff8a80))
                .on_click(cx.listener(|this, _, _, cx| this.delete_selected(cx))),
        )
        .into_any_element()
}

const CURSOR_SPEEDS: [(&str, Icon, f32); 4] = [
    ("Smooth", Icon::Motion, 0.8),
    ("Medium", Icon::Target, 0.5),
    ("Rapid", Icon::Speed, 0.2),
    ("None", Icon::Cursor, 0.0),
];

pub fn animation_panel(ed: &mut Editor, cx: &mut Context<Editor>) -> AnyElement {
    let st = &ed.project.style;
    let motion = st.screen_motion;
    let smoothing = st.cursor.smoothing;
    let blur = st.motion_blur;
    // The nearest named speed.
    let speed = (0..4)
        .min_by(|a, b| (CURSOR_SPEEDS[*a].2 - smoothing).abs().total_cmp(&(CURSOR_SPEEDS[*b].2 - smoothing).abs()))
        .unwrap_or(1);
    let screens = [(ScreenMotion::Focused, "Focused", Icon::Target), (ScreenMotion::Smooth, "Smooth", Icon::Motion)].map(|(m, label, i)| {
        icon_card(label, i, label, motion == m)
            .on_click(cx.listener(move |this, _, _, cx| this.edit("screen-motion", cx, |p| p.style.screen_motion = m)))
    });
    let cursors = [0usize, 1, 2, 3].map(|n| {
        let (label, i, v) = CURSOR_SPEEDS[n];
        icon_card(["cur-a", "cur-b", "cur-c", "cur-d"][n], i, label, speed == n)
            .on_click(cx.listener(move |this, _, _, cx| this.edit("cur-smooth", cx, |p| p.style.cursor.smoothing = v)))
    });
    div()
        .flex()
        .flex_col()
        .gap(px(14.))
        .child(section_label("Screen animation"))
        .child(div().flex().gap(px(6.)).children(screens))
        .child(hint(match motion {
            ScreenMotion::Focused => "Zooms settle quickly, so the content is easy to read.",
            ScreenMotion::Smooth => "Zooms take their time for a calmer, more cinematic look.",
        }))
        .child(divider())
        .child(section_label("Cursor animation"))
        .child(div().flex().gap(px(6.)).children(cursors))
        .child(hint("How closely the pointer follows your real mouse. Clicks always land where you clicked."))
        .child(divider())
        .child(labeled_slider(
            "motion-blur",
            "Motion blur",
            blur,
            0.0,
            1.0,
            0.35,
            Editor::handler(cx, |this, v: f32, cx| this.edit("motion-blur", cx, |p| p.style.motion_blur = v)),
        ))
        .child(hint("Blurs the screen and pointer while they move fast."))
        .child(divider())
        .child(plain_button("anim-reset", "Reset animations").on_click(cx.listener(|this, _, _, cx| {
            this.edit("anim-reset", cx, |p| {
                let d = easydemo_core::style::EditStyle::default();
                p.style.screen_motion = d.screen_motion;
                p.style.motion_blur = d.motion_blur;
                p.style.cursor.smoothing = d.cursor.smoothing;
            })
        })))
        .into_any_element()
}

/// Section title used by the rail tooltip-like header.
pub fn panel_title(text: &str) -> gpui::Div {
    div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(text.to_string())
}
