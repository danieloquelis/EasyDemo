//! Media Foundation cameras: a list, and one reader per camera that the preview and the recording share.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;

use anyhow::{Context as _, bail};
use parking_lot::Mutex;
use windows::Win32::Media::MediaFoundation::*;
use windows::core::{GUID, HSTRING, Interface, PWSTR};

use super::reader::attributes;
use super::util::{host_seconds, init};
use crate::media::{AssetWriter, VideoCodec, VideoSettings};

/// The first pictures of a camera are dark while the exposure settles.
const WARM_UP: f64 = 0.9;

#[derive(Clone, Debug, PartialEq)]
pub struct CameraInfo {
    pub id: String,
    pub name: String,
}

fn string(a: &IMFActivate, key: &GUID) -> String {
    unsafe {
        let (mut s, mut len) = (PWSTR::null(), 0u32);
        if a.GetAllocatedString(key, &mut s, &mut len).is_err() {
            return String::new();
        }
        let text = s.to_string().unwrap_or_default();
        windows::Win32::System::Com::CoTaskMemFree(Some(s.0.cast()));
        text
    }
}

fn devices() -> anyhow::Result<Vec<IMFActivate>> {
    init();
    let a = attributes(1)?;
    unsafe {
        a.SetGUID(&MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE, &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID)?;
        let (mut list, mut count) = (std::ptr::null_mut(), 0u32);
        MFEnumDeviceSources(&a, &mut list, &mut count)?;
        // Without a camera the list is null, and a slice may not start at null even when empty.
        if list.is_null() {
            return Ok(Vec::new());
        }
        let found = std::slice::from_raw_parts(list as *const Option<IMFActivate>, count as usize).iter().flatten().cloned().collect();
        // The list holds a reference of each; the clones above hold their own.
        for i in 0..count as usize {
            std::ptr::drop_in_place(list.add(i));
        }
        windows::Win32::System::Com::CoTaskMemFree(Some(list.cast()));
        Ok(found)
    }
}

pub fn list_cameras() -> Vec<CameraInfo> {
    let list = devices().unwrap_or_else(|e| {
        log::warn!("cameras: {e:#}");
        Vec::new()
    });
    list.iter()
        .map(|a| CameraInfo {
            id: string(a, &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK),
            name: string(a, &MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME),
        })
        .collect()
}

/// Windows asks nothing; a camera that is switched off in the privacy settings fails to open.
pub fn camera_permission() -> Option<bool> {
    Some(true)
}

pub fn microphone_permission() -> Option<bool> {
    Some(true)
}

pub fn request_camera_permission() -> bool {
    true
}

pub fn request_microphone_permission() -> bool {
    true
}

/// One camera picture: BGRA, top row first.
pub struct CamFrame {
    pub bgra: Vec<u8>,
    pub width: u32,
    pub height: u32,
    /// Seconds on the [`host_seconds`] clock.
    pub time: f64,
}

type Listener = Box<dyn FnMut(&CamFrame) + Send>;

/// A running camera. It stops when nobody listens any more.
struct Session {
    id: String,
    listeners: Mutex<Vec<(u64, Listener)>>,
    stop: Arc<AtomicBool>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

static SESSIONS: Mutex<Vec<Weak<Session>>> = Mutex::new(Vec::new());
static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

impl Drop for Session {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.lock().take() {
            if t.thread().id() != std::thread::current().id() {
                let _ = t.join();
            }
        }
    }
}

/// Receives the pictures of a camera for as long as it exists.
pub struct Listening {
    session: Arc<Session>,
    key: u64,
}

impl Drop for Listening {
    fn drop(&mut self) {
        self.session.listeners.lock().retain(|(k, _)| *k != self.key);
    }
}

fn listen(device_id: &str, f: Listener) -> anyhow::Result<Listening> {
    let mut sessions = SESSIONS.lock();
    sessions.retain(|s| s.strong_count() > 0);
    let session = match sessions.iter().filter_map(Weak::upgrade).find(|s| s.id == device_id) {
        Some(s) => s,
        None => {
            let s = start_session(device_id)?;
            sessions.push(Arc::downgrade(&s));
            s
        }
    };
    let key = NEXT.fetch_add(1, Ordering::Relaxed);
    session.listeners.lock().push((key, f));
    Ok(Listening { session, key })
}

