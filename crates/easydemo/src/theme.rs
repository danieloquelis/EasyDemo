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
pub const ACCENT_BLUE: u32 = 0x2f7bf6;

// Editor palette
pub const EDITOR_BG: u32 = 0x0b0b0d;
pub const PANEL_BG: u32 = 0x161618;
pub const PANEL_BORDER: u32 = 0x232327;
pub const CONTROL_BG: u32 = 0x1f1f23;
pub const CONTROL_HOVER: u32 = 0x2a2a30;
pub const TEXT: u32 = 0xeeeef0;
pub const TEXT_DIM: u32 = 0x8b8b93;
pub const TEXT_FAINT: u32 = 0x5c5c64;
pub const PURPLE: u32 = 0x6a5cff;
pub const PURPLE_DARK: u32 = 0x4e3fe0;
pub const PURPLE_SOFT: u32 = 0xa79dff;
pub const CLIP_YELLOW: u32 = 0xc08a2e;
pub const RECORD_RED: u32 = 0xff453a;

pub fn hsla_from(hex: u32) -> Hsla {
    c(hex).into()
}
