//! Compositor: background, shadowed rounded screen, zoom camera, cursor, camera bubble.
//!
//! [`plan`] decides what is drawn where, the same on every system. The renderer of the system only
//! carries it out: Metal on the Mac, Direct3D on Windows.

pub mod caption;
pub(crate) mod cursor_art;

use easydemo_core::camera::CameraFrame;
use easydemo_core::cursor::CursorFrame;
use easydemo_core::layout::{OutputLayout, RectF, SQUIRCLE_EXPONENT, camera_uv, caption_rect, floating_camera};
use easydemo_core::style::{Background, CameraStyle, EditStyle, LOOKS, SceneKind, WALLPAPERS};
use easydemo_core::timeline::SceneMix;

pub use crate::sys::renderer::{Mask, Picture, Renderer, create_pixel_buffer, paint, picture_size, pixel_buffer_to_rgba};
#[cfg(target_os = "macos")]
pub use crate::sys::renderer::create_yuv_pixel_buffer;
#[cfg(target_os = "windows")]
pub use crate::sys::renderer::picture_to_bgra;

#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub(crate) struct Quad {
    pub rect: [f32; 4],
    pub color: [f32; 4],
    pub params: [f32; 4],
    pub uv: [f32; 4],
    pub extra: [f32; 4],
    pub extra2: [f32; 4],
    pub viewport: [f32; 2],
    pub _pad: [f32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub(crate) struct Bg {
    c0: [f32; 4],
    c1: [f32; 4],
    c2: [f32; 4],
    c3: [f32; 4],
    accent: [f32; 4],
    p: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub(crate) struct Grade {
    a: [f32; 4],
    b: [f32; 4],
    p: [f32; 4],
}

impl Grade {
    pub fn new(cam: &CameraStyle, look: Option<usize>, use_mask: bool) -> Self {
        let l = look.and_then(|i| LOOKS.get(i)).copied().unwrap_or_default();
        Self {
            a: [l.exposure, l.fill, l.contrast, l.saturation],
            b: [l.warmth, l.tint, l.fade, l.split],
            p: [if look.is_some() { cam.look_strength } else { 0.0 }, cam.sharpen, cam.edge_softness, use_mask as u8 as f32],
        }
    }
}

/// Corner radius and exponent of the camera picture: a squircle that turns into a true circle at 1.
fn camera_corner(roundness: f32, short: f32) -> (f32, f32) {
    let k = roundness.clamp(0.0, 1.0);
    let t = ((k - 0.8) / 0.2).clamp(0.0, 1.0);
    // The superellipse looks tighter than an arc of the same radius, so it gets a larger one.
    let radius = (k * (1.35 - 0.35 * t)).min(1.0) * short / 2.0;
    (radius, SQUIRCLE_EXPONENT + (2.0 - SQUIRCLE_EXPONENT) * t)
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn lerp4(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    std::array::from_fn(|i| lerp(a[i], b[i], t))
}

/// The camera picture of a scene.
#[derive(Clone, Copy)]
struct Pic {
    rect: [f32; 4],
    /// Corner radius and exponent.
    corner: (f32, f32),
    alpha: f32,
    shadow: f32,
}

fn mix_pic(a: Option<Pic>, b: Option<Pic>, t: f32) -> Option<Pic> {
    match (a, b) {
        (Some(a), Some(b)) => Some(Pic {
            rect: lerp4(a.rect, b.rect, t),
            corner: (lerp(a.corner.0, b.corner.0, t), lerp(a.corner.1, b.corner.1, t)),
            alpha: lerp(a.alpha, b.alpha, t),
            shadow: lerp(a.shadow, b.shadow, t),
        }),
        (Some(a), None) => Some(Pic { alpha: a.alpha * (1.0 - t), ..a }),
        (None, Some(b)) => Some(Pic { alpha: b.alpha * t, ..b }),
        (None, None) => None,
    }
}

/// Everything that moves when the scene changes.
#[derive(Clone, Copy)]
struct View {
    /// Screen rect in output pixels, and the part of the (cropped) recording it shows.
    screen: [f32; 4],
    uv: [f32; 4],
    /// `uv` a moment ago, for motion blur.
    uv_before: [f32; 4],
    background: [f32; 4],
    radius: f32,
    /// Scale of shadow and border.
    frame_zoom: f32,
    /// Keep the pointer inside the screen rect.
    clip: bool,
    camera: Option<Pic>,
    person: Option<Pic>,
}

impl View {
    fn mix(a: View, b: View, t: f32) -> View {
        if t <= 0.0 {
            return a;
        }
        if t >= 1.0 {
            return b;
        }
        let (mut camera, mut person) = (mix_pic(a.camera, b.camera, t), mix_pic(a.person, b.person, t));
        // Between a camera picture and the cutout only the room fades; the person moves along.
        let shared = match (a.camera, a.person, b.camera, b.person) {
            (Some(c), None, None, Some(p)) => Some((lerp4(c.rect, p.rect, t), (3.0 * t).min(1.0))),
            (None, Some(p), Some(c), None) => Some((lerp4(p.rect, c.rect, t), (3.0 * (1.0 - t)).min(1.0))),
            _ => None,
        };
        if let (Some((rect, solid)), Some(c), Some(p)) = (shared, &mut camera, &mut person) {
            (c.rect, p.rect, p.alpha) = (rect, rect, solid);
        }
        View {
            screen: lerp4(a.screen, b.screen, t),
            uv: lerp4(a.uv, b.uv, t),
            uv_before: lerp4(a.uv_before, b.uv_before, t),
            background: lerp4(a.background, b.background, t),
            radius: lerp(a.radius, b.radius, t),
            frame_zoom: lerp(a.frame_zoom, b.frame_zoom, t),
            clip: a.clip || b.clip,
            camera,
            person,
        }
    }

    /// `now` and `before` are in coordinates of the cropped recording. `cam` is the camera's pixel size.
    fn new(scene: SceneKind, l: &OutputLayout, style: &EditStyle, now: &CameraFrame, before: &CameraFrame, cam: Option<(f32, f32)>) -> View {
        let (w, h) = (l.width as f32, l.height as f32);
        let place = l.place(style, scene);
        let (sx, sy, sw, sh) = place.screen;
        let cs = &style.camera;
        let (screen, uv, uv_before, background, frame_zoom);
        if place.split_camera.is_some() {
            // The split layout zooms inside the screen's own frame.
            let part = |f: &CameraFrame| -> [f32; 4] {
                let half = 0.5 / f.zoom.max(1.0) as f32;
                let (x, y) = ((f.cx as f32).clamp(half, 1.0 - half), (f.cy as f32).clamp(half, 1.0 - half));
                [x - half, y - half, x + half, y + half]
            };
            (screen, uv, uv_before) = ([sx, sy, sw, sh], part(now), part(before));
            (background, frame_zoom) = ([0.0, 0.0, w, h], 1.0);
        } else {
            // Everything else zooms the whole picture.
            let clamp_axis = |f: f32, s0: f32, slen: f32, v: f32| -> f32 {
                let e = (v - slen).max(0.0) / 2.0;
                let lo = s0 + v / 2.0 - e;
                let hi = s0 + slen - v / 2.0 + e;
                if lo > hi { s0 + slen / 2.0 } else { f.clamp(lo, hi) }
            };
            // Center of the visible part (output px at zoom 1) and zoom.
            let view = |f: &CameraFrame| -> (f32, f32, f32) {
                let z = f.zoom.max(1.0) as f32;
                let x = clamp_axis(sx + f.cx as f32 * sw, sx, sw, w / z);
                let y = clamp_axis(sy + f.cy as f32 * sh, sy, sh, h / z);
                (x, y, z)
            };
            let (cx, cy, z) = view(now);
            let map = |x: f32, y: f32, rw: f32, rh: f32| [(x - cx) * z + w / 2.0, (y - cy) * z + h / 2.0, rw * z, rh * z];
            let r = map(sx, sy, sw, sh);
            let (bx, by, bz) = view(before);
            let back = |px: f32, py: f32| [((px - w / 2.0) / bz + bx - sx) / sw, ((py - h / 2.0) / bz + by - sy) / sh];
            let (a, b) = (back(r[0], r[1]), back(r[0] + r[2], r[1] + r[3]));
            (screen, uv, uv_before) = (r, [0.0, 0.0, 1.0, 1.0], [a[0], a[1], b[0], b[1]]);
            (background, frame_zoom) = (map(0.0, 0.0, w, h), z);
        }

        let (mut camera, mut person) = (None, None);
        if let Some((cw, ch)) = cam {
            let floating = |cutout: bool| {
                let aspect = (cs.crop[2] - cs.crop[0]) * cw / ((cs.crop[3] - cs.crop[1]) * ch).max(1.0);
                let r = floating_camera(cs, cutout, w, h, aspect, now.zoom as f32).rect;
                [r.0, r.1, r.2, r.3]
            };
            match scene {
                SceneKind::Overlay => {
                    let rect = floating(false);
                    let corner = camera_corner(cs.roundness, rect[2].min(rect[3]));
                    camera = Some(Pic { rect, corner, alpha: 1.0, shadow: cs.shadow });
                }
                SceneKind::Split => {
                    let r = place.split_camera.unwrap_or_default();
                    let corner = if cs.padded { camera_corner(cs.roundness.min(0.55), r.2.min(r.3)) } else { (0.0, SQUIRCLE_EXPONENT) };
                    let shadow = if cs.padded { cs.shadow } else { 0.0 };
                    camera = Some(Pic { rect: [r.0, r.1, r.2, r.3], corner, alpha: 1.0, shadow });
                }
                SceneKind::Camera => {
                    camera = Some(Pic { rect: [0.0, 0.0, w, h], corner: (0.0, SQUIRCLE_EXPONENT), alpha: 1.0, shadow: 0.0 });
                }
                SceneKind::Cutout => {
                    person = Some(Pic { rect: floating(true), corner: (0.0, SQUIRCLE_EXPONENT), alpha: 1.0, shadow: 0.0 });
                }
                SceneKind::Screen => {}
            }
        }
        let radius = place.radius * frame_zoom;
        View { screen, uv, uv_before, background, radius, frame_zoom, clip: place.split_camera.is_some(), camera, person }
    }
}

fn hex4(h: u32) -> [f32; 4] {
    [((h >> 16) & 0xff) as f32 / 255.0, ((h >> 8) & 0xff) as f32 / 255.0, (h & 0xff) as f32 / 255.0, 1.0]
}

/// Everything needed to render one output frame.
pub struct FrameInputs<'a> {
    pub screen: &'a Picture,
    pub camera: Option<&'a Picture>,
    /// Person mask for the cutout layout.
    pub person: Option<&'a Mask>,
    /// Face center and height in the camera picture.
    pub face: Option<(f32, f32, f32)>,
    /// 0 hides the camera (used during silence).
    pub camera_visibility: f32,
    pub style: &'a EditStyle,
    pub layout: OutputLayout,
    pub scene: SceneMix,
    pub camera_frame: CameraFrame,
    /// Zoom camera and pointer at the start of the exposure, for motion blur.
    pub before: CameraFrame,
    pub cursor: Option<CursorFrame>,
    pub cursor_before: Option<(f64, f64)>,
    pub caption: Option<caption::Caption>,
}

/// Which shader draws a [`Quad`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Pipe {
    Background,
    Shadow,
    Screen,
    Sprite,
    Ring,
    Camera,
}

/// Which picture it shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Tex {
    None,
    Blank,
    Background,
    Screen,
    Cursor,
    Camera,
    Caption,
}

