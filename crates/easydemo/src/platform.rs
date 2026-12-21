//! What GPUI doesn't offer. Both systems have the same functions.

#[cfg(target_os = "macos")]
#[path = "mac/platform.rs"]
mod sys;
#[cfg(target_os = "windows")]
#[path = "win/platform.rs"]
mod sys;

pub use sys::*;

/// The words each system uses.
#[cfg(target_os = "macos")]
pub mod words {
    pub const REVEAL: &str = "Show in Finder";
    pub const OPEN_SETTINGS: &str = "Open System Settings";
    pub const COMMAND_KEY: &str = "⌘";
    pub const CAPTIONS_INTRO: &str = "Turns what you say into text on the video. Your recording stays on this Mac.";
}
#[cfg(target_os = "windows")]
pub mod words {
    pub const REVEAL: &str = "Show in Explorer";
    pub const OPEN_SETTINGS: &str = "Open Windows Settings";
    pub const COMMAND_KEY: &str = "Ctrl";
    pub const CAPTIONS_INTRO: &str = "Turns what you say into text on the video. Your recording stays on this PC.";
}

/// Whether the app can be in the Dock or not. The Windows taskbar only shows its normal windows anyway.
pub const HAS_DOCK: bool = cfg!(target_os = "macos");

#[derive(Clone, Copy)]
pub struct PanelStyle {
    /// Corner radius for the window content (and its blur), in points. 0 = square.
    pub radius: f64,
    /// Higher ones are in front (on macOS the NSWindow level).
    pub level: Option<isize>,
    /// Keep the window out of screen captures.
    pub hide_from_capture: bool,
    pub all_spaces: bool,
    pub shadow: bool,
    /// Hide the traffic-light buttons.
    pub hide_buttons: bool,
}

impl Default for PanelStyle {
    fn default() -> Self {
        Self { radius: 0.0, level: None, hide_from_capture: true, all_spaces: true, shadow: true, hide_buttons: true }
    }
}

/// Running a scripted self-test that saves pictures of our windows.
pub fn is_self_test() -> bool {
    std::env::var_os("EASYDEMO_SNAPSHOT").is_some()
}

/// Between a position on one display, in GPUI's points, and the global position of recordable
/// displays, windows and areas. Those are points on macOS and pixels on Windows, where every
/// display can have another scale.
#[derive(Clone, Copy, Debug)]
pub struct Space {
    /// Global position of the display's top left corner.
    pub origin: (f64, f64),
    /// Global units per point.
    pub scale: f64,
}

impl Space {
    pub fn to_global(self, p: gpui::Point<gpui::Pixels>) -> (f64, f64) {
        (self.origin.0 + f64::from(f32::from(p.x)) * self.scale, self.origin.1 + f64::from(f32::from(p.y)) * self.scale)
    }

    pub fn to_local(self, x: f64, y: f64) -> gpui::Point<gpui::Pixels> {
        gpui::point(gpui::px(((x - self.origin.0) / self.scale) as f32), gpui::px(((y - self.origin.1) / self.scale) as f32))
    }

    pub fn local_size(self, w: f64, h: f64) -> gpui::Size<gpui::Pixels> {
        gpui::size(gpui::px((w / self.scale) as f32), gpui::px((h / self.scale) as f32))
    }

    /// Pixels in a global length, for a display with `factor` pixels per point.
    pub fn pixels(self, len: f64, factor: f32) -> u32 {
        (len / self.scale * f64::from(factor)).round() as u32
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, px, size};

    #[test]
    fn positions_on_a_scaled_second_display() {
        // To the right of a 2560 pixel wide display, at 150 %.
        let s = Space { origin: (2560.0, 0.0), scale: 1.5 };
        assert_eq!(s.to_global(point(px(100.), px(40.))), (2710.0, 60.0));
        assert_eq!(s.to_local(2710.0, 60.0), point(px(100.), px(40.)));
        assert_eq!(s.local_size(300.0, 150.0), size(px(200.), px(100.)));
        assert_eq!(s.pixels(300.0, 1.5), 300);
        // On a Mac: points, twice as many pixels.
        assert_eq!(Space { origin: (0.0, 0.0), scale: 1.0 }.pixels(300.0, 2.0), 600);
    }
}
