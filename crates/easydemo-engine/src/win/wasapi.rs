//! WASAPI: sound from a microphone, from everything that plays, or from some apps.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread::JoinHandle;

use anyhow::{Context as _, bail};
use parking_lot::Mutex;
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Media::Audio::*;
use windows::Win32::Media::Multimedia::WAVE_FORMAT_IEEE_FLOAT;
use windows::Win32::System::Com::StructuredStorage::{PROPVARIANT, PROPVARIANT_0, PROPVARIANT_0_0, PROPVARIANT_0_0_0};
use windows::Win32::System::Com::{BLOB, CLSCTX_ALL, CoCreateInstance, CoTaskMemAlloc, STGM_READ};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::Win32::System::Variant::VT_BLOB;
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::core::{HSTRING, Interface, PCWSTR, implement};

use super::util::{host_seconds, init};
use crate::media::SAMPLE_RATE;

pub enum Source {
    /// A microphone by its id; empty or "default" for the one Windows uses.
    Mic(String),
    /// Everything that plays, except this app.
    Everything,
    /// Only these processes and the processes they started.
    Apps(Vec<u32>),
}

/// Sound arrives here: interleaved f32 samples, their channel count and the time of the first one.
pub type OnSound = Box<dyn FnMut(&[f32], u32, f64) + Send>;

pub struct AudioCapture {
    stop: Arc<AtomicBool>,
    threads: Vec<JoinHandle<()>>,
    live: Arc<AtomicBool>,
}

impl AudioCapture {
    pub fn start(source: Source, on_sound: OnSound) -> anyhow::Result<Self> {
        init();
        let stop = Arc::new(AtomicBool::new(false));
        let live = Arc::new(AtomicBool::new(false));
        let on_sound = Arc::new(Mutex::new(on_sound));
        let clients: Vec<(String, Box<dyn FnOnce() -> anyhow::Result<IAudioClient> + Send>, u32)> = match source {
            Source::Mic(id) => vec![("microphone".into(), Box::new(move || microphone(&id)), 0)],
            Source::Everything => {
                let me = std::process::id();
                vec![("system sound".into(), Box::new(move || process_loopback(me, false)), AUDCLNT_STREAMFLAGS_LOOPBACK)]
            }
            Source::Apps(pids) => pids
                .into_iter()
                .map(|pid| {
                    let f: Box<dyn FnOnce() -> anyhow::Result<IAudioClient> + Send> = Box::new(move || process_loopback(pid, true));
                    (format!("sound of {pid}"), f, AUDCLNT_STREAMFLAGS_LOOPBACK)
                })
                .collect(),
        };
        let mut threads = Vec::new();
        for (name, make, flags) in clients {
            let (ready_tx, ready_rx) = mpsc::channel();
            let (stop, live, on_sound) = (stop.clone(), live.clone(), on_sound.clone());
            let thread = std::thread::Builder::new().name("sound".into()).spawn(move || {
                init();
                let client = make().and_then(|c| prepare(&c, flags).map(|e| (c, e)));
                match client {
                    Ok((client, (event, channels))) => {
                        let _ = ready_tx.send(Ok(()));
                        if let Err(e) = pump(&client, event, channels, &stop, &live, &on_sound) {
                            log::warn!("{name}: {e:#}");
                        }
                        unsafe {
                            let _ = client.Stop();
                            let _ = CloseHandle(event);
                        }
                    }
                    Err(e) => drop(ready_tx.send(Err(e.context(name)))),
                }
            })?;
            ready_rx.recv().context("sound thread ended")??;
            threads.push(thread);
        }
        Ok(Self { stop, threads, live })
    }

    /// Something has arrived.
    pub fn live(&self) -> bool {
        self.live.load(Ordering::Relaxed)
    }

    pub fn stop(mut self) {
        self.halt();
    }

    fn halt(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
    }
}

impl Drop for AudioCapture {
    fn drop(&mut self) {
        self.halt();
    }
}

/// 48 kHz float, as everything else in the app.
fn format(channels: u16) -> WAVEFORMATEX {
    WAVEFORMATEX {
        wFormatTag: WAVE_FORMAT_IEEE_FLOAT as u16,
        nChannels: channels,
        nSamplesPerSec: SAMPLE_RATE as u32,
        nAvgBytesPerSec: SAMPLE_RATE as u32 * 4 * channels as u32,
        nBlockAlign: 4 * channels,
        wBitsPerSample: 32,
        cbSize: 0,
    }
}

fn enumerator() -> anyhow::Result<IMMDeviceEnumerator> {
    Ok(unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)? })
}

fn microphone(id: &str) -> anyhow::Result<IAudioClient> {
    unsafe {
        let e = enumerator()?;
        let device = if id.is_empty() || id == "default" {
            e.GetDefaultAudioEndpoint(eCapture, eConsole).context("no microphone")?
        } else {
            e.GetDevice(&HSTRING::from(id)).context("this microphone is gone")?
        };
        Ok(device.Activate(CLSCTX_ALL, None)?)
    }
}

