//! Media Foundation: writes H.264 or HEVC video and AAC sound into an MP4 file.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context as _, bail};
use windows::Win32::Graphics::Direct3D11::{D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_USAGE_DEFAULT, ID3D11Texture2D};
use windows::Win32::Media::MediaFoundation::*;
use windows::core::{GUID, Interface, PCWSTR};

use super::gpu::gpu;
use super::pcm::PcmChunk;
use super::reader::attributes;
use super::renderer::to_yuv;
use super::util::{init, ticks, wide_path};
use crate::media::{AudioSettings, VideoCodec, VideoSettings};
use crate::render::Picture;

/// How many pieces may wait for the encoder.
const MAX_WAITING: u64 = 12;

struct Video {
    stream: u32,
    settings: VideoSettings,
    /// Textures for the encoder, used again once it is done with them.
    pool: IMFVideoSampleAllocatorEx,
    /// The newest frame. It is written once the next one shows how long it lasts.
    last: Option<(f64, IMFSample)>,
}

struct Audio {
    stream: u32,
    channels: u32,
    /// Position of the next sample, so that rounding never leaves gaps.
    next: Option<i64>,
}

pub struct AssetWriter {
    sink: IMFSinkWriter,
    path: PathBuf,
    video: Option<Video>,
    audio: Option<Audio>,
    start: Option<f64>,
    end: Option<f64>,
    wrote: bool,
    failed: Option<String>,
}

// Sink writers are free-threaded; the caller uses one thread at a time.
unsafe impl Send for AssetWriter {}

fn both(high: u32, low: u32) -> u64 {
    (high as u64) << 32 | low as u64
}

fn video_type(v: &VideoSettings, subtype: &GUID) -> windows::core::Result<IMFMediaType> {
    unsafe {
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        t.SetGUID(&MF_MT_SUBTYPE, subtype)?;
        t.SetUINT64(&MF_MT_FRAME_SIZE, both(v.width, v.height))?;
        t.SetUINT64(&MF_MT_FRAME_RATE, both(v.fps, 1))?;
        t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, both(1, 1))?;
        t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        // Tag the file so every player shows the same colors.
        t.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32)?;
        t.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32)?;
        t.SetUINT32(&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_sRGB.0 as u32)?;
        t.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)?;
        Ok(t)
    }
}

impl AssetWriter {
    pub fn new(path: &Path, video: Option<VideoSettings>, audio: Option<AudioSettings>) -> anyhow::Result<Self> {
        init();
        if path.exists() {
            std::fs::remove_file(path).ok();
        }
        let a = attributes(6)?;
        unsafe {
            // Also for `.mov` and `.m4a`, which Media Foundation can only read.
            a.SetGUID(&MF_TRANSCODE_CONTAINERTYPE, &MFTranscodeContainerType_MPEG4)?;
            // We watch the queue ourselves: waiting inside for sound that comes later would hang.
            a.SetUINT32(&MF_SINK_WRITER_DISABLE_THROTTLING, 1)?;
            if video.is_some() {
                a.SetUnknown(&MF_SINK_WRITER_D3D_MANAGER, &gpu()?.manager)?;
                a.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
            }
            let sink = MFCreateSinkWriterFromURL(PCWSTR(wide_path(path).as_ptr()), None, &a)
                .with_context(|| format!("creating {}", path.display()))?;
            let video = video.map(|v| add_video(&sink, v)).transpose()?;
            let audio = audio.map(|s| add_audio(&sink, &s)).transpose()?;
            sink.BeginWriting().context("starting the video file")?;
            Ok(Self { sink, path: path.into(), video, audio, start: None, end: None, wrote: false, failed: None })
        }
    }

    pub fn is_failed(&self) -> bool {
        self.failed.is_some()
    }

    pub fn start_session(&mut self, t: f64) {
        self.start.get_or_insert(t);
    }

    pub fn end_session(&mut self, t: f64) {
        self.end = Some(t);
    }

    pub fn session_started(&self) -> bool {
        self.start.is_some()
    }

    /// An empty picture of the video's size.
    pub fn new_picture(&self, width: u32, height: u32) -> anyhow::Result<Picture> {
        crate::render::create_pixel_buffer(width, height)
    }

    fn ready(&self, stream: u32) -> bool {
        let mut s = MF_SINK_WRITER_STATISTICS { cb: size_of::<MF_SINK_WRITER_STATISTICS>() as u32, ..Default::default() };
        // Before the first sample there are no numbers yet.
        unsafe { self.sink.GetStatistics(stream, &mut s) }.is_err()
            || s.qwNumSamplesReceived.saturating_sub(s.qwNumSamplesEncoded) < MAX_WAITING
    }

    pub fn video_ready(&self) -> bool {
        self.video.as_ref().is_some_and(|v| self.ready(v.stream))
    }

    pub fn audio_ready(&self) -> bool {
        self.audio.as_ref().is_some_and(|a| self.ready(a.stream))
    }

