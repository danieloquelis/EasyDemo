//! Recording: ScreenCaptureKit video + audio streams, cursor tracking, project output.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::{Context as _, anyhow, bail};
use easydemo_core::cursor::{CursorSample, CursorShape, CursorTrack};
use easydemo_core::project::{CaptureSource, Project, ProjectPaths, RecordingMeta, Rect};
use objc2_core_graphics::{CGEvent, CGEventSource, CGEventSourceStateID, CGMouseButton};
use objc2_core_media::CMTime;
use parking_lot::Mutex;
use screencapturekit::cm::SCFrameStatus;
use screencapturekit::prelude::*;

use crate::media::writer::{AssetWriter, AudioSettings, VideoCodec, VideoSettings, bitrate_for};
use crate::util::{cmtime_to_seconds, host_seconds};

#[derive(Clone, Debug, PartialEq)]
pub enum CaptureTarget {
    Display { display_id: u32 },
    Window { window_id: u32 },
    /// Area in global points (top-left origin) on a given display.
    Area { display_id: u32, x: f64, y: f64, width: f64, height: f64 },
}

#[derive(Clone, Debug, PartialEq, Default)]
pub enum SystemAudio {
    #[default]
    Off,
    All,
    /// Only these apps (bundle identifiers).
    Apps(Vec<String>),
}

#[derive(Clone, Debug)]
pub struct RecordOptions {
    pub target: CaptureTarget,
    pub system_audio: SystemAudio,
    /// Microphone device id (see [`crate::content::list_microphones`]).
    pub mic: Option<String>,
    /// Camera device unique id.
    pub camera: Option<String>,
    pub fps: u32,
    /// Exclude Finder's desktop icon windows from display/area captures.
    pub hide_desktop_icons: bool,
    /// Project directory to create (e.g. `~/Movies/EasyDemo/Recording 1.easydemo`).
    pub project_dir: PathBuf,
}

struct Writers {
    screen: AssetWriter,
    system: Option<AssetWriter>,
    mic: Option<AssetWriter>,
    t0: Option<CMTime>,
    last_video: f64,
    frames: u64,
    paused: bool,
}

pub struct Recorder {
    opts: RecordOptions,
    video_stream: SCStream,
    audio_stream: Option<SCStream>,
    writers: Arc<Mutex<Option<Writers>>>,
    cursor_stop: Arc<AtomicBool>,
    cursor_thread: Option<JoinHandle<Vec<RawCursor>>>,
    camera: Option<crate::camera::CameraRecorder>,
    source: CaptureSource,
    region: Rect,
    width: u32,
    height: u32,
    started: Instant,
}

#[derive(Clone, Copy)]
struct RawCursor {
    host: f64,
    x: f64,
    y: f64,
    down: bool,
    shape: CursorShape,
}

fn sc_rect(x: f64, y: f64, w: f64, h: f64) -> screencapturekit::cg::CGRect {
    screencapturekit::cg::CGRect::new(x, y, w, h)
}

/// Reinterpret a screencapturekit sample buffer as an objc2 one (same CF object).
fn as_cm(sb: &CMSampleBuffer) -> &objc2_core_media::CMSampleBuffer {
    unsafe { &*(sb.as_ptr() as *const objc2_core_media::CMSampleBuffer) }
}