#[implement(IActivateAudioInterfaceCompletionHandler)]
struct Activated(HANDLE);

impl IActivateAudioInterfaceCompletionHandler_Impl for Activated_Impl {
    fn ActivateCompleted(&self, _: windows::core::Ref<IActivateAudioInterfaceAsyncOperation>) -> windows::core::Result<()> {
        unsafe { windows::Win32::System::Threading::SetEvent(self.0) }
    }
}

/// Sound of one process tree, or of everything except it (Windows 10 2004 and later).
fn process_loopback(pid: u32, include: bool) -> anyhow::Result<IAudioClient> {
    let mode = if include { PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE } else { PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE };
    unsafe {
        // Windows frees the parameters itself once it has read them, so they must come from its allocator.
        // Freeing them here as well damaged the heap.
        let params = CoTaskMemAlloc(size_of::<AUDIOCLIENT_ACTIVATION_PARAMS>()) as *mut AUDIOCLIENT_ACTIVATION_PARAMS;
        anyhow::ensure!(!params.is_null(), "out of memory");
        params.write(AUDIOCLIENT_ACTIVATION_PARAMS {
            ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
            Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
                ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS { TargetProcessId: pid, ProcessLoopbackMode: mode },
            },
        });
        let blob = PROPVARIANT {
            Anonymous: PROPVARIANT_0 {
                Anonymous: std::mem::ManuallyDrop::new(PROPVARIANT_0_0 {
                    vt: VT_BLOB,
                    wReserved1: 0,
                    wReserved2: 0,
                    wReserved3: 0,
                    Anonymous: PROPVARIANT_0_0_0 {
                        blob: BLOB { cbSize: size_of::<AUDIOCLIENT_ACTIVATION_PARAMS>() as u32, pBlobData: params.cast() },
                    },
                }),
            },
        };
        let done = CreateEventW(None, true, false, PCWSTR::null())?;
        let handler: IActivateAudioInterfaceCompletionHandler = Activated(done).into();
        let op = ActivateAudioInterfaceAsync(VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK, &IAudioClient::IID, Some(&raw const blob), &handler);
        let answered = op.is_ok() && WaitForSingleObject(done, 5000) == WAIT_OBJECT_0;
        let _ = CloseHandle(done);
        let op = op?;
        anyhow::ensure!(answered, "Windows didn't answer");
        let (mut result, mut client) = (windows::core::HRESULT(0), None);
        op.GetActivateResult(&mut result, &mut client)?;
        result.ok().context("system sound")?;
        Ok(client.context("no sound client")?.cast()?)
    }
}

/// Start the client in the app's format. Returns the event that says when sound is waiting, and
/// the number of channels.
fn prepare(client: &IAudioClient, flags: u32) -> anyhow::Result<(HANDLE, u32)> {
    unsafe {
        let channels = if flags & AUDCLNT_STREAMFLAGS_LOOPBACK != 0 { 2 } else { 1 };
        let flags = flags
            | AUDCLNT_STREAMFLAGS_EVENTCALLBACK
            | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
            | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
        // 200 ms of room.
        client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 2_000_000, 0, &format(channels), None).context("sound format")?;
        let event = CreateEventW(None, false, false, PCWSTR::null())?;
        client.SetEventHandle(event)?;
        client.Start()?;
        Ok((event, channels.into()))
    }
}

fn pump(
    client: &IAudioClient,
    event: HANDLE,
    channels: u32,
    stop: &AtomicBool,
    live: &AtomicBool,
    on_sound: &Mutex<OnSound>,
) -> anyhow::Result<()> {
    let capture: IAudioCaptureClient = unsafe { client.GetService()? };
    let mut samples = Vec::new();
    while !stop.load(Ordering::Relaxed) {
        if unsafe { WaitForSingleObject(event, 100) } != WAIT_OBJECT_0 {
            continue;
        }
        loop {
            let (mut data, mut frames, mut flags, mut qpc) = (std::ptr::null_mut(), 0u32, 0u32, 0u64);
            match unsafe { capture.GetBuffer(&mut data, &mut frames, &mut flags, None, Some(&mut qpc)) } {
                Ok(()) => {}
                Err(e) if e.code() == AUDCLNT_S_BUFFER_EMPTY => break,
                Err(e) => bail!("reading sound: {e}"),
            }
            if frames == 0 {
                unsafe { capture.ReleaseBuffer(0)? };
                break;
            }
            let n = frames as usize * channels as usize;
            samples.clear();
            if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 {
                samples.resize(n, 0.0);
            } else {
                samples.extend_from_slice(unsafe { std::slice::from_raw_parts(data as *const f32, n) });
            }
            unsafe { capture.ReleaseBuffer(frames)? };
            // Process loopback gives no time; then the sound is as old as it is long.
            let t = if qpc > 0 { qpc as f64 / 1e7 } else { host_seconds() - frames as f64 / SAMPLE_RATE };
            live.store(true, Ordering::Relaxed);
            (on_sound.lock())(&samples, channels, t);
        }
    }
    Ok(())
}

