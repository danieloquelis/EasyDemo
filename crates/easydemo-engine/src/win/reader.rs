//! Media Foundation: video frames in order, and sound as interleaved f32.

use std::collections::VecDeque;
use std::io::{Read as _, Seek as _};
use std::path::Path;

use anyhow::{Context as _, bail};
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::core::{GUID, Interface, PCWSTR};

use super::gpu::gpu;
use super::renderer::{Decoded, YuvKind, from_yuv};
use super::util::{init, ticks, wide_path};
use crate::media::{CHANNELS, Frame, SAMPLE_RATE};

const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
const AUDIO: u32 = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;
const ALL: u32 = MF_SOURCE_READER_ALL_STREAMS.0 as u32;
const FILE: u32 = MF_SOURCE_READER_MEDIASOURCE.0 as u32;

pub struct MediaInfo {
    pub duration: f64,
    pub width: u32,
    pub height: u32,
    pub fps: f32,
    pub has_video: bool,
    pub has_audio: bool,
}

pub(crate) fn attributes(n: u32) -> anyhow::Result<IMFAttributes> {
    let mut a = None;
    unsafe { MFCreateAttributes(&mut a, n)? };
    a.context("attributes")
}

fn open(path: &Path, video: bool) -> anyhow::Result<IMFSourceReader> {
    if !path.exists() {
        bail!("{} does not exist", path.display());
    }
    init();
    let a = attributes(3)?;
    unsafe {
        if video {
            a.SetUnknown(&MF_SOURCE_READER_D3D_MANAGER, &gpu()?.manager)?;
            a.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
        }
        let r = MFCreateSourceReaderFromURL(PCWSTR(wide_path(path).as_ptr()), &a)
            .with_context(|| format!("opening {}", path.display()))?;
        r.SetStreamSelection(ALL, false)?;
        Ok(r)
    }
}

fn duration(r: &IMFSourceReader) -> f64 {
    unsafe { r.GetPresentationAttribute(FILE, &MF_PD_DURATION) }
        .ok()
        .and_then(|v| u64::try_from(&v).ok())
        .map_or(0.0, |t| t as f64 / 1e7)
}

/// The two halves of a size or a rate.
pub(crate) fn pair(t: &IMFMediaType, key: &GUID) -> Option<(u32, u32)> {
    let v = unsafe { t.GetUINT64(key) }.ok()?;
    Some(((v >> 32) as u32, v as u32))
}

pub fn media_info(path: &Path) -> anyhow::Result<MediaInfo> {
    let r = open(path, false)?;
    let kind = |stream| unsafe { r.GetNativeMediaType(stream, 0) }.ok();
    let (v, a) = (kind(VIDEO), kind(AUDIO));
    let (width, height) = v.as_ref().and_then(|t| pair(t, &MF_MT_FRAME_SIZE)).unwrap_or_default();
    let (num, den) = v.as_ref().and_then(|t| pair(t, &MF_MT_FRAME_RATE)).unwrap_or_default();
    let fps = num as f32 / den.max(1) as f32;
    Ok(MediaInfo { duration: duration(&r), width, height, fps, has_video: v.is_some(), has_audio: a.is_some() })
}

/// The visible part of the decoder's pictures, which are often a little taller.
fn visible(t: &IMFMediaType) -> Option<(u32, u32)> {
    let mut area = MFVideoArea::default();
    let bytes = unsafe { std::slice::from_raw_parts_mut((&raw mut area).cast::<u8>(), size_of::<MFVideoArea>()) };
    unsafe { t.GetBlob(&MF_MT_MINIMUM_DISPLAY_APERTURE, bytes, None) }.ok()?;
    (area.Area.cx > 0 && area.Area.cy > 0).then_some((area.Area.cx as u32, area.Area.cy as u32))
}

/// Windows usually leaves out what a file says about its colors. Our own recordings are always BT.709.
fn colors(types: &[&IMFMediaType]) -> YuvKind {
    let get = |k: &GUID| types.iter().find_map(|t| unsafe { t.GetUINT32(k) }.ok()).map(|v| v as i32);
    let mut kind = match get(&MF_MT_YUV_MATRIX) {
        Some(m) if m == MFVideoTransferMatrix_BT601.0 => YuvKind::SD,
        _ => YuvKind::HD,
    };
    kind.full_range = get(&MF_MT_VIDEO_NOMINAL_RANGE) == Some(MFNominalRange_0_255.0);
    kind
}

/// Sequential reader of frames starting at a given time.
pub struct VideoReader {
    reader: IMFSourceReader,
    pub width: u32,
    pub height: u32,
    pub duration: f64,
    kind: YuvKind,
    /// Frames already decoded while looking for the start.
    waiting: VecDeque<(f64, IMFSample)>,
}

unsafe impl Send for VideoReader {}

