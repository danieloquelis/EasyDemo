//! Recording: Windows.Graphics.Capture for the picture, WASAPI for sound, the pointer, the project.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::{Context as _, bail};
use easydemo_core::project::{CaptureSource, Project, ProjectPaths, RecordingMeta, Rect};
use parking_lot::Mutex;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Dwm::{DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND, DWM_WINDOW_CORNER_PREFERENCE, DwmGetWindowAttribute};
use windows::Win32::UI::HiDpi::GetDpiForWindow;

use super::content::frame_of;
use super::wasapi::{AudioCapture, Mixer, Source};
use super::wgc::{Capture, Frame, copy_part};
use crate::capture::{CaptureTarget, DEVICE_TIMEOUT, MicStats, RawCursor, RecordOptions, SystemAudio, save_project};
use crate::content::list_content;
use crate::media::{AssetWriter, AudioSettings, SCREEN_CODEC, VideoSettings, bitrate_for};
use crate::render::Picture;
use crate::util::host_seconds;

struct Writers {
    screen: AssetWriter,
    system: Option<AssetWriter>,
    mic: Option<AssetWriter>,
    /// Time of the first picture: time zero of the recording.
    t0: Option<f64>,
    last_video: f64,
    frames: u64,
    /// Pictures that came from Windows, and those the encoder had no room for.
    arrived: u64,
    busy: u64,
    mic_stats: MicStats,
    /// Where the picture is copied before it is written.
    scratch: Picture,
}

pub struct Recorder {
    opts: RecordOptions,
    capture: Capture,
    system: Option<(AudioCapture, Arc<Mutex<Mixer>>)>,
    mic: Option<(AudioCapture, Arc<Mutex<Mixer>>)>,
    writers: Arc<Mutex<Option<Writers>>>,
    cursor_stop: Arc<AtomicBool>,
    cursor_thread: Option<JoinHandle<Vec<RawCursor>>>,
    camera: Option<crate::camera::CameraRecorder>,
    source: CaptureSource,
    region: Rect,
    width: u32,
    height: u32,
    corner_px: f64,
    started: Instant,
    /// The display would otherwise go dark while someone only talks.
    _awake: crate::util::KeepAwake,
    /// Shown again when the recording ends.
    _icons: Option<super::desktop::HiddenIcons>,
}

fn rect(r: windows::Win32::Foundation::RECT) -> Rect {
    Rect::new(r.left.into(), r.top.into(), (r.right - r.left).into(), (r.bottom - r.top).into())
}

fn hwnd(id: u32) -> HWND {
    HWND(id as i32 as isize as _)
}

/// Windows 11 rounds the corners of most windows by 8 points.
fn corner_px(window: HWND) -> f64 {
    let mut pref = DWM_WINDOW_CORNER_PREFERENCE::default();
    let size = size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32;
    let known = unsafe { DwmGetWindowAttribute(window, DWMWA_WINDOW_CORNER_PREFERENCE, (&raw mut pref).cast(), size) }.is_ok();
    if known && pref == DWMWCP_DONOTROUND {
        return 0.0;
    }
    8.0 * f64::from(unsafe { GetDpiForWindow(window) }.max(96)) / 96.0
}

/// The processes whose sound to record, found by their program file.
fn app_processes(exes: &[String]) -> Vec<u32> {
    use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS};
    let mut all = Vec::new();
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return Vec::new() };
        let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(snap, &mut e).is_ok();
        while more {
            let n = e.szExeFile.iter().position(|c| *c == 0).unwrap_or(e.szExeFile.len());
            all.push((e.th32ProcessID, e.th32ParentProcessID, String::from_utf16_lossy(&e.szExeFile[..n]).to_lowercase()));
            more = Process32NextW(snap, &mut e).is_ok();
        }
        let _ = windows::Win32::Foundation::CloseHandle(snap);
    }
    // The first process of each app: its tree holds the others.
    all.iter()
        .filter(|(_, parent, exe)| exes.contains(exe) && !all.iter().any(|(p, _, e)| p == parent && e == exe))
        .map(|(pid, _, _)| *pid)
        .collect()
}

