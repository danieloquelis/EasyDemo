//! Output geometry: where the screen sits inside the output frame.

use crate::style::EditStyle;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OutputLayout {
    pub width: u32,
    pub height: u32,
    /// Screen rect inside the output (pixels): x, y, w, h.
    pub screen: (f32, f32, f32, f32),
    /// Corner radius in output pixels.
    pub radius: f32,
    /// Output pixels per reference (1080p) pixel.
    pub scale: f32,
}

/// Standard output heights offered at export.
pub const EXPORT_HEIGHTS: [u32; 4] = [720, 1080, 1440, 2160];

/// Compute output size for a recording of `src_w`×`src_h` rendered at `target_height`.
pub fn output_layout(src_w: u32, src_h: u32, style: &EditStyle, target_height: u32) -> OutputLayout {
    let src_aspect = src_w.max(1) as f64 / src_h.max(1) as f64;
    let pad = style.padding.clamp(0.0, 0.45) as f64;

    // Aspect of the full output.
    let out_aspect = style.aspect.ratio().unwrap_or_else(|| {
        // Auto: keep the recording's aspect; padding is applied equally on all sides, so the
        // frame aspect shifts slightly toward square. Use the padded box aspect.
        let w = src_aspect * (1.0 - 2.0 * pad) + 2.0 * pad;
        let h = 1.0;
        w / h
    });

    let mut height = target_height as f64;
    let mut width = (height * out_aspect).round();
    // Keep the width bounded for very wide outputs.
    if width > 4096.0 {
        width = 4096.0;
        height = (width / out_aspect).round();
    }
    let width = even(width as u32);
    let height = even(height as u32);

    let short = width.min(height) as f64;
    let margin = short * pad;
    let avail_w = width as f64 - 2.0 * margin;
    let avail_h = height as f64 - 2.0 * margin;
    let (sw, sh) = if avail_w / avail_h > src_aspect {
        (avail_h * src_aspect, avail_h)
    } else {
        (avail_w, avail_w / src_aspect)
    };
    let sx = (width as f64 - sw) / 2.0;
    let sy = (height as f64 - sh) / 2.0;
    let scale = height as f32 / 1080.0;
    let radius = (style.corner_radius * scale).min((sw.min(sh) / 2.0) as f32);
    OutputLayout { width, height, screen: (sx as f32, sy as f32, sw as f32, sh as f32), radius, scale }
}

fn even(v: u32) -> u32 {
    (v + 1) & !1
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::style::AspectRatio;

    #[test]
    fn auto_layout_no_padding_matches_source() {
        let mut st = EditStyle::default();
        st.padding = 0.0;
        let l = output_layout(1920, 1080, &st, 1080);
        assert_eq!((l.width, l.height), (1920, 1080));
        assert_eq!(l.screen, (0.0, 0.0, 1920.0, 1080.0));
    }

    #[test]
    fn fixed_aspect_centers_screen() {
        let mut st = EditStyle::default();
        st.aspect = AspectRatio::Square;
        st.padding = 0.1;
        let l = output_layout(1600, 900, &st, 1080);
        assert_eq!((l.width, l.height), (1080, 1080));
        let (x, y, w, h) = l.screen;
        assert!((x - 108.0).abs() < 0.5);
        assert!((w - 864.0).abs() < 0.5);
        assert!((y + h / 2.0 - 540.0).abs() < 0.5);
    }
}