impl Recorder {
    pub fn start(opts: RecordOptions) -> anyhow::Result<Self> {
        let content = SCShareableContent::get().map_err(|e| anyhow!("screen recording permission needed ({e})"))?;
        let own_pid = std::process::id() as i32;
        let apps = content.applications();
        let own_apps: Vec<&SCRunningApplication> = apps.iter().filter(|a| a.process_id() == own_pid).collect();

        let displays = content.displays();
        let all_windows = content.windows();
        let desktop_icons: Vec<&SCWindow> = if opts.hide_desktop_icons {
            all_windows
                .iter()
                .filter(|w| {
                    w.window_layer() < 0
                        && w.owning_application().map(|a| a.bundle_identifier() == "com.apple.finder").unwrap_or(false)
                })
                .collect()
        } else {
            Vec::new()
        };
        let find_display = |id: u32| -> anyhow::Result<&SCDisplay> {
            displays.iter().find(|d| d.display_id() == id).context("display not found")
        };

        let (filter, source, region, source_rect) = match &opts.target {
            CaptureTarget::Display { display_id } => {
                let d = find_display(*display_id)?;
                let f = d.frame();
                let filter = SCContentFilter::create()
                    .with_display(d)
                    .with_excluding_applications(&own_apps, &desktop_icons)
                    .build()?;
                let src = CaptureSource::Display { display_id: *display_id, name: "Display".into() };
                (filter, src, Rect::new(f.origin.x, f.origin.y, f.size.width, f.size.height), None)
            }
            CaptureTarget::Window { window_id } => {
                let windows = content.windows();
                let w = windows.iter().find(|w| w.window_id() == *window_id).context("window not found")?;
                let f = w.frame();
                let filter = SCContentFilter::create().with_window(w).build()?;
                let app = w.owning_application().map(|a| a.application_name()).unwrap_or_default();
                let src = CaptureSource::Window { window_id: *window_id, app, title: w.title().unwrap_or_default() };
                (filter, src, Rect::new(f.origin.x, f.origin.y, f.size.width, f.size.height), None)
            }
            CaptureTarget::Area { display_id, x, y, width, height } => {
                let d = find_display(*display_id)?;
                let f = d.frame();
                let filter = SCContentFilter::create()
                    .with_display(d)
                    .with_excluding_applications(&own_apps, &desktop_icons)
                    .build()?;
                let src = CaptureSource::Area { display_id: *display_id, x: *x, y: *y, width: *width, height: *height };
                // source rect is display-local
                let local = sc_rect(x - f.origin.x, y - f.origin.y, *width, *height);
                (filter, src, Rect::new(*x, *y, *width, *height), Some(local))
            }
        };

        let scale = filter.point_pixel_scale().max(1.0) as f64;
        let even = |v: f64| ((v.round() as u32) + 1) & !1;
        let width = even(region.width * scale);
        let height = even(region.height * scale);

        let mut config = SCStreamConfiguration::new()
            .with_width(width)
            .with_height(height)
            .with_pixel_format(PixelFormat::BGRA)
            .with_shows_cursor(false)
            .with_fps(opts.fps)
            .with_queue_depth(8);
        if let Some(r) = source_rect {
            config = config.with_source_rect(r);
        }

        let paths = ProjectPaths::new(&opts.project_dir);
        std::fs::create_dir_all(&opts.project_dir)?;

        let screen = AssetWriter::new(
            &paths.screen(),
            Some(VideoSettings {
                width,
                height,
                fps: opts.fps,
                codec: VideoCodec::Hevc,
                bitrate: bitrate_for(width, height, opts.fps, 0.09),
                realtime: true,
                adaptor: false,
            }),
            None,
        )?;
        let system = if opts.system_audio != SystemAudio::Off {
            Some(AssetWriter::new(&paths.system_audio(), None, Some(AudioSettings::default()))?)
        } else {
            None
        };
        let mic = if opts.mic.is_some() {
            Some(AssetWriter::new(&paths.mic(), None, Some(AudioSettings { channels: 1, bitrate: 128_000, ..Default::default() }))?)
        } else {
            None
        };
        let writers = Arc::new(Mutex::new(Some(Writers {
            screen,
            system,
            mic,
            t0: None,
            last_video: 0.0,
            frames: 0,
            paused: false,
        })));

        // --- video stream
        let mut video_stream = SCStream::new(&filter, &config)?;
        {
            let w = writers.clone();
            video_stream.add_output_handler(
                move |sb: CMSampleBuffer, _t: SCStreamOutputType| {
                    let status = sb.frame_status();
                    if !matches!(status, Some(SCFrameStatus::Complete) | Some(SCFrameStatus::Started) | None) {
                        return;
                    }
                    if sb.image_buffer().is_none() {
                        return;
                    }
                    let cm = as_cm(&sb);
                    let pts = unsafe { cm.presentation_time_stamp() };
                    let mut guard = w.lock();
                    let Some(g) = guard.as_mut() else { return };
                    if g.paused {
                        return;
                    }
                    if g.t0.is_none() {
                        g.t0 = Some(pts);
                        g.screen.start_session(pts);
                        if let Some(s) = g.system.as_mut() {
                            s.start_session(pts);
                        }
                        if let Some(m) = g.mic.as_mut() {
                            m.start_session(pts);
                        }
                    }
                    if g.screen.append_video_sample(cm) {
                        g.frames += 1;
                        g.last_video = cmtime_to_seconds(pts);
                    }
                },
                SCStreamOutputType::Screen,
            )?;
        }

        // --- audio stream (system audio and/or mic). A separate stream lets us pick apps
        // independently of what is visible.
        let audio_stream = if opts.system_audio != SystemAudio::Off || opts.mic.is_some() {
            let d = displays.first().context("no display")?;
            let afilter = match &opts.system_audio {
                SystemAudio::Apps(bundles) => {
                    let sel: Vec<&SCRunningApplication> =
                        apps.iter().filter(|a| bundles.contains(&a.bundle_identifier())).collect();
                    SCContentFilter::create().with_display(d).with_including_applications(&sel, &[]).build()?
                }
                _ => SCContentFilter::create().with_display(d).with_excluding_applications(&own_apps, &[]).build()?,
            };
            let mut aconfig = SCStreamConfiguration::new()
                .with_width(2)
                .with_height(2)
                .with_fps(1)
                .with_captures_audio(opts.system_audio != SystemAudio::Off)
                .with_excludes_current_process_audio(true)
                .with_sample_rate(48_000)
                .with_channel_count(2);
            if let Some(id) = &opts.mic {
                aconfig = aconfig.with_captures_microphone(true)?;
                if !id.is_empty() && id != "default" {
                    aconfig = aconfig.with_microphone_capture_device_id(id)?;
                }
            }
            let mut s = SCStream::new(&afilter, &aconfig)?;
            if opts.system_audio != SystemAudio::Off {
                let w = writers.clone();
                s.add_output_handler(
                    move |sb: CMSampleBuffer, _t: SCStreamOutputType| {
                        let cm = as_cm(&sb);
                        let mut guard = w.lock();
                        let Some(g) = guard.as_mut() else { return };
                        let Some(t0) = g.t0 else { return };
                        if g.paused {
                            return;
                        }
                        let pts = unsafe { cm.presentation_time_stamp() };
                        if cmtime_to_seconds(pts) < cmtime_to_seconds(t0) {
                            return;
                        }
                        if let Some(sys) = g.system.as_mut() {
                            sys.append_audio_sample(cm);
                        }
                    },
                    SCStreamOutputType::Audio,
                )?;
            }
            if opts.mic.is_some() {
                let w = writers.clone();
                s.add_output_handler(
                    move |sb: CMSampleBuffer, _t: SCStreamOutputType| {
                        let cm = as_cm(&sb);
                        let mut guard = w.lock();
                        let Some(g) = guard.as_mut() else { return };
                        let Some(t0) = g.t0 else { return };
                        if g.paused {
                            return;
                        }
                        let pts = unsafe { cm.presentation_time_stamp() };
                        if cmtime_to_seconds(pts) < cmtime_to_seconds(t0) {
                            return;
                        }
                        if let Some(m) = g.mic.as_mut() {
                            m.append_audio_sample(cm);
                        }
                    },
                    SCStreamOutputType::Microphone,
                )?;
            }
            Some(s)
        } else {
            None
        };

        // --- cursor tracking
        let cursor_stop = Arc::new(AtomicBool::new(false));
        let cursor_thread = {
            let stop = cursor_stop.clone();
            let window_id = match &opts.target {
                CaptureTarget::Window { window_id } => Some(*window_id),
                _ => None,
            };
            Some(std::thread::Builder::new().name("cursor".into()).spawn(move || cursor_loop(stop, region, window_id))?)
        };

        let camera = match &opts.camera {
            Some(id) => match crate::camera::CameraRecorder::start(id, &paths.camera()) {
                Ok(c) => Some(c),
                Err(e) => {
                    log::warn!("camera failed to start: {e:#}");
                    None
                }
            },
            None => None,
        };

        video_stream.start_capture().map_err(|e| anyhow!("start capture: {e}"))?;
        if let Some(a) = &audio_stream {
            if let Err(e) = a.start_capture() {
                log::warn!("audio capture failed: {e}");
            }
        }

        Ok(Self {
            opts,
            video_stream,
            audio_stream,
            writers,
            cursor_stop,
            cursor_thread,
            camera,
            source,
            region,
            width,
            height,
            started: Instant::now(),
        })
    }

