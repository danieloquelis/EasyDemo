//! Plays a sound file with XAudio2.

use std::path::Path;

use anyhow::Context as _;
use parking_lot::Mutex;
use windows::Win32::Media::Audio::AudioCategory_Media;
use windows::Win32::Media::Audio::WAVEFORMATEX;
use windows::Win32::Media::Audio::XAudio2::{
    IXAudio2, IXAudio2MasteringVoice, IXAudio2SourceVoice, XAUDIO2_BUFFER, XAUDIO2_COMMIT_NOW, XAUDIO2_DEFAULT_CHANNELS,
    XAUDIO2_DEFAULT_FREQ_RATIO, XAUDIO2_DEFAULT_PROCESSOR, XAUDIO2_DEFAULT_SAMPLERATE, XAUDIO2_END_OF_STREAM,
    XAudio2CreateWithVersionInfo,
};
use windows::Win32::Media::Multimedia::WAVE_FORMAT_IEEE_FLOAT;

use crate::media::{CHANNELS, SAMPLE_RATE, read_audio_pcm};

pub struct Player {
    playing: Mutex<Option<Voice>>,
    pcm: Vec<f32>,
    silent: bool,
}

struct Voice {
    source: IXAudio2SourceVoice,
    out: IXAudio2MasteringVoice,
    _engine: IXAudio2,
}

unsafe impl Send for Voice {}

impl Drop for Voice {
    fn drop(&mut self) {
        // Waits until the samples are no longer in use.
        unsafe {
            self.source.DestroyVoice();
            self.out.DestroyVoice();
        }
    }
}

impl Player {
    pub fn open(path: &Path, silent: bool) -> anyhow::Result<Self> {
        Ok(Self { playing: Mutex::new(None), pcm: read_audio_pcm(path)?, silent })
    }

    pub fn play_from(&self, t: f64) {
        let mut playing = self.playing.lock();
        *playing = None;
        // Made new each time, so it always uses the speakers that are current now.
        match self.start(t) {
            Ok(v) => *playing = v,
            Err(e) => log::warn!("no sound: {e:#}"),
        }
    }

    fn start(&self, t: f64) -> anyhow::Result<Option<Voice>> {
        let from = (t * SAMPLE_RATE) as usize;
        if from >= self.pcm.len() / CHANNELS {
            return Ok(None);
        }
        super::util::init();
        let block = (CHANNELS * 4) as u16;
        let format = WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_IEEE_FLOAT as u16,
            nChannels: CHANNELS as u16,
            nSamplesPerSec: SAMPLE_RATE as u32,
            nAvgBytesPerSec: SAMPLE_RATE as u32 * u32::from(block),
            nBlockAlign: block,
            wBitsPerSample: 32,
            cbSize: 0,
        };
        unsafe {
            let mut engine = None;
            XAudio2CreateWithVersionInfo(&mut engine, 0, XAUDIO2_DEFAULT_PROCESSOR, windows::Win32::System::SystemInformation::NTDDI_WIN10)?;
            let engine: IXAudio2 = engine.context("audio engine")?;
            let mut out = None;
            engine.CreateMasteringVoice(
                &mut out,
                XAUDIO2_DEFAULT_CHANNELS,
                XAUDIO2_DEFAULT_SAMPLERATE,
                0,
                None,
                None,
                AudioCategory_Media,
            )?;
            let out = out.context("speakers")?;
            let mut source = None;
            engine.CreateSourceVoice(&mut source, &format, 0, XAUDIO2_DEFAULT_FREQ_RATIO, None, None, None)?;
            let voice = Voice { source: source.context("voice")?, out, _engine: engine };
            if self.silent {
                voice.source.SetVolume(0.0, XAUDIO2_COMMIT_NOW)?;
            }
            let rest = &self.pcm[from * CHANNELS..];
            let buffer = XAUDIO2_BUFFER {
                Flags: XAUDIO2_END_OF_STREAM,
                AudioBytes: size_of_val(rest) as u32,
                pAudioData: rest.as_ptr().cast(),
                ..Default::default()
            };
            voice.source.SubmitSourceBuffer(&buffer, None)?;
            voice.source.Start(0, XAUDIO2_COMMIT_NOW)?;
            log::debug!("preview audio play from {t:.2}s duration={:.2}s", self.pcm.len() as f64 / CHANNELS as f64 / SAMPLE_RATE);
            Ok(Some(voice))
        }
    }

    pub fn pause(&self) {
        *self.playing.lock() = None;
    }
}
