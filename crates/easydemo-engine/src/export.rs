//! Offline export: render every output frame, mix audio, encode to MP4/MOV.

use std::path::{Path, PathBuf};
use std::ptr::NonNull;

use anyhow::{Context as _, bail};
use easydemo_core::project::{Project, ProjectPaths};
use easydemo_core::timeline::Timeline;
use objc2_core_foundation::CFRetained;
use objc2_core_video::CVPixelBuffer;

use crate::composer::Composer;
use crate::media::pcm::{CHANNELS, PcmFormat, SAMPLE_RATE};
use crate::media::reader::read_audio_pcm;
use crate::media::writer::{AssetWriter, AudioSettings, VideoCodec, VideoSettings, bitrate_for};
use crate::util::cmtime_seconds;

#[derive(Clone, Debug)]
pub struct ExportOptions {
    pub out: PathBuf,
    pub height: u32,
    pub fps: u32,
    pub codec: VideoCodec,
    /// Bitrate quality factor (bits per pixel per frame).
    pub quality: f64,
}

impl ExportOptions {
    pub fn new(out: PathBuf) -> Self {
        Self { out, height: 1080, fps: 60, codec: VideoCodec::H264, quality: 0.2 }
    }
}

/// Export `project` (stored in `dir`). `progress` receives 0..1 and returns false to cancel.
pub fn export(dir: &Path, project: &Project, opts: &ExportOptions, mut progress: impl FnMut(f32) -> bool) -> anyhow::Result<()> {
    let _awake = crate::util::KeepAwake::new("Exporting a video", false);
    let paths = ProjectPaths::new(dir);
    let mut composer = Composer::with_project(paths.clone(), project.clone())?;
    composer.prepare()?;
    let layout = composer.layout(opts.height);
    let timeline = project.timeline.clone();
    let duration = timeline.output_duration();
    if duration <= 0.0 {
        bail!("nothing to export");
    }
    let n_frames = (duration * opts.fps as f64).round().max(1.0) as u64;

    let audio = mix_audio(&paths, project, &timeline)?;
    let has_audio = audio.iter().any(|s| s.abs() > 1e-6);

    // Written elsewhere first: the sandbox gives access to the chosen file, not to its folder.
    let tmp = std::env::temp_dir().join(format!(
        "easydemo-export-{}-{}.{}",
        std::process::id(),
        (crate::util::host_seconds() * 1000.0) as u64,
        opts.out.extension().and_then(|e| e.to_str()).unwrap_or("mp4")
    ));
    let mut writer = AssetWriter::new(
        &tmp,
        Some(VideoSettings {
            width: layout.width,
            height: layout.height,
            fps: opts.fps,
            codec: opts.codec,
            bitrate: bitrate_for(layout.width, layout.height, opts.fps, opts.quality),
            realtime: false,
            adaptor: true,
            srgb: true,
        }),
        has_audio.then(|| AudioSettings { realtime: false, ..Default::default() }),
    )?;
    writer.start_session(cmtime_seconds(0.0));
    let pool = writer.pixel_buffer_pool();
    let fmt = if has_audio { Some(PcmFormat::stereo_f32()?) } else { None };
    let mut audio_pos = 0usize; // in frames
    let audio_frames = audio.len() / CHANNELS;
    let chunk = 4096usize;

    // Append the next piece of audio if the writer takes it.
    let mut feed_audio = |writer: &mut AssetWriter, until: usize| -> anyhow::Result<bool> {
        let Some(fmt) = &fmt else { return Ok(false) };
        if audio_pos >= until || !writer.audio_ready() {
            return Ok(false);
        }
        let end = (audio_pos + chunk).min(audio_frames);
        let sb = fmt.sample_buffer(&audio[audio_pos * CHANNELS..end * CHANNELS], cmtime_seconds(audio_pos as f64 / SAMPLE_RATE))?;
        writer.append_audio_blocking(&sb)?;
        audio_pos = end;
        if audio_pos == audio_frames {
            // Otherwise the writer would hold back the video, waiting for more audio.
            writer.finish_audio();
        }
        Ok(true)
    };

    let result = (|| -> anyhow::Result<()> {
        for i in 0..n_frames {
            let t = i as f64 / opts.fps as f64;
            let (_, s) = timeline.to_source(t).context("timeline mapping")?;
            // Frees the frame's temporary system objects now instead of at the end of the export.
            objc2::rc::autoreleasepool(|_| -> anyhow::Result<()> {
                let pb = match &pool {
                    Some(p) => pool_buffer(p)?,
                    None => crate::render::create_pixel_buffer(layout.width, layout.height)?,
                };
                composer.render_source(s, layout, &pb)?;
                // The writer stops taking video until it has enough audio (and the other way
                // round), so keep feeding audio while waiting.
                let started = std::time::Instant::now();
                while !writer.video_ready() {
                    writer.check()?;
                    if !feed_audio(&mut writer, audio_frames)? {
                        std::thread::sleep(std::time::Duration::from_micros(300));
                    }
                    if started.elapsed().as_secs() > 20 {
                        bail!("timed out waiting for video encoder");
                    }
                }
                writer.append_pixel_buffer(&pb, cmtime_seconds(t))?;
                // Stay slightly ahead of the video.
                let want = (((t + 0.5) * SAMPLE_RATE) as usize).min(audio_frames);
                while feed_audio(&mut writer, want)? {}
                Ok(())
            })?;
            if i % 4 == 0 && !progress(i as f32 / n_frames as f32) {
                bail!("export cancelled");
            }
        }
        writer.finish_video();
        let started = std::time::Instant::now();
        while has_audio && writer.has_audio() {
            if !feed_audio(&mut writer, audio_frames)? {
                writer.check()?;
                std::thread::sleep(std::time::Duration::from_micros(300));
            }
            if started.elapsed().as_secs() > 60 {
                bail!("timed out waiting for audio encoder");
            }
        }
        writer.end_session(cmtime_seconds(duration));
        Ok(())
    })();

    match result {
        Ok(()) => {
            let moved = writer.finish().and_then(|()| move_file(&tmp, &opts.out).context("saving the video"));
            if moved.is_err() {
                std::fs::remove_file(&tmp).ok();
            }
            moved?;
            progress(1.0);
            Ok(())
        }
        Err(e) => {
            drop(writer);
            std::fs::remove_file(&tmp).ok();
            Err(e)
        }
    }
}