    pub fn elapsed(&self) -> Duration {
        self.started.elapsed()
    }

    pub fn frames(&self) -> u64 {
        self.writers.lock().as_ref().map(|w| w.frames).unwrap_or(0)
    }

    pub fn project_dir(&self) -> &Path {
        &self.opts.project_dir
    }

    /// Stop everything and write the project. Returns the project.
    pub fn stop(mut self) -> anyhow::Result<Project> {
        let end_host = host_seconds();
        let _ = self.video_stream.stop_capture();
        if let Some(a) = &self.audio_stream {
            let _ = a.stop_capture();
        }
        self.cursor_stop.store(true, Ordering::SeqCst);
        let raw_cursor = self.cursor_thread.take().map(|h| h.join().unwrap_or_default()).unwrap_or_default();
        let camera_start = self.camera.take().map(|c| c.stop());

        // Let in-flight callbacks drain.
        std::thread::sleep(Duration::from_millis(150));

        let writers = self.writers.lock().take().context("recorder already stopped")?;
        let (t0, last_video) = (writers.t0, writers.last_video);
        let Some(t0) = t0 else {
            bail!("no frames were captured (is screen recording permission granted?)");
        };
        let t0s = cmtime_to_seconds(t0);
        let duration = (end_host - t0s).max(last_video - t0s).max(0.1);

        let end = crate::util::cmtime_seconds(t0s + duration);
        let mut has_system = false;
        let mut has_mic = false;
        let Writers { mut screen, system, mic, .. } = writers;
        screen.end_session(end);
        screen.finish().context("finalizing screen recording")?;
        if let Some(mut s) = system {
            s.end_session(end);
            has_system = s.finish().map_err(|e| log::warn!("system audio: {e:#}")).is_ok();
        }
        if let Some(mut m) = mic {
            m.end_session(end);
            has_mic = m.finish().map_err(|e| log::warn!("mic audio: {e:#}")).is_ok();
        }

        let paths = ProjectPaths::new(&self.opts.project_dir);
        if !has_system {
            std::fs::remove_file(paths.system_audio()).ok();
        }
        if !has_mic {
            std::fs::remove_file(paths.mic()).ok();
        }

        let track = CursorTrack {
            samples: raw_cursor
                .iter()
                .filter(|c| c.host >= t0s - 0.05)
                .map(|c| CursorSample { t: (c.host - t0s).max(0.0), x: c.x, y: c.y, down: c.down, shape: c.shape })
                .collect(),
        };
        std::fs::write(paths.cursor(), serde_json::to_vec(&track)?)?;

        let (has_camera, camera_offset) = match camera_start {
            Some(Ok(start_host)) if paths.camera().exists() => (true, start_host - t0s),
            Some(Err(e)) => {
                log::warn!("camera: {e:#}");
                (false, 0.0)
            }
            _ => (false, 0.0),
        };

        let name = self
            .opts
            .project_dir
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "Recording".into());
        let meta = RecordingMeta {
            source: self.source.clone(),
            width: self.width,
            height: self.height,
            duration,
            fps: self.opts.fps,
            region: self.region,
            has_system_audio: has_system,
            has_mic,
            has_camera,
            camera_offset,
            created_at: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0),
        };
        let mut project = Project::new(name, meta);
        project.timeline.auto_zooms(&track.clicks());
        project.save(&self.opts.project_dir)?;
        Ok(project)
    }

    /// Abort and delete the partial project.
    pub fn cancel(mut self) {
        let _ = self.video_stream.stop_capture();
        if let Some(a) = &self.audio_stream {
            let _ = a.stop_capture();
        }
        self.cursor_stop.store(true, Ordering::SeqCst);
        if let Some(h) = self.cursor_thread.take() {
            let _ = h.join();
        }
        if let Some(c) = self.camera.take() {
            let _ = c.stop();
        }
        std::fs::remove_dir_all(&self.opts.project_dir).ok();
    }
}

