//! Caption text, drawn with Core Text into a picture for the compositor.

use std::ffi::c_void;

use anyhow::Context as _;
use easydemo_core::style::CaptionLook;
use objc2_core_foundation::{CFAttributedString, CFDictionary, CFMutableAttributedString, CFRange, CFRetained, CFString, CFType, CGFloat, CGRect, CGPoint, CGSize};
use objc2_core_graphics::{CGBitmapContextCreate, CGColor, CGColorSpace, CGContext, CGImageAlphaInfo, CGPath};
use objc2_core_text::{CTFont, CTFontUIFontType, CTLine, kCTFontAttributeName, kCTForegroundColorAttributeName};

use crate::render::caption::{CaptionArt, CaptionKey, wrap};

struct Pen {
    font: CFRetained<CTFont>,
    white: CFRetained<CGColor>,
    accent: Option<CFRetained<CGColor>>,
}

fn color(c: [f32; 4]) -> anyhow::Result<CFRetained<CGColor>> {
    let space = CGColorSpace::new_device_rgb().context("color space")?;
    let v = c.map(CGFloat::from);
    unsafe { CGColor::new(Some(&space), v.as_ptr()) }.context("color")
}

impl Pen {
    /// A line of text; `spoken` is colored.
    fn line(&self, words: &[String], spoken: Option<usize>) -> anyhow::Result<CFRetained<CTLine>> {
        let text = CFString::from_str(&words.join(" "));
        unsafe {
            let attrs = CFDictionary::<CFString, CFType>::from_slices(
                &[kCTFontAttributeName, kCTForegroundColorAttributeName],
                &[self.font.as_ref(), self.white.as_ref()],
            );
            let plain = CFAttributedString::new(None, Some(&text), Some(attrs.as_opaque())).context("text")?;
            let (Some(i), Some(accent)) = (spoken, &self.accent) else { return Ok(CTLine::with_attributed_string(&plain)) };
            let len16 = |w: &String| w.encode_utf16().count() as isize;
            let from: isize = words[..i].iter().map(|w| len16(w) + 1).sum();
            let s = CFMutableAttributedString::new_copy(None, 0, Some(&plain)).context("text")?;
            let range = CFRange { location: from, length: len16(&words[i]) };
            CFMutableAttributedString::set_attribute(Some(&s), range, Some(kCTForegroundColorAttributeName), Some(accent.as_ref()));
            Ok(CTLine::with_attributed_string(&s))
        }
    }

    fn width(&self, words: &[String]) -> anyhow::Result<f64> {
        let n = std::ptr::null_mut();
        Ok(unsafe { self.line(words, None)?.typographic_bounds(n, n, n) })
    }
}

pub fn draw(key: &CaptionKey) -> anyhow::Result<CaptionArt> {
    let size = f64::from(key.size);
    let words = &key.caption.words;
    let pen = Pen {
        font: unsafe { CTFont::new_ui_font_for_language(CTFontUIFontType::EmphasizedSystem, size, None) }.context("font")?,
        white: color([1.0; 4])?,
        accent: key.color.map(color).transpose()?,
    };
    let boxed = key.look == CaptionLook::Box;
    let (pad_x, pad_y) = if boxed { (size * 0.55, size * 0.32) } else { (size * 0.4, size * 0.4) };
    let ranges = wrap(words, f64::from(key.max_width) - 2.0 * pad_x, |w| pen.width(w))?;
    let mut lines = Vec::new();
    let (mut widest, mut ascent, mut descent) = (0.0f64, 0.0f64, 0.0f64);
    for r in ranges {
        let line = pen.line(&words[r.clone()], r.contains(&key.caption.spoken).then(|| key.caption.spoken - r.start))?;
        let (mut a, mut d) = (0.0, 0.0);
        let w = unsafe { line.typographic_bounds(&mut a, &mut d, std::ptr::null_mut()) };
        (widest, ascent, descent) = (widest.max(w), ascent.max(a), descent.max(d));
        lines.push((line, w));
    }
    let step = (ascent + descent) * 1.08;
    // A single word can be wider than the frame; let it run out rather than make a giant picture.
    let width = (widest + 2.0 * pad_x).min(f64::from(key.max_width) * 1.16).ceil().max(1.0);
    let height = (step * lines.len() as f64 + 2.0 * pad_y).ceil().max(1.0);
    let (w, h) = (width as usize, height as usize);
    let mut rgba = vec![0u8; w * h * 4];
    {
        let space = CGColorSpace::new_device_rgb().context("color space")?;
        let ctx = unsafe {
            CGBitmapContextCreate(rgba.as_mut_ptr() as *mut c_void, w, h, 8, w * 4, Some(&space), CGImageAlphaInfo::PremultipliedLast.0)
        }
        .context("text canvas")?;
        let ctx = Some(&*ctx);
        // Subpixel smoothing assumes a solid background.
        CGContext::set_should_smooth_fonts(ctx, false);
        if boxed {
            let rect = CGRect { origin: CGPoint { x: 0.0, y: 0.0 }, size: CGSize { width, height } };
            let r = (size * 0.38).min(height / 2.0);
            let path = unsafe { CGPath::with_rounded_rect(rect, r, r, std::ptr::null()) };
            CGContext::add_path(ctx, Some(&path));
            CGContext::set_rgb_fill_color(ctx, 0.04, 0.045, 0.06, 0.78);
            CGContext::fill_path(ctx);
        } else {
            let off = CGSize { width: 0.0, height: -size * 0.03 };
            CGContext::set_shadow_with_color(ctx, off, size * 0.18, Some(&*color([0.0, 0.0, 0.0, 0.9])?));
        }
        // Twice makes the shadow strong enough for white pages.
        for _ in 0..if boxed { 1 } else { 2 } {
            for (i, (line, lw)) in lines.iter().enumerate() {
                // Core Graphics counts from the bottom.
                let y = height - pad_y - step * i as f64 - ascent - (step - ascent - descent) / 2.0;
                CGContext::set_text_position(ctx, (width - lw) / 2.0, y);
                unsafe { line.draw(ctx.unwrap()) };
            }
        }
    }
    for px in rgba.chunks_exact_mut(4) {
        let a = u32::from(px[3]);
        if a > 0 && a < 255 {
            for c in &mut px[..3] {
                *c = (u32::from(*c) * 255 / a).min(255) as u8;
            }
        }
    }
    Ok(CaptionArt { width: w as u32, height: h as u32, rgba })
}
