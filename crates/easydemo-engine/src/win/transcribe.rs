//! Turns recorded speech into words with times, on this PC only (Whisper, through whisper.cpp).
//!
//! The speech model is downloaded the first time captions are made, and checked against its known checksum.

use std::io::Write as _;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::time::Duration;

use anyhow::{Context as _, bail};
use easydemo_core::captions::Word;
use easydemo_core::project::ProjectPaths;
use easydemo_core::speech::passages;
use sha2::{Digest, Sha256};
use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters};
use windows::Win32::Globalization::{CompareStringEx, LINGUISTIC_IGNORECASE, GetLocaleInfoEx, GetUserDefaultLocaleName, LOCALE_SLOCALIZEDLANGUAGENAME};
use windows::Win32::Networking::WinHttp::*;
use windows::core::{HSTRING, PCWSTR, w};

use crate::media::{CHANNELS, SAMPLE_RATE, read_audio_pcm};

const RATE: f64 = 16_000.0;
/// Longest part given to Whisper at once; it listens to 30 seconds at a time.
const MAX_PASSAGE: f64 = 28.0;

/// Whisper "small", made smaller (q5_1): OpenAI's model, MIT, converted by the whisper.cpp project.
const MODEL_HOST: PCWSTR = w!("huggingface.co");
const MODEL_PATH: PCWSTR = w!("/ggerganov/whisper.cpp/resolve/main/ggml-small-q5_1.bin");
const MODEL_FILE: &str = "ggml-small-q5_1.bin";
const MODEL_SIZE: u64 = 190_085_487;
const MODEL_SHA256: &str = "ae85e4a935d7a567bd102fe55afc16bb595bdb618e11b2fc7591bc08120411bb";
/// Part of the progress bar for the download, when there is one.
const DOWNLOAD_SHARE: f32 = 0.4;

/// Languages Whisper "small" recognizes well enough for captions.
const LANGUAGES: &[&str] = &[
    "ar", "ca", "cs", "da", "de", "el", "en", "es", "fi", "fr", "he", "hi", "hu", "id", "it", "ja", "ko", "ms", "nl",
    "no", "pl", "pt", "ro", "ru", "sk", "sv", "th", "tr", "uk", "vi", "zh",
];

/// Windows asks nothing for this.
pub fn permission() -> Option<bool> {
    Some(true)
}

pub fn request_permission() -> bool {
    true
}

fn language_name(code: &str) -> String {
    let mut buf = [0u16; 100];
    let n = unsafe { GetLocaleInfoEx(&HSTRING::from(code), LOCALE_SLOCALIZEDLANGUAGENAME, Some(&mut buf)) };
    if n > 1 { String::from_utf16_lossy(&buf[..n as usize - 1]) } else { code.to_string() }
}

/// Languages that can be recognized: code and name in the user's language, sorted by name.
pub fn languages() -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = LANGUAGES.iter().map(|c| (c.to_string(), language_name(c))).collect();
    // In the user's own alphabetical order, so that "Árabe" comes first in Spanish.
    out.sort_by(|a, b| {
        let (a, b): (Vec<u16>, Vec<u16>) = (a.1.encode_utf16().collect(), b.1.encode_utf16().collect());
        let r = unsafe { CompareStringEx(PCWSTR::null(), LINGUISTIC_IGNORECASE, &a, &b, None, None, None) };
        (r.0 - 2).cmp(&0)
    });
    out
}

/// The user's own language when it is offered, else English.
pub fn default_language(available: &[(String, String)]) -> Option<String> {
    let mut buf = [0u16; 85];
    let n = unsafe { GetUserDefaultLocaleName(&mut buf) };
    let own = String::from_utf16_lossy(&buf[..(n.max(1) - 1) as usize]);
    let own = own.split('-').next().unwrap_or("").to_lowercase();
    let find = |code: &str| available.iter().map(|(id, _)| id).find(|id| *id == code).cloned();
    find(&own).or_else(|| find("en")).or_else(|| available.first().map(|l| l.0.clone()))
}

/// The speech model is fetched the first time captions are made.
pub fn needs_download() -> bool {
    !model_path().exists()
}

fn model_path() -> PathBuf {
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    local.join("EasyDemo").join("models").join(MODEL_FILE)
}

