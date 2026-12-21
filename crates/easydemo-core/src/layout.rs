//! Output geometry: where the screen and the camera sit inside the output frame.
//!
//! The renderer and the editor's drag handles share this code, so what you grab is what you see.

use crate::style::{CameraStyle, CaptionStyle, EditStyle, SceneKind, SplitRatio};

/// x, y, w, h in output pixels.
pub type RectF = (f32, f32, f32, f32);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OutputLayout {
    pub width: u32,
    pub height: u32,
    /// Aspect of the used part of the recording.
    pub src_aspect: f64,
    /// Radius of the recorded window's own corners, relative to the recording's width.
    pub content_corner: f32,
    /// Output pixels per reference (1080p) pixel.
    pub scale: f32,
}

/// Where a scene puts the screen, and the camera of the split layout.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    pub screen: RectF,
    pub split_camera: Option<RectF>,
    /// Corner radius of the screen in output pixels.
    pub radius: f32,
}

/// Standard output heights offered at export.
pub const EXPORT_HEIGHTS: [u32; 4] = [720, 1080, 1440, 2160];

/// Corners are superellipses ("squircles"): exponent, and how much larger the corner must be to look
/// as round as (or fully cover) a circular corner.
pub const SQUIRCLE_EXPONENT: f32 = 3.2;
pub const SQUIRCLE_VS_ARC: f32 = 1.5;

/// Width of the split camera relative to the height, for [`SplitRatio::Auto`].
const SPLIT_CAMERA_ASPECT: f64 = 9.0 / 16.0;
/// Distance of the overlay from the frame edge, relative to the shorter side.
const CAMERA_MARGIN: f32 = 0.035;
const CAPTION_MARGIN: f32 = 0.04;

/// Where a caption of `size` goes in a `w`×`h` frame.
pub fn caption_rect(style: &CaptionStyle, w: f32, h: f32, size: (f32, f32)) -> RectF {
    let m = w.min(h) * CAPTION_MARGIN;
    let x = (style.x * w - size.0 / 2.0).min(w - m - size.0).max(m.min((w - size.0) / 2.0));
    (x, m + style.y * (h - size.1 - 2.0 * m).max(0.0), size.0, size.1)
}

/// The position settings that put a caption's top-left corner at `x`, `y`, inside the frame.
pub fn caption_position(w: f32, h: f32, size: (f32, f32), x: f32, y: f32) -> (f32, f32) {
    let m = w.min(h) * CAPTION_MARGIN;
    let free = (h - size.1 - 2.0 * m).max(1.0);
    (((x + size.0 / 2.0) / w).clamp(0.0, 1.0), ((y - m) / free).clamp(0.0, 1.0))
}

fn fit(aspect: f64, x: f64, y: f64, w: f64, h: f64) -> RectF {
    let (fw, fh) = if w / h > aspect { (h * aspect, h) } else { (w, w / aspect) };
    ((x + (w - fw) / 2.0) as f32, (y + (h - fh) / 2.0) as f32, fw as f32, fh as f32)
}

/// Compute output size for a recording of `src_w`×`src_h` rendered at `target_height`.
/// `has_camera` is false when there is no camera picture to place.
pub fn output_layout(src_w: u32, src_h: u32, style: &EditStyle, has_camera: bool, target_height: u32) -> OutputLayout {
    let crop = style.screen_crop;
    let src_aspect = src_w.max(1) as f64 * (crop[2] - crop[0]).max(0.01) as f64
        / (src_h.max(1) as f64 * (crop[3] - crop[1]).max(0.01) as f64);
    let cam = &style.camera;
    let split = has_camera && cam.default_scene() == SceneKind::Split;
    let pad = if split && !cam.padded { 0.0 } else { style.padding.clamp(0.0, 0.45) as f64 };

    // Aspect of the full output.
    let out_aspect = style.aspect.ratio().unwrap_or_else(|| {
        // Auto: keep the recording's aspect; padding is applied equally on all sides, so the
        // frame aspect shifts slightly toward square. Use the padded box aspect.
        let inner = if split { src_aspect + SPLIT_CAMERA_ASPECT } else { src_aspect };
        let gap = if split { pad } else { 0.0 };
        inner * (1.0 - 2.0 * pad) + 2.0 * pad + gap
    });

    let mut height = target_height as f64;
    let mut width = (height * out_aspect).round();
    // Keep the width bounded for very wide outputs.
    if width > 4096.0 {
        width = 4096.0;
        height = (width / out_aspect).round();
    }
    let width = even(width as u32);
    let height = even(height as u32);
    OutputLayout { width, height, src_aspect, content_corner: 0.0, scale: height as f32 / 1080.0 }
}