impl VideoReader {
    pub fn open(path: &Path, start: f64) -> anyhow::Result<Self> {
        let r = open(path, true)?;
        unsafe {
            r.SetStreamSelection(VIDEO, true).context("no video track")?;
            let native = r.GetNativeMediaType(VIDEO, 0).context("no video track")?;
            let want = MFCreateMediaType()?;
            want.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            want.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)?;
            r.SetCurrentMediaType(VIDEO, None, &want).with_context(|| match native.GetGUID(&MF_MT_SUBTYPE) {
                Ok(MFVideoFormat_HEVC) => {
                    "this is an HEVC video, which needs the \"HEVC Video Extensions\" from the Microsoft Store"
                }
                _ => "this video can't be decoded",
            })?;
            let decoded = r.GetCurrentMediaType(VIDEO)?;
            let (width, height) =
                visible(&native).or_else(|| pair(&native, &MF_MT_FRAME_SIZE)).context("video has no size")?;
            let mut this = Self {
                duration: duration(&r),
                kind: colors(&[&decoded, &native]),
                reader: r,
                width,
                height,
                waiting: VecDeque::new(),
            };
            log::debug!("{}: {width}x{height} {:?}", path.display(), this.kind);
            let start = start.min(this.duration);
            if start > 0.0 {
                this.reader.SetCurrentPosition(&GUID::zeroed(), &PROPVARIANT::from(ticks(start)))?;
                // Decoding starts at a complete picture before that time: drop what comes before
                // the frame that is visible at the start.
                let mut last = None;
                while let Some(s) = this.next_sample()? {
                    if s.0 > start + 1e-3 {
                        this.waiting.extend(last.take());
                        this.waiting.push_back(s);
                        break;
                    }
                    last = Some(s);
                }
                this.waiting.extend(last);
            }
            Ok(this)
        }
    }

    fn next_sample(&mut self) -> anyhow::Result<Option<(f64, IMFSample)>> {
        loop {
            let (mut flags, mut time, mut sample) = (0u32, 0i64, None);
            unsafe { self.reader.ReadSample(VIDEO, 0, None, Some(&mut flags), Some(&mut time), Some(&mut sample)) }
                .context("reading video")?;
            if let Some(s) = sample {
                return Ok(Some((time as f64 / 1e7, s)));
            }
            if flags & (MF_SOURCE_READERF_ENDOFSTREAM.0 as u32) != 0 {
                return Ok(None);
            }
        }
    }

    /// Next decoded frame, or None at end of stream.
    pub fn next_frame(&mut self) -> anyhow::Result<Option<Frame>> {
        let next = match self.waiting.pop_front() {
            Some(s) => Some(s),
            None => self.next_sample()?,
        };
        let Some((pts, sample)) = next else { return Ok(None) };
        Ok(Some(Frame { pts, buffer: sample_picture(&sample, self.width, self.height, self.kind)? }))
    }
}

/// The picture in a decoded 4:2:0 sample.
pub(crate) fn sample_picture(sample: &IMFSample, w: u32, h: u32, kind: YuvKind) -> anyhow::Result<crate::render::Picture> {
    unsafe {
        let buffer = sample.GetBufferByIndex(0)?;
        if let Ok(dxgi) = buffer.cast::<IMFDXGIBuffer>() {
            let mut tex: Option<ID3D11Texture2D> = None;
            dxgi.GetResource(&ID3D11Texture2D::IID, (&raw mut tex).cast())?;
            return from_yuv(Decoded::Texture(&tex.context("no texture")?, dxgi.GetSubresourceIndex()?), w, h, kind);
        }
        // Decoded without the graphics chip.
        let two_d: IMF2DBuffer2 = buffer.cast()?;
        let (mut row, mut stride, mut start, mut len) = (std::ptr::null_mut(), 0i32, std::ptr::null_mut(), 0u32);
        two_d.Lock2DSize(MF2DBuffer_LockFlags_Read, &mut row, &mut stride, &mut start, &mut len)?;
        let out = (|| {
            anyhow::ensure!(stride > 0, "video is upside down");
            // The planes are 3/2 of the picture's rows.
            let rows = len / stride as u32 * 2 / 3;
            from_yuv(Decoded::Memory(std::slice::from_raw_parts(start, len as usize), stride as u32, rows), w, h, kind)
        })();
        two_d.Unlock2D()?;
        out
    }
}

