//! Video and sound files: what they hold, and reading them at any time.

use std::path::Path;

use crate::render::Picture;

pub use crate::sys::pcm::PcmFormat;
pub use crate::sys::reader::{MediaInfo, VideoReader, media_info, read_audio_pcm};
pub use crate::sys::writer::AssetWriter;

pub const SAMPLE_RATE: f64 = 48_000.0;
pub const CHANNELS: usize = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoCodec {
    H264,
    Hevc,
}

/// How the screen is recorded. Many Windows PCs can't play HEVC without buying an extension.
pub const SCREEN_CODEC: VideoCodec = if cfg!(target_os = "macos") { VideoCodec::Hevc } else { VideoCodec::H264 };

#[derive(Clone, Copy, Debug)]
pub struct VideoSettings {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub codec: VideoCodec,
    pub bitrate: u64,
    /// Real-time source (capture) vs. offline (export).
    pub realtime: bool,
    /// Attach a BGRA pixel-buffer adaptor (export) instead of appending sample buffers (capture).
    pub adaptor: bool,
    /// The frames hold sRGB values: tag the file so every player shows the same colors.
    pub srgb: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct AudioSettings {
    pub sample_rate: f64,
    pub channels: u32,
    pub bitrate: u32,
    pub realtime: bool,
}

impl Default for AudioSettings {
    fn default() -> Self {
        Self { sample_rate: 48_000.0, channels: 2, bitrate: 192_000, realtime: true }
    }
}

pub fn bitrate_for(width: u32, height: u32, fps: u32, factor: f64) -> u64 {
    ((width as f64 * height as f64 * fps as f64 * factor) as u64).clamp(12_000_000, 160_000_000)
}

/// A decoded video frame.
#[derive(Clone)]
pub struct Frame {
    pub pts: f64,
    pub buffer: Picture,
}

// The pictures are only passed between threads, never changed by two at once.
unsafe impl Send for Frame {}

/// Provides "the frame visible at time t" for monotonically increasing t, reopening the
/// reader when seeking backwards or far forward.
pub struct FrameCursor {
    path: std::path::PathBuf,
    reader: Option<VideoReader>,
    current: Option<Frame>,
    next: Option<Frame>,
    eof: bool,
}

impl FrameCursor {
    pub fn new(path: &Path) -> Self {
        Self { path: path.to_path_buf(), reader: None, current: None, next: None, eof: false }
    }

    fn reopen(&mut self, t: f64) -> anyhow::Result<()> {
        self.reader = Some(VideoReader::open(&self.path, (t - 0.05).max(0.0))?);
        self.current = None;
        self.next = None;
        self.eof = false;
        Ok(())
    }

    pub fn frame_at(&mut self, t: f64) -> anyhow::Result<Option<&Frame>> {
        let need_reopen = match (&self.reader, &self.current) {
            (None, _) => true,
            (Some(_), Some(cur)) => t + 1e-4 < cur.pts || t - cur.pts > 3.0,
            (Some(_), None) => false,
        };
        if need_reopen {
            self.reopen(t)?;
        }
        loop {
            if self.next.is_none() && !self.eof {
                self.next = self.reader.as_mut().unwrap().next_frame()?;
                if self.next.is_none() {
                    self.eof = true;
                }
            }
            match &self.next {
                Some(n) if n.pts <= t + 1e-4 || self.current.is_none() => {
                    self.current = self.next.take();
                }
                _ => break,
            }
        }
        Ok(self.current.as_ref())
    }
}
