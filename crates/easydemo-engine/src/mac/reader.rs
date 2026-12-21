//! AVAssetReader wrappers: sequential BGRA video frames and interleaved f32 PCM audio.

use std::path::Path;

use anyhow::{Context as _, anyhow, bail};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_av_foundation::{
    AVAssetReader, AVAssetReaderStatus, AVAssetReaderTrackOutput, AVAssetTrack, AVMediaTypeAudio, AVMediaTypeVideo,
    AVURLAsset,
};
use objc2_core_foundation::CFRetained;
use objc2_core_media::{CMBlockBuffer, CMTimeRange};
use objc2_core_video::{
    CVPixelBuffer, kCVPixelBufferIOSurfacePropertiesKey, kCVPixelBufferMetalCompatibilityKey,
    kCVPixelBufferPixelFormatTypeKey, kCVPixelFormatType_32BGRA,
};
use objc2_foundation::{NSArray, NSDictionary, NSString};

use crate::media::Frame;
use crate::util::{cmtime_seconds, cmtime_to_seconds, dict, file_url, ns, ns_error_string, num_b, num_f, num_i};

fn cfkey(s: &objc2_core_foundation::CFString) -> &NSString {
    unsafe { &*(s as *const _ as *const NSString) }
}

pub struct MediaInfo {
    pub duration: f64,
    pub width: u32,
    pub height: u32,
    pub fps: f32,
    pub has_video: bool,
    pub has_audio: bool,
}

fn load_asset(path: &Path) -> anyhow::Result<Retained<AVURLAsset>> {
    if !path.exists() {
        bail!("{} does not exist", path.display());
    }
    Ok(unsafe { AVURLAsset::URLAssetWithURL_options(&file_url(path), None) })
}

#[allow(deprecated)]
fn first_track(asset: &AVURLAsset, video: bool) -> Option<Retained<AVAssetTrack>> {
    unsafe {
        let ty = if video { AVMediaTypeVideo.unwrap() } else { AVMediaTypeAudio.unwrap() };
        let tracks: Retained<NSArray<AVAssetTrack>> = asset.tracksWithMediaType(ty);
        tracks.firstObject()
    }
}

#[allow(deprecated)]
pub fn media_info(path: &Path) -> anyhow::Result<MediaInfo> {
    let asset = load_asset(path)?;
    unsafe {
        let duration = cmtime_to_seconds(asset.duration());
        let v = first_track(&asset, true);
        let a = first_track(&asset, false);
        let (width, height, fps) = match &v {
            Some(t) => {
                let s = t.naturalSize();
                (s.width as u32, s.height as u32, t.nominalFrameRate())
            }
            None => (0, 0, 0.0),
        };
        Ok(MediaInfo { duration, width, height, fps, has_video: v.is_some(), has_audio: a.is_some() })
    }
}

/// Sequential reader of BGRA frames starting at a given time.
pub struct VideoReader {
    reader: Retained<AVAssetReader>,
    output: Retained<AVAssetReaderTrackOutput>,
    pub width: u32,
    pub height: u32,
    pub duration: f64,
}

unsafe impl Send for VideoReader {}

impl VideoReader {
    pub fn open(path: &Path, start: f64) -> anyhow::Result<Self> {
        let asset = load_asset(path)?;
        unsafe {
            let track = first_track(&asset, true).context("no video track")?;
            let size = track.naturalSize();
            let duration = cmtime_to_seconds(asset.duration());
            let reader = AVAssetReader::assetReaderWithAsset_error(&asset)
                .map_err(|e| anyhow!("AVAssetReader: {}", ns_error_string(&e)))?;
            let fmt = num_i(kCVPixelFormatType_32BGRA as i64);
            let yes = num_b(true);
            let empty: Retained<NSDictionary<NSString, AnyObject>> = NSDictionary::new();
            let settings = dict(&[
                (cfkey(kCVPixelBufferPixelFormatTypeKey), &fmt),
                (cfkey(kCVPixelBufferMetalCompatibilityKey), &yes),
                (cfkey(kCVPixelBufferIOSurfacePropertiesKey), &empty),
            ]);
            let output = AVAssetReaderTrackOutput::assetReaderTrackOutputWithTrack_outputSettings(&track, Some(&settings));
            output.setAlwaysCopiesSampleData(false);
            if !reader.canAddOutput(&output) {
                bail!("cannot add reader output");
            }
            reader.addOutput(&output);
            if start > 0.0 {
                let range = CMTimeRange {
                    start: cmtime_seconds(start.min(duration)),
                    duration: objc2_core_media::kCMTimePositiveInfinity,
                };
                reader.setTimeRange(range);
            }
            if !reader.startReading() {
                let err = reader.error().map(|e| ns_error_string(&e)).unwrap_or_default();
                bail!("startReading failed: {err}");
            }
            Ok(Self { reader, output, width: size.width as u32, height: size.height as u32, duration })
        }
    }

