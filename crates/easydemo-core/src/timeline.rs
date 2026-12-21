//! Timeline: clips (trim/cut/speed) and zoom segments.
//!
//! *Source time* is time in the raw recording. *Output time* is time in the edited video:
//! clips are played back-to-back, each at its own speed. Zoom segments live in source time
//! so they stay attached to the content when clips are trimmed or sped up.

use serde::{Deserialize, Serialize};

use crate::cursor::Click;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub struct Clip {
    pub id: u64,
    /// Source range [start, end) in seconds.
    pub start: f64,
    pub end: f64,
    pub speed: f64,
}

impl Clip {
    pub fn output_len(&self) -> f64 {
        (self.end - self.start).max(0.0) / self.speed.max(0.01)
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Default)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ZoomTarget {
    /// Follow the cursor, keeping it visible.
    #[default]
    Auto,
    /// Fixed point, normalized to the recording.
    Manual { x: f64, y: f64 },
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub struct ZoomSegment {
    pub id: u64,
    /// Source time range.
    pub start: f64,
    pub end: f64,
    /// Zoom factor (1 = no zoom).
    pub level: f64,
    pub target: ZoomTarget,
    /// Skip the animated transition.
    #[serde(default)]
    pub instant: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Timeline {
    pub source_duration: f64,
    pub clips: Vec<Clip>,
    pub zooms: Vec<ZoomSegment>,
    #[serde(default)]
    pub next_id: u64,
}

impl Default for Timeline {
    fn default() -> Self {
        Self::new(0.0)
    }
}

pub const DEFAULT_ZOOM: f64 = 2.0;
pub const MIN_ZOOM_LEN: f64 = 0.5;

impl Timeline {
    pub fn new(source_duration: f64) -> Self {
        Self {
            source_duration,
            clips: vec![Clip { id: 1, start: 0.0, end: source_duration, speed: 1.0 }],
            zooms: Vec::new(),
            next_id: 2,
        }
    }

    pub fn alloc_id(&mut self) -> u64 {
        let id = self.next_id.max(1);
        self.next_id = id + 1;
        id
    }

    pub fn output_duration(&self) -> f64 {
        self.clips.iter().map(Clip::output_len).sum()
    }

    /// Map output time → (clip index, source time).
    pub fn to_source(&self, t: f64) -> Option<(usize, f64)> {
        let mut acc = 0.0;
        for (i, c) in self.clips.iter().enumerate() {
            let len = c.output_len();
            if t < acc + len || i == self.clips.len() - 1 {
                let local = (t - acc).clamp(0.0, len);
                return Some((i, (c.start + local * c.speed).min(c.end)));
            }
            acc += len;
        }
        None
    }

    /// Map source time → output time. Returns None if the source time was cut out.
    pub fn to_output(&self, s: f64) -> Option<f64> {
        let mut acc = 0.0;
        for c in &self.clips {
            if s >= c.start && s <= c.end {
                return Some(acc + (s - c.start) / c.speed);
            }
            acc += c.output_len();
        }
        None
    }

    /// Output start time of clip `i`.
    pub fn clip_output_start(&self, i: usize) -> f64 {
        self.clips[..i].iter().map(Clip::output_len).sum()
    }

    /// Split the clip under output time `t`. Returns false when `t` is at a boundary.
    pub fn split_at(&mut self, t: f64) -> bool {
        let Some((i, s)) = self.to_source(t) else { return false };
        let c = self.clips[i];
        if s - c.start < 0.05 || c.end - s < 0.05 {
            return false;
        }
        let id = self.alloc_id();
        self.clips[i].end = s;
        self.clips.insert(i + 1, Clip { id, start: s, end: c.end, speed: c.speed });
        true
    }

    pub fn remove_clip(&mut self, id: u64) {
        if self.clips.len() > 1 {
            self.clips.retain(|c| c.id != id);
        }
    }

    pub fn zoom_at(&self, s: f64) -> Option<&ZoomSegment> {
        self.zooms.iter().find(|z| s >= z.start && s < z.end)
    }

    pub fn add_zoom(&mut self, start: f64, end: f64, level: f64, target: ZoomTarget) -> u64 {
        let id = self.alloc_id();
        self.zooms.push(ZoomSegment { id, start, end, level, target, instant: false });
        self.normalize_zooms();
        id
    }

    pub fn remove_zoom(&mut self, id: u64) {
        self.zooms.retain(|z| z.id != id);
    }

    /// Sort zooms and trim overlaps so segments never intersect.
    pub fn normalize_zooms(&mut self) {
        let dur = self.source_duration;
        for z in &mut self.zooms {
            z.start = z.start.clamp(0.0, dur);
            z.end = z.end.clamp(0.0, dur);
        }
        self.zooms.retain(|z| z.end - z.start >= 0.05);
        self.zooms.sort_by(|a, b| a.start.total_cmp(&b.start));
        for i in 1..self.zooms.len() {
            let prev_end = self.zooms[i - 1].end;
            if self.zooms[i].start < prev_end {
                self.zooms[i].start = prev_end;
            }
        }
        self.zooms.retain(|z| z.end - z.start >= 0.05);
    }

    /// Generate zoom segments from click activity (replacing existing auto ones).
    pub fn auto_zooms(&mut self, clicks: &[Click]) {
        self.zooms.clear();
        // The last moment usually holds the click on the Stop button.
        let last = self.source_duration - 0.6;
        let clicks: Vec<Click> = clicks.iter().copied().filter(|c| c.t < last).collect();
        let groups = group_clicks(&clicks, 2.5);
        for (start, end) in groups {
            let s = (start - 0.6).max(0.0);
            let mut e = (end + 1.8).min(self.source_duration);
            if e - s < 2.0 {
                e = (s + 2.0).min(self.source_duration);
            }
            self.add_zoom(s, e, DEFAULT_ZOOM, ZoomTarget::Auto);
        }
        // merge segments separated by tiny gaps so the camera doesn't bounce in/out
        let mut merged: Vec<ZoomSegment> = Vec::new();
        for z in self.zooms.drain(..) {
            if let Some(last) = merged.last_mut() {
                if z.start - last.end < 1.0 {
                    last.end = z.end;
                    continue;
                }
            }
            merged.push(z);
        }
        self.zooms = merged;
    }
}

fn group_clicks(clicks: &[Click], gap: f64) -> Vec<(f64, f64)> {
    let mut out: Vec<(f64, f64)> = Vec::new();
    for c in clicks {
        match out.last_mut() {
            Some(g) if c.t - g.1 <= gap => g.1 = c.t,
            _ => out.push((c.t, c.t)),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mapping_with_speed_and_cut() {
        let mut tl = Timeline::new(10.0);
        assert!(tl.split_at(4.0));
        assert!(tl.split_at(6.0));
        assert_eq!(tl.clips.len(), 3);
        let mid = tl.clips[1].id;
        tl.remove_clip(mid);
        assert!((tl.output_duration() - 8.0).abs() < 1e-9);
        assert_eq!(tl.to_output(5.0), None);
        let (_, s) = tl.to_source(5.0).unwrap();
        assert!((s - 7.0).abs() < 1e-9);
        tl.clips[1].speed = 2.0;
        assert!((tl.output_duration() - 6.0).abs() < 1e-9);
        let (_, s) = tl.to_source(5.0).unwrap();
        assert!((s - 8.0).abs() < 1e-9);
        assert!((tl.to_output(8.0).unwrap() - 5.0).abs() < 1e-9);
    }

    #[test]
    fn auto_zoom_groups() {
        let mut tl = Timeline::new(30.0);
        let c = |t| Click { t, x: 0.5, y: 0.5 };
        tl.auto_zooms(&[c(2.0), c(3.0), c(4.0), c(15.0)]);
        assert_eq!(tl.zooms.len(), 2);
        assert!(tl.zooms[0].start < 2.0 && tl.zooms[0].end > 4.0);
        assert!(tl.zooms[1].start < 15.0);
    }

    #[test]
    fn normalize_removes_overlap() {
        let mut tl = Timeline::new(10.0);
        tl.add_zoom(1.0, 4.0, 2.0, ZoomTarget::Auto);
        tl.add_zoom(3.0, 6.0, 2.0, ZoomTarget::Auto);
        assert_eq!(tl.zooms.len(), 2);
        assert!(tl.zooms[1].start >= tl.zooms[0].end);
    }

    #[test]
    fn stop_click_makes_no_zoom() {
        let mut tl = Timeline::new(10.0);
        tl.auto_zooms(&[Click { t: 9.8, x: 0.5, y: 0.95 }]);
        assert!(tl.zooms.is_empty());
    }
}
