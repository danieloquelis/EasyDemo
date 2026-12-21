//! AVAssetWriter wrapper for video (pixel buffers or pre-made sample buffers) and AAC audio.

use std::path::Path;
use std::sync::mpsc;
use std::time::Duration;

use anyhow::{Context as _, anyhow, bail};
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_av_foundation::{
    AVAssetWriter, AVAssetWriterInput, AVAssetWriterInputPixelBufferAdaptor, AVAssetWriterStatus, AVFileTypeMPEG4,
    AVFileTypeQuickTimeMovie, AVMediaTypeAudio, AVMediaTypeVideo, AVVideoAverageBitRateKey, AVVideoCodecKey,
    AVVideoCodecTypeH264, AVVideoCodecTypeHEVC, AVVideoColorPropertiesKey, AVVideoCompressionPropertiesKey, AVVideoExpectedSourceFrameRateKey,
    AVVideoHeightKey, AVVideoMaxKeyFrameIntervalKey, AVVideoWidthKey,
};
use objc2_core_media::{CMSampleBuffer, CMTime};
use objc2_core_video::{CVPixelBuffer, CVPixelBufferPool, kCVPixelBufferHeightKey, kCVPixelBufferIOSurfacePropertiesKey,
    kCVPixelBufferMetalCompatibilityKey, kCVPixelBufferPixelFormatTypeKey, kCVPixelBufferWidthKey, kCVPixelFormatType_32BGRA};
use objc2_foundation::NSDictionary;

use crate::util::{dict, file_url, ns, ns_error_string, num_b, num_i};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoCodec {
    H264,
    Hevc,
}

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

// kCVImageBuffer* values, which AVVideoColorPropertiesKey shares.
const PRIMARIES_709: &str = "ITU_R_709_2";
const TRANSFER_SRGB: &str = "IEC_sRGB";

