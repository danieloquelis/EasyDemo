//! Virtual camera: animates zoom level and focus point across the recording.

use crate::cursor::SmoothedCursor;
use crate::spring::Spring;
use crate::style::ScreenMotion;
use crate::timeline::{Timeline, ZoomTarget};

/// Camera state in normalized recording coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CameraFrame {
    /// Visible center, normalized 0..1.
    pub cx: f64,
    pub cy: f64,
    /// 1 = whole recording visible.
    pub zoom: f64,
    /// Rate of change, used for motion blur: (dcx/dt, dcy/dt, dzoom/dt).
    pub velocity: (f64, f64, f64),
}

impl CameraFrame {
    pub const IDENTITY: CameraFrame = CameraFrame { cx: 0.5, cy: 0.5, zoom: 1.0, velocity: (0.0, 0.0, 0.0) };

    /// Visible rect in normalized coordinates (x, y, w, h).
    pub fn visible_rect(&self) -> (f64, f64, f64, f64) {
        let w = 1.0 / self.zoom;
        (self.cx - w / 2.0, self.cy - w / 2.0, w, w)
    }
}

const RATE: f64 = 120.0;
/// Fraction of the visible area (per side) the cursor may approach before the camera follows.
const FOLLOW_MARGIN: f64 = 0.22;
/// Clicks get closer to the middle than plain movement does.
const CLICK_MARGIN: f64 = 0.36;
/// Start moving toward a click this long before it happens, so it is in view in time.
const CLICK_LEAD: f64 = 0.75;
/// Look this far ahead on the pointer path.
const MOVE_LEAD: f64 = 0.25;
/// While following, the pointer stays at least this far (fraction of the view) from the edge.
const KEEP_IN_VIEW: f64 = 0.1;
/// Speed limit for that correction, in recording widths per second.
const KEEP_SPEED: f64 = 3.0;

#[derive(Clone, Debug, Default)]
pub struct CameraTrack {
    frames: Vec<CameraFrame>,
}

impl CameraTrack {
    pub fn compute(timeline: &Timeline, cursor: &SmoothedCursor, motion: ScreenMotion) -> Self {
        let dur = timeline.source_duration.max(0.0);
        let n = (dur * RATE).ceil() as usize + 2;
        let dt = 1.0 / RATE;
        let (zoom_k, pan_k) = match motion {
            ScreenMotion::Focused => (75.0, 60.0),
            ScreenMotion::Smooth => (38.0, 30.0),
        };
        let mut zoom = Spring::new(1.0, zoom_k, 1.0);
        let mut cx = Spring::new(0.5, pan_k, 1.0);
        let mut cy = Spring::new(0.5, pan_k, 1.0);
        let mut follow: Option<(f64, f64)> = None;
        let mut active_id: Option<u64> = None;
        let mut frames = Vec::with_capacity(n);
        let mut prev = CameraFrame::IDENTITY;

        for i in 0..n {
            let t = i as f64 * dt;
            let seg = timeline.zoom_at(t).copied();
            let (tz, tx, ty, instant) = match seg {
                Some(z) => {
                    let level = z.level.max(1.0);
                    let (px, py) = match z.target {
                        ZoomTarget::Manual { x, y } => {
                            follow = None;
                            (x, y)
                        }
                        ZoomTarget::Auto => {
                            // Upcoming clicks come first, then where the pointer is about to be.
                            let clicks = cursor.clicks();
                            let next = clicks.get(clicks.partition_point(|c| c.t < t));
                            let next = next.filter(|c| c.t - t <= CLICK_LEAD && c.t <= z.end);
                            let ((mx, my), margin) = match next {
                                Some(c) => ((c.x, c.y), CLICK_MARGIN),
                                None => (cursor.position((t + MOVE_LEAD).min(z.end)).unwrap_or((0.5, 0.5)), FOLLOW_MARGIN),
                            };
                            // A pointer outside the recorded window isn't worth following.
                            let inside = (0.0..=1.0).contains(&mx) && (0.0..=1.0).contains(&my);
                            let half = 0.5 / level;
                            let f = if !inside {
                                follow.unwrap_or((0.5, 0.5))
                            } else if active_id != Some(z.id) || follow.is_none() {
                                (mx, my)
                            } else {
                                let (mut fx, mut fy) = follow.unwrap();
                                let inner = half * (1.0 - 2.0 * margin);
                                if mx > fx + inner {
                                    fx = mx - inner;
                                } else if mx < fx - inner {
                                    fx = mx + inner;
                                }
                                if my > fy + inner {
                                    fy = my - inner;
                                } else if my < fy - inner {
                                    fy = my + inner;
                                }
                                (fx, fy)
                            };
                            let f = (f.0.clamp(half, 1.0 - half), f.1.clamp(half, 1.0 - half));
                            follow = Some(f);
                            f
                        }
                    };
                    let half = 0.5 / level;
                    let entering = active_id != Some(z.id);
                    active_id = Some(z.id);
                    (level, px.clamp(half, 1.0 - half), py.clamp(half, 1.0 - half), z.instant && entering)
                }
                None => {
                    let was_instant = active_id
                        .and_then(|id| timeline.zooms.iter().find(|z| z.id == id))
                        .map(|z| z.instant)
                        .unwrap_or(false);
                    active_id = None;
                    follow = None;
                    (1.0, 0.5, 0.5, was_instant)
                }
            };
            if instant {
                zoom.snap(tz);
                cx.snap(tx);
                cy.snap(ty);
            } else {
                zoom.step(tz, dt);
                cx.step(tx, dt);
                cy.step(ty, dt);
            }
            let z = zoom.pos.max(1.0);
            let half = 0.5 / z;
            // Moving early must not leave the pointer behind.
            if seg.is_some_and(|s| matches!(s.target, ZoomTarget::Auto)) {
                if let Some((mx, my)) = cursor.position(t) {
                    if (0.0..=1.0).contains(&mx) && (0.0..=1.0).contains(&my) {
                        let reach = half * (1.0 - 2.0 * KEEP_IN_VIEW);
                        let limit = KEEP_SPEED * dt;
                        for (s, m) in [(&mut cx, mx), (&mut cy, my)] {
                            let c = s.pos.clamp(half, 1.0 - half);
                            let off = c.clamp(m - reach, m + reach).clamp(half, 1.0 - half) - c;
                            s.pos = c + off.clamp(-limit, limit);
                        }
                    }
                }
            }
            let fx = cx.pos.clamp(half, 1.0 - half);
            let fy = cy.pos.clamp(half, 1.0 - half);
            let velocity = if i == 0 { (0.0, 0.0, 0.0) } else { ((fx - prev.cx) / dt, (fy - prev.cy) / dt, (z - prev.zoom) / dt) };
            let f = CameraFrame { cx: fx, cy: fy, zoom: z, velocity };
            frames.push(f);
            prev = f;
        }
        Self { frames }
    }

