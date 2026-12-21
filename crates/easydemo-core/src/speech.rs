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
}