/// Mark a BGRA buffer as sRGB, so the encoder keeps its values instead of guessing.
fn tag_srgb(pb: &CVPixelBuffer) {
    use objc2_core_foundation::{CFString, CFType};
    use objc2_core_video::{CVAttachmentMode, CVBufferSetAttachment};
    for (key, value) in [("CVImageBufferColorPrimaries", PRIMARIES_709), ("CVImageBufferTransferFunction", TRANSFER_SRGB)] {
        let (key, value) = (CFString::from_static_str(key), CFString::from_static_str(value));
        let value: &CFType = &value;
        unsafe { CVBufferSetAttachment(pb, &key, value, CVAttachmentMode::ShouldPropagate) };
    }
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

pub struct AssetWriter {
    writer: Retained<AVAssetWriter>,
    video: Option<Retained<AVAssetWriterInput>>,
    adaptor: Option<Retained<AVAssetWriterInputPixelBufferAdaptor>>,
    audio: Option<Retained<AVAssetWriterInput>>,
    session_started: bool,
}

// AVAssetWriter is thread-safe for our usage pattern (single producer per input, guarded by caller).
unsafe impl Send for AssetWriter {}

pub fn bitrate_for(width: u32, height: u32, fps: u32, factor: f64) -> u64 {
    ((width as f64 * height as f64 * fps as f64 * factor) as u64).clamp(12_000_000, 160_000_000)
}

impl AssetWriter {
    pub fn new(path: &Path, video: Option<VideoSettings>, audio: Option<AudioSettings>) -> anyhow::Result<Self> {
        if path.exists() {
            std::fs::remove_file(path).ok();
        }
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("mov").to_ascii_lowercase();
        unsafe {
            let file_type = match ext.as_str() {
                "mp4" => AVFileTypeMPEG4.unwrap(),
                "m4a" => objc2_av_foundation::AVFileTypeAppleM4A.unwrap(),
                _ => AVFileTypeQuickTimeMovie.unwrap(),
            };
            let writer = AVAssetWriter::assetWriterWithURL_fileType_error(&file_url(path), file_type)
                .map_err(|e| anyhow!("AVAssetWriter: {}", ns_error_string(&e)))?;

            let mut out = Self { writer, video: None, adaptor: None, audio: None, session_started: false };

            if let Some(v) = video {
                let codec = match v.codec {
                    VideoCodec::H264 => AVVideoCodecTypeH264.unwrap(),
                    VideoCodec::Hevc => AVVideoCodecTypeHEVC.unwrap(),
                };
                let bitrate = num_i(v.bitrate as i64);
                let fps = num_i(v.fps as i64);
                let gop = num_i((v.fps * 2) as i64);
                let compression = dict(&[
                    (AVVideoAverageBitRateKey.unwrap(), &bitrate),
                    (AVVideoExpectedSourceFrameRateKey.unwrap(), &fps),
                    (AVVideoMaxKeyFrameIntervalKey.unwrap(), &gop),
                ]);
                let w = num_i(v.width as i64);
                let h = num_i(v.height as i64);
                let (primaries, transfer) = (ns(PRIMARIES_709), ns(TRANSFER_SRGB));
                let color = dict(&[
                    (&ns("ColorPrimaries"), &primaries),
                    (&ns("TransferFunction"), &transfer),
                    (&ns("YCbCrMatrix"), &primaries),
                ]);
                let mut entries: Vec<(&objc2_foundation::NSString, &AnyObject)> = vec![
                    (AVVideoCodecKey.unwrap(), codec as &AnyObject),
                    (AVVideoWidthKey.unwrap(), &w),
                    (AVVideoHeightKey.unwrap(), &h),
                    (AVVideoCompressionPropertiesKey.unwrap(), &compression),
                ];
                if v.srgb {
                    entries.push((AVVideoColorPropertiesKey.unwrap(), &color));
                }
                let settings = dict(&entries);
                let input = AVAssetWriterInput::assetWriterInputWithMediaType_outputSettings(
                    AVMediaTypeVideo.unwrap(),
                    Some(&settings),
                );
                input.setExpectsMediaDataInRealTime(v.realtime);
                if !out.writer.canAddInput(&input) {
                    bail!("cannot add video input");
                }
                out.writer.addInput(&input);
                if v.adaptor {
                    let attrs = pixel_buffer_attributes(v.width, v.height);
                    let adaptor = AVAssetWriterInputPixelBufferAdaptor::assetWriterInputPixelBufferAdaptorWithAssetWriterInput_sourcePixelBufferAttributes(
                        &input,
                        Some(&attrs),
                    );
                    out.adaptor = Some(adaptor);
                }
                out.video = Some(input);
            }

            if let Some(a) = audio {
                let fmt = num_i(0x6161_6320); // 'aac '
                let sr = objc2_foundation::NSNumber::new_f64(a.sample_rate);
                let ch = num_i(a.channels as i64);
                let br = num_i(a.bitrate as i64);
                let settings = dict(&[
                    (&ns("AVFormatIDKey"), &fmt),
                    (&ns("AVSampleRateKey"), &sr),
                    (&ns("AVNumberOfChannelsKey"), &ch),
                    (&ns("AVEncoderBitRateKey"), &br),
                ]);
                let input = AVAssetWriterInput::assetWriterInputWithMediaType_outputSettings(
                    AVMediaTypeAudio.unwrap(),
                    Some(&settings),
                );
                input.setExpectsMediaDataInRealTime(a.realtime);
                if !out.writer.canAddInput(&input) {
                    bail!("cannot add audio input");
                }
                out.writer.addInput(&input);
                out.audio = Some(input);
            }

            if !out.writer.startWriting() {
                bail!("startWriting failed: {}", out.error_string());
            }
            Ok(out)
        }
    }

    fn error_string(&self) -> String {
        unsafe { self.writer.error().map(|e| ns_error_string(&e)).unwrap_or_else(|| "unknown error".into()) }
    }

    pub fn is_failed(&self) -> bool {
        unsafe { self.writer.status() == AVAssetWriterStatus::Failed }
    }

    pub fn start_session(&mut self, t: CMTime) {
        if !self.session_started {
            unsafe { self.writer.startSessionAtSourceTime(t) };
            self.session_started = true;
        }
    }

    pub fn end_session(&mut self, t: CMTime) {
        if self.session_started {
            unsafe { self.writer.endSessionAtSourceTime(t) };
        }
    }

    pub fn session_started(&self) -> bool {
        self.session_started
    }

    pub fn pixel_buffer_pool(&self) -> Option<Retained<CVPixelBufferPool>> {
        unsafe { self.adaptor.as_ref()?.pixelBufferPool() }
    }

    pub fn video_ready(&self) -> bool {
        self.video.as_ref().map(|v| unsafe { v.isReadyForMoreMediaData() }).unwrap_or(false)
    }

    pub fn audio_ready(&self) -> bool {
        self.audio.as_ref().map(|v| unsafe { v.isReadyForMoreMediaData() }).unwrap_or(false)
    }

    /// Append a video sample buffer (capture path). Returns false if dropped.
    pub fn append_video_sample(&mut self, sb: &CMSampleBuffer) -> bool {
        let Some(input) = &self.video else { return false };
        unsafe {
            if !input.isReadyForMoreMediaData() {
                return false;
            }
            input.appendSampleBuffer(sb)
        }
    }

    pub fn append_audio_sample(&mut self, sb: &CMSampleBuffer) -> bool {
        let Some(input) = &self.audio else { return false };
        unsafe {
            if !input.isReadyForMoreMediaData() {
                return false;
            }
            input.appendSampleBuffer(sb)
        }
    }

    /// Error if the writer has given up (e.g. the disk is full).
    pub fn check(&self) -> anyhow::Result<()> {
        if unsafe { self.writer.status() } == AVAssetWriterStatus::Failed {
            bail!("writer failed: {}", self.error_string());
        }
        Ok(())
    }

    /// True until all audio has been handed over.
    pub fn has_audio(&self) -> bool {
        self.audio.is_some()
    }

    /// No more frames will follow, so the writer stops waiting for them.
    pub fn finish_video(&mut self) {
        if let Some(v) = self.video.take() {
            unsafe { v.markAsFinished() };
        }
    }

    /// Append a rendered frame (export path). Blocks until the input is ready.
    pub fn append_pixel_buffer(&mut self, pb: &CVPixelBuffer, pts: CMTime) -> anyhow::Result<()> {
        let adaptor = self.adaptor.as_ref().context("writer has no pixel buffer adaptor")?;
        let input = self.video.as_ref().unwrap();
        unsafe {
            let mut spins = 0;
            while !input.isReadyForMoreMediaData() {
                if self.writer.status() == AVAssetWriterStatus::Failed {
                    bail!("writer failed: {}", self.error_string());
                }
                std::thread::sleep(Duration::from_micros(500));
                spins += 1;
                if spins > 20_000 {
                    bail!("timed out waiting for video encoder");
                }
            }
            tag_srgb(pb);
            if !adaptor.appendPixelBuffer_withPresentationTime(pb, pts) {
                bail!("appendPixelBuffer failed: {}", self.error_string());
            }
        }
        Ok(())
    }

    /// Append an audio sample buffer, waiting for the input (offline export path).
    pub fn append_audio_blocking(&mut self, sb: &CMSampleBuffer) -> anyhow::Result<()> {
        let input = self.audio.as_ref().context("writer has no audio input")?;
        unsafe {
            let mut spins = 0;
            while !input.isReadyForMoreMediaData() {
                if self.writer.status() == AVAssetWriterStatus::Failed {
                    bail!("writer failed: {}", self.error_string());
                }
                std::thread::sleep(Duration::from_micros(500));
                spins += 1;
                if spins > 20_000 {
                    bail!("timed out waiting for audio encoder");
                }
            }
            if !input.appendSampleBuffer(sb) {
                bail!("append audio failed: {}", self.error_string());
            }
        }
        Ok(())
    }

    pub fn finish_audio(&mut self) {
        if let Some(a) = self.audio.take() {
            unsafe { a.markAsFinished() };
        }
    }

    /// Finish writing and wait for completion.
    pub fn finish(mut self) -> anyhow::Result<()> {
        unsafe {
            if !self.session_started {
                // Nothing was written; cancel to avoid an error and remove the file.
                self.writer.cancelWriting();
                bail!("no media was written");
            }
            if let Some(v) = self.video.take() {
                v.markAsFinished();
            }
            if let Some(a) = self.audio.take() {
                a.markAsFinished();
            }
            let (tx, rx) = mpsc::channel::<()>();
            let block = RcBlock::new(move || {
                let _ = tx.send(());
            });
            self.writer.finishWritingWithCompletionHandler(&block);
            rx.recv_timeout(Duration::from_secs(60)).context("timed out finalizing file")?;
            if self.writer.status() != AVAssetWriterStatus::Completed {
                bail!("writing failed: {}", self.error_string());
            }
        }
        Ok(())
    }
}

pub fn pixel_buffer_attributes(width: u32, height: u32) -> Retained<NSDictionary<objc2_foundation::NSString, AnyObject>> {
    pixel_buffer_attributes_fmt(width, height, kCVPixelFormatType_32BGRA)
}

pub fn pixel_buffer_attributes_fmt(
    width: u32,
    height: u32,
    format: u32,
) -> Retained<NSDictionary<objc2_foundation::NSString, AnyObject>> {
    unsafe {
        let fmt = num_i(format as i64);
        let w = num_i(width as i64);
        let h = num_i(height as i64);
        let metal = num_b(true);
        let empty: Retained<NSDictionary<objc2_foundation::NSString, AnyObject>> = NSDictionary::new();
        let k = |s: &objc2_core_foundation::CFString| -> &objc2_foundation::NSString { &*(s as *const _ as *const objc2_foundation::NSString) };
        dict(&[
            (k(kCVPixelBufferPixelFormatTypeKey), &fmt),
            (k(kCVPixelBufferWidthKey), &w),
            (k(kCVPixelBufferHeightKey), &h),
            (k(kCVPixelBufferMetalCompatibilityKey), &metal),
            (k(kCVPixelBufferIOSurfacePropertiesKey), &empty),
        ])
    }
}