/// Microphones: (id, name, whether it is the one Windows uses).
pub fn microphones() -> Vec<(String, String, bool)> {
    init();
    let list = || -> anyhow::Result<Vec<(String, String, bool)>> {
        unsafe {
            let e = enumerator()?;
            let default = e.GetDefaultAudioEndpoint(eCapture, eConsole).ok().and_then(|d| d.GetId().ok()).map(|id| {
                let s = id.to_string().unwrap_or_default();
                windows::Win32::System::Com::CoTaskMemFree(Some(id.0.cast()));
                s
            });
            let all = e.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE)?;
            let mut out = Vec::new();
            for i in 0..all.GetCount()? {
                let d = all.Item(i)?;
                let pid = d.GetId()?;
                let id = pid.to_string().unwrap_or_default();
                windows::Win32::System::Com::CoTaskMemFree(Some(pid.0.cast()));
                let name = d.OpenPropertyStore(STGM_READ)?.GetValue(&PKEY_Device_FriendlyName).map(|v| v.to_string()).unwrap_or_default();
                let is_default = default.as_deref() == Some(id.as_str());
                out.push((id, name, is_default));
            }
            Ok(out)
        }
    };
    list().unwrap_or_else(|e| {
        log::warn!("microphones: {e:#}");
        Vec::new()
    })
}

/// Lays sound from several sources over each other by time, and hands it on in order.
pub struct Mixer {
    channels: usize,
    /// Number of the first sample in `buf`, counted from time zero of the clock.
    first: Option<i64>,
    buf: Vec<f32>,
    out: Box<dyn FnMut(&[f32], f64) + Send>,
}

impl Mixer {
    pub fn new(channels: usize, out: impl FnMut(&[f32], f64) + Send + 'static) -> Self {
        Self { channels, first: None, buf: Vec::new(), out: Box::new(out) }
    }

    pub fn add(&mut self, samples: &[f32], channels: u32, t: f64) {
        let ch = channels.max(1) as usize;
        let frames = samples.len() / ch;
        let mut at = (t * SAMPLE_RATE).round() as i64;
        let first = *self.first.get_or_insert(at);
        let mut skip = 0;
        if at < first {
            // Already handed on.
            skip = ((first - at) as usize).min(frames);
            at = first;
        }
        let start = (at - first) as usize * self.channels;
        let end = start + (frames - skip) * self.channels;
        if self.buf.len() < end {
            self.buf.resize(end, 0.0);
        }
        for (i, f) in samples.chunks_exact(ch).skip(skip).enumerate() {
            for c in 0..self.channels {
                // Mono goes to both sides; stereo to one channel is averaged.
                let v = if self.channels == 1 { f.iter().sum::<f32>() / ch as f32 } else { f[c.min(ch - 1)] };
                self.buf[start + i * self.channels + c] += v;
            }
        }
    }

    /// Hand on all sound before time `t`.
    pub fn flush(&mut self, t: f64) {
        let Some(first) = self.first else { return };
        let upto = (t * SAMPLE_RATE).round() as i64;
        let n = ((upto - first).max(0) as usize).min(self.buf.len() / self.channels);
        if n == 0 {
            return;
        }
        let part: Vec<f32> = self.buf.drain(..n * self.channels).collect();
        (self.out)(&part, first as f64 / SAMPLE_RATE);
        self.first = Some(first + n as i64);
    }

    /// Hand on everything.
    pub fn finish(&mut self) {
        self.flush(f64::MAX / 2.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixes_by_time() {
        let got = Arc::new(Mutex::new(Vec::new()));
        let g = got.clone();
        let mut m = Mixer::new(2, move |s, t| g.lock().push((t, s.to_vec())));
        let r = SAMPLE_RATE;
        m.add(&[1.0, 1.0, 1.0, 1.0], 2, 10.0);
        // Mono, one sample later, overlapping the second sample.
        m.add(&[0.5, 0.5], 1, 10.0 + 1.0 / r);
        // A gap of one sample is silence.
        m.add(&[2.0, 2.0], 2, 10.0 + 4.0 / r);
        m.flush(10.0 + 2.0 / r);
        m.finish();
        let got = got.lock();
        assert_eq!(got[0], (10.0, vec![1.0, 1.0, 1.5, 1.5]));
        assert_eq!(got[1].1, vec![0.5, 0.5, 0.0, 0.0, 2.0, 2.0]);
        assert!((got[1].0 - (10.0 + 2.0 / r)).abs() < 1e-9);
        drop(got);
        // Sound older than what was handed on is dropped.
        m.add(&[9.0, 9.0], 2, 10.0);
        m.finish();
    }
}
