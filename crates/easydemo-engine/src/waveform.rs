//! Loudness of a recording over time, for drawing the sound on the timeline.

use easydemo_core::project::{ProjectPaths, RecordingMeta};

use crate::media::pcm::{CHANNELS, SAMPLE_RATE};
use crate::media::reader::read_audio_pcm;

/// Values per second.
const RATE: usize = 100;
/// Quiet recordings are drawn up to this much taller, but silence stays flat.
const MAX_GAIN: f32 = 8.0;

#[derive(Default)]
pub struct Waveform {
    system: Vec<f32>,
    mic: Vec<f32>,
    gain: f32,
}

impl Waveform {
    /// Reads all the sound, so call it in the background. None when there is none.
    pub fn load(paths: &ProjectPaths, rec: &RecordingMeta) -> anyhow::Result<Option<Self>> {
        let read = |used: bool, path: std::path::PathBuf| -> anyhow::Result<Vec<f32>> {
            if used && path.exists() { Ok(peaks(&read_audio_pcm(&path)?)) } else { Ok(Vec::new()) }
        };
        let system = read(rec.has_system_audio, paths.system_audio())?;
        let mic = read(rec.has_mic, paths.mic())?;
        Ok((!system.is_empty() || !mic.is_empty()).then(|| Self::new(system, mic)))
    }

    fn new(system: Vec<f32>, mic: Vec<f32>) -> Self {
        let mut w = Self { system, mic, gain: 1.0 };
        let mut all: Vec<f32> = (0..w.system.len().max(w.mic.len())).map(|i| w.at(i, 1.0, 1.0)).collect();
        all.sort_by(f32::total_cmp);
        // Ignore the few loudest moments, like a cough.
        let loud = all.get(all.len() * 99 / 100).copied().unwrap_or(0.0);
        w.gain = (1.0 / loud.max(1e-6)).clamp(1.0, MAX_GAIN);
        w
    }

    fn at(&self, i: usize, system: f32, mic: f32) -> f32 {
        self.system.get(i).copied().unwrap_or(0.0) * system + self.mic.get(i).copied().unwrap_or(0.0) * mic
    }

    /// Height from 0 to 1 for the source seconds `from..to`, with the volumes applied.
    pub fn level(&self, from: f64, to: f64, system: f32, mic: f32) -> f32 {
        let (a, b) = (from.max(0.0) * RATE as f64, to.max(0.0) * RATE as f64);
        let v = if b - a >= 1.0 {
            (a as usize..(b.ceil() as usize).max(a as usize + 1)).map(|i| self.at(i, system, mic)).fold(0.0, f32::max)
        } else {
            // Zoomed in closer than the values: draw a line between them.
            let mid = (a + b) / 2.0;
            let (i, f) = (mid as usize, mid.fract() as f32);
            self.at(i, system, mic) * (1.0 - f) + self.at(i + 1, system, mic) * f
        };
        (v * self.gain).min(1.0)
    }
}

/// The loudest sample in each short slice of time.
fn peaks(pcm: &[f32]) -> Vec<f32> {
    pcm.chunks(SAMPLE_RATE as usize / RATE * CHANNELS).map(|c| c.iter().fold(0.0, |m, s| s.abs().max(m))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_the_sound() {
        // One second of silence, then one second at a fifth of full volume.
        let second = SAMPLE_RATE as usize * CHANNELS;
        let pcm: Vec<f32> = (0..second * 2).map(|i| if i < second { 0.0 } else { 0.2 }).collect();
        let w = Waveform::new(Vec::new(), peaks(&pcm));
        assert_eq!(w.mic.len(), 2 * RATE);
        assert_eq!(w.level(0.2, 0.8, 1.0, 1.0), 0.0);
        assert!((w.level(1.2, 1.8, 1.0, 1.0) - 1.0).abs() < 1e-3);
        // Lowering the microphone lowers the drawing, also when zoomed in.
        assert!((w.level(1.5, 1.501, 1.0, 0.5) - 0.5).abs() < 1e-3);
        assert_eq!(w.level(5.0, 6.0, 1.0, 1.0), 0.0);
    }

    #[test]
    fn silence_stays_flat() {
        let w = Waveform::new(vec![0.002; 300], Vec::new());
        assert!(w.level(0.0, 3.0, 1.0, 1.0) < 0.02);
    }
}