    pub fn at(&self, t: f64) -> CameraFrame {
        if self.frames.is_empty() {
            return CameraFrame::IDENTITY;
        }
        let f = (t.max(0.0) * RATE).min((self.frames.len() - 1) as f64);
        let i = f.floor() as usize;
        let j = (i + 1).min(self.frames.len() - 1);
        let k = f - i as f64;
        let a = self.frames[i];
        let b = self.frames[j];
        let l = |x: f64, y: f64| x + (y - x) * k;
        CameraFrame {
            cx: l(a.cx, b.cx),
            cy: l(a.cy, b.cy),
            zoom: l(a.zoom, b.zoom),
            velocity: (l(a.velocity.0, b.velocity.0), l(a.velocity.1, b.velocity.1), l(a.velocity.2, b.velocity.2)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cursor::{CursorSample, CursorShape, CursorTrack};

    #[test]
    fn zooms_in_and_out() {
        let mut tl = Timeline::new(10.0);
        tl.add_zoom(2.0, 6.0, 2.0, ZoomTarget::Manual { x: 0.8, y: 0.8 });
        let track = CursorTrack {
            samples: vec![CursorSample { t: 0.0, x: 0.5, y: 0.5, down: false, shape: CursorShape::Arrow }],
        };
        let cur = SmoothedCursor::new(&track, 0.0, 10.0);
        let cam = CameraTrack::compute(&tl, &cur, ScreenMotion::Smooth);
        assert!((cam.at(1.0).zoom - 1.0).abs() < 1e-6);
        let mid = cam.at(5.5);
        assert!((mid.zoom - 2.0).abs() < 0.02, "{mid:?}");
        // clamped to stay inside the recording: half = 0.25 → max center 0.75
        assert!((mid.cx - 0.75).abs() < 0.02);
        assert!((cam.at(9.9).zoom - 1.0).abs() < 0.02);
    }

    #[test]
    fn ignores_cursor_outside_recording() {
        let mut tl = Timeline::new(10.0);
        tl.add_zoom(0.0, 10.0, 2.0, ZoomTarget::Auto);
        let sample = |t, x, y| CursorSample { t, x, y, down: false, shape: CursorShape::Arrow };
        let cam = |samples| CameraTrack::compute(&tl, &SmoothedCursor::new(&CursorTrack { samples }, 0.0, 10.0), ScreenMotion::Focused);
        // Never inside: stay centered.
        let f = cam(vec![sample(0.0, 1.6, 1.4)]).at(8.0);
        assert!((f.cx - 0.5).abs() < 0.01 && (f.cy - 0.5).abs() < 0.01, "{f:?}");
        // Leaves the window: hold the last view instead of running to the corner.
        let f = cam(vec![sample(0.0, 0.3, 0.3), sample(4.0, 0.3, 0.3), sample(4.01, 3.0, 3.0)]).at(9.0);
        assert!(f.cx < 0.5 && f.cy < 0.5, "{f:?}");
    }

    #[test]
    fn clicks_and_pointer_are_in_view() {
        let s = |t, x, y, down| CursorSample { t, x, y, down, shape: CursorShape::Arrow };
        // Corner to corner in 0.4 s with a click right after arriving, there and back.
        let track = CursorTrack {
            samples: vec![
                s(0.0, 0.1, 0.1, false), s(2.0, 0.1, 0.1, true), s(2.1, 0.1, 0.1, false), s(3.6, 0.1, 0.1, false),
                s(4.0, 0.9, 0.9, false), s(4.05, 0.9, 0.9, true), s(4.15, 0.9, 0.9, false), s(5.6, 0.9, 0.9, false),
                s(6.0, 0.1, 0.9, false), s(6.05, 0.1, 0.9, true), s(6.15, 0.1, 0.9, false),
            ],
        };
        let cur = SmoothedCursor::new(&track, 0.5, 10.0);
        let mut tl = Timeline::new(10.0);
        tl.auto_zooms(cur.clicks());
        assert_eq!(tl.zooms.len(), 1);
        for motion in [ScreenMotion::Smooth, ScreenMotion::Focused] {
        let cam = CameraTrack::compute(&tl, &cur, motion);
        let inside = |(x, y, w, h): (f64, f64, f64, f64), px: f64, py: f64, pad: f64| {
            px >= x + pad && px <= x + w - pad && py >= y + pad && py <= y + h - pad
        };
        for c in cur.clicks() {
            assert!(cam.at(c.t).zoom > 1.8, "not zoomed at {}: {:?}", c.t, cam.at(c.t));
            assert!(inside(cam.at(c.t).visible_rect(), c.x, c.y, 0.04), "click at {} is off: {:?}", c.t, cam.at(c.t));
        }
        let mut i = tl.zooms[0].start;
        while i < tl.zooms[0].end {
            let (x, y) = cur.position(i).unwrap();
            assert!(inside(cam.at(i).visible_rect(), x, y, 0.0), "pointer lost at {i}: {x},{y} {:?}", cam.at(i));
            i += 1.0 / 60.0;
        }
        // No jumps: at most a few percent of the recording per frame.
        for k in 1..600 {
            let (a, b) = (cam.at((k - 1) as f64 / 60.0), cam.at(k as f64 / 60.0));
            assert!((a.cx - b.cx).abs() < 0.06 && (a.cy - b.cy).abs() < 0.06, "jump at {k}");
        }
        }
    }

    #[test]
    fn auto_follows_cursor() {
        let mut tl = Timeline::new(10.0);
        tl.add_zoom(0.0, 10.0, 2.0, ZoomTarget::Auto);
        let track = CursorTrack {
            samples: vec![
                CursorSample { t: 0.0, x: 0.3, y: 0.3, down: false, shape: CursorShape::Arrow },
                CursorSample { t: 4.0, x: 0.3, y: 0.3, down: false, shape: CursorShape::Arrow },
                CursorSample { t: 5.0, x: 0.9, y: 0.9, down: false, shape: CursorShape::Arrow },
            ],
        };
        let cur = SmoothedCursor::new(&track, 0.0, 10.0);
        let cam = CameraTrack::compute(&tl, &cur, ScreenMotion::Smooth);
        let a = cam.at(3.5);
        let b = cam.at(9.0);
        assert!(b.cx > a.cx + 0.2, "{a:?} {b:?}");
        let (x, y, w, h) = b.visible_rect();
        assert!(0.9 >= x && 0.9 <= x + w && 0.9 >= y && 0.9 <= y + h);
    }
}