/// One step of drawing a frame.
pub(crate) struct Draw {
    pub pipe: Pipe,
    pub quad: Quad,
    pub tex: Tex,
    pub bg: Option<Bg>,
    pub grade: Option<Grade>,
    /// Only the person, using the mask.
    pub person: bool,
    /// Draw only inside x, y, width, height.
    pub clip: Option<[usize; 4]>,
}

impl Draw {
    fn new(pipe: Pipe, quad: Quad, tex: Tex) -> Self {
        Self { pipe, quad, tex, bg: None, grade: None, person: false, clip: None }
    }
}

/// Pixel sizes of the pictures of a frame.
pub(crate) struct Sizes {
    pub screen: (u32, u32),
    pub camera: Option<(u32, u32)>,
    /// None when the picture can't be read.
    pub background: Option<(u32, u32)>,
    pub caption: Option<(u32, u32)>,
    /// Size and hotspot of the pointer in logical points.
    pub cursor: (f32, f32),
    pub hotspot: (f32, f32),
}

/// The steps that draw a frame, back to front, and where its caption is.
pub(crate) fn plan(inp: &FrameInputs, sizes: &Sizes) -> (Vec<Draw>, Option<RectF>) {
    let mut out = Vec::with_capacity(12);
    let l = &inp.layout;
    let w = l.width as f32;
    let h = l.height as f32;
    let viewport = [w, h];
    let style = inp.style;

    // ---- where everything goes
    let crop = style.screen_crop;
    let (crop_w, crop_h) = ((crop[2] - crop[0]).max(0.01), (crop[3] - crop[1]).max(0.01));
    // Position in the whole recording to position in the used part of it.
    let cropped = |x: f64, y: f64| ((x as f32 - crop[0]) / crop_w, (y as f32 - crop[1]) / crop_h);
    let crop_frame = |f: &CameraFrame| {
        let (x, y) = cropped(f.cx, f.cy);
        CameraFrame { cx: x.clamp(0.0, 1.0) as f64, cy: y.clamp(0.0, 1.0) as f64, ..*f }
    };
    let (now, before) = (crop_frame(&inp.camera_frame), crop_frame(&inp.before));
    let cam_px = sizes.camera.map(|(w, h)| (w as f32, h as f32));
    let view = |scene| View::new(scene, l, style, &now, &before, cam_px);
    let mut v = View::mix(view(inp.scene.from), view(inp.scene.to), inp.scene.t);
    let hidden = 1.0 - inp.camera_visibility.clamp(0.0, 1.0);
    if hidden > 0.0 && !inp.scene.any(|k| k == SceneKind::Camera) {
        v = View::mix(v, view(SceneKind::Screen), hidden);
    }
    let z = now.zoom.max(1.0) as f32;
    let srect = v.screen;
    // Position in the used part of the recording to output px.
    let on_screen = |(x, y): (f32, f32), uv: &[f32; 4]| -> (f32, f32) {
        (srect[0] + (x - uv[0]) / (uv[2] - uv[0]) * srect[2], srect[1] + (y - uv[1]) / (uv[3] - uv[1]) * srect[3])
    };
    let full_uv = |uv: [f32; 4]| [crop[0] + uv[0] * crop_w, crop[1] + uv[1] * crop_h, crop[0] + uv[2] * crop_w, crop[1] + uv[3] * crop_h];
    // Output width of the whole recording at the current zoom.
    let full_w = srect[2] / (v.uv[2] - v.uv[0]) / crop_w;


    // ---- background (scaled with the view so zooming feels physical)
    let mut bg = Bg::default();
    let mut bg_tex = Tex::Blank;
    let mut bg_uv = [0.0, 0.0, 1.0, 1.0];
    match &style.background {
        Background::Wallpaper { index } => {
            let wp = WALLPAPERS[*index % WALLPAPERS.len()];
            bg.c0 = hex4(wp.corners[0]);
            bg.c1 = hex4(wp.corners[1]);
            bg.c2 = hex4(wp.corners[2]);
            bg.c3 = hex4(wp.corners[3]);
            bg.accent = hex4(wp.accent);
            bg.p = [0.0, 0.0, wp.wave, *index as f32];
        }
        Background::Gradient { from, to, angle_deg } => {
            bg.c0 = from.0;
            bg.c1 = to.0;
            bg.p = [1.0, angle_deg.to_radians(), 0.0, 0.0];
        }
        Background::Color { color } => {
            bg.c0 = color.0;
            bg.p = [2.0, 0.0, 0.0, 0.0];
        }
        Background::Image { .. } => match sizes.background {
            Some((iw, ih)) => {
                bg.p = [3.0, 0.0, 0.0, 0.0];
                // cover fit
                let ia = iw as f32 / ih as f32;
                let oa = w / h;
                if ia > oa {
                    let f = oa / ia;
                    bg_uv = [(1.0 - f) / 2.0, 0.0, (1.0 + f) / 2.0, 1.0];
                } else {
                    let f = ia / oa;
                    bg_uv = [0.0, (1.0 - f) / 2.0, 1.0, (1.0 + f) / 2.0];
                }
                bg_tex = Tex::Background;
            }
            None => {
                bg.c0 = hex4(0x1f2430);
                bg.p = [2.0, 0.0, 0.0, 0.0];
            }
        },
    }
    let q = Quad { rect: v.background, uv: bg_uv, params: [0.0, 0.0, 0.0, 1.0], viewport, ..Default::default() };
    out.push(Draw { bg: Some(bg), ..Draw::new(Pipe::Background, q, bg_tex) });

    // ---- shadow
    let fz = v.frame_zoom;
    let radius = v.radius;
    if style.shadow > 0.01 {
        let blur = (18.0 + 50.0 * style.shadow) * l.scale * fz;
        let off_y = 10.0 * style.shadow * l.scale * fz;
        let pad = blur * 2.0;
        let q = Quad {
            rect: [srect[0] - pad, srect[1] - pad + off_y, srect[2] + 2.0 * pad, srect[3] + 2.0 * pad],
            color: [0.0, 0.0, 0.0, 0.25 + 0.5 * style.shadow],
            params: [radius, blur, SQUIRCLE_EXPONENT, 1.0],
            extra: [0.0, 0.0, srect[2], srect[3]],
            viewport,
            ..Default::default()
        };
        out.push(Draw::new(Pipe::Shadow, q, Tex::None));
    }

    // ---- screen
    let q = Quad {
        rect: srect,
        params: [radius, 0.75, SQUIRCLE_EXPONENT, 1.0],
        uv: full_uv(v.uv),
        extra: [style.inset, (1.5 * l.scale * fz).max(1.0), l.content_corner * full_w, 0.0],
        extra2: full_uv(v.uv_before),
        viewport,
        ..Default::default()
    };
    out.push(Draw::new(Pipe::Screen, q, Tex::Screen));

    // ---- cursor
    let in_crop = |c: &CursorFrame| {
        let (x, y) = cropped(c.x, c.y);
        (-0.002..=1.002).contains(&x) && (-0.002..=1.002).contains(&y)
    };
    if let Some(c) = inp.cursor.filter(|c| style.cursor.visible && in_crop(c)) {
        let clip = v.clip.then(|| {
            // Zoomed content must not spill over the camera.
            let x0 = srect[0].clamp(0.0, w - 1.0) as usize;
            let y0 = srect[1].clamp(0.0, h - 1.0) as usize;
            let x1 = (srect[0] + srect[2]).ceil().min(w) as usize;
            let y1 = (srect[1] + srect[3]).ceil().min(h) as usize;
            [x0, y0, (x1 - x0).max(1), (y1 - y0).max(1)]
        });
        let (ox, oy) = on_screen(cropped(c.x, c.y), &v.uv);
        // click ripple
        if let Some((rx, ry, p)) = c.ripple {
            let (rox, roy) = on_screen(cropped(rx, ry), &v.uv);
            let ease = 1.0 - (1.0 - p).powi(3);
            // Radius of the quad; the shader keeps a small rim for the soft edge.
            let r = (14.0 + 34.0 * ease) * l.scale * z * style.cursor.size.max(0.5) * 0.8;
            let k = style.cursor.click_color.0;
            // Stay strong at first, then fade.
            let fade = 1.0 - ((p - 0.35) / 0.65).clamp(0.0, 1.0).powi(2);
            let q = Quad {
                rect: [rox - r, roy - r, 2.0 * r, 2.0 * r],
                color: [k[0], k[1], k[2], k[3] * fade],
                params: [0.0, ((5.0 - 2.5 * ease) * l.scale * z).max(1.5), 0.45 * (1.0 - ease) + 0.12, c.opacity],
                viewport,
                ..Default::default()
            };
            out.push(Draw { clip, ..Draw::new(Pipe::Ring, q, Tex::None) });
        }
        // The cursor scales with the content, sized relative to the recording's pixel density.
        let content_scale = full_w / sizes.screen.0 as f32 * 2.0; // output px per recorded point (assumes 2x capture)
        let s = style.cursor.size * c.press_scale * content_scale;
        let cw = sizes.cursor.0 * s;
        let ch = sizes.cursor.1 * s;
        // How far the pointer moved across the picture during the exposure.
        let (mx, my) = match inp.cursor_before {
            Some((bx, by)) => {
                let (px, py) = on_screen(cropped(bx, by), &v.uv_before);
                (ox - px, oy - py)
            }
            None => (0.0, 0.0),
        };
        let trail = if mx.hypot(my) > 3.0 { [mx, my] } else { [0.0, 0.0] };
        let (gx, gy) = (trail[0].abs() / 2.0, trail[1].abs() / 2.0);
        let q = Quad {
            rect: [ox - sizes.hotspot.0 * s - gx, oy - sizes.hotspot.1 * s - gy, cw + 2.0 * gx, ch + 2.0 * gy],
            uv: [-gx / cw, -gy / ch, 1.0 + gx / cw, 1.0 + gy / ch],
            params: [0.0, 0.0, 0.0, c.opacity],
            extra: [trail[0] / cw, trail[1] / ch, 0.0, 0.0],
            viewport,
            ..Default::default()
        };
        out.push(Draw { clip, ..Draw::new(Pipe::Sprite, q, Tex::Cursor) });
    }

    // ---- camera (not affected by zoom)
    if let Some((cwf, chf)) = cam_px {
        let cs = &style.camera;
        for (pic, cutout) in [(v.camera, false), (v.person, true)] {
            let Some(p) = pic.filter(|p| p.alpha > 0.001) else { continue };
            let [bx, by, bw, bh] = p.rect;
            let mut uv = camera_uv(cs.crop, cwf, chf, bw / bh, inp.face.filter(|_| !cutout));
            if cs.mirror {
                uv.swap(0, 2);
            }
            if p.shadow > 0.01 {
                let blur = 30.0 * l.scale;
                let pad = blur * 2.0;
                let q = Quad {
                    rect: [bx - pad, by - pad + 6.0 * l.scale, bw + 2.0 * pad, bh + 2.0 * pad],
                    color: [0.0, 0.0, 0.0, 0.5 * p.shadow],
                    params: [p.corner.0, blur, p.corner.1, p.alpha],
                    extra: [0.0, 0.0, bw, bh],
                    viewport,
                    ..Default::default()
                };
                out.push(Draw::new(Pipe::Shadow, q, Tex::None));
            }
            if cutout && inp.person.is_none() {
                continue; // better nobody than the whole room
            }
            let q = Quad { rect: p.rect, uv, params: [p.corner.0, p.corner.1, 0.0, p.alpha], viewport, ..Default::default() };
            out.push(Draw { grade: Some(Grade::new(cs, cs.look, cutout)), person: cutout, ..Draw::new(Pipe::Camera, q, Tex::Camera) });
        }
    }

    // ---- caption, above everything
    let mut caption = None;
    if let Some((tw, th)) = sizes.caption {
        let r = caption_rect(&style.captions, w, h, (tw as f32, th as f32));
        caption = Some(r);
        // Whole pixels keep the letters sharp.
        let q = Quad {
            rect: [r.0.round(), r.1.round(), r.2, r.3],
            uv: [0.0, 0.0, 1.0, 1.0],
            params: [0.0, 0.0, 0.0, 1.0],
            viewport,
            ..Default::default()
        };
        out.push(Draw::new(Pipe::Sprite, q, Tex::Caption));
    }
    (out, caption)
}

/// The user's background picture, blurred and ready to use.
pub(crate) fn background_picture(path: &str, blur: f32) -> Option<image::RgbaImage> {
    let img = image::open(path).ok()?;
    let mut img = img.resize(2560, 2560, image::imageops::FilterType::Triangle).to_rgba8();
    if blur > 0.01 {
        let small = image::imageops::resize(&img, img.width() / 4, img.height() / 4, image::imageops::FilterType::Triangle);
        let small = image::imageops::blur(&small, blur * 12.0);
        img = image::imageops::resize(&small, img.width(), img.height(), image::imageops::FilterType::Triangle);
    }
    Some(img)
}
