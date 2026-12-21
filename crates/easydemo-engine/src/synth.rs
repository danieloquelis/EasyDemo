//! Synthetic test project generator: a fake "app window" video with scripted cursor activity.
//! Used for automated end-to-end tests without capturing the real screen.

use std::path::Path;

use anyhow::bail;
use easydemo_core::cursor::{CursorSample, CursorShape, CursorTrack};
use easydemo_core::project::{CaptureSource, Project, ProjectPaths, RecordingMeta, Rect};
use objc2_core_video::{
    CVPixelBufferGetBaseAddress, CVPixelBufferGetBytesPerRow, CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags,
    CVPixelBufferUnlockBaseAddress,
};

use crate::media::pcm::{CHANNELS, PcmFormat, SAMPLE_RATE};
use crate::media::writer::{AssetWriter, AudioSettings, VideoCodec, VideoSettings, bitrate_for};
use crate::util::cmtime_seconds;

/// Cursor keyframes: (time, x, y, click)
const PATH: &[(f64, f64, f64, bool)] = &[
    (0.0, 0.50, 0.50, false),
    (1.0, 0.20, 0.25, false),
    (1.4, 0.20, 0.25, true),
    (2.2, 0.30, 0.30, true),
    (3.0, 0.75, 0.70, false),
    (3.4, 0.75, 0.70, true),
    (4.2, 0.80, 0.75, true),
    (5.5, 0.50, 0.50, false),
    (8.0, 0.45, 0.55, false),
];

fn cursor_at(t: f64) -> (f64, f64) {
    let i = PATH.partition_point(|k| k.0 <= t);
    if i == 0 {
        return (PATH[0].1, PATH[0].2);
    }
    if i >= PATH.len() {
        let l = PATH[PATH.len() - 1];
        return (l.1, l.2);
    }
    let a = PATH[i - 1];
    let b = PATH[i];
    let f = ((t - a.0) / (b.0 - a.0)).clamp(0.0, 1.0);
    let f = f * f * (3.0 - 2.0 * f);
    (a.1 + (b.1 - a.1) * f, a.2 + (b.2 - a.2) * f)
}

pub fn make_synthetic_project(dir: &Path, seconds: f64, with_audio: bool) -> anyhow::Result<Project> {
    make_synthetic_project_with(dir, seconds, with_audio, false)
}

/// Draw a simple stylised "person" (not a real camera feed) for camera-overlay tests.
fn draw_camera(base: *mut u8, bpr: usize, w: u32, h: u32, t: f64) {
    let (cx, cy) = (w as f64 * (0.5 + 0.03 * (t * 1.3).sin()), h as f64 * 0.42);
    let head_r = h as f64 * 0.17;
    for y in 0..h {
        let row = unsafe { std::slice::from_raw_parts_mut(base.add(y as usize * bpr), w as usize * 4) };
        for x in 0..w {
            let (fx, fy) = (x as f64, y as f64);
            let g = fy / h as f64;
            let mut c = [(90.0 + 60.0 * g) as u8, (110.0 + 40.0 * g) as u8, (140.0 - 30.0 * g) as u8]; // BGR bg
            let dh = ((fx - cx).powi(2) + (fy - cy).powi(2)).sqrt();
            let body = ((fx - cx) / (head_r * 2.1)).powi(2) + ((fy - h as f64 * 1.02) / (h as f64 * 0.42)).powi(2);
            if body < 1.0 {
                c = [170, 90, 60];
            }
            if dh < head_r {
                c = [150, 185, 230];
            }
            let px = &mut row[x as usize * 4..x as usize * 4 + 4];
            px[0] = c[0];
            px[1] = c[1];
            px[2] = c[2];
            px[3] = 255;
        }
    }
}

fn write_synthetic_camera(path: &Path, seconds: f64) -> anyhow::Result<()> {
    let (w, h, fps) = (640u32, 480u32, 30u32);
    let mut writer = AssetWriter::new(
        path,
        Some(VideoSettings {
            width: w,
            height: h,
            fps,
            codec: VideoCodec::H264,
            bitrate: bitrate_for(w, h, fps, 0.1),
            realtime: false,
            adaptor: true,
            srgb: true,
        }),
        None,
    )?;
    writer.start_session(cmtime_seconds(0.0));
    let n = (seconds * fps as f64) as u32;
    for i in 0..n {
        let t = i as f64 / fps as f64;
        let pb = crate::render::create_pixel_buffer(w, h)?;
        unsafe {
            CVPixelBufferLockBaseAddress(&pb, CVPixelBufferLockFlags(0));
            let base = CVPixelBufferGetBaseAddress(&pb) as *mut u8;
            let bpr = CVPixelBufferGetBytesPerRow(&pb);
            if base.is_null() {
                bail!("no base address");
            }
            draw_camera(base, bpr, w, h, t);
            CVPixelBufferUnlockBaseAddress(&pb, CVPixelBufferLockFlags(0));
        }
        writer.append_pixel_buffer(&pb, cmtime_seconds(t))?;
    }
    writer.end_session(cmtime_seconds(seconds));
    writer.finish()
}