impl OutputLayout {
    pub fn place(&self, style: &EditStyle, scene: SceneKind) -> Placement {
        let cam = &style.camera;
        let split = scene == SceneKind::Split;
        let full = split && !cam.padded;
        let pad = if full { 0.0 } else { style.padding.clamp(0.0, 0.45) as f64 };
        let margin = self.width.min(self.height) as f64 * pad;
        let (aw, ah) = (self.width as f64 - 2.0 * margin, self.height as f64 - 2.0 * margin);
        let (screen, split_camera) = if split {
            let (s, c) = split_rects(self.src_aspect, cam, margin, aw, ah);
            (s, Some(c))
        } else {
            (fit(self.src_aspect, margin, margin, aw, ah), None)
        };
        let corner = if full { 0.0 } else { style.corner_radius };
        let mut radius = corner * SQUIRCLE_VS_ARC * self.scale;
        if !split && style.screen_crop == [0.0, 0.0, 1.0, 1.0] {
            // Cover the recorded window's own round corners.
            radius = radius.max(self.content_corner * SQUIRCLE_VS_ARC * screen.2);
        }
        Placement { screen, split_camera, radius: radius.min(screen.2.min(screen.3) / 2.0) }
    }
}

fn split_rects(src_aspect: f64, cam: &CameraStyle, margin: f64, aw: f64, ah: f64) -> (RectF, RectF) {
    // Tall frames stack the two pictures.
    let stacked = aw < ah;
    let gap = margin;
    let (long, short) = if stacked { (ah - gap, aw) } else { (aw - gap, ah) };
    let cam_len = match cam.split {
        SplitRatio::Half => long / 2.0,
        SplitRatio::TwoThirds => long / 3.0,
        // Whatever the screen leaves free, within reason.
        SplitRatio::Auto => {
            let screen = if stacked { short / src_aspect } else { short * src_aspect };
            (long - screen).clamp(long * 0.2, long * 0.6)
        }
    };
    let screen_len = long - cam_len;
    let (screen_at, cam_at) = if cam.flip { (cam_len + gap, 0.0) } else { (0.0, screen_len + gap) };
    if stacked {
        let c = (margin as f32, (margin + cam_at) as f32, aw as f32, cam_len as f32);
        (fit(src_aspect, margin, margin + screen_at, aw, screen_len), c)
    } else {
        let c = ((margin + cam_at) as f32, margin as f32, cam_len as f32, ah as f32);
        (fit(src_aspect, margin + screen_at, margin, screen_len, ah), c)
    }
}

const CUTOUT_OVERHANG: f32 = 0.35;

/// Lowest and highest position of a picture of length `c` in a frame of length `len`.
fn travel(len: f32, c: f32, margin: f32) -> (f32, f32) {
    let (a, b) = (margin.min(0.0), len - c - margin.min(0.0));
    (a.min(b), b.max(a))
}

/// Placement of a floating camera (overlay or cutout).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FloatingCamera {
    pub rect: RectF,
    margin: (f32, f32),
    frame: (f32, f32),
    cutout: bool,
    shrink: f32,
}

