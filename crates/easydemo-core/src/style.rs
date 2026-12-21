//! Visual styling of the composed output (background, frame, cursor, camera bubble).

use serde::{Deserialize, Serialize};

/// Linear RGBA in 0..1 (sRGB-encoded values, the compositor treats them as sRGB).
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub struct Rgba(pub [f32; 4]);

impl Rgba {
    pub const fn rgb(r: f32, g: f32, b: f32) -> Self {
        Self([r, g, b, 1.0])
    }
    pub fn hex(hex: u32) -> Self {
        let r = ((hex >> 16) & 0xff) as f32 / 255.0;
        let g = ((hex >> 8) & 0xff) as f32 / 255.0;
        let b = (hex & 0xff) as f32 / 255.0;
        Self([r, g, b, 1.0])
    }
    pub fn to_hex(self) -> u32 {
        let c = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
        (c(self.0[0]) << 16) | (c(self.0[1]) << 8) | c(self.0[2])
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Background {
    /// One of the built-in procedural wallpapers (index into [`WALLPAPERS`]).
    Wallpaper { index: usize },
    Gradient { from: Rgba, to: Rgba, angle_deg: f32 },
    Color { color: Rgba },
    Image { path: String },
}

impl Default for Background {
    fn default() -> Self {
        Background::Wallpaper { index: 0 }
    }
}

/// A procedural wallpaper: a soft four-corner mesh gradient with flowing waves.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wallpaper {
    pub name: &'static str,
    /// top-left, top-right, bottom-left, bottom-right
    pub corners: [u32; 4],
    /// Accent used for the wave highlights.
    pub accent: u32,
    pub wave: f32,
}

pub const WALLPAPERS: &[Wallpaper] = &[
    Wallpaper { name: "Midnight", corners: [0x1b1d3a, 0x2c2463, 0x141327, 0x3a2c7a], accent: 0x8d7bff, wave: 0.9 },
    Wallpaper { name: "Dune", corners: [0xe8dccb, 0xc9b49b, 0xa38a74, 0xf3ebe1], accent: 0xffffff, wave: 0.7 },
    Wallpaper { name: "Lagoon", corners: [0x0b3d91, 0x1fa2ff, 0x06204d, 0x3ad6e0], accent: 0xb5f1ff, wave: 1.0 },
    Wallpaper { name: "Indigo", corners: [0x0f0c29, 0x302b63, 0x24243e, 0x4b39c6], accent: 0x6e8bff, wave: 1.1 },
    Wallpaper { name: "Ember", corners: [0xff7e5f, 0xfeb47b, 0xb33951, 0xffd194], accent: 0xffe3c4, wave: 0.8 },
    Wallpaper { name: "Spectrum", corners: [0x00c6ff, 0x7b2ff7, 0x00f5a0, 0x0072ff], accent: 0xffffff, wave: 1.2 },
    Wallpaper { name: "Meadow", corners: [0x134e5e, 0x71b280, 0x0b3d2e, 0xc6e377], accent: 0xeaffc2, wave: 0.9 },
    Wallpaper { name: "Citrus", corners: [0xf7971e, 0xffd200, 0x5bb318, 0xb9e769], accent: 0xffffff, wave: 1.0 },
    Wallpaper { name: "Rose", corners: [0xee9ca7, 0xffdde1, 0xc0336d, 0xf7b2c4], accent: 0xffffff, wave: 0.8 },
    Wallpaper { name: "Volcano", corners: [0x3a0b0b, 0xc31432, 0x240b36, 0xff6a00], accent: 0xffb199, wave: 1.1 },
    Wallpaper { name: "Glacier", corners: [0xe0eafc, 0xcfdef3, 0x8fb8de, 0xffffff], accent: 0xffffff, wave: 0.6 },
    Wallpaper { name: "Forest", corners: [0x0f2027, 0x203a43, 0x2c5364, 0x3e7c59], accent: 0x9be7c4, wave: 0.9 },
    Wallpaper { name: "Peach", corners: [0xffecd2, 0xfcb69f, 0xff9a8b, 0xffd3a5], accent: 0xffffff, wave: 0.7 },
    Wallpaper { name: "Neon", corners: [0x12c2e9, 0xc471ed, 0xf64f59, 0x3b1d60], accent: 0xffffff, wave: 1.3 },
    Wallpaper { name: "Slate", corners: [0x232526, 0x414345, 0x1c1d1f, 0x5a5e66], accent: 0xb8c0cc, wave: 0.7 },
    Wallpaper { name: "Sunrise", corners: [0xff512f, 0xf09819, 0xdd2476, 0xffc371], accent: 0xfff1d6, wave: 1.0 },
];

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum AspectRatio {
    /// Same aspect as the recording (plus padding).
    #[default]
    Auto,
    Wide16x9,
    Vertical9x16,
    Square,
    Classic4x3,
}

impl AspectRatio {
    pub const ALL: [AspectRatio; 5] = [
        AspectRatio::Auto,
        AspectRatio::Wide16x9,
        AspectRatio::Vertical9x16,
        AspectRatio::Square,
        AspectRatio::Classic4x3,
    ];
    pub fn label(self) -> &'static str {
        match self {
            AspectRatio::Auto => "Auto",
            AspectRatio::Wide16x9 => "16:9",
            AspectRatio::Vertical9x16 => "9:16",
            AspectRatio::Square => "1:1",
            AspectRatio::Classic4x3 => "4:3",
        }
    }
    pub fn ratio(self) -> Option<f64> {
        match self {
            AspectRatio::Auto => None,
            AspectRatio::Wide16x9 => Some(16.0 / 9.0),
            AspectRatio::Vertical9x16 => Some(9.0 / 16.0),
            AspectRatio::Square => Some(1.0),
            AspectRatio::Classic4x3 => Some(4.0 / 3.0),
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum CameraShape {
    #[default]
    Circle,
    RoundedRect,
    Square,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum Corner {
    TopLeft,
    TopRight,
    BottomLeft,
    #[default]
    BottomRight,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct CameraStyle {
    pub visible: bool,
    pub shape: CameraShape,
    pub corner: Corner,
    /// Size as a fraction of the output's shorter side.
    pub size: f32,
    pub mirror: bool,
    pub shadow: f32,
}

impl Default for CameraStyle {
    fn default() -> Self {
        Self { visible: true, shape: CameraShape::Circle, corner: Corner::BottomRight, size: 0.22, mirror: true, shadow: 0.5 }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct CursorStyle {
    pub visible: bool,
    /// Multiplier on the natural cursor size.
    pub size: f32,
    /// 0 = raw movement, 1 = very smooth/slow.
    pub smoothing: f32,
    /// Hide the cursor when it hasn't moved for a while.
    pub hide_when_idle: bool,
    /// Ripple effect on click.
    pub click_effect: bool,
    pub click_color: Rgba,
    /// Briefly shrink the cursor when clicking.
    pub click_bounce: bool,
}

impl Default for CursorStyle {
    fn default() -> Self {
        Self { visible: true, size: 1.6, smoothing: 0.5, hide_when_idle: false, click_effect: true, click_color: Rgba::hex(0x3D8BFF), click_bounce: true }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct EditStyle {
    pub background: Background,
    /// Background blur 0..1.
    pub background_blur: f32,
    /// Padding around the screen as a fraction of the output's shorter side (0..0.4).
    pub padding: f32,
    /// Corner radius in output pixels at 1080p reference height.
    pub corner_radius: f32,
    /// Shadow strength 0..1.
    pub shadow: f32,
    /// Inset border (light hairline around the screen) 0..1.
    pub inset: f32,
    pub aspect: AspectRatio,
    pub cursor: CursorStyle,
    pub camera: CameraStyle,
    /// Motion blur while the camera pans/zooms, 0..1.
    pub motion_blur: f32,
    pub system_volume: f32,
    pub mic_volume: f32,
}

impl Default for EditStyle {
    fn default() -> Self {
        Self {
            background: Background::default(),
            background_blur: 0.0,
            padding: 0.08,
            corner_radius: 14.0,
            shadow: 0.6,
            inset: 0.0,
            aspect: AspectRatio::Auto,
            cursor: CursorStyle::default(),
            camera: CameraStyle::default(),
            motion_blur: 0.35,
            system_volume: 1.0,
            mic_volume: 1.0,
        }
    }
}