pub fn make_synthetic_project_with(dir: &Path, seconds: f64, with_audio: bool, with_camera: bool) -> anyhow::Result<Project> {
    let (w, h, fps) = (1920u32, 1200u32, 30u32);
    std::fs::create_dir_all(dir)?;
    let paths = ProjectPaths::new(dir);
    let mut writer = AssetWriter::new(
        &paths.screen(),
        Some(VideoSettings {
            width: w,
            height: h,
            fps,
            codec: VideoCodec::Hevc,
            bitrate: bitrate_for(w, h, fps, 0.1),
            realtime: false,
            adaptor: true,
            srgb: true,
        }),
        None,
    )?;
    writer.start_session(cmtime_seconds(0.0));
    let n = (seconds * fps as f64) as u32;
    for i in 0..n {
        let t = i as f64 / fps as f64;
        let pb = crate::render::create_pixel_buffer(w, h)?;
        unsafe {
            CVPixelBufferLockBaseAddress(&pb, CVPixelBufferLockFlags(0));
            let base = CVPixelBufferGetBaseAddress(&pb) as *mut u8;
            let bpr = CVPixelBufferGetBytesPerRow(&pb);
            if base.is_null() {
                bail!("no base address");
            }
            draw_frame(base, bpr, w, h, t);
            CVPixelBufferUnlockBaseAddress(&pb, CVPixelBufferLockFlags(0));
        }
        writer.append_pixel_buffer(&pb, cmtime_seconds(t))?;
    }
    writer.end_session(cmtime_seconds(seconds));
    writer.finish()?;

    let mut has_audio = false;
    if with_audio {
        // 440 Hz tone with a soft envelope, written as system audio.
        let mut aw = AssetWriter::new(&paths.system_audio(), None, Some(AudioSettings { realtime: false, ..Default::default() }))?;
        aw.start_session(cmtime_seconds(0.0));
        let fmt = PcmFormat::stereo_f32()?;
        let total = (seconds * SAMPLE_RATE) as usize;
        let chunk = 4096;
        let mut pos = 0;
        while pos < total {
            let end = (pos + chunk).min(total);
            let mut buf = Vec::with_capacity((end - pos) * CHANNELS);
            for k in pos..end {
                let t = k as f64 / SAMPLE_RATE;
                let v = (t * 440.0 * std::f64::consts::TAU).sin() * 0.2 * (t * 1.5).sin().abs();
                buf.push(v as f32);
                buf.push(v as f32);
            }
            let sb = fmt.sample_buffer(&buf, cmtime_seconds(pos as f64 / SAMPLE_RATE))?;
            aw.append_audio_blocking(&sb)?;
            pos = end;
        }
        aw.finish()?;
        has_audio = true;
    }

    if with_camera {
        write_synthetic_camera(&paths.camera(), seconds)?;
    }

    // Cursor at 120 Hz.
    let mut samples = Vec::new();
    let steps = (seconds * 120.0) as usize;
    for k in 0..=steps {
        let t = k as f64 / 120.0;
        let (x, y) = cursor_at(t);
        let down = PATH.iter().any(|p| p.3 && t >= p.0 && t < p.0 + 0.12);
        samples.push(CursorSample { t, x, y, down, shape: CursorShape::Arrow });
    }
    let track = CursorTrack { samples };
    std::fs::write(paths.cursor(), serde_json::to_vec(&track)?)?;

    let meta = RecordingMeta {
        source: CaptureSource::Display { display_id: 0, name: "Synthetic".into() },
        width: w,
        height: h,
        duration: seconds,
        fps,
        region: Rect::new(0.0, 0.0, 960.0, 600.0),
        has_system_audio: has_audio,
        has_mic: false,
        has_camera: with_camera,
        camera_offset: 0.0,
        corner_px: 0.0,
        created_at: 0,
    };
    let mut project = Project::new("Synthetic".into(), meta);
    project.timeline.auto_zooms(&track.clicks());
    project.save(dir)?;
    Ok(project)
}

unsafe fn draw_frame(base: *mut u8, bpr: usize, w: u32, h: u32, t: f64) {
    let px = |x: u32, y: u32, c: [u8; 3]| unsafe {
        let p = base.add(y as usize * bpr + x as usize * 4);
        *p = c[2];
        *p.add(1) = c[1];
        *p.add(2) = c[0];
        *p.add(3) = 255;
    };
    let sidebar = w / 5;
    let toolbar = h / 14;
    let moving = ((t * 0.35).fract() * (w - sidebar - 200) as f64) as u32 + sidebar;
    for y in 0..h {
        for x in 0..w {
            let mut c = if y < toolbar {
                [0x2b, 0x2d, 0x33]
            } else if x < sidebar {
                [0x1e, 0x20, 0x26]
            } else {
                [0xf4, 0xf5, 0xf7]
            };
            // traffic lights
            if y < toolbar {
                for (i, col) in [[0xff, 0x5f, 0x57], [0xfe, 0xbc, 0x2e], [0x28, 0xc8, 0x40]].iter().enumerate() {
                    let cx = 40 + i as i64 * 34;
                    let cy = (toolbar / 2) as i64;
                    let dx = x as i64 - cx;
                    let dy = y as i64 - cy;
                    if dx * dx + dy * dy < 100 {
                        c = *col;
                    }
                }
            }
            // sidebar items
            if x < sidebar && y > toolbar && (y - toolbar) % 64 > 18 && (y - toolbar) % 64 < 34 && x > 30 && x < sidebar - 40 {
                c = [0x5a, 0x5e, 0x6a];
            }
            // content: text-like lines
            if x >= sidebar && y > toolbar + 40 {
                let row = (y - toolbar - 40) / 36;
                let in_line = (y - toolbar - 40) % 36 < 14;
                let line_len = sidebar + 120 + ((row * 7919) % 900);
                if in_line && x > sidebar + 60 && x < line_len.min(w - 60) {
                    c = if row % 5 == 0 { [0x31, 0x5b, 0xf5] } else { [0x9a, 0x9e, 0xa8] };
                }
            }
            // moving card
            if x >= moving && x < moving + 200 && y > h / 2 && y < h / 2 + 140 {
                c = [0xff, 0x6b, 0x4a];
            }
            px(x, y, c);
        }
    }
}