/// `zoom` is the current screen zoom, `cam_aspect` the aspect of the visible camera picture.
pub fn floating_camera(cam: &CameraStyle, cutout: bool, w: f32, h: f32, cam_aspect: f32, zoom: f32) -> FloatingCamera {
    let short = w.min(h);
    let t = ((zoom - 1.0) / 0.6).clamp(0.0, 1.0);
    let shrink = 1.0 + (cam.zoom_size - 1.0) * t * t * (3.0 - 2.0 * t);
    let (px, py, size) = if cutout { (cam.cutout_x, cam.cutout_y, cam.cutout_size) } else { (cam.x, cam.y, cam.size) };
    let size = size.clamp(0.05, 1.0) * shrink * short;
    let (cw, ch) = if cutout {
        // The person stands on the bottom edge, so the picture keeps its own shape.
        (size * cam_aspect, size)
    } else {
        // Same area for every aspect.
        let a = cam.aspect.ratio().sqrt();
        (size * a, size / a)
    };
    let k = if cutout { (h / ch).min(1.0) } else { (w / cw).min(h / ch).min(1.0) };
    let (cw, ch) = (cw * k, ch * k);
    // The person rarely fills the picture's width, so a cutout may hang over the sides.
    let margin = if cutout { (-CUTOUT_OVERHANG * cw, 0.0) } else { (CAMERA_MARGIN * short, CAMERA_MARGIN * short) };
    let place = |p: f32, len: f32, c: f32, m: f32| {
        let (lo, hi) = travel(len, c, m);
        (m + p * (len - c - 2.0 * m)).clamp(lo, hi)
    };
    let rect = (place(px, w, cw, margin.0), place(py, h, ch, margin.1), cw, ch);
    FloatingCamera { rect, margin, frame: (w, h), cutout, shrink }
}

impl FloatingCamera {
    /// Write the position so the picture's top-left corner is at `x`, `y`.
    pub fn move_to(&self, cam: &mut CameraStyle, x: f32, y: f32) {
        let back = |v: f32, len: f32, c: f32, m: f32| {
            let (lo, hi) = travel(len, c, m);
            let v = v.clamp(lo, hi);
            let room = len - c - 2.0 * m;
            if room.abs() < 1.0 { 0.5 } else { (v - m) / room }
        };
        let px = back(x, self.frame.0, self.rect.2, self.margin.0);
        let py = back(y, self.frame.1, self.rect.3, self.margin.1);
        if self.cutout {
            (cam.cutout_x, cam.cutout_y) = (px, py);
        } else {
            (cam.x, cam.y) = (px, py);
        }
    }

    /// Scale the picture by `k`, keeping it where it is as far as possible.
    pub fn resize(&self, cam: &mut CameraStyle, k: f32) {
        let short = self.frame.0.min(self.frame.1);
        let a = if self.cutout { 1.0 } else { cam.aspect.ratio().sqrt() };
        let now = self.rect.3 * a / short / self.shrink.max(0.01);
        let new = (now * k).clamp(0.08, 1.0);
        if self.cutout { cam.cutout_size = new } else { cam.size = new }
    }

    /// Positions that attract the picture while dragging: margins, center and the frame edge.
    pub fn snap(&self, x: f32, y: f32, distance: f32) -> (f32, f32) {
        let near = |v: f32, len: f32, c: f32, m: f32| {
            let stops = [m, (len - c) / 2.0, len - c - m, m.min(0.0), len - c - m.min(0.0)];
            stops.into_iter().filter(|s| (s - v).abs() < distance).min_by(|a, b| (a - v).abs().total_cmp(&(b - v).abs())).unwrap_or(v)
        };
        (near(x, self.frame.0, self.rect.2, self.margin.0), near(y, self.frame.1, self.rect.3, self.margin.1))
    }
}

