//! On-device analysis of the camera picture (Apple Vision): person mask and face position.

use std::path::Path;
use std::sync::mpsc::{Receiver, Sender, channel};

use anyhow::{Context as _, anyhow};
use objc2::AnyThread;
use objc2::rc::Retained;
use objc2_core_video::{CVPixelBuffer, kCVPixelFormatType_OneComponent8};
use objc2_foundation::NSArray;
use objc2_vision::{
    VNDetectFaceRectanglesRequest, VNGeneratePersonSegmentationRequest, VNGeneratePersonSegmentationRequestQualityLevel,
    VNRequest, VNSequenceRequestHandler,
};
use serde::{Deserialize, Serialize};

use crate::media::reader::{Frame, VideoReader};
use crate::util::ns_error_string;

/// Separates the person from the room, frame by frame.
pub struct PersonMask {
    request: Retained<VNGeneratePersonSegmentationRequest>,
    handler: Retained<VNSequenceRequestHandler>,
}

impl PersonMask {
    pub fn new() -> Self {
        unsafe {
            let request = VNGeneratePersonSegmentationRequest::new();
            request.setQualityLevel(VNGeneratePersonSegmentationRequestQualityLevel::Balanced);
            request.setOutputPixelFormat(kCVPixelFormatType_OneComponent8);
            Self { request, handler: VNSequenceRequestHandler::init(VNSequenceRequestHandler::alloc()) }
        }
    }

    /// 8-bit mask, white where the person is.
    pub fn mask(&mut self, frame: &CVPixelBuffer) -> anyhow::Result<Retained<CVPixelBuffer>> {
        unsafe {
            let req: &VNRequest = &self.request;
            self.handler
                .performRequests_onCVPixelBuffer_error(&NSArray::from_slice(&[req]), frame)
                .map_err(|e| anyhow!("person segmentation: {}", ns_error_string(&e)))?;
            let results = self.request.results().context("no mask")?;
            Ok(results.firstObject().context("no mask")?.pixelBuffer())
        }
    }
}

impl Default for PersonMask {
    fn default() -> Self {
        Self::new()
    }
}

/// A camera picture together with the mask made from it.
#[derive(Clone)]
pub struct MaskedFrame {
    pub frame: Frame,
    pub mask: Retained<CVPixelBuffer>,
}

unsafe impl Send for MaskedFrame {}

/// Runs [`PersonMask`] on its own thread, one picture at a time.
pub struct PersonWorker {
    jobs: Sender<Frame>,
    done: Receiver<Option<MaskedFrame>>,
    busy: bool,
    latest: Option<MaskedFrame>,
}

impl PersonWorker {
    pub fn new() -> anyhow::Result<Self> {
        let (jobs, todo) = channel::<Frame>();
        let (send, done) = channel();
        std::thread::Builder::new().name("person-mask".into()).spawn(move || {
            let mut person = PersonMask::new();
            for frame in todo {
                let out = match objc2::rc::autoreleasepool(|_| person.mask(&frame.buffer)) {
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
        Ok(Self { jobs, done, busy: false, latest: None })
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
        let request = unsafe { VNDetectFaceRectanglesRequest::new() };
        let handler = unsafe { VNSequenceRequestHandler::init(VNSequenceRequestHandler::alloc()) };
        let mut samples: Vec<FaceSample> = Vec::new();
        let mut next = 0.0;
        while let Some(frame) = reader.next_frame()? {
            if frame.pts + 1e-3 < next {
                continue;
            }
            next = frame.pts + 1.0 / FACES_PER_SECOND;
            objc2::rc::autoreleasepool(|_| unsafe {
                let req: &VNRequest = &request;
                if handler.performRequests_onCVPixelBuffer_error(&NSArray::from_slice(&[req]), &frame.buffer).is_err() {
                    return;
                }
                // The largest face is the presenter.
                let Some(faces) = request.results() else { return };
                let best = faces.iter().map(|f| f.boundingBox()).max_by(|a, b| a.size.height.total_cmp(&b.size.height));
                if let Some(b) = best {
                    samples.push(FaceSample {
                        t: frame.pts,
                        x: (b.origin.x + b.size.width / 2.0) as f32,
                        y: (1.0 - b.origin.y - b.size.height / 2.0) as f32,
                        h: b.size.height as f32,
                    });
                }
            });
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
