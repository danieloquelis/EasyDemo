//! Audio playback for the editor preview: mixes the project's tracks (with clip edits and
//! volumes applied) into a temporary WAV and plays it with AVAudioPlayer.

use std::io::Write;
use std::path::{Path, PathBuf};

use easydemo_core::project::{Project, ProjectPaths};
use objc2::rc::Retained;
use objc2::AllocAnyThread;
use objc2_avf_audio::AVAudioPlayer;

use crate::export::mix_audio;
use crate::media::pcm::{CHANNELS, SAMPLE_RATE};
use crate::util::file_url;

pub struct PreviewAudio {
    dir: PathBuf,
    key: String,
    player: Option<Retained<AVAudioPlayer>>,
    wav: PathBuf,
}

impl PreviewAudio {
    pub fn new(dir: &Path) -> Self {
        let tag = format!("{:x}", fxhash(&dir.to_string_lossy()));
        let wav = std::env::temp_dir().join(format!("easydemo-preview-{tag}.wav"));
        Self { dir: dir.to_path_buf(), key: String::new(), player: None, wav }
    }

    fn key_for(project: &Project) -> String {
        format!(
            "{}|{}|{}",
            serde_json::to_string(&project.timeline.clips).unwrap_or_default(),
            project.style.system_volume,
            project.style.mic_volume
        )
    }

    /// Rebuild the mixed audio if the edit state that affects it changed.
    pub fn sync(&mut self, project: &Project) -> anyhow::Result<()> {
        let rec = &project.recording;
        if !rec.has_system_audio && !rec.has_mic {
            self.player = None;
            return Ok(());
        }
        let key = Self::key_for(project);
        if key == self.key && self.player.is_some() {
            return Ok(());
        }
        self.stop();
        let paths = ProjectPaths::new(&self.dir);
        let pcm = mix_audio(&paths, project, &project.timeline)?;
        self.key = key;
        if pcm.is_empty() {
            self.player = None;
            return Ok(());
        }
        write_wav_f32(&self.wav, &pcm)?;
        let url = file_url(&self.wav);
        let player = unsafe { AVAudioPlayer::initWithContentsOfURL_error(AVAudioPlayer::alloc(), &url) }
            .map_err(|e| anyhow::anyhow!("audio player: {}", e.localizedDescription()))?;
        unsafe {
            player.prepareToPlay();
            if std::env::var_os("EASYDEMO_SNAPSHOT").is_some() {
                player.setVolume(0.0); // silent self-tests
            }
        }
        self.player = Some(player);
        Ok(())
    }

    pub fn play_from(&mut self, t: f64) {
        if let Some(p) = &self.player {
            unsafe {
                p.setCurrentTime(t.max(0.0));
                let ok = p.play();
                log::debug!("preview audio play from {t:.2}s ok={ok} duration={:.2}s", p.duration());
            }
        }
    }

    pub fn stop(&mut self) {
        if let Some(p) = &self.player {
            unsafe { p.pause() };
        }
    }
}

impl Drop for PreviewAudio {
    fn drop(&mut self) {
        self.stop();
        std::fs::remove_file(&self.wav).ok();
    }
}

fn fxhash(s: &str) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

/// Write interleaved f32 PCM (48 kHz stereo) as an IEEE-float WAV file.
pub fn write_wav_f32(path: &Path, samples: &[f32]) -> anyhow::Result<()> {
    let ch = CHANNELS as u16;
    let rate = SAMPLE_RATE as u32;
    let data_len = (samples.len() * 4) as u32;
    let mut f = std::io::BufWriter::new(std::fs::File::create(path)?);
    f.write_all(b"RIFF")?;
    f.write_all(&(36 + data_len).to_le_bytes())?;
    f.write_all(b"WAVEfmt ")?;
    f.write_all(&16u32.to_le_bytes())?;
    f.write_all(&3u16.to_le_bytes())?; // IEEE float
    f.write_all(&ch.to_le_bytes())?;
    f.write_all(&rate.to_le_bytes())?;
    f.write_all(&(rate * ch as u32 * 4).to_le_bytes())?;
    f.write_all(&(ch * 4).to_le_bytes())?;
    f.write_all(&32u16.to_le_bytes())?;
    f.write_all(b"data")?;
    f.write_all(&data_len.to_le_bytes())?;
    for s in samples {
        f.write_all(&s.to_le_bytes())?;
    }
    f.flush()?;
    Ok(())
}