/// Part of the camera picture (left, top, right, bottom in 0..1) that fills a box of aspect
/// `box_aspect`. `face` is the face center and height in 0..1 of the full picture.
pub fn camera_uv(crop: [f32; 4], cam_w: f32, cam_h: f32, box_aspect: f32, face: Option<(f32, f32, f32)>) -> [f32; 4] {
    let (l, t) = (crop[0].clamp(0.0, 0.95), crop[1].clamp(0.0, 0.95));
    let (r, b) = (crop[2].clamp(l + 0.05, 1.0), crop[3].clamp(t + 0.05, 1.0));
    let (w, h) = (r - l, b - t);
    let aspect = (w * cam_w) / (h * cam_h);
    let (mut uw, mut uh) = if aspect > box_aspect { (w * box_aspect / aspect, h) } else { (w, h * aspect / box_aspect) };
    let (mut cx, mut cy) = (l + w / 2.0, t + h / 2.0);
    if let Some((fx, fy, fh)) = face {
        // Bring the face to a comfortable size, but don't enlarge more than 1.8 times.
        let k = (fh / 0.42 / uh).clamp(1.0 / 1.8, 1.0);
        uw *= k;
        uh *= k;
        // Eyes a little above the middle.
        (cx, cy) = (fx, fy + uh * 0.06);
    }
    let cx = cx.clamp(l + uw / 2.0, (r - uw / 2.0).max(l + uw / 2.0));
    let cy = cy.clamp(t + uh / 2.0, (b - uh / 2.0).max(t + uh / 2.0));
    [cx - uw / 2.0, cy - uh / 2.0, cx + uw / 2.0, cy + uh / 2.0]
}