/// Decode an entire audio file into interleaved stereo f32 at 48 kHz.
pub fn read_audio_pcm(path: &Path) -> anyhow::Result<Vec<f32>> {
    let r = open(path, false)?;
    unsafe {
        if r.SetStreamSelection(AUDIO, true).is_err() {
            return Ok(Vec::new());
        }
        let want = MFCreateMediaType()?;
        want.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
        want.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_Float)?;
        r.SetCurrentMediaType(AUDIO, None, &want).context("this sound can't be decoded")?;
        let got = r.GetCurrentMediaType(AUDIO)?;
        let channels = got.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS)?.max(1) as usize;
        let rate = got.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND)?;
        let mut out: Vec<f32> = Vec::new();
        loop {
            let (mut flags, mut time, mut sample) = (0u32, 0i64, None);
            r.ReadSample(AUDIO, 0, None, Some(&mut flags), Some(&mut time), Some(&mut sample)).context("reading sound")?;
            if let Some(s) = sample {
                // Leave gaps silent, so that sound stays in time with the picture.
                let at = (time as f64 / 1e7 * rate as f64).round().max(0.0) as usize * CHANNELS;
                if at > out.len() + 64 * CHANNELS {
                    out.resize(at, 0.0);
                }
                append(&s, channels, &mut out)?;
            }
            if flags & (MF_SOURCE_READERF_ENDOFSTREAM.0 as u32) != 0 {
                break;
            }
        }
        let skip = (lead_in(path).unwrap_or(0) * CHANNELS).min(out.len());
        out.drain(..skip);
        Ok(resample(out, rate))
    }
}

/// Sound recorded on a Mac starts with silence from the encoder (44 ms). A note in the file says how
/// much, but Windows plays it. Files made on Windows have no such note and no silence.
fn lead_in(path: &Path) -> Option<usize> {
    let mut f = std::fs::File::open(path).ok()?;
    loop {
        let mut head = [0u8; 16];
        f.read_exact(&mut head[..8]).ok()?;
        let mut size = u64::from(u32::from_be_bytes(head[..4].try_into().ok()?));
        let mut header = 8;
        if size == 1 {
            f.read_exact(&mut head[8..]).ok()?;
            (size, header) = (u64::from_be_bytes(head[8..].try_into().ok()?), 16);
        }
        let rest = size.checked_sub(header)?;
        if &head[4..8] == b"moov" {
            let mut moov = Vec::new();
            f.take(rest).read_to_end(&mut moov).ok()?;
            return parse_lead_in(&moov);
        }
        f.seek_relative(rest as i64).ok()?;
    }
}

/// The second number of the note, e.g. ` 00000000 00000840 000003C0 …`.
fn parse_lead_in(moov: &[u8]) -> Option<usize> {
    let at = moov.windows(8).position(|w| w == b"iTunSMPB")?;
    let note = &moov[at + 8..moov.len().min(at + 80)];
    let text = &note[note.windows(4).position(|w| w == b"data")? + 12..];
    let number = std::str::from_utf8(text.get(..20)?).ok()?.split_whitespace().nth(1)?;
    usize::from_str_radix(number, 16).ok().filter(|n| *n < 48_000)
}

/// Add a sample's f32 values to `out` as stereo.
fn append(sample: &IMFSample, channels: usize, out: &mut Vec<f32>) -> anyhow::Result<()> {
    unsafe {
        let b = sample.ConvertToContiguousBuffer()?;
        let (mut p, mut len) = (std::ptr::null_mut(), 0u32);
        b.Lock(&mut p, None, Some(&mut len))?;
        let pcm = std::slice::from_raw_parts(p as *const f32, len as usize / 4);
        for f in pcm.chunks_exact(channels) {
            out.extend_from_slice(&[f[0], f[1.min(channels - 1)]]);
        }
        b.Unlock()?;
    }
    Ok(())
}

/// Our own recordings are always 48 kHz.
fn resample(pcm: Vec<f32>, rate: u32) -> Vec<f32> {
    if rate as f64 == SAMPLE_RATE || pcm.is_empty() {
        return pcm;
    }
    let step = rate as f64 / SAMPLE_RATE;
    let frames = pcm.len() / CHANNELS;
    let n = (frames as f64 / step) as usize;
    (0..n * CHANNELS)
        .map(|k| {
            let pos = (k / CHANNELS) as f64 * step;
            let (i, f, ch) = (pos as usize, pos.fract() as f32, k % CHANNELS);
            let at = |i: usize| pcm[i.min(frames - 1) * CHANNELS + ch];
            at(i) * (1.0 - f) + at(i + 1) * f
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_encoder_silence_of_a_mac_recording() {
        let mut moov = b"xxxx iTunSMPB\0\0\0\x84data\0\0\0\x01\0\0\0\0 00000000 00000840 000003C0 000000000005DC00 00000000".to_vec();
        assert_eq!(parse_lead_in(&moov), Some(2112));
        moov.truncate(40);
        assert_eq!(parse_lead_in(&moov), None);
        assert_eq!(parse_lead_in(b"no note"), None);
    }

    #[test]
    fn resamples_to_48_khz() {
        let pcm: Vec<f32> = (0..4410).flat_map(|i| [i as f32, -(i as f32)]).collect();
        let out = resample(pcm, 44_100);
        assert_eq!(out.len(), 4800 * CHANNELS);
        assert!((out[2400 * CHANNELS] - 2205.0).abs() < 0.01 && (out[2400 * CHANNELS + 1] + 2205.0).abs() < 0.01);
    }
}
