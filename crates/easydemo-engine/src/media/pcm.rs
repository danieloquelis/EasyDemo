//! Build CMSampleBuffers from raw interleaved stereo f32 PCM (48 kHz).

#![allow(deprecated)]

use std::ffi::c_void;
use std::ptr::NonNull;

use anyhow::bail;
use objc2_core_audio_types::AudioStreamBasicDescription;
use objc2_core_foundation::CFRetained;
use objc2_core_media::{
    CMAudioFormatDescription, CMAudioFormatDescriptionCreate, CMAudioSampleBufferCreateReadyWithPacketDescriptions,
    CMBlockBuffer, CMBlockBufferCreateWithMemoryBlock, CMBlockBufferFlags, CMBlockBufferReplaceDataBytes,
    CMFormatDescription, CMSampleBuffer, CMTime,
};

pub const SAMPLE_RATE: f64 = 48_000.0;
pub const CHANNELS: usize = 2;

pub struct PcmFormat {
    desc: CFRetained<CMFormatDescription>,
}

unsafe impl Send for PcmFormat {}

impl PcmFormat {
    pub fn stereo_f32() -> anyhow::Result<Self> {
        let asbd = AudioStreamBasicDescription {
            mSampleRate: SAMPLE_RATE,
            mFormatID: 0x6c70_636d, // 'lpcm'
            mFormatFlags: 1 | 8,    // float | packed
            mBytesPerPacket: 8,
            mFramesPerPacket: 1,
            mBytesPerFrame: 8,
            mChannelsPerFrame: 2,
            mBitsPerChannel: 32,
            mReserved: 0,
        };
        unsafe {
            let mut out: *const CMAudioFormatDescription = std::ptr::null();
            let st = CMAudioFormatDescriptionCreate(
                None,
                NonNull::from(&asbd),
                0,
                std::ptr::null(),
                0,
                std::ptr::null(),
                None,
                NonNull::from(&mut out),
            );
            if st != 0 || out.is_null() {
                bail!("CMAudioFormatDescriptionCreate: {st}");
            }
            Ok(Self { desc: CFRetained::from_raw(NonNull::new_unchecked(out as *mut CMFormatDescription)) })
        }
    }

    /// `samples` is interleaved stereo; `pts` is the time of the first frame.
    pub fn sample_buffer(&self, samples: &[f32], pts: CMTime) -> anyhow::Result<CFRetained<CMSampleBuffer>> {
        let frames = samples.len() / CHANNELS;
        let bytes = frames * CHANNELS * 4;
        unsafe {
            let mut bb: *mut CMBlockBuffer = std::ptr::null_mut();
            let st = CMBlockBufferCreateWithMemoryBlock(
                None,
                std::ptr::null_mut(),
                bytes,
                None,
                std::ptr::null(),
                0,
                bytes,
                1 /* kCMBlockBufferAssureMemoryNowFlag */,
                NonNull::from(&mut bb),
            );
            if st != 0 || bb.is_null() {
                bail!("CMBlockBufferCreateWithMemoryBlock: {st}");
            }
            let bb = CFRetained::from_raw(NonNull::new_unchecked(bb));
            let st = CMBlockBufferReplaceDataBytes(NonNull::new(samples.as_ptr() as *mut c_void).unwrap(), &bb, 0, bytes);
            if st != 0 {
                bail!("CMBlockBufferReplaceDataBytes: {st}");
            }
            let mut sb: *mut CMSampleBuffer = std::ptr::null_mut();
            let st = CMAudioSampleBufferCreateReadyWithPacketDescriptions(
                None,
                &bb,
                &self.desc,
                frames as isize,
                pts,
                std::ptr::null(),
                NonNull::from(&mut sb),
            );
            if st != 0 || sb.is_null() {
                bail!("CMAudioSampleBufferCreateReadyWithPacketDescriptions: {st}");
            }
            Ok(CFRetained::from_raw(NonNull::new_unchecked(sb)))
        }
    }
}