    /// Next decoded frame, or None at end of stream.
    pub fn next_frame(&mut self) -> anyhow::Result<Option<Frame>> {
        unsafe {
            loop {
                let Some(sb) = self.output.copyNextSampleBuffer() else {
                    if self.reader.status() == AVAssetReaderStatus::Failed {
                        let err = self.reader.error().map(|e| ns_error_string(&e)).unwrap_or_default();
                        bail!("reader failed: {err}");
                    }
                    return Ok(None);
                };
                let pts = cmtime_to_seconds(sb.presentation_time_stamp());
                let Some(img) = sb.image_buffer() else { continue };
                // CVImageBuffer and CVPixelBuffer are the same CF type.
                let pb: CFRetained<CVPixelBuffer> = CFRetained::cast_unchecked(img);
                return Ok(Some(Frame { pts, buffer: pb }));
            }
        }
    }
}

impl Drop for VideoReader {
    fn drop(&mut self) {
        unsafe {
            if self.reader.status() == AVAssetReaderStatus::Reading {
                self.reader.cancelReading();
            }
        }
    }
}

/// Decode an entire audio file into interleaved stereo f32 at 48 kHz.
pub fn read_audio_pcm(path: &Path) -> anyhow::Result<Vec<f32>> {
    let asset = load_asset(path)?;
    unsafe {
        let Some(track) = first_track(&asset, false) else { return Ok(Vec::new()) };
        let reader = AVAssetReader::assetReaderWithAsset_error(&asset)
            .map_err(|e| anyhow!("AVAssetReader: {}", ns_error_string(&e)))?;
        let fmt = num_i(0x6c70_636d); // 'lpcm'
        let sr = num_f(48_000.0);
        let ch = num_i(2);
        let bits = num_i(32);
        let yes = num_b(true);
        let no = num_b(false);
        let settings = dict(&[
            (&ns("AVFormatIDKey"), &fmt),
            (&ns("AVSampleRateKey"), &sr),
            (&ns("AVNumberOfChannelsKey"), &ch),
            (&ns("AVLinearPCMBitDepthKey"), &bits),
            (&ns("AVLinearPCMIsFloatKey"), &yes),
            (&ns("AVLinearPCMIsNonInterleaved"), &no),
            (&ns("AVLinearPCMIsBigEndianKey"), &no),
        ]);
        let output = AVAssetReaderTrackOutput::assetReaderTrackOutputWithTrack_outputSettings(&track, Some(&settings));
        reader.addOutput(&output);
        if !reader.startReading() {
            bail!("audio startReading failed");
        }
        let mut out = Vec::new();
        while let Some(sb) = output.copyNextSampleBuffer() {
            let Some(bb) = sb.data_buffer() else { continue };
            append_block(&bb, &mut out);
        }
        Ok(out)
    }
}

/// Add the 32-bit float samples of a block to `out`.
pub(crate) unsafe fn append_block(bb: &CMBlockBuffer, out: &mut Vec<f32>) {
    unsafe {
        let len = bb.data_length();
        if len == 0 {
            return;
        }
        let n = len / 4;
        let start = out.len();
        out.resize(start + n, 0.0);
        let dst = std::ptr::NonNull::new(out[start..].as_mut_ptr() as *mut std::ffi::c_void).unwrap();
        let st = bb.copy_data_bytes(0, n * 4, dst);
        if st != 0 {
            out.truncate(start);
        }
    }
}