    /// Error if the writer has given up (e.g. the disk is full).
    pub fn check(&self) -> anyhow::Result<()> {
        match &self.failed {
            Some(e) => bail!("writer failed: {e}"),
            None => Ok(()),
        }
    }

    /// True until all audio has been handed over.
    pub fn has_audio(&self) -> bool {
        self.audio.is_some()
    }

    fn write(&mut self, stream: u32, sample: &IMFSample) -> anyhow::Result<()> {
        if let Err(e) = unsafe { self.sink.WriteSample(stream, sample) } {
            self.failed = Some(e.to_string());
            bail!("writing {}: {e}", self.path.display());
        }
        self.wrote = true;
        Ok(())
    }

    /// Append a frame while recording. False if it was dropped because the encoder is behind.
    pub fn append_video(&mut self, p: &Picture, pts: f64) -> anyhow::Result<bool> {
        self.check()?;
        if !self.video_ready() {
            return Ok(false);
        }
        self.push_frame(p, pts)
    }

    /// Append a rendered frame. Blocks until the encoder is ready.
    pub fn append_pixel_buffer(&mut self, p: &Picture, pts: f64) -> anyhow::Result<()> {
        let started = Instant::now();
        loop {
            self.check()?;
            if self.video_ready() && self.push_frame(p, pts)? {
                return Ok(());
            }
            if started.elapsed() > Duration::from_secs(20) {
                bail!("timed out waiting for video encoder");
            }
            std::thread::sleep(Duration::from_micros(500));
        }
    }

    /// False when all textures are still in use.
    fn push_frame(&mut self, p: &Picture, pts: f64) -> anyhow::Result<bool> {
        let v = self.video.as_mut().context("writer has no video")?;
        let start = self.start.context("the video hasn't started")?;
        let sample = match unsafe { v.pool.AllocateSample() } {
            Ok(s) => s,
            Err(e) if e.code() == MF_E_SAMPLEALLOCATOR_EMPTY => return Ok(false),
            Err(e) => return Err(e).context("video texture"),
        };
        unsafe {
            let buffer = sample.GetBufferByIndex(0)?;
            let dxgi: IMFDXGIBuffer = buffer.cast()?;
            let mut tex: Option<ID3D11Texture2D> = None;
            dxgi.GetResource(&ID3D11Texture2D::IID, (&raw mut tex).cast())?;
            to_yuv(p, &tex.context("no texture")?, dxgi.GetSubresourceIndex()?)?;
            buffer.SetCurrentLength(buffer.GetMaxLength()?)?;
            sample.SetSampleTime(ticks(pts - start))?;
        }
        let before = v.last.replace((pts, sample));
        let stream = v.stream;
        if let Some((t, s)) = before {
            unsafe { s.SetSampleDuration(ticks(pts - t).max(1))? };
            self.write(stream, &s)?;
        }
        Ok(true)
    }

    /// Append sound while recording. False if it was dropped.
    pub fn append_audio(&mut self, c: &PcmChunk) -> bool {
        // Never wait for the sound encoder: it only works while it is fed, so in a file of its own it would
        // wait forever. Sound is small, and the queue empties with every piece.
        self.push_audio(c).inspect_err(|e| log::warn!("{e:#}")).is_ok()
    }

    /// Append sound, waiting for the encoder (offline export path).
    pub fn append_audio_blocking(&mut self, c: &PcmChunk) -> anyhow::Result<()> {
        let started = Instant::now();
        while !self.audio_ready() {
            self.check()?;
            if started.elapsed() > Duration::from_secs(20) {
                bail!("timed out waiting for audio encoder");
            }
            std::thread::sleep(Duration::from_micros(500));
        }
        self.push_audio(c)
    }

