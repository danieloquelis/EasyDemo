//! On-device analysis of the camera picture (Apple Vision): person mask and face position.

use anyhow::{Context as _, anyhow};
use objc2::AnyThread;
use objc2::rc::Retained;
use objc2_core_video::{CVPixelBuffer, kCVPixelFormatType_OneComponent8};
use objc2_foundation::NSArray;
use objc2_vision::{
    VNDetectFaceRectanglesRequest, VNGeneratePersonSegmentationRequest, VNGeneratePersonSegmentationRequestQualityLevel,
    VNRequest, VNSequenceRequestHandler,
};

use crate::util::ns_error_string;

/// Separates the person from the room, frame by frame.
pub struct PersonMask {
    request: Retained<VNGeneratePersonSegmentationRequest>,
    handler: Retained<VNSequenceRequestHandler>,
}

impl PersonMask {
    pub fn new() -> anyhow::Result<Self> {
        unsafe {
            let request = VNGeneratePersonSegmentationRequest::new();
            request.setQualityLevel(VNGeneratePersonSegmentationRequestQualityLevel::Balanced);
            request.setOutputPixelFormat(kCVPixelFormatType_OneComponent8);
            Ok(Self { request, handler: VNSequenceRequestHandler::init(VNSequenceRequestHandler::alloc()) })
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

/// Finds the presenter's face.
pub struct FaceFinder {
    request: Retained<VNDetectFaceRectanglesRequest>,
    handler: Retained<VNSequenceRequestHandler>,
}

impl FaceFinder {
    pub fn new() -> anyhow::Result<Self> {
        unsafe {
            let handler = VNSequenceRequestHandler::init(VNSequenceRequestHandler::alloc());
            Ok(Self { request: VNDetectFaceRectanglesRequest::new(), handler })
        }
    }

    /// Center and height of the largest face, 0..1 with a top-left origin.
    pub fn largest(&mut self, frame: &CVPixelBuffer) -> Option<(f32, f32, f32)> {
        unsafe {
            let req: &VNRequest = &self.request;
            self.handler.performRequests_onCVPixelBuffer_error(&NSArray::from_slice(&[req]), frame).ok()?;
            let faces = self.request.results()?;
            let b = faces.iter().map(|f| f.boundingBox()).max_by(|a, b| a.size.height.total_cmp(&b.size.height))?;
            Some((
                (b.origin.x + b.size.width / 2.0) as f32,
                (1.0 - b.origin.y - b.size.height / 2.0) as f32,
                b.size.height as f32,
            ))
        }
    }
}