/// Recognize everything said in a project's microphone track (or its system sound when there is no
/// microphone). `progress` receives 0..1 and returns false to cancel.
pub fn transcribe(paths: &ProjectPaths, lang: &str, mut progress: impl FnMut(f32) -> bool) -> anyhow::Result<Vec<Word>> {
    // whisper.cpp is built for processors with AVX2 (.cargo/config.toml); older ones would crash inside it.
    #[cfg(target_arch = "x86_64")]
    if !(std::arch::is_x86_feature_detected!("avx2")
        && std::arch::is_x86_feature_detected!("fma")
        && std::arch::is_x86_feature_detected!("f16c")
        && std::arch::is_x86_feature_detected!("bmi2"))
    {
        bail!("captions need a processor with AVX2, which most PCs since 2015 have");
    }
    let file = [paths.mic(), paths.system_audio()].into_iter().find(|p| p.exists()).context("this recording has no sound")?;
    // Projects from a Mac name the language with its region.
    let lang = lang.split(['-', '_']).next().unwrap_or("en").to_string();
    let model = model_path();
    let start = if model.exists() {
        0.0
    } else {
        download(&model, &mut |p| progress(p * DOWNLOAD_SHARE)).context("downloading the speech model")?;
        DOWNLOAD_SHARE
    };
    let pcm = mono(&read_audio_pcm(&file)?);
    let mut ctx_params = WhisperContextParameters::default();
    ctx_params.use_gpu(false);
    let ctx = WhisperContext::new_with_params(&model, ctx_params).context("loading the speech model")?;
    let mut state = ctx.create_state().context("speech model")?;
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).div_ceil(2).clamp(1, 8) as i32;

    let parts = passages(&pcm, RATE, MAX_PASSAGE);
    let total: f64 = parts.iter().map(|p| p.1 - p.0).sum::<f64>().max(0.001);
    let mut done = 0.0;
    // Seconds of work per second of sound, measured on the passages so far; at first a guess for a laptop.
    let mut pace = 1.0;
    let mut words = Vec::new();
    for (a, b) in parts {
        let clip = &pcm[(a * RATE) as usize..((b * RATE) as usize).min(pcm.len())];
        let cancel = Arc::new(AtomicBool::new(false));
        let percent = Arc::new(AtomicI32::new(0));
        // One guess per word: beam search (several guesses at once) is several times slower on a laptop, for little.
        let mut params = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
        params.set_language(Some(&lang));
        params.set_n_threads(threads);
        // One word per piece, each with its own times.
        params.set_token_timestamps(true);
        params.set_max_len(1);
        params.set_split_on_word(true);
        params.set_suppress_nst(true);
        params.set_print_progress(false);
        params.set_print_realtime(false);
        params.set_print_special(false);
        params.set_print_timestamps(false);
        let (c, p) = (cancel.clone(), percent.clone());
        // whisper-rs 0.16's `set_abort_callback_safe` reads its closure as the wrong type, so the flag is passed as is.
        unsafe extern "C" fn stop_asked(flag: *mut std::ffi::c_void) -> bool {
            unsafe { (*(flag as *const AtomicBool)).load(Ordering::Relaxed) }
        }
        unsafe {
            params.set_abort_callback(Some(stop_asked));
            params.set_abort_callback_user_data(Arc::as_ptr(&c) as *mut std::ffi::c_void);
        }
        params.set_progress_callback_safe(move |v| p.store(v, Ordering::Relaxed));
        let began = std::time::Instant::now();
        let result = std::thread::scope(|s| {
            let job = s.spawn(|| state.full(params, clip));
            while !job.is_finished() {
                std::thread::sleep(Duration::from_millis(100));
                // whisper.cpp reports a passage only when it is finished, so the time taken so far moves the bar.
                let guess = (began.elapsed().as_secs_f64() / (pace * (b - a)).max(0.1)).min(0.95);
                let part = (percent.load(Ordering::Relaxed) as f64 / 100.0).max(guess);
                let now = done + (b - a) * part;
                if !progress(start + (1.0 - start) * (now / total) as f32) {
                    cancel.store(true, Ordering::Relaxed);
                }
            }
            job.join().map_err(|_| anyhow::anyhow!("speech recognition failed"))
        })?;
        if cancel.load(Ordering::Relaxed) {
            bail!("cancelled");
        }
        pace = began.elapsed().as_secs_f64() / (b - a).max(0.1);
        log::debug!("{a:.1}..{b:.1}: {pace:.2} s of work per second of sound");
        result.context("speech recognition")?;
        let mut found = Vec::new();
        for seg in state.as_iter() {
            let text = seg.to_str_lossy().map(|t| t.trim().to_string()).unwrap_or_default();
            // Sounds such as [Music] or (laughs) aren't words.
            if text.is_empty() || text.starts_with('[') || text.starts_with('(') {
                continue;
            }
            let (t0, t1) = (seg.start_timestamp() as f64 / 100.0, seg.end_timestamp() as f64 / 100.0);
            found.push(Word { text, start: a + t0, end: (a + t1).min(b), starts: false });
        }
        log::debug!("{a:.1}..{b:.1}: {}", found.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" "));
        words.extend(found);
        done += b - a;
    }
    tidy(&mut words);
    progress(1.0);
    Ok(words)
}