    fn push_audio(&mut self, c: &PcmChunk) -> anyhow::Result<()> {
        const RATE: i64 = crate::media::SAMPLE_RATE as i64;
        let a = self.audio.as_mut().context("writer has no audio")?;
        let start = self.start.unwrap_or(0.0);
        let (from, to) = (c.channels as usize, a.channels as usize);
        let frames = c.samples.len() / from;
        if frames == 0 {
            return Ok(());
        }
        // The encoder takes 16-bit samples.
        let mut pcm: Vec<i16> = Vec::with_capacity(frames * to);
        for f in c.samples.chunks_exact(from) {
            let mono = f.iter().sum::<f32>() / from as f32;
            for ch in 0..to {
                let v = if to == 1 { mono } else { f[ch.min(from - 1)] };
                pcm.push((v.clamp(-1.0, 1.0) * 32767.0).round() as i16);
            }
        }
        let at = ((c.pts - start) * RATE as f64).round() as i64;
        // Follow the clock only when it is really off, by more than 20 ms.
        let at = a.next.filter(|n| (n - at).abs() < RATE / 50).unwrap_or(at).max(0);
        a.next = Some(at + frames as i64);
        let stream = a.stream;
        let sample = unsafe {
            let bytes = std::slice::from_raw_parts(pcm.as_ptr().cast::<u8>(), pcm.len() * 2);
            let b = MFCreateMemoryBuffer(bytes.len() as u32)?;
            let mut p = std::ptr::null_mut();
            b.Lock(&mut p, None, None)?;
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), p, bytes.len());
            b.Unlock()?;
            b.SetCurrentLength(bytes.len() as u32)?;
            let s = MFCreateSample()?;
            s.AddBuffer(&b)?;
            s.SetSampleTime(at * 10_000_000 / RATE)?;
            s.SetSampleDuration(frames as i64 * 10_000_000 / RATE)?;
            s
        };
        self.write(stream, &sample)
    }

    /// No more frames will follow, so the writer stops waiting for them.
    pub fn finish_video(&mut self) {
        let Some(mut v) = self.video.take() else { return };
        if let Some((t, s)) = v.last.take() {
            let rest = self.end.map_or(0.0, |e| e - t).max(1.0 / v.settings.fps.max(1) as f64);
            let r = unsafe { s.SetSampleDuration(ticks(rest)) }.map_err(Into::into).and_then(|()| self.write(v.stream, &s));
            if let Err(e) = r {
                log::warn!("last frame: {e:#}");
            }
        }
        let _ = unsafe { self.sink.NotifyEndOfSegment(v.stream) };
    }

    pub fn finish_audio(&mut self) {
        if let Some(a) = self.audio.take() {
            let _ = unsafe { self.sink.NotifyEndOfSegment(a.stream) };
        }
    }

    /// Finish writing and wait for completion.
    pub fn finish(mut self) -> anyhow::Result<()> {
        self.finish_video();
        self.finish_audio();
        self.check()?;
        if !self.wrote {
            bail!("no media was written");
        }
        unsafe { self.sink.Finalize() }.with_context(|| format!("finishing {}", self.path.display()))
    }
}

fn add_video(sink: &IMFSinkWriter, v: VideoSettings) -> anyhow::Result<Video> {
    unsafe {
        let codec = match v.codec {
            VideoCodec::H264 => &MFVideoFormat_H264,
            VideoCodec::Hevc => &MFVideoFormat_HEVC,
        };
        let out = video_type(&v, codec)?;
        out.SetUINT32(&MF_MT_AVG_BITRATE, v.bitrate.min(u32::MAX as u64) as u32)?;
        if v.codec == VideoCodec::H264 {
            out.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_High.0 as u32)?;
        }
        let stream = sink.AddStream(&out).context("video format")?;
        let input = video_type(&v, &MFVideoFormat_NV12)?;
        let wishes = attributes(3)?;
        wishes.SetUINT32(&CODECAPI_AVEncMPVGOPSize, v.fps * 2)?;
        wishes.SetUINT32(&CODECAPI_AVEncCommonRateControlMode, eAVEncCommonRateControlMode_UnconstrainedVBR.0 as u32)?;
        wishes.SetUINT32(&CODECAPI_AVEncCommonMeanBitRate, v.bitrate.min(u32::MAX as u64) as u32)?;
        if let Err(e) = sink.SetInputMediaType(stream, &input, &wishes) {
            log::debug!("encoder settings: {e}");
            sink.SetInputMediaType(stream, &input, None).context("no encoder for this video format")?;
        }

        let mut pool: Option<IMFVideoSampleAllocatorEx> = None;
        MFCreateVideoSampleAllocatorEx(&IMFVideoSampleAllocatorEx::IID, (&raw mut pool).cast())?;
        let pool = pool.context("video textures")?;
        pool.SetDirectXManager(&gpu()?.manager)?;
        let a = attributes(2)?;
        a.SetUINT32(&MF_SA_D3D11_BINDFLAGS, (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32)?;
        a.SetUINT32(&MF_SA_D3D11_USAGE, D3D11_USAGE_DEFAULT.0 as u32)?;
        pool.InitializeSampleAllocatorEx(4, MAX_WAITING as u32 + 16, &a, &input).context("video textures")?;
        Ok(Video { stream, settings: v, pool, last: None })
    }
}

fn audio_type(subtype: &GUID, s: &AudioSettings) -> windows::core::Result<IMFMediaType> {
    unsafe {
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
        t.SetGUID(&MF_MT_SUBTYPE, subtype)?;
        t.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
        t.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, s.sample_rate as u32)?;
        t.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, s.channels)?;
        Ok(t)
    }
}

fn add_audio(sink: &IMFSinkWriter, s: &AudioSettings) -> anyhow::Result<Audio> {
    unsafe {
        let out = audio_type(&MFAudioFormat_AAC, s)?;
        // The encoder knows these four rates, in bytes per second.
        let rate = [12_000, 16_000, 20_000, 24_000].into_iter().find(|r| r * 8 >= s.bitrate).unwrap_or(24_000);
        out.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, rate)?;
        let stream = sink.AddStream(&out).context("sound format")?;
        let input = audio_type(&MFAudioFormat_PCM, s)?;
        input.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, s.channels * 2)?;
        input.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, s.sample_rate as u32 * s.channels * 2)?;
        sink.SetInputMediaType(stream, &input, None).context("no encoder for sound")?;
        Ok(Audio { stream, channels: s.channels, next: None })
    }
}
