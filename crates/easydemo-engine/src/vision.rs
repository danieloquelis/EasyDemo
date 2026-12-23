//! On-device analysis of the camera picture: person mask and face position.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};

use serde::{Deserialize, Serialize};

use crate::media::{Frame, VideoReader};
use crate::render::Mask;

pub use crate::sys::vision::{FaceFinder, PersonMask};

/// A camera picture together with the mask made from it.
#[derive(Clone)]
pub struct MaskedFrame {
    pub frame: Frame,
    pub mask: Mask,
}

unsafe impl Send for MaskedFrame {}

/// Runs [`PersonMask`] on its own thread, one picture at a time.
pub struct PersonWorker {
    jobs: Sender<Frame>,
    done: Receiver<Option<MaskedFrame>>,
    busy: bool,
    latest: Option<MaskedFrame>,
    /// Set when the model has loaded (or failed to), which can take seconds on Windows.
    loaded: Arc<AtomicBool>,
}

impl PersonWorker {
    pub fn new() -> anyhow::Result<Self> {
        let (jobs, todo) = channel::<Frame>();
        let (send, done) = channel();
        let loaded = Arc::new(AtomicBool::new(false));
        let flag = loaded.clone();
        std::thread::Builder::new().name("person-mask".into()).spawn(move || {
            let person = PersonMask::new();
            flag.store(true, Ordering::Release);
            let mut person = match person {
                Ok(p) => p,
                Err(e) => return log::warn!("person mask: {e:#}"),
            };
            for frame in todo {
                let out = match crate::util::pooled(|| person.mask(&frame.buffer)) {
                    Ok(mask) => Some(MaskedFrame { frame, mask }),
                    Err(e) => {
                        log::warn!("{e:#}");
                        None
                    }
                };
                if send.send(out).is_err() {
                    break;
                }
            }
        })?;
        Ok(Self { jobs, done, busy: false, latest: None, loaded })
    }

    /// True while the model is still loading: asking for a mask now would wait for it.
    pub fn is_loading(&self) -> bool {
        !self.loaded.load(Ordering::Acquire)
    }

    fn finish(&mut self, out: Option<MaskedFrame>) {
        self.busy = false;
        if out.is_some() {
            self.latest = out;
        }
    }

    fn start(&mut self, frame: &Frame) {
        self.busy = self.jobs.send(frame.clone()).is_ok();
    }

    /// The mask for exactly this picture.
    pub fn exact(&mut self, frame: &Frame) -> Option<MaskedFrame> {
        while self.busy {
            let out = self.done.recv().ok().flatten();
            self.finish(out);
        }
        if self.latest.as_ref().is_none_or(|m| m.frame.pts != frame.pts) {
            self.start(frame);
            let out = self.done.recv().ok().flatten();
            self.finish(out);
        }
        self.latest.clone().filter(|m| m.frame.pts == frame.pts)
    }

    /// For playback: the newest finished picture, up to `max_lag` seconds old, without waiting.
    pub fn live(&mut self, frame: &Frame, max_lag: f64) -> Option<MaskedFrame> {
        while let Ok(out) = self.done.try_recv() {
            self.finish(out);
        }
        match &self.latest {
            Some(m) if (0.0..=max_lag).contains(&(frame.pts - m.frame.pts)) => {}
            _ => return self.exact(frame),
        }
        if !self.busy && self.latest.as_ref().is_some_and(|m| m.frame.pts != frame.pts) {
            self.start(frame);
        }
        self.latest.clone()
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
struct FaceSample {
    t: f64,
    /// Center and height, 0..1 with a top-left origin.
    x: f32,
    y: f32,
    h: f32,
}

/// Smoothed face position over the camera video.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct FaceTrack {
    samples: Vec<FaceSample>,
}

const FACES_PER_SECOND: f64 = 6.0;

impl FaceTrack {
    /// Read the saved analysis next to the camera video, or make it. This decodes the whole video,
    /// so don't call it on the UI thread.
    pub fn load_or_analyze(camera: &Path) -> anyhow::Result<Self> {
        let cache = camera.with_file_name("faces.json");
        if let Some(t) = std::fs::read(&cache).ok().and_then(|d| serde_json::from_slice(&d).ok()) {
            return Ok(t);
        }
        let track = Self::analyze(camera)?;
        std::fs::write(&cache, serde_json::to_vec(&track)?).ok();
        Ok(track)
    }

    fn analyze(camera: &Path) -> anyhow::Result<Self> {
        let mut reader = VideoReader::open(camera, 0.0)?;
        let mut finder = FaceFinder::new()?;
        let mut samples: Vec<FaceSample> = Vec::new();
        let mut next = 0.0;
        while let Some(frame) = reader.next_frame()? {
            if frame.pts + 1e-3 < next {
                continue;
            }
            next = frame.pts + 1.0 / FACES_PER_SECOND;
            // The largest face is the presenter.
            if let Some((x, y, h)) = crate::util::pooled(|| finder.largest(&frame.buffer)) {
                samples.push(FaceSample { t: frame.pts, x, y, h });
            }
        }
        Ok(Self { samples })
    }

    /// Face center and height at `t`, averaged over about a second so the picture moves calmly.
    pub fn at(&self, t: f64) -> Option<(f32, f32, f32)> {
        const SPREAD: f64 = 0.45;
        let from = self.samples.partition_point(|s| s.t < t - 3.0 * SPREAD);
        let mut sum = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
        for s in self.samples[from..].iter().take_while(|s| s.t <= t + 3.0 * SPREAD) {
            let d = (s.t - t) / SPREAD;
            let w = (-0.5 * d * d).exp();
            sum = (sum.0 + w * s.x as f64, sum.1 + w * s.y as f64, sum.2 + w * s.h as f64, sum.3 + w);
        }
        if sum.3 > 1e-6 {
            return Some(((sum.0 / sum.3) as f32, (sum.1 / sum.3) as f32, (sum.2 / sum.3) as f32));
        }
        // Nobody in view right now: stay where the face was last seen.
        let last = from.checked_sub(1).and_then(|i| self.samples.get(i)).or_else(|| self.samples.first())?;
        Some((last.x, last.y, last.h))
    }

    pub fn is_empty(&self) -> bool {
        self.samples.is_empty()
    }
}
