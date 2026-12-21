//! Finds where someone is talking, to hide the camera during silence.

/// Samples of [`Speech`] per second.
const RATE: f64 = 50.0;
/// Show the camera this long before speech and keep it this long after.
const BEFORE: f64 = 0.45;
const AFTER: f64 = 1.2;
const FADE: f64 = 0.3;

/// Camera visibility (0..1) over time.
#[derive(Clone, Debug, Default)]
pub struct Speech {
    visible: Vec<f32>,
}

impl Speech {
    /// `pcm` is interleaved audio in -1..1.
    pub fn new(pcm: &[f32], channels: usize, sample_rate: f64) -> Self {
        let hop = (sample_rate / RATE) as usize * channels.max(1);
        let db: Vec<f32> = pcm
            .chunks(hop.max(1))
            .map(|c| 10.0 * (c.iter().map(|s| s * s).sum::<f32>() / c.len() as f32 + 1e-10).log10())
            .collect();
        if db.is_empty() {
            return Self::default();
        }
        // The room's own noise is the quiet end of the recording.
        let mut sorted = db.clone();
        sorted.sort_by(f32::total_cmp);
        let floor = sorted[sorted.len() / 10];
        let threshold = (floor + 12.0).clamp(-58.0, -32.0);
        // Needs 60 ms in a row, so clicks and taps don't count.
        let loud = |i: usize| (0..3).all(|k| db.get(i + k).is_some_and(|d| *d > threshold));
        let mut on = vec![false; db.len()];
        for i in (0..db.len()).filter(|i| loud(*i)) {
            let a = i.saturating_sub((BEFORE * RATE) as usize);
            let b = (i + (AFTER * RATE) as usize).min(db.len() - 1);
            on[a..=b].fill(true);
        }
        let step = (1.0 / (FADE * RATE)) as f32;
        let mut v = on[0] as u8 as f32;
        let visible = on
            .iter()
            .map(|on| {
                v = (v + if *on { step } else { -step }).clamp(0.0, 1.0);
                v
            })
            .collect();
        Self { visible }
    }

    pub fn visibility(&self, t: f64) -> f32 {
        if self.visible.is_empty() {
            return 1.0;
        }
        let v = self.visible[((t.max(0.0) * RATE) as usize).min(self.visible.len() - 1)];
        v * v * (3.0 - 2.0 * v)
    }
}

/// Parts of a recording with speech, for a recognizer: split at pauses, none longer than `max` seconds.
/// `pcm` is mono.
pub fn passages(pcm: &[f32], rate: f64, max: f64) -> Vec<(f64, f64)> {
    const PAD: f64 = 0.3;
    const GAP: f64 = 0.7;
    let hop = (rate / RATE) as usize;
    let db: Vec<f32> =
        pcm.chunks(hop.max(1)).map(|c| 10.0 * (c.iter().map(|s| s * s).sum::<f32>() / c.len() as f32 + 1e-10).log10()).collect();
    if db.is_empty() {
        return Vec::new();
    }
    let mut sorted = db.clone();
    sorted.sort_by(f32::total_cmp);
    let threshold = (sorted[sorted.len() / 10] + 10.0).clamp(-62.0, -34.0);
    let len = db.len() as f64 / RATE;
    let mut out: Vec<(f64, f64)> = Vec::new();
    for i in (0..db.len()).filter(|i| (0..3).all(|k| db.get(i + k).is_some_and(|d| *d > threshold))) {
        let t = i as f64 / RATE;
        match out.last_mut() {
            Some(p) if t - p.1 <= GAP => p.1 = t + 3.0 / RATE,
            _ => out.push((t, t + 3.0 / RATE)),
        }
    }
    // Cut long passages where it is quietest.
    let mut cut = Vec::new();
    for (mut a, b) in out {
        while b - a > max {
            let (lo, hi) = (((a + max * 0.6) * RATE) as usize, ((a + max) * RATE) as usize);
            let loud = |i: usize| db[i.saturating_sub(4)..(i + 5).min(db.len())].iter().sum::<f32>();
            let q = (lo..hi.min(db.len())).min_by(|x, y| loud(*x).total_cmp(&loud(*y))).unwrap_or(hi) as f64 / RATE;
            cut.push((a, q));
            a = q;
        }
        cut.push((a, b));
    }
    // A little room around each, without overlapping.
    let raw = cut.clone();
    for (i, p) in cut.iter_mut().enumerate() {
        let before = if i > 0 { (raw[i - 1].1 + raw[i].0) / 2.0 } else { 0.0 };
        let after = raw.get(i + 1).map_or(len, |n| (raw[i].1 + n.0) / 2.0);
        *p = ((p.0 - PAD).max(before), (p.1 + PAD).min(after));
    }
    cut
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hides_only_when_quiet() {
        let sr = 8000.0;
        // 3 s quiet, 2 s talking, 5 s quiet, with one short click at 8 s.
        let pcm: Vec<f32> = (0..(10.0 * sr) as usize)
            .map(|i| {
                let t = i as f64 / sr;
                let amp = if (3.0..5.0).contains(&t) { 0.1 } else if (8.0..8.02).contains(&t) { 0.5 } else { 0.001 };
                (amp * (t * 1400.0).sin()) as f32
            })
            .collect();
        let s = Speech::new(&pcm, 1, sr);
        assert!(s.visibility(1.0) < 0.01);
        assert!(s.visibility(3.0) > 0.95 && s.visibility(4.9) > 0.95 && s.visibility(5.8) > 0.95);
        assert!(s.visibility(7.0) < 0.01 && s.visibility(8.3) < 0.01);
    }

    #[test]
    fn no_audio_keeps_the_camera() {
        assert_eq!(Speech::new(&[], 2, 48000.0).visibility(1.0), 1.0);
    }

    #[test]
    fn passages_cover_speech_in_short_parts() {
        let sr = 8000.0;
        // Talking from 2 to 6 s and from 10 to 80 s, with a tiny pause at 45 s.
        let pcm: Vec<f32> = (0..(90.0 * sr) as usize)
            .map(|i| {
                let t = i as f64 / sr;
                let on = (2.0..6.0).contains(&t) || ((10.0..80.0).contains(&t) && !(45.0..45.3).contains(&t));
                (if on { 0.1 } else { 0.001 } * (t * 1400.0).sin()) as f32
            })
            .collect();
        let p = passages(&pcm, sr, 40.0);
        assert_eq!(p.len(), 3, "{p:?}");
        assert!((p[0].0 - 1.7).abs() < 0.1 && (p[0].1 - 6.3).abs() < 0.1);
        assert!((p[1].1 - 45.1).abs() < 0.4 && p[1].1 <= p[2].0, "{p:?}");
        assert!((p[2].1 - 80.3).abs() < 0.1);
        assert!(passages(&[], sr, 40.0).is_empty());
    }
}