impl Recorder {
    pub fn start(opts: RecordOptions) -> anyhow::Result<Self> {
        let displays = list_content()?.displays;
        let display = |id: u32| displays.iter().find(|d| d.id == id).context("display not found");
        let (item, source, region, offset, corner) = match &opts.target {
            CaptureTarget::Display { display_id } => {
                let d = display(*display_id)?;
                let (x, y, w, h) = d.frame;
                let src = CaptureSource::Display { display_id: *display_id, name: d.name.clone() };
                (super::wgc::display_item(*display_id)?, src, Rect::new(x, y, w, h), (0, 0), 0.0)
            }
            CaptureTarget::Window { window_id } => {
                let h = hwnd(*window_id);
                let frame = frame_of(h).context("window not found")?;
                let title = list_content()?.windows.into_iter().find(|w| w.id == *window_id);
                let (app, title) = title.map(|w| (w.app, w.title)).unwrap_or_default();
                let src = CaptureSource::Window { window_id: *window_id, app, title };
                (super::wgc::window_item(*window_id)?, src, rect(frame), (0, 0), corner_px(h))
            }
            CaptureTarget::Area { display_id, x, y, width, height } => {
                let d = display(*display_id)?;
                let src = CaptureSource::Area { display_id: *display_id, x: *x, y: *y, width: *width, height: *height };
                let offset = ((x - d.frame.0).max(0.0).round() as u32, (y - d.frame.1).max(0.0).round() as u32);
                (super::wgc::display_item(*display_id)?, src, Rect::new(*x, *y, *width, *height), offset, 0.0)
            }
        };
        // A window recording shows no desktop.
        let hide = opts.hide_desktop_icons && !matches!(source, CaptureSource::Window { .. });
        let icons = hide.then(super::desktop::HiddenIcons::new);
        let even = |v: f64| ((v.round() as u32) + 1) & !1;
        let (width, height) = (even(region.width), even(region.height));

        let paths = ProjectPaths::new(&opts.project_dir);
        std::fs::create_dir_all(&opts.project_dir)?;
        let screen = AssetWriter::new(
            &paths.screen(),
            Some(VideoSettings {
                width,
                height,
                fps: opts.fps,
                codec: SCREEN_CODEC,
                bitrate: bitrate_for(width, height, opts.fps, 0.2),
                realtime: true,
                adaptor: false,
                srgb: true,
            }),
            None,
        )?;
        let system = match opts.system_audio {
            SystemAudio::Off => None,
            _ => Some(AssetWriter::new(&paths.system_audio(), None, Some(AudioSettings::default()))?),
        };
        let mic = match opts.mic {
            Some(_) => Some(AssetWriter::new(&paths.mic(), None, Some(AudioSettings { channels: 1, bitrate: 128_000, ..Default::default() }))?),
            None => None,
        };
        let scratch = screen.new_picture(width, height)?;
        let writers = Arc::new(Mutex::new(Some(Writers {
            screen,
            system,
            mic,
            t0: None,
            last_video: 0.0,
            frames: 0,
            arrived: 0,
            busy: 0,
            mic_stats: MicStats::default(),
            scratch,
        })));

        // Sound waits a moment in a mixer, so that pieces from several apps line up by time.
        let sound = |is_mic: bool, src: Source| -> anyhow::Result<(AudioCapture, Arc<Mutex<Mixer>>)> {
            let w = writers.clone();
            let mixer = Arc::new(Mutex::new(Mixer::new(if is_mic { 1 } else { 2 }, move |samples, t| {
                let mut guard = w.lock();
                let Some(g) = guard.as_mut() else { return };
                let Some(t0) = g.t0 else { return };
                let channels = if is_mic { 1 } else { 2 };
                // Only sound from the first picture on.
                let skip = (((t0 - t) * crate::media::SAMPLE_RATE).ceil().max(0.0) as usize * channels).min(samples.len());
                let (samples, t) = (&samples[skip..], t.max(t0));
                if samples.is_empty() {
                    return;
                }
                let chunk = super::pcm::PcmChunk { samples: samples.to_vec(), channels: channels as u32, pts: t };
                if is_mic {
                    if let Some(m) = g.mic.as_mut() {
                        let ok = m.append_audio(&chunk);
                        g.mic_stats.add(ok, t - t0);
                    }
                } else if let Some(s) = g.system.as_mut() {
                    s.append_audio(&chunk);
                }
            })));
            let m = mixer.clone();
            let capture = AudioCapture::start(
                src,
                Box::new(move |samples, channels, t| {
                    let mut m = m.lock();
                    m.add(samples, channels, t);
                    m.flush(host_seconds() - 0.3);
                }),
            )?;
            Ok((capture, mixer))
        };
        let system_sound = match &opts.system_audio {
            SystemAudio::Off => None,
            SystemAudio::All => Some(Source::Everything),
            SystemAudio::Apps(exes) => Some(Source::Apps(app_processes(exes))),
        };
        let system = system_sound.and_then(|s| sound(false, s).inspect_err(|e| log::warn!("system sound: {e:#}")).ok());
        let mic_sound = opts.mic.clone().and_then(|id| sound(true, Source::Mic(id)).inspect_err(|e| log::warn!("microphone: {e:#}")).ok());

        let cursor_stop = Arc::new(AtomicBool::new(false));
        let cursor_thread = {
            let stop = cursor_stop.clone();
            let window = match &opts.target {
                CaptureTarget::Window { window_id } => Some(*window_id),
                _ => None,
            };
            Some(std::thread::Builder::new().name("cursor".into()).spawn(move || cursor_loop(stop, region, window))?)
        };

        let camera = match &opts.camera {
            Some(id) => crate::camera::CameraRecorder::start(id, &paths.camera()).inspect_err(|e| log::warn!("camera failed to start: {e:#}")).ok(),
            None => None,
        };

        // Microphones and cameras take a moment to deliver, so the picture starts last: its first
        // frame is time zero for everything.
        let waiting = Instant::now();
        while waiting.elapsed() < DEVICE_TIMEOUT {
            let mic_ok = mic_sound.as_ref().is_none_or(|(m, _)| m.live());
            if mic_ok && camera.as_ref().is_none_or(|c| c.warmed_up()) {
                break;
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        log::debug!("devices ready after {:.2}s", waiting.elapsed().as_secs_f64());

        let w = writers.clone();
        let capture = Capture::start(&item, opts.fps, move |f: Frame| {
            let mut guard = w.lock();
            let Some(g) = guard.as_mut() else { return };
            if g.t0.is_none() {
                g.t0 = Some(f.time);
                g.screen.start_session(f.time);
                g.system.as_mut().map(|s| s.start_session(f.time));
                g.mic.as_mut().map(|m| m.start_session(f.time));
            }
            g.arrived += 1;
            if f.time <= g.last_video {
                return;
            }
            if let Err(e) = copy_part(&f, offset.0, offset.1, &g.scratch) {
                log::warn!("{e:#}");
                return;
            }
            match g.screen.append_video(&g.scratch, f.time) {
                Ok(true) => {
                    g.frames += 1;
                    g.last_video = f.time;
                }
                Ok(false) => g.busy += 1,
                Err(e) => log::warn!("{e:#}"),
            }
        });
        let capture = match capture {
            Ok(c) => c,
            Err(e) => {
                cursor_stop.store(true, Ordering::SeqCst);
                if let Some(c) = camera {
                    let _ = c.stop();
                }
                bail!("start capture: {e:#}");
            }
        };

        Ok(Self {
            opts,
            capture,
            system,
            mic: mic_sound,
            writers,
            cursor_stop,
            cursor_thread,
            camera,
            source,
            region,
            width,
            height,
            corner_px: corner,
            started: Instant::now(),
            _awake: crate::util::KeepAwake::new("Recording the screen", true),
            _icons: icons,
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

    /// Stop everything and write the project.
    pub fn stop(mut self) -> anyhow::Result<Project> {
        let end_host = host_seconds();
        self.capture.stop();
        for (capture, mixer) in [self.system.take(), self.mic.take()].into_iter().flatten() {
            capture.stop();
            mixer.lock().finish();
        }
        self.cursor_stop.store(true, Ordering::SeqCst);
        let raw_cursor = self.cursor_thread.take().map(|h| h.join().unwrap_or_default()).unwrap_or_default();
        let camera_start = self.camera.take().map(|c| c.stop());

        let writers = self.writers.lock().take().context("recorder already stopped")?;
        let Writers { mut screen, system, mic, mic_stats, t0, last_video, frames, arrived, busy, .. } = writers;
        log::info!("pictures: {arrived} arrived, {frames} written, {busy} dropped while the encoder was busy");
        let Some(t0) = t0 else { bail!("no frames were captured") };
        let duration = (end_host - t0).max(last_video - t0).max(0.1);
        let end = t0 + duration;
        if mic.is_some() && (mic_stats.dropped > 0 || mic_stats.last < duration - 0.5 || mic_stats.first.is_none_or(|f| f > 0.2)) {
            log::warn!("microphone audio is incomplete: {mic_stats:?}, video {duration:.2}s");
        }
        screen.end_session(end);
        screen.finish().context("finalizing screen recording")?;
        let finish = |w: Option<AssetWriter>, name: &str| {
            w.is_some_and(|mut w| {
                w.end_session(end);
                w.finish().map_err(|e| log::warn!("{name}: {e:#}")).is_ok()
            })
        };
        let has_system = finish(system, "system audio");
        let has_mic = finish(mic, "mic audio");
        let paths = ProjectPaths::new(&self.opts.project_dir);
        if !has_system {
            std::fs::remove_file(paths.system_audio()).ok();
        }
        if !has_mic {
            std::fs::remove_file(paths.mic()).ok();
        }
        let meta = RecordingMeta {
            source: self.source.clone(),
            width: self.width,
            height: self.height,
            duration,
            fps: self.opts.fps,
            region: self.region,
            has_system_audio: has_system,
            has_mic,
            has_camera: false,
            camera_offset: 0.0,
            corner_px: self.corner_px,
            created_at: 0,
        };
        save_project(&self.opts.project_dir, meta, &raw_cursor, t0, camera_start)
    }

    /// Abort and delete the partial project.
    pub fn cancel(mut self) {
        self.capture.stop();
        self.system.take();
        self.mic.take();
        self.cursor_stop.store(true, Ordering::SeqCst);
        if let Some(h) = self.cursor_thread.take() {
            let _ = h.join();
        }
        if let Some(c) = self.camera.take() {
            let _ = c.stop();
        }
        // The writers close their files before the folder goes.
        self.writers.lock().take();
        std::fs::remove_dir_all(&self.opts.project_dir).ok();
    }
}

fn cursor_loop(stop: Arc<AtomicBool>, mut region: Rect, window: Option<u32>) -> Vec<RawCursor> {
    let mut out = Vec::with_capacity(120 * 60 * 5);
    let period = Duration::from_micros(1_000_000 / 120);
    let pointer = super::cursor::Pointer::new();
    let mut last_refresh = Instant::now();
    while !stop.load(Ordering::Relaxed) {
        let t = host_seconds();
        if let Some(id) = window.filter(|_| last_refresh.elapsed() > Duration::from_millis(100)) {
            if let Some(r) = frame_of(hwnd(id)) {
                region = rect(r);
            }
            last_refresh = Instant::now();
        }
        if let Some((p, down, shape)) = pointer.now() {
            let x = (f64::from(p.x) - region.x) / region.width.max(1.0);
            let y = (f64::from(p.y) - region.y) / region.height.max(1.0);
            out.push(RawCursor { host: t, x, y, down, shape });
        }
        std::thread::sleep(period);
    }
    out
}