fn start_session(device_id: &str) -> anyhow::Result<Arc<Session>> {
    let session = Arc::new(Session {
        id: device_id.into(),
        listeners: Mutex::new(Vec::new()),
        stop: Arc::new(AtomicBool::new(false)),
        thread: Mutex::new(None),
    });
    let weak = Arc::downgrade(&session);
    let (id, stop) = (device_id.to_string(), session.stop.clone());
    let (ready_tx, ready_rx) = std::sync::mpsc::channel();
    let thread = std::thread::Builder::new().name("camera".into()).spawn(move || {
        init();
        let reader = match open(&id) {
            Ok(r) => {
                let _ = ready_tx.send(Ok(()));
                r
            }
            Err(e) => return drop(ready_tx.send(Err(e))),
        };
        while !stop.load(Ordering::Relaxed) {
            match read(&reader) {
                Ok(Some(frame)) => {
                    let Some(s) = weak.upgrade() else { break };
                    for (_, f) in s.listeners.lock().iter_mut() {
                        f(&frame);
                    }
                }
                Ok(None) => {}
                Err(e) => {
                    log::warn!("camera: {e:#}");
                    std::thread::sleep(Duration::from_millis(50));
                }
            }
        }
        unsafe {
            let _ = reader.Flush(MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32);
        }
    })?;
    ready_rx.recv().context("camera thread ended")?.context("opening the camera")?;
    *session.thread.lock() = Some(thread);
    Ok(session)
}

fn frame_size(t: &IMFMediaType) -> (u32, u32) {
    let v = unsafe { t.GetUINT64(&MF_MT_FRAME_SIZE) }.unwrap_or(0);
    ((v >> 32) as u32, v as u32)
}

fn frame_rate(t: &IMFMediaType) -> f64 {
    let v = unsafe { t.GetUINT64(&MF_MT_FRAME_RATE) }.unwrap_or(0);
    (v >> 32) as f64 / (v as u32).max(1) as f64
}

/// Open the camera at up to 1080p and at least 24 pictures a second, delivering BGRA.
fn open(id: &str) -> anyhow::Result<IMFSourceReader> {
    unsafe {
        let a = attributes(2)?;
        a.SetGUID(&MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE, &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID)?;
        a.SetString(&MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK, &HSTRING::from(id))?;
        let source = MFCreateDeviceSource(&a).context("this camera is busy, gone or switched off in the privacy settings")?;
        let r = attributes(1)?;
        // Decodes MJPEG and converts to RGB.
        r.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)?;
        let reader = MFCreateSourceReaderFromMediaSource(&source, &r)?;
        let stream = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
        let mut best: Option<(IMFMediaType, (u32, u32), f64)> = None;
        let mut i = 0;
        while let Ok(t) = reader.GetNativeMediaType(stream, i) {
            i += 1;
            let (size, fps) = (frame_size(&t), frame_rate(&t));
            if size.1 > 1080 || fps < 23.0 {
                continue;
            }
            let better = best.as_ref().is_none_or(|(_, s, f)| (size.1, fps.min(31.0) as u32) > (s.1, f.min(31.0) as u32));
            if better {
                best = Some((t, size, fps));
            }
        }
        if let Some((t, size, fps)) = &best {
            log::debug!("camera {}x{} at {fps:.0}", size.0, size.1);
            reader.SetCurrentMediaType(stream, None, t)?;
        }
        let out = MFCreateMediaType()?;
        out.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        out.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
        if let Some((_, (w, h), _)) = best {
            out.SetUINT64(&MF_MT_FRAME_SIZE, (w as u64) << 32 | h as u64)?;
            // Top row first.
            out.SetUINT32(&MF_MT_DEFAULT_STRIDE, w * 4)?;
        }
        reader.SetCurrentMediaType(stream, None, &out).context("the camera can't give RGB pictures")?;
        Ok(reader)
    }
}