/// 16 kHz mono from the interleaved recording.
fn mono(pcm: &[f32]) -> Vec<f32> {
    let n = (SAMPLE_RATE / RATE) as usize * CHANNELS;
    pcm.chunks(n).map(|c| c.iter().sum::<f32>() / c.len() as f32).collect()
}

/// Make the times usable: in order, not empty and not overlapping.
fn tidy(words: &mut Vec<Word>) {
    words.retain(|w| !w.text.trim().is_empty());
    for i in 1..words.len() {
        let before = words[i - 1].start + 0.02;
        words[i].start = words[i].start.max(before);
        words[i - 1].end = words[i - 1].end.clamp(before, words[i].start.max(before));
    }
    if let Some(l) = words.last_mut() {
        l.end = l.end.max(l.start + 0.1);
    }
}

struct Handle(*mut std::ffi::c_void);

impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            let _ = unsafe { WinHttpCloseHandle(self.0) };
        }
    }
}

fn handle(h: *mut std::ffi::c_void, what: &str) -> anyhow::Result<Handle> {
    if h.is_null() { Err(windows::core::Error::from_thread()).context(what.to_string()) } else { Ok(Handle(h)) }
}

/// Download the model next to where it belongs, check it, then put it in place.
fn download(to: &std::path::Path, progress: &mut dyn FnMut(f32) -> bool) -> anyhow::Result<()> {
    std::fs::create_dir_all(to.parent().context("model folder")?)?;
    let part = to.with_extension("part");
    let result = (|| {
        unsafe {
            let session = handle(
                WinHttpOpen(w!("EasyDemo"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0),
                "no internet access",
            )?;
            let conn = handle(WinHttpConnect(session.0, MODEL_HOST, INTERNET_DEFAULT_HTTPS_PORT, 0), "can't reach the server")?;
            let req = handle(
                WinHttpOpenRequest(conn.0, w!("GET"), MODEL_PATH, PCWSTR::null(), PCWSTR::null(), std::ptr::null(), WINHTTP_FLAG_SECURE),
                "request",
            )?;
            WinHttpSendRequest(req.0, None, None, 0, 0, 0).context("no internet connection")?;
            WinHttpReceiveResponse(req.0, std::ptr::null_mut()).context("no answer from the server")?;
            let mut status = 0u32;
            let mut len = 4u32;
            WinHttpQueryHeaders(
                req.0,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                PCWSTR::null(),
                Some(&mut status as *mut u32 as *mut _),
                &mut len,
                std::ptr::null_mut(),
            )?;
            if status != 200 {
                bail!("the server answered {status}");
            }
            let mut file = std::fs::File::create(&part)?;
            let mut hash = Sha256::new();
            let mut got = 0u64;
            let mut buf = vec![0u8; 1 << 16];
            loop {
                let mut read = 0u32;
                WinHttpReadData(req.0, buf.as_mut_ptr().cast(), buf.len() as u32, &mut read).context("download stopped")?;
                if read == 0 {
                    break;
                }
                let chunk = &buf[..read as usize];
                file.write_all(chunk)?;
                hash.update(chunk);
                got += read as u64;
                if !progress((got as f64 / MODEL_SIZE as f64).min(1.0) as f32) {
                    bail!("cancelled");
                }
            }
            file.sync_all()?;
            let sum: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
            if got != MODEL_SIZE || sum != MODEL_SHA256 {
                bail!("the downloaded model is damaged ({got} bytes)");
            }
        }
        std::fs::rename(&part, to)?;
        Ok(())
    })();
    if result.is_err() {
        std::fs::remove_file(&part).ok();
    }
    result
}
