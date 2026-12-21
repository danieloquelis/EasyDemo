//! Cursor recording data and smoothing.

use serde::{Deserialize, Serialize};

use crate::spring::Spring2;

/// A cursor sample. Positions are normalized to the captured region:
/// (0,0) top-left, (1,1) bottom-right. Values outside 0..1 mean the cursor left the region.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub struct CursorSample {
    /// Seconds since the first screen frame.
    pub t: f64,
    pub x: f64,
    pub y: f64,
    /// Left mouse button held.
    #[serde(default)]
    pub down: bool,
    /// Cursor shape at this time.
    #[serde(default)]
    pub shape: CursorShape,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum CursorShape {
    #[default]
    Arrow,
    IBeam,
    PointingHand,
    OpenHand,
    ClosedHand,
    Crosshair,
    ResizeLeftRight,
    ResizeUpDown,
}

impl CursorShape {
    pub const ALL: [CursorShape; 8] = [
        CursorShape::Arrow,
        CursorShape::IBeam,
        CursorShape::PointingHand,
        CursorShape::OpenHand,
        CursorShape::ClosedHand,
        CursorShape::Crosshair,
        CursorShape::ResizeLeftRight,
        CursorShape::ResizeUpDown,
    ];
    pub fn index(self) -> usize {
        Self::ALL.iter().position(|s| *s == self).unwrap_or(0)
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub struct Click {
    pub t: f64,
    pub x: f64,
    pub y: f64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct CursorTrack {
    pub samples: Vec<CursorSample>,
}

impl CursorTrack {
    /// Mouse-down transitions.
    /// Clicks inside the recorded region.
    pub fn clicks(&self) -> Vec<Click> {
        let inside = |v: f64| (0.0..=1.0).contains(&v);
        let mut out = Vec::new();
        let mut prev = false;
        for s in &self.samples {
            if s.down && !prev && inside(s.x) && inside(s.y) {
                out.push(Click { t: s.t, x: s.x, y: s.y });
            }
            prev = s.down;
        }
        out
    }

    /// Linearly interpolated raw position at `t`.
    pub fn raw_at(&self, t: f64) -> Option<(f64, f64, CursorShape)> {
        let s = &self.samples;
        if s.is_empty() {
            return None;
        }
        let i = s.partition_point(|p| p.t <= t);
        if i == 0 {
            return Some((s[0].x, s[0].y, s[0].shape));
        }
        if i >= s.len() {
            let l = s[s.len() - 1];
            return Some((l.x, l.y, l.shape));
        }
        let a = s[i - 1];
        let b = s[i];
        let span = (b.t - a.t).max(1e-9);
        let f = ((t - a.t) / span).clamp(0.0, 1.0);
        Some((a.x + (b.x - a.x) * f, a.y + (b.y - a.y) * f, a.shape))
    }
}

/// Cursor state used by the renderer at a given time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CursorFrame {
    pub x: f64,
    pub y: f64,
    pub shape: CursorShape,
    /// 0..1 visibility (idle hiding).
    pub opacity: f32,
    /// Scale multiplier from click bounce (1 = normal).
    pub press_scale: f32,
    /// Most recent click within the ripple window: (x, y, progress 0..1).
    pub ripple: Option<(f64, f64, f32)>,
}

/// Precomputed smoothed cursor path sampled at a fixed rate.
#[derive(Clone, Debug, Default)]
pub struct SmoothedCursor {
    rate: f64,
    points: Vec<(f64, f64)>,
    track: CursorTrack,
    clicks: Vec<Click>,
}

pub const RIPPLE_SECONDS: f64 = 0.6;
const IDLE_HIDE_AFTER: f64 = 1.6;

/// Bend the smoothed path so it passes exactly through every click.
fn land_on_clicks(points: &mut [(f64, f64)], clicks: &[Click], rate: f64) {
    const BEFORE: f64 = 0.25;
    const AFTER: f64 = 0.3;
    let ease = |p: f64| p * p * (3.0 - 2.0 * p);
    // Measure all errors first: windows of quick clicks overlap.
    let index = |t: f64| ((t * rate).round() as usize).min(points.len() - 1);
    let errors: Vec<_> = clicks.iter().map(|c| (c.x - points[index(c.t)].0, c.y - points[index(c.t)].1)).collect();
    let (mut lo, n) = (0, points.len());
    for i in 0..n {
        let t = i as f64 / rate;
        while lo < clicks.len() && clicks[lo].t + AFTER < t {
            lo += 1;
        }
        // Blend between the clicks on either side.
        let prev = clicks[lo..].iter().rposition(|c| c.t <= t).map(|k| lo + k);
        let next = prev.map_or(lo, |k| k + 1);
        let wp = prev.map_or(0.0, |k| {
            let span = clicks.get(next).map_or(AFTER, |c| (c.t - clicks[k].t).min(AFTER)).max(1e-6);
            1.0 - ease(((t - clicks[k].t) / span).clamp(0.0, 1.0))
        });
        let wn = clicks.get(next).map_or(0.0, |c| {
            let span = prev.map_or(BEFORE, |k| (c.t - clicks[k].t).min(BEFORE)).max(1e-6);
            ease((1.0 - (c.t - t) / span).clamp(0.0, 1.0))
        });
        for (k, w) in [(prev, wp), (Some(next), wn)] {
            if let Some(e) = k.and_then(|k| errors.get(k)).filter(|_| w > 0.0) {
                points[i].0 += e.0 * w;
                points[i].1 += e.1 * w;
            }
        }
    }
}

impl SmoothedCursor {
    /// `smoothing` in 0..1. 0 returns the raw path.
    pub fn new(track: &CursorTrack, smoothing: f32, duration: f64) -> Self {
        let rate = 240.0;
        let n = ((duration.max(0.0) * rate).ceil() as usize) + 2;
        let mut points = Vec::with_capacity(n);
        let clicks = track.clicks();
        if track.samples.is_empty() {
            return Self { rate, points, track: track.clone(), clicks };
        }
        let s = smoothing.clamp(0.0, 1.0) as f64;
        // Map smoothing to spring stiffness: higher smoothing → softer spring.
        let stiffness = 1400.0 * (1.0 - s).powi(2) + 90.0;
        let (x0, y0, _) = track.raw_at(0.0).unwrap();
        let mut spring = Spring2::new(x0, y0, stiffness, 1.0);
        let dt = 1.0 / rate;
        // A critically damped spring trails a moving target by 2/omega seconds. Read the path that
        // much ahead, so the pointer has arrived when a click happens.
        let lead = if s <= 0.001 { 0.0 } else { 2.0 / stiffness.sqrt() };
        for i in 0..n {
            let t = i as f64 * dt + lead;
            let (tx, ty, _) = track.raw_at(t).unwrap();
            if s <= 0.001 {
                points.push((tx, ty));
                continue;
            }
            spring.step(tx, ty, dt);
            points.push((spring.x.pos, spring.y.pos));
        }
        if s > 0.001 {
            land_on_clicks(&mut points, &clicks, rate);
        }
        Self { rate, points, track: track.clone(), clicks }
    }

    pub fn is_empty(&self) -> bool {
        self.points.is_empty()
    }

    pub fn position(&self, t: f64) -> Option<(f64, f64)> {
        if self.points.is_empty() {
            return None;
        }
        let f = (t.max(0.0) * self.rate).min((self.points.len() - 1) as f64);
        let i = f.floor() as usize;
        let j = (i + 1).min(self.points.len() - 1);
        let a = self.points[i];
        let b = self.points[j];
        let k = f - i as f64;
        Some((a.0 + (b.0 - a.0) * k, a.1 + (b.1 - a.1) * k))
    }

    pub fn clicks(&self) -> &[Click] {
        &self.clicks
    }

    pub fn frame(&self, t: f64, style: &crate::style::CursorStyle) -> Option<CursorFrame> {
        let (x, y) = self.position(t)?;
        let (rx, ry, shape) = self.track.raw_at(t)?;

        // Hide the cursor while it is outside the recorded region (window / area capture),
        // fading over a small margin so it doesn't pop at the edge.
        let outside = (-rx).max(rx - 1.0).max(-ry).max(ry - 1.0).max(0.0);
        let mut opacity = (1.0 - (outside / 0.01) as f32).clamp(0.0, 1.0);
        if opacity <= 0.0 {
            return None;
        }
        if style.hide_when_idle {
            let idle = self.idle_time(t);
            if idle > IDLE_HIDE_AFTER {
                opacity *= (1.0 - ((idle - IDLE_HIDE_AFTER) / 0.3) as f32).clamp(0.0, 1.0);
            }
        }

        let mut press_scale = 1.0f32;
        let mut ripple = None;
        let i = self.clicks.partition_point(|c| c.t <= t);
        if i > 0 {
            let c = self.clicks[i - 1];
            let dt = t - c.t;
            if style.click_bounce && dt < 0.3 {
                // quick dip to 0.8 and back
                let p = (dt / 0.3) as f32;
                press_scale = 1.0 - 0.2 * (p * std::f32::consts::PI).sin();
            }
            if style.click_effect && dt < RIPPLE_SECONDS {
                ripple = Some((c.x, c.y, (dt / RIPPLE_SECONDS) as f32));
            }
        }
        Some(CursorFrame { x, y, shape, opacity, press_scale, ripple })
    }

    fn idle_time(&self, t: f64) -> f64 {
        let s = &self.track.samples;
        let i = s.partition_point(|p| p.t <= t);
        if i == 0 {
            return 0.0;
        }
        let cur = s[i - 1];
        let mut j = i - 1;
        while j > 0 {
            let p = s[j - 1];
            if (p.x - cur.x).abs() > 1e-4 || (p.y - cur.y).abs() > 1e-4 || p.down != cur.down {
                return t - s[j].t;
            }
            j -= 1;
        }
        t - s[0].t
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track() -> CursorTrack {
        CursorTrack {
            samples: vec![
                CursorSample { t: 0.0, x: 0.1, y: 0.1, down: false, shape: CursorShape::Arrow },
                CursorSample { t: 1.0, x: 0.9, y: 0.9, down: false, shape: CursorShape::Arrow },
                CursorSample { t: 1.1, x: 0.9, y: 0.9, down: true, shape: CursorShape::Arrow },
                CursorSample { t: 1.2, x: 0.9, y: 0.9, down: false, shape: CursorShape::Arrow },
            ],
        }
    }

    #[test]
    fn hidden_outside_region() {
        let tr = CursorTrack {
            samples: vec![
                CursorSample { t: 0.0, x: -0.2, y: 0.5, down: false, shape: CursorShape::Arrow },
                CursorSample { t: 1.0, x: 0.5, y: 0.5, down: false, shape: CursorShape::Arrow },
            ],
        };
        let sm = SmoothedCursor::new(&tr, 0.5, 2.0);
        let st = crate::style::CursorStyle::default();
        assert!(sm.frame(0.1, &st).is_none());
        assert!(sm.frame(1.5, &st).is_some());
    }

    #[test]
    fn smoothed_pointer_is_on_target_when_it_clicks() {
        // A quick flick that clicks 30 ms after arriving.
        let s = |t, x, down| CursorSample { t, x, y: 0.5, down, shape: CursorShape::Arrow };
        let track = CursorTrack { samples: vec![s(0.0, 0.1, false), s(1.0, 0.1, false), s(1.2, 0.9, false), s(1.23, 0.9, true)] };
        let x = SmoothedCursor::new(&track, 0.5, 3.0).position(1.23).unwrap().0;
        assert!((x - 0.9).abs() < 0.005, "{x}");
    }

    #[test]
    fn clicks_detected() {
        let c = track().clicks();
        assert_eq!(c.len(), 1);
        assert!((c[0].t - 1.1).abs() < 1e-9);
    }

    #[test]
    fn smoothing_converges() {
        let sm = SmoothedCursor::new(&track(), 0.5, 4.0);
        let (x, y) = sm.position(3.9).unwrap();
        assert!((x - 0.9).abs() < 0.01 && (y - 0.9).abs() < 0.01, "{x} {y}");
        // Smoothing must not make the pointer trail the real one.
        let (x, _) = sm.position(0.5).unwrap();
        let (raw, _, _) = track().raw_at(0.5).unwrap();
        assert!((x - raw).abs() < 0.04, "{x} vs {raw}");
    }

    #[test]
    fn raw_when_no_smoothing() {
        let sm = SmoothedCursor::new(&track(), 0.0, 2.0);
        let (x, _) = sm.position(0.5).unwrap();
        assert!((x - 0.5).abs() < 0.01);
    }
}
