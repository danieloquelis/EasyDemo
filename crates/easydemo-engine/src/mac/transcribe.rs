//! Turns recorded speech into words with times, on this Mac only (Apple Speech).

use std::sync::mpsc;
use std::time::Duration;

use anyhow::{Context as _, anyhow, bail};
use block2::RcBlock;
use easydemo_core::captions::Word;
use easydemo_core::project::ProjectPaths;
use easydemo_core::speech::passages;
use objc2::AnyThread;
use objc2::rc::Retained;
use objc2_avf_audio::{AVAudioFormat, AVAudioPCMBuffer};
use objc2_foundation::{NSError, NSLocale, NSOperationQueue};
use objc2_speech::{
    SFSpeechAudioBufferRecognitionRequest, SFSpeechRecognitionResult, SFSpeechRecognitionTaskHint, SFSpeechRecognizer,
    SFSpeechRecognizerAuthorizationStatus,
};

use crate::media::{CHANNELS, SAMPLE_RATE, read_audio_pcm};
use crate::util::{ns, ns_error_string};

const RATE: f64 = 16_000.0;
/// Longest part given to the recognizer at once.
const MAX_PASSAGE: f64 = 45.0;

/// Some(true) granted, Some(false) denied, None not asked yet.
pub fn permission() -> Option<bool> {
    match unsafe { SFSpeechRecognizer::authorizationStatus() } {
        SFSpeechRecognizerAuthorizationStatus::Authorized => Some(true),
        SFSpeechRecognizerAuthorizationStatus::NotDetermined => None,
        _ => Some(false),
    }
}

/// Shows the system prompt the first time. Blocks until answered.
pub fn request_permission() -> bool {
    if let Some(p) = permission() {
        return p;
    }
    let (tx, rx) = mpsc::channel();
    let block = RcBlock::new(move |s: SFSpeechRecognizerAuthorizationStatus| {
        let _ = tx.send(s == SFSpeechRecognizerAuthorizationStatus::Authorized);
    });
    unsafe { SFSpeechRecognizer::requestAuthorization(&block) };
    rx.recv_timeout(Duration::from_secs(300)).unwrap_or(false)
}

fn recognizer(lang: &str) -> Option<Retained<SFSpeechRecognizer>> {
    unsafe {
        let locale = NSLocale::initWithLocaleIdentifier(NSLocale::alloc(), &ns(lang));
        SFSpeechRecognizer::initWithLocale(SFSpeechRecognizer::alloc(), &locale)
    }
}

/// Speech recognition comes with macOS.
pub fn needs_download() -> bool {
    false
}

/// Languages this Mac can recognize without the internet: identifier and name, sorted by name.
pub fn languages() -> Vec<(String, String)> {
    let here = NSLocale::currentLocale();
    let mut out: Vec<(String, String)> = unsafe { SFSpeechRecognizer::supportedLocales() }
        .iter()
        .map(|l| l.localeIdentifier().to_string())
        .filter(|id| recognizer(id).is_some_and(|r| unsafe { r.supportsOnDeviceRecognition() }))
        .map(|id| {
            let name = here.localizedStringForLocaleIdentifier(&ns(&id)).to_string();
            (id, name)
        })
        .collect();
    out.sort_by(|a, b| a.1.cmp(&b.1));
    out
}

/// The language to suggest: the first of the user's own that is available, else US English.
pub fn default_language(available: &[(String, String)]) -> Option<String> {
    let find = |f: &dyn Fn(&str) -> bool| available.iter().map(|(id, _)| id).find(|id| f(id)).cloned();
    let norm = |s: &str| s.replace('_', "-");
    for p in NSLocale::preferredLanguages().iter().map(|l| norm(&l.to_string())) {
        let lang = p.split('-').next().unwrap_or("").to_string();
        let us = format!("{lang}-US");
        let hit = find(&|id| norm(id) == p)
            .or_else(|| find(&|id| norm(id) == us))
            .or_else(|| find(&|id| norm(id).split('-').next() == Some(lang.as_str())));
        if hit.is_some() {
            return hit;
        }
    }
    find(&|id| norm(id) == "en-US").or_else(|| find(&|_| true))
}