fn cursor_loop(stop: Arc<AtomicBool>, mut region: Rect, window_id: Option<u32>) -> Vec<RawCursor> {
    let mut out = Vec::with_capacity(120 * 60 * 5);
    let period = Duration::from_micros(1_000_000 / 120);
    let mut last_region_refresh = Instant::now();
    let shapes = crate::cursor_shape::ShapeDetector::new();
    let mut shape = CursorShape::Arrow;
    let mut last_shape_check = Instant::now() - Duration::from_secs(1);
    while !stop.load(Ordering::Relaxed) {
        let t = host_seconds();
        let loc = CGEvent::location(CGEvent::new(None).as_deref());
        let down = CGEventSource::button_state(CGEventSourceStateID::CombinedSessionState, CGMouseButton::Left);
        if let Some(wid) = window_id {
            if last_region_refresh.elapsed() > Duration::from_millis(100) {
                if let Some(r) = crate::cursor_shape::window_frame(wid) {
                    region = r;
                }
                last_region_refresh = Instant::now();
            }
        }
        if last_shape_check.elapsed() > Duration::from_millis(50) {
            shape = shapes.current();
            last_shape_check = Instant::now();
        }
        let x = (loc.x - region.x) / region.width.max(1.0);
        let y = (loc.y - region.y) / region.height.max(1.0);
        out.push(RawCursor { host: t, x, y, down, shape });
        std::thread::sleep(period);
    }
    out
}