fn even(v: u32) -> u32 {
    (v + 1) & !1
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::style::{AspectRatio, CameraAspect, CameraLayout};

    fn inside(r: RectF, l: &OutputLayout) -> bool {
        r.0 >= -0.5 && r.1 >= -0.5 && r.0 + r.2 <= l.width as f32 + 0.5 && r.1 + r.3 <= l.height as f32 + 0.5
    }

    #[test]
    fn auto_layout_no_padding_matches_source() {
        let mut st = EditStyle::default();
        st.padding = 0.0;
        let l = output_layout(1920, 1080, &st, false, 1080);
        assert_eq!((l.width, l.height), (1920, 1080));
        assert_eq!(l.place(&st, SceneKind::Overlay).screen, (0.0, 0.0, 1920.0, 1080.0));
    }

    #[test]
    fn fixed_aspect_centers_screen() {
        let mut st = EditStyle::default();
        st.aspect = AspectRatio::Square;
        st.padding = 0.1;
        let l = output_layout(1600, 900, &st, false, 1080);
        assert_eq!((l.width, l.height), (1080, 1080));
        let (x, y, w, h) = l.place(&st, SceneKind::Overlay).screen;
        assert!((x - 108.0).abs() < 0.5);
        assert!((w - 864.0).abs() < 0.5);
        assert!((y + h / 2.0 - 540.0).abs() < 0.5);
    }

    #[test]
    fn split_never_overlaps_and_keeps_screen_shape() {
        for aspect in AspectRatio::ALL {
            for split in [SplitRatio::Auto, SplitRatio::Half, SplitRatio::TwoThirds] {
                for (flip, padded) in [(false, false), (true, false), (false, true), (true, true)] {
                    for (sw, sh) in [(3456, 2038), (460, 816)] {
                        let mut st = EditStyle { aspect, ..Default::default() };
                        st.camera = CameraStyle { layout: CameraLayout::Split, split, flip, padded, ..Default::default() };
                        let l = output_layout(sw, sh, &st, true, 1080);
                        let p = l.place(&st, SceneKind::Split);
                        let (s, c) = (p.screen, p.split_camera.unwrap());
                        assert!(inside(s, &l) && inside(c, &l), "{st:?} {l:?}");
                        let apart = s.0 + s.2 <= c.0 + 0.5 || c.0 + c.2 <= s.0 + 0.5 || s.1 + s.3 <= c.1 + 0.5 || c.1 + c.3 <= s.1 + 0.5;
                        assert!(apart, "overlap: {l:?}");
                        assert!((s.2 / s.3 - sw as f32 / sh as f32).abs() < 0.02, "{l:?}");
                        assert!(c.2 > 50.0 && c.3 > 50.0, "{l:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn hidden_camera_uses_the_plain_layout() {
        let mut st = EditStyle::default();
        let plain = output_layout(1600, 900, &st, true, 1080);
        st.camera.layout = CameraLayout::Split;
        st.camera.visible = false;
        assert_eq!(output_layout(1600, 900, &st, true, 1080), plain);
        st.camera.visible = true;
        assert_eq!(output_layout(1600, 900, &st, false, 1080), plain);
    }

    #[test]
    fn dragging_puts_the_camera_where_it_is_dropped() {
        for cutout in [false, true] {
            for aspect in CameraAspect::ALL {
                for zoom in [1.0, 2.0] {
                    let mut cam = CameraStyle { aspect, ..Default::default() };
                    let f = floating_camera(&cam, cutout, 1920.0, 1080.0, 1.5, zoom);
                    for (x, y) in [(0.0, 0.0), (333.0, 217.0), (900.0, 400.0)] {
                        f.move_to(&mut cam, x, y);
                        let r = floating_camera(&cam, cutout, 1920.0, 1080.0, 1.5, zoom).rect;
                        assert!((r.0 - x).abs() < 0.5 && (r.1 - y).abs() < 0.5, "{r:?} vs {x},{y}");
                    }
                    // Far outside stays in the frame.
                    f.move_to(&mut cam, 5000.0, -500.0);
                    let r = floating_camera(&cam, cutout, 1920.0, 1080.0, 1.5, zoom).rect;
                    let over = if cutout { CUTOUT_OVERHANG * r.2 } else { 0.0 };
                    assert!((r.0 + r.2 - over - 1920.0).abs() < 0.5 && r.1.abs() < 0.5, "{r:?}");
                }
            }
        }
    }

    #[test]
    fn captions_stay_in_the_frame_and_move_freely() {
        let mut st = CaptionStyle::default();
        let r = caption_rect(&st, 1920.0, 1080.0, (600.0, 60.0));
        assert!((r.0 - 660.0).abs() < 0.01 && (r.1 + r.3 - (1080.0 - 43.2)).abs() < 0.01, "{r:?}");
        (st.x, st.y) = caption_position(1920.0, 1080.0, (600.0, 60.0), 200.0, 300.0);
        let r = caption_rect(&st, 1920.0, 1080.0, (600.0, 60.0));
        assert!((r.0 - 200.0).abs() < 0.01 && (r.1 - 300.0).abs() < 0.01, "{r:?}");
        (st.x, st.y) = caption_position(1920.0, 1080.0, (600.0, 60.0), 5000.0, -50.0);
        let r = caption_rect(&st, 1920.0, 1080.0, (600.0, 60.0));
        assert!(r.0 + r.2 <= 1920.0 - 43.0 && (r.1 - 43.2).abs() < 0.01, "{r:?}");
        assert!(st.max_chars(608.0, 1.0) < st.max_chars(1920.0, 1.0));
    }

    #[test]
    fn resizing_scales_by_the_factor() {
        for aspect in CameraAspect::ALL {
            let mut cam = CameraStyle { aspect, size: 0.3, ..Default::default() };
            let f = floating_camera(&cam, false, 1920.0, 1080.0, 1.0, 2.0);
            f.resize(&mut cam, 1.5);
            let g = floating_camera(&cam, false, 1920.0, 1080.0, 1.0, 2.0);
            assert!((g.rect.2 / f.rect.2 - 1.5).abs() < 0.01, "{:?} {:?}", f.rect, g.rect);
        }
    }

    #[test]
    fn cropping_the_screen_changes_the_shape() {
        let st = EditStyle { padding: 0.0, screen_crop: [0.25, 0.0, 0.75, 1.0], ..Default::default() };
        let l = output_layout(1920, 1080, &st, false, 1080);
        assert_eq!((l.width, l.height), (960, 1080));
    }

    #[test]
    fn camera_crop_keeps_proportions() {
        for face in [None, Some((0.3, 0.4, 0.2)), Some((0.99, 0.01, 0.5))] {
            for crop in [[0.0, 0.0, 1.0, 1.0], [0.2, 0.1, 0.7, 0.9]] {
                for a in [0.5625, 1.0, 1.7778] {
                    let u = camera_uv(crop, 1920.0, 1080.0, a, face);
                    let got = (u[2] - u[0]) * 1920.0 / ((u[3] - u[1]) * 1080.0);
                    assert!((got - a).abs() < 0.01, "{u:?}");
                    assert!(u[0] >= crop[0] - 1e-4 && u[1] >= crop[1] - 1e-4 && u[2] <= crop[2] + 1e-4 && u[3] <= crop[3] + 1e-4, "{u:?}");
                }
            }
        }
    }
}
