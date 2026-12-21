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
    Wallpaper { name: "EasyDemo", corners: [0x1a64d4, 0x3380ff, 0xff6347, 0xff9a28], accent: 0xffebad, wave: 0.9 },
    Wallpaper { name: "Dune", corners: [0xe8dccb, 0xc9b49b, 0xa38a74, 0xf3ebe1], accent: 0xffffff, wave: 0.7 },
    Wallpaper { name: "Lagoon", corners: [0x0b3d91, 0x1fa2ff, 0x06204d, 0x3ad6e0], accent: 0xb5f1ff, wave: 1.0 },
    Wallpaper { name: "Navy", corners: [0x081226, 0x12305f, 0x0b1a38, 0x1a64d4], accent: 0x6ea8ff, wave: 1.1 },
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

/// How the webcam is combined with the screen.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum CameraLayout {
    /// A floating picture on top of the screen.
    #[default]
    Overlay,
    /// Screen and camera side by side.
    Split,
    /// Only the person, without the room behind them.
    Cutout,
}

/// What a moment of the video shows.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SceneKind {
    Overlay,
    Split,
    Cutout,
    /// The camera fills the frame.
    Camera,
    /// No camera.
    Screen,
}

impl SceneKind {
    pub const ALL: [SceneKind; 5] =
        [SceneKind::Overlay, SceneKind::Split, SceneKind::Cutout, SceneKind::Camera, SceneKind::Screen];
    pub fn label(self) -> &'static str {
        match self {
            SceneKind::Overlay => "Overlay",
            SceneKind::Split => "Split screen",
            SceneKind::Cutout => "Cutout",
            SceneKind::Camera => "Camera only",
            SceneKind::Screen => "No camera",
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum SplitRatio {
    /// The screen keeps its full size and the camera gets a tall strip next to it.
    #[default]
    Auto,
    Half,
    TwoThirds,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum CameraAspect {
    Wide16x9,
    Classic4x3,
    #[default]
    Square,
    Portrait3x4,
    Vertical9x16,
}

impl CameraAspect {
    pub const ALL: [CameraAspect; 5] = [
        CameraAspect::Wide16x9,
        CameraAspect::Classic4x3,
        CameraAspect::Square,
        CameraAspect::Portrait3x4,
        CameraAspect::Vertical9x16,
    ];
    pub fn label(self) -> &'static str {
        ["16:9", "4:3", "1:1", "3:4", "9:16"][Self::ALL.iter().position(|a| *a == self).unwrap_or(2)]
    }
    pub fn ratio(self) -> f32 {
        match self {
            CameraAspect::Wide16x9 => 16.0 / 9.0,
            CameraAspect::Classic4x3 => 4.0 / 3.0,
            CameraAspect::Square => 1.0,
            CameraAspect::Portrait3x4 => 3.0 / 4.0,
            CameraAspect::Vertical9x16 => 9.0 / 16.0,
        }
    }
}

/// A color look for the camera. All values are neutral at 0.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Look {
    pub name: &'static str,
    /// Stops.
    pub exposure: f32,
    /// Lifts dark areas (backlit faces) without touching bright ones.
    pub fill: f32,
    pub contrast: f32,
    pub saturation: f32,
    /// Positive is warmer.
    pub warmth: f32,
    /// Positive is more magenta, negative more green.
    pub tint: f32,
    /// Raises black, for a matte film look.
    pub fade: f32,
    /// Pushes shadows to teal and highlights to orange.
    pub split: f32,
}

const NEUTRAL: Look =
    Look { name: "", exposure: 0.0, fill: 0.0, contrast: 0.0, saturation: 0.0, warmth: 0.0, tint: 0.0, fade: 0.0, split: 0.0 };

pub const LOOKS: &[Look] = &[
    Look { name: "Studio", fill: 0.35, contrast: 0.12, saturation: 0.08, warmth: 0.06, ..NEUTRAL },
    Look { name: "Fill light", exposure: 0.1, fill: 0.8, saturation: 0.1, ..NEUTRAL },
    Look { name: "Bright", exposure: 0.35, fill: 0.2, contrast: 0.05, ..NEUTRAL },
    Look { name: "Warm", fill: 0.2, warmth: 0.35, saturation: 0.08, ..NEUTRAL },
    Look { name: "Golden", exposure: 0.1, fill: 0.2, warmth: 0.6, tint: 0.05, saturation: 0.12, ..NEUTRAL },
    Look { name: "Cool", fill: 0.15, warmth: -0.35, contrast: 0.08, ..NEUTRAL },
    Look { name: "Cinema", contrast: 0.2, split: 0.7, saturation: 0.05, fill: 0.15, ..NEUTRAL },
    Look { name: "Film", fade: 0.5, contrast: 0.1, saturation: -0.12, warmth: 0.12, ..NEUTRAL },
    Look { name: "Vivid", saturation: 0.4, contrast: 0.18, fill: 0.1, ..NEUTRAL },
    Look { name: "Punch", contrast: 0.4, saturation: 0.15, ..NEUTRAL },
    Look { name: "Soft", contrast: -0.2, fill: 0.3, fade: 0.2, saturation: -0.08, ..NEUTRAL },
    Look { name: "Muted", saturation: -0.45, fade: 0.15, fill: 0.15, ..NEUTRAL },
    Look { name: "Mono", saturation: -1.0, contrast: 0.2, fill: 0.2, ..NEUTRAL },
];

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct CameraStyle {
    pub visible: bool,
    pub layout: CameraLayout,
    /// Free position of the overlay: 0 = against the left/top margin, 1 = right/bottom margin.
    /// Values slightly outside 0..1 reach the very edge of the frame.
    pub x: f32,
    pub y: f32,
    pub aspect: CameraAspect,
    /// 0 = square corners, 1 = circle.
    pub roundness: f32,
    /// Overlay size as a fraction of the output's shorter side.
    pub size: f32,
    /// Overlay size multiplier while zoomed in.
    pub zoom_size: f32,
    pub split: SplitRatio,
    /// Camera on the left (or on top).
    pub flip: bool,
    /// Split: keep the background visible around both pictures.
    pub padded: bool,
    /// Same meaning as `x`, `y` and `size`, for the cutout.
    pub cutout_x: f32,
    pub cutout_y: f32,
    pub cutout_size: f32,
    pub edge_softness: f32,
    pub mirror: bool,
    pub shadow: f32,
    /// Index into [`LOOKS`].
    pub look: Option<usize>,
    pub look_strength: f32,
    pub sharpen: f32,
    /// Used part of the camera picture: left, top, right, bottom in 0..1.
    pub crop: [f32; 4],
    pub face_tracking: bool,
    pub hide_in_silence: bool,
}

impl Default for CameraStyle {
    fn default() -> Self {
        Self {
            visible: true,
            layout: CameraLayout::Overlay,
            x: 1.0,
            y: 1.0,
            aspect: CameraAspect::Square,
            roundness: 0.55,
            size: 0.3,
            zoom_size: 0.75,
            split: SplitRatio::Auto,
            flip: false,
            padded: true,
            cutout_x: 0.8,
            cutout_y: 1.0,
            cutout_size: 0.6,
            edge_softness: 0.3,
            mirror: true,
            shadow: 0.5,
            look: None,
            look_strength: 1.0,
            sharpen: 0.0,
            crop: [0.0, 0.0, 1.0, 1.0],
            face_tracking: false,
            hide_in_silence: false,
        }
    }
}

impl CameraStyle {
    /// Scene used wherever the timeline has no layout block.
    pub fn default_scene(&self) -> SceneKind {
        match self.layout {
            _ if !self.visible => SceneKind::Screen,
            CameraLayout::Overlay => SceneKind::Overlay,
            CameraLayout::Split => SceneKind::Split,
            CameraLayout::Cutout => SceneKind::Cutout,
        }
    }
}

/// How quickly the zoom settles.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum ScreenMotion {
    #[default]
    Focused,
    Smooth,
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

/// How many words a caption shows at once.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CaptionLength {
    /// A few words.
    Short,
    /// One line.
    #[default]
    Line,
    /// Up to two lines.
    TwoLines,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CaptionLook {
    /// On a dark box.
    #[default]
    Box,
    /// Only the text, with a shadow.
    Shadow,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct CaptionStyle {
    pub visible: bool,
    /// Text height in output pixels at 1080p reference height.
    pub size: f32,
    /// Center of the text, 0 left to 1 right.
    pub x: f32,
    /// 0 at the top edge, 1 at the bottom edge.
    pub y: f32,
    pub length: CaptionLength,
    pub look: CaptionLook,
    /// Color the word being spoken.
    pub highlight: bool,
    pub highlight_color: Rgba,
}

impl Default for CaptionStyle {
    fn default() -> Self {
        Self {
            visible: true,
            size: 38.0,
            x: 0.5,
            y: 1.0,
            length: CaptionLength::default(),
            look: CaptionLook::default(),
            highlight: true,
            highlight_color: Rgba::hex(0xFFB054),
        }
    }
}

/// Widest caption, relative to the frame.
pub const CAPTION_WIDTH: f32 = 0.86;

impl CaptionStyle {
    /// Longest caption for a frame `width` output pixels wide, `scale` output pixels per reference pixel.
    pub fn max_chars(&self, width: f32, scale: f32) -> usize {
        // Letters are about half as wide as the text is high.
        let line = (width * CAPTION_WIDTH / (self.size * scale * 0.54)).round().max(8.0) as usize;
        match self.length {
            CaptionLength::Short => line.min(18),
            CaptionLength::Line => line.min(42),
            CaptionLength::TwoLines => (line * 2).min(80),
        }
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
    pub screen_motion: ScreenMotion,
    /// Used part of the recording: left, top, right, bottom in 0..1.
    pub screen_crop: [f32; 4],
    pub captions: CaptionStyle,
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
            screen_motion: ScreenMotion::default(),
            screen_crop: [0.0, 0.0, 1.0, 1.0],
            captions: CaptionStyle::default(),
            system_volume: 1.0,
            mic_volume: 1.0,
        }
    }
}
