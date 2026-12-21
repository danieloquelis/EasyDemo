//! Capture, media files, compositor and export.
//!
//! What every system needs is here. The parts that talk to the system are in `mac/` and `win/`,
//! with the same names and functions, and are reached through `sys`.

#[cfg(target_os = "macos")]
#[path = "mac/mod.rs"]
mod sys;
#[cfg(target_os = "windows")]
#[path = "win/mod.rs"]
mod sys;

pub mod capture;
pub mod composer;
pub mod content;
pub mod export;
pub mod media;
pub mod preview;
pub mod preview_audio;
pub mod render;
pub mod synth;
pub mod vision;
pub mod waveform;

pub use sys::{camera, transcribe, util};
