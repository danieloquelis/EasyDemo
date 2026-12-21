//! Plays a sound file with AVAudioPlayer.

use std::path::Path;

use objc2::AllocAnyThread;
use objc2::rc::Retained;
use objc2_avf_audio::AVAudioPlayer;

use crate::util::file_url;

pub struct Player(Retained<AVAudioPlayer>);

impl Player {
    pub fn open(path: &Path, silent: bool) -> anyhow::Result<Self> {
        let player = unsafe { AVAudioPlayer::initWithContentsOfURL_error(AVAudioPlayer::alloc(), &file_url(path)) }
            .map_err(|e| anyhow::anyhow!("audio player: {}", e.localizedDescription()))?;
        unsafe {
            player.prepareToPlay();
            if silent {
                player.setVolume(0.0);
            }
        }
        Ok(Self(player))
    }

    pub fn play_from(&self, t: f64) {
        unsafe {
            self.0.setCurrentTime(t);
            let ok = self.0.play();
            log::debug!("preview audio play from {t:.2}s ok={ok} duration={:.2}s", self.0.duration());
        }
    }

    pub fn pause(&self) {
        unsafe { self.0.pause() };
    }
}
