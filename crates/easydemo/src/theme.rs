//! Colors and small styling helpers shared by all windows.

use gpui::{Hsla, Rgba, rgba};

pub fn c(hex: u32) -> Rgba {
    rgba((hex << 8) | 0xff)
}

pub fn ca(hex: u32, alpha: f32) -> Rgba {
    rgba((hex << 8) | ((alpha.clamp(0.0, 1.0) * 255.0) as u32))
}

pub fn white(alpha: f32) -> Rgba {
    ca(0xffffff, alpha)
}

pub fn black(alpha: f32) -> Rgba {
    ca(0x000000, alpha)
}

// Recorder (glass) palette
pub const GLASS_TINT: u32 = 0x24343e;
/// Covers the window about to be recorded.
pub const WINDOW_TINT: u32 = 0x1c48b4;

// Editor palette
pub const EDITOR_BG: u32 = 0x0b0b0d;
pub const PANEL_BG: u32 = 0x161618;
pub const PANEL_BORDER: u32 = 0x232327;
pub const CONTROL_BG: u32 = 0x1f1f23;
pub const CONTROL_HOVER: u32 = 0x2a2a30;
pub const TEXT: u32 = 0xeeeef0;
pub const TEXT_DIM: u32 = 0x8b8b93;
pub const TEXT_FAINT: u32 = 0x5c5c64;

// EasyDemo's own colors, from the app icon
pub const ACCENT: u32 = 0x3380ff;
pub const ACCENT_DARK: u32 = 0x1a64d6;
pub const ACCENT_SOFT: u32 = 0x8ab6ff;
pub const CORAL: u32 = 0xff664d;
pub const CORAL_SOFT: u32 = 0xffb3a5;
pub const CLIP_ORANGE: u32 = 0xe8892b;

pub const RECORD_RED: u32 = 0xff453a;

pub fn hsla_from(hex: u32) -> Hsla {
    c(hex).into()
}