fn read(reader: &IMFSourceReader) -> anyhow::Result<Option<CamFrame>> {
    unsafe {
        let stream = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
        let (mut flags, mut ts, mut sample) = (0u32, 0i64, None);
        reader.ReadSample(stream, 0, None, Some(&mut flags), Some(&mut ts), Some(&mut sample))?;
        let arrived = host_seconds();
        if flags & MF_SOURCE_READERF_ERROR.0 as u32 != 0 {
            bail!("the camera stopped");
        }
        let Some(sample) = sample else { return Ok(None) };
        let t = reader.GetCurrentMediaType(stream)?;
        let (w, h) = frame_size(&t);
        // The camera's own time of the picture, on the same clock as everything else.
        let time = sample.GetUINT64(&MFSampleExtension_DeviceTimestamp).map(|v| v as f64 / 1e7).unwrap_or(arrived);
        let time = if (time - arrived).abs() < 1.0 { time } else { arrived };
        let buffer = sample.ConvertToContiguousBuffer()?;
        let mut bgra = vec![0u8; w as usize * h as usize * 4];
        let row = w as usize * 4;
        if let Ok(b2) = buffer.cast::<IMF2DBuffer>() {
            let (mut scan0, mut pitch) = (std::ptr::null_mut(), 0i32);
            b2.Lock2D(&mut scan0, &mut pitch)?;
            for y in 0..h as usize {
                let src = std::slice::from_raw_parts(scan0.offset(y as isize * pitch as isize), row);
                bgra[y * row..(y + 1) * row].copy_from_slice(src);
            }
            b2.Unlock2D()?;
        } else {
            let (mut p, mut len) = (std::ptr::null_mut(), 0u32);
            buffer.Lock(&mut p, None, Some(&mut len))?;
            // A negative stride means the bottom row comes first.
            let bottom_up = t.GetUINT32(&MF_MT_DEFAULT_STRIDE).is_ok_and(|s| (s as i32) < 0);
            for y in 0..h as usize {
                let from = if bottom_up { h as usize - 1 - y } else { y } * row;
                if from + row <= len as usize {
                    bgra[y * row..(y + 1) * row].copy_from_slice(std::slice::from_raw_parts(p.add(from), row));
                }
            }
            buffer.Unlock()?;
        }
        for px in bgra.chunks_exact_mut(4) {
            px[3] = 255;
        }
        Ok(Some(CamFrame { bgra, width: w, height: h, time }))
    }
}

/// Keep the newest camera picture in `latest`, for the camera window.
pub(crate) fn preview(device_id: &str, latest: Arc<Mutex<Option<image::RgbaImage>>>) -> anyhow::Result<Listening> {
    listen(device_id, Box::new(move |f| *latest.lock() = image::RgbaImage::from_raw(f.width, f.height, f.bgra.clone())))
}

struct CamState {
    writer: Option<AssetWriter>,
    first: Option<f64>,
    path: PathBuf,
    error: Option<String>,
}

pub struct CameraRecorder {
    listening: Option<Listening>,
    state: Arc<Mutex<CamState>>,
}

impl CameraRecorder {
    pub fn start(device_id: &str, path: &Path) -> anyhow::Result<Self> {
        let state = Arc::new(Mutex::new(CamState { writer: None, first: None, path: path.into(), error: None }));
        let s = state.clone();
        let listening = listen(
            device_id,
            Box::new(move |f| {
                let mut st = s.lock();
                if st.error.is_some() {
                    return;
                }
                if let Err(e) = write(&mut st, f) {
                    log::warn!("camera recording: {e:#}");
                    st.error = Some(format!("{e:#}"));
                }
            }),
        )?;
        Ok(Self { listening: Some(listening), state })
    }

    /// True once pictures have been arriving long enough for the exposure to settle.
    pub fn warmed_up(&self) -> bool {
        self.state.lock().first.is_some_and(|t| host_seconds() - t >= WARM_UP)
    }

    /// Stop and finish the file. Returns the time of the first picture.
    pub fn stop(mut self) -> anyhow::Result<f64> {
        self.listening.take();
        let mut st = self.state.lock();
        if let Some(e) = st.error.take() {
            bail!(e);
        }
        let writer = st.writer.take().context("camera produced no frames")?;
        writer.finish()?;
        st.first.context("camera produced no frames")
    }
}

fn write(st: &mut CamState, f: &CamFrame) -> anyhow::Result<()> {
    if st.writer.is_none() {
        let settings = VideoSettings {
            width: f.width & !1,
            height: f.height & !1,
            fps: 30,
            codec: VideoCodec::H264,
            bitrate: 6_000_000,
            realtime: true,
            adaptor: false,
            srgb: false,
        };
        let mut w = AssetWriter::new(&st.path, Some(settings), None)?;
        w.start_session(f.time);
        st.writer = Some(w);
        st.first = Some(f.time);
    }
    let w = st.writer.as_mut().context("no writer")?;
    let p = crate::render::paint(f.width & !1, f.height & !1, |buf, stride| {
        let row = (f.width & !1) as usize * 4;
        for y in 0..(f.height & !1) as usize {
            let from = y * f.width as usize * 4;
            buf[y * stride..y * stride + row].copy_from_slice(&f.bgra[from..from + row]);
        }
    })?;
    w.append_video(&p, f.time)?;
    Ok(())
}
