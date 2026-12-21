//! Checking the camera and the microphone before recording. Nothing is saved.

pub use crate::sys::preview::{CameraPreview, MicMeter};

/// What a level meter shows: how loud it is now, and the loudest moment a little while ago.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Level {
    pub now: f32,
    pub recent: f32,
}

impl Level {
    /// Rises at once and falls slowly. `peak` is a sample value, `dt` the seconds since the last call.
    pub fn update(&mut self, peak: f32, dt: f32) {
        // Ears hear loudness in steps of dB: -50 dB is silence in a normal room.
        let v = ((20.0 * peak.max(1e-6).log10() + 50.0) / 50.0).clamp(0.0, 1.0);
        self.now = v.max(self.now - 1.6 * dt);
        self.recent = self.now.max(self.recent - 0.35 * dt);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn level_rises_fast_and_falls_slowly() {
        let mut l = Level::default();
        l.update(0.001, 0.03);
        assert_eq!(l, Level::default());
        l.update(0.1, 0.03);
        assert!((l.now - 0.6).abs() < 0.01 && l.recent == l.now);
        for _ in 0..10 {
            l.update(0.0, 0.03);
        }
        assert!(l.now < 0.2 && l.recent > 0.45, "{l:?}");
        l.update(1.0, 0.03);
        assert_eq!(l.now, 1.0);
        for _ in 0..200 {
            l.update(0.0, 0.03);
        }
        assert_eq!(l, Level::default());
    }
}