/// Move `from` to `to`, also onto another disk.
fn move_file(from: &Path, to: &Path) -> std::io::Result<()> {
    if std::fs::rename(from, to).is_err() {
        std::fs::copy(from, to)?;
        std::fs::remove_file(from).ok();
    }
    Ok(())
}

fn pool_buffer(pool: &objc2_core_video::CVPixelBufferPool) -> anyhow::Result<CFRetained<CVPixelBuffer>> {
    unsafe {
        let mut out: *mut CVPixelBuffer = std::ptr::null_mut();
        let r = objc2_core_video::CVPixelBufferPool::create_pixel_buffer(None, pool, NonNull::from(&mut out));
        if r != 0 || out.is_null() {
            bail!("CVPixelBufferPoolCreatePixelBuffer: {r}");
        }
        Ok(CFRetained::from_raw(NonNull::new_unchecked(out)))
    }
}

/// Mix system + mic audio and lay it out along the output timeline (interleaved stereo).
pub fn mix_audio(paths: &ProjectPaths, project: &Project, timeline: &Timeline) -> anyhow::Result<Vec<f32>> {
    let rec = &project.recording;
    let mut src: Vec<f32> = Vec::new();
    let mut add = |path: PathBuf, vol: f32| -> anyhow::Result<()> {
        if !path.exists() || vol <= 0.0 {
            return Ok(());
        }
        let pcm = read_audio_pcm(&path)?;
        if src.len() < pcm.len() {
            src.resize(pcm.len(), 0.0);
        }
        for (d, s) in src.iter_mut().zip(pcm.iter()) {
            *d += s * vol;
        }
        Ok(())
    };
    if rec.has_system_audio {
        add(paths.system_audio(), project.style.system_volume)?;
    }
    if rec.has_mic {
        add(paths.mic(), project.style.mic_volume)?;
    }
    if src.is_empty() {
        return Ok(src);
    }
    for s in &mut src {
        *s = s.clamp(-1.0, 1.0);
    }
    let src_frames = src.len() / CHANNELS;
    let mut out = Vec::with_capacity(src.len());
    for clip in &timeline.clips {
        let start = clip.start * SAMPLE_RATE;
        let out_len = (clip.output_len() * SAMPLE_RATE) as usize;
        for k in 0..out_len {
            let pos = start + k as f64 * clip.speed;
            let i = pos.floor() as usize;
            let f = (pos - i as f64) as f32;
            for ch in 0..CHANNELS {
                let a = if i < src_frames { src[i * CHANNELS + ch] } else { 0.0 };
                let b = if i + 1 < src_frames { src[(i + 1) * CHANNELS + ch] } else { a };
                out.push(a + (b - a) * f);
            }
        }
    }
    Ok(out)
}

/// Render a single composed frame at output time `t` to a PNG (used by tests and thumbnails).
pub fn render_png(dir: &Path, project: &Project, t: f64, height: u32, out: &Path) -> anyhow::Result<()> {
    let paths = ProjectPaths::new(dir);
    let mut composer = Composer::with_project(paths, project.clone())?;
    composer.prepare()?;
    let layout = composer.layout(height);
    let (_, s) = project.timeline.to_source(t).context("time out of range")?;
    let pb = crate::render::create_pixel_buffer(layout.width, layout.height)?;
    composer.render_source(s, layout, &pb)?;
    crate::render::pixel_buffer_to_rgba(&pb)?.save(out)?;
    Ok(())
}