/// Recognize everything said in a project's microphone track (or its system sound when there is no
/// microphone). `progress` receives 0..1 and returns false to cancel.
pub fn transcribe(paths: &ProjectPaths, lang: &str, mut progress: impl FnMut(f32) -> bool) -> anyhow::Result<Vec<Word>> {
    let file = [paths.mic(), paths.system_audio()].into_iter().find(|p| p.exists()).context("this recording has no sound")?;
    let pcm = mono(&read_audio_pcm(&file)?);
    let rec = recognizer(lang).context("this language is not available")?;
    if !unsafe { rec.supportsOnDeviceRecognition() } {
        bail!("this language is not available without the internet");
    }
    // Answers come on this queue; the default is the main thread, which the caller may be blocking.
    let queue = NSOperationQueue::new();
    unsafe { rec.setQueue(&queue) };
    let parts = passages(&pcm, RATE, MAX_PASSAGE);
    let total: f64 = parts.iter().map(|p| p.1 - p.0).sum();
    let mut done = 0.0;
    let mut words = Vec::new();
    for (a, b) in parts {
        if !progress((done / total.max(0.001)) as f32) {
            bail!("cancelled");
        }
        let clip = &pcm[(a * RATE) as usize..((b * RATE) as usize).min(pcm.len())];
        let found = objc2::rc::autoreleasepool(|_| passage(&rec, clip))?;
        log::debug!("{a:.1}..{b:.1}: {}", found.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" "));
        words.extend(found.into_iter().map(|w| Word { start: w.start + a, end: (w.end + a).min(b), ..w }));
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

fn passage(rec: &SFSpeechRecognizer, pcm: &[f32]) -> anyhow::Result<Vec<Word>> {
    enum Msg {
        /// Words so far, and whether they are settled.
        Words(Vec<Word>, bool),
        Done,
        Failed(isize, String),
    }
    let (tx, rx) = mpsc::channel();
    unsafe {
        let format = AVAudioFormat::initStandardFormatWithSampleRate_channels(AVAudioFormat::alloc(), RATE, 1).context("audio format")?;
        let buf = AVAudioPCMBuffer::initWithPCMFormat_frameCapacity(AVAudioPCMBuffer::alloc(), &format, pcm.len() as u32)
            .context("audio buffer")?;
        buf.setFrameLength(pcm.len() as u32);
        let data = buf.floatChannelData();
        if data.is_null() {
            bail!("audio buffer");
        }
        std::ptr::copy_nonoverlapping(pcm.as_ptr(), (*data).as_ptr(), pcm.len());

        let req = SFSpeechAudioBufferRecognitionRequest::new();
        req.setRequiresOnDeviceRecognition(true);
        req.setShouldReportPartialResults(true);
        req.setAddsPunctuation(true);
        req.setTaskHint(SFSpeechRecognitionTaskHint::Dictation);
        req.appendAudioPCMBuffer(&buf);
        req.endAudio();
        let block = RcBlock::new(move |res: *mut SFSpeechRecognitionResult, err: *mut NSError| {
            if let Some(r) = res.as_ref() {
                let words = r
                    .bestTranscription()
                    .segments()
                    .iter()
                    .map(|s| Word {
                        text: s.substring().to_string(),
                        start: s.timestamp(),
                        end: s.timestamp() + s.duration(),
                        starts: false,
                    })
                    .collect();
                let _ = tx.send(Msg::Words(words, r.isFinal() || r.speechRecognitionMetadata().is_some()));
                if r.isFinal() {
                    let _ = tx.send(Msg::Done);
                }
            } else if let Some(e) = err.as_ref() {
                let _ = tx.send(Msg::Failed(e.code(), ns_error_string(e)));
            }
        });
        let task = rec.recognitionTaskWithRequest_resultHandler(&req, &block);

        // After a pause the recognizer starts over with only the new words, so settled ones are kept.
        let (mut kept, mut current): (Vec<Word>, Vec<Word>) = (Vec::new(), Vec::new());
        loop {
            match rx.recv_timeout(Duration::from_secs(60)) {
                Ok(Msg::Words(w, settled)) => {
                    if settled {
                        let from = kept.last().map_or(-1.0, |k| k.end - 0.05);
                        kept.extend(w.into_iter().filter(|w| w.start >= from));
                        current.clear();
                    } else {
                        current = w;
                    }
                }
                Ok(Msg::Done) => break,
                // 1110: nothing was said.
                Ok(Msg::Failed(1110, _)) => break,
                Ok(Msg::Failed(code, e)) => {
                    if kept.is_empty() && current.is_empty() {
                        return Err(anyhow!("speech recognition: {e} ({code})"));
                    }
                    log::warn!("speech recognition stopped early: {e} ({code})");
                    kept.append(&mut current);
                    break;
                }
                Err(_) => {
                    task.cancel();
                    bail!("speech recognition didn't answer");
                }
            }
        }
        Ok(kept)
    }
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
