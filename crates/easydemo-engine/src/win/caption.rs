//! Caption text, drawn with DirectWrite into a picture for the compositor.

use anyhow::Context as _;
use easydemo_core::style::CaptionLook;
use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT};
use windows::Win32::Graphics::Direct2D::{
    D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT, D2D1_FACTORY_TYPE_MULTI_THREADED, D2D1_RENDER_TARGET_PROPERTIES,
    D2D1_ROUNDED_RECT, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE, D2D1CreateFactory, ID2D1Factory,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_BOLD,
    DWRITE_LINE_METRICS, DWRITE_TEXT_METRICS, DWRITE_TEXT_RANGE, DWRITE_WORD_WRAPPING_NO_WRAP, DWriteCreateFactory,
    IDWriteFactory, IDWriteTextFormat, IDWriteTextLayout,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICImagingFactory, WICBitmapCacheOnDemand,
};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::core::w;
use windows_numerics::Vector2;

use crate::render::caption::{CaptionArt, CaptionKey, wrap};

/// Above and below the baseline, in font sizes. The Mac's font has these, so captions are equally
/// tall on both systems.
const ASCENT: f64 = 0.952;
const DESCENT: f64 = 0.241;

struct Pen {
    write: IDWriteFactory,
    format: IDWriteTextFormat,
}

impl Pen {
    fn line(&self, words: &[String]) -> anyhow::Result<IDWriteTextLayout> {
        let text: Vec<u16> = words.join(" ").encode_utf16().collect();
        Ok(unsafe { self.write.CreateTextLayout(&text, &self.format, 100_000.0, 10_000.0)? })
    }

    fn width(&self, words: &[String]) -> anyhow::Result<f64> {
        let mut m = DWRITE_TEXT_METRICS::default();
        unsafe { self.line(words)?.GetMetrics(&mut m)? };
        Ok(f64::from(m.widthIncludingTrailingWhitespace))
    }
}

fn baseline(line: &IDWriteTextLayout) -> f64 {
    let (mut m, mut n) = ([DWRITE_LINE_METRICS::default()], 0);
    unsafe { line.GetLineMetrics(Some(&mut m), &mut n) }.map_or(0.0, |()| f64::from(m[0].baseline))
}

pub fn draw(key: &CaptionKey) -> anyhow::Result<CaptionArt> {
    super::util::init();
    let size = f64::from(key.size);
    let words = &key.caption.words;
    let pen = unsafe {
        let write: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
        let (weight, style, stretch) = (DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL);
        let format = write.CreateTextFormat(w!("Segoe UI"), None, weight, style, stretch, key.size, w!(""))?;
        format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
        Pen { write, format }
    };
    let boxed = key.look == CaptionLook::Box;
    let (pad_x, pad_y) = if boxed { (size * 0.55, size * 0.32) } else { (size * 0.4, size * 0.4) };
    let ranges = wrap(words, f64::from(key.max_width) - 2.0 * pad_x, |w| pen.width(w))?;
    let mut lines = Vec::new();
    let mut widest = 0.0f64;
    for r in ranges {
        let line = pen.line(&words[r.clone()])?;
        let w = pen.width(&words[r.clone()])?;
        widest = widest.max(w);
        lines.push((line, w, r));
    }
    let step = (ASCENT + DESCENT) * size * 1.08;
    // A single word can be wider than the frame; let it run out rather than make a giant picture.
    let width = (widest + 2.0 * pad_x).min(f64::from(key.max_width) * 1.16).ceil().max(1.0);
    let height = (step * lines.len() as f64 + 2.0 * pad_y).ceil().max(1.0);
    let (w, h) = (width as usize, height as usize);

    // BGRA with the colors already multiplied by the alpha.
    let mut px = vec![0u8; w * h * 4];
    unsafe {
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let bitmap = wic.CreateBitmap(w as u32, h as u32, &GUID_WICPixelFormat32bppPBGRA, WICBitmapCacheOnDemand)?;
        let d2d: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_MULTI_THREADED, None)?;
        let rt = d2d.CreateWicBitmapRenderTarget(
            &bitmap,
            &D2D1_RENDER_TARGET_PROPERTIES {
                pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                dpiX: 96.0,
                dpiY: 96.0,
                ..Default::default()
            },
        )?;
        let brush = |c: [f32; 4]| rt.CreateSolidColorBrush(&D2D1_COLOR_F { r: c[0], g: c[1], b: c[2], a: c[3] }, None);
        let white = brush([1.0; 4])?;
        let accent = key.color.map(brush).transpose()?;
        rt.BeginDraw();
        rt.Clear(Some(&D2D1_COLOR_F::default()));
        // Subpixel smoothing assumes a solid background.
        rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        if boxed {
            let r = (size * 0.38).min(height / 2.0) as f32;
            let rect = D2D_RECT_F { left: 0.0, top: 0.0, right: width as f32, bottom: height as f32 };
            rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect, radiusX: r, radiusY: r }, &brush([0.04, 0.045, 0.06, 0.78])?);
        }
        for (i, (line, lw, r)) in lines.iter().enumerate() {
            if let (Some(accent), true) = (&accent, r.contains(&key.caption.spoken)) {
                let len16 = |w: &String| w.encode_utf16().count() as u32;
                let from = words[r.start..key.caption.spoken].iter().map(|w| len16(w) + 1).sum();
                let range = DWRITE_TEXT_RANGE { startPosition: from, length: len16(&words[key.caption.spoken]) };
                line.SetDrawingEffect(accent, range)?;
            }
            let base = pad_y + step * i as f64 + (step - (ASCENT + DESCENT) * size) / 2.0 + ASCENT * size;
            let at = Vector2 { X: ((width - lw) / 2.0) as f32, Y: (base - baseline(line)) as f32 };
            rt.DrawTextLayout(at, line, &white, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT);
        }
        rt.EndDraw(None, None).context("drawing captions")?;
        bitmap.CopyPixels(std::ptr::null(), (w * 4) as u32, &mut px)?;
    }
    if !boxed {
        px = with_shadow(&px, w, h, size);
    }
    for p in px.chunks_exact_mut(4) {
        p.swap(0, 2);
        let a = u32::from(p[3]);
        if a > 0 && a < 255 {
            for c in &mut p[..3] {
                *c = (u32::from(*c) * 255 / a).min(255) as u8;
            }
        }
    }
    Ok(CaptionArt { width: w as u32, height: h as u32, rgba: px })
}

/// The text over its own soft shadow, twice: strong enough for white pages.
fn with_shadow(text: &[u8], w: usize, h: usize, size: f64) -> Vec<u8> {
    let sigma = size * 0.09;
    let radius = (sigma * 3.0).ceil() as isize;
    let weights: Vec<f32> = (-radius..=radius).map(|d| (-0.5 * (d as f64 / sigma).powi(2)).exp() as f32).collect();
    let total: f32 = weights.iter().sum();
    let blur = |src: &[f32], dx: isize, dy: isize| -> Vec<f32> {
        let at = |x: isize, y: isize| {
            if x < 0 || y < 0 || x >= w as isize || y >= h as isize { 0.0 } else { src[y as usize * w + x as usize] }
        };
        (0..w * h)
            .map(|i| {
                let (x, y) = ((i % w) as isize, (i / w) as isize);
                weights.iter().zip(-radius..).map(|(k, d)| k * at(x + d * dx, y + d * dy)).sum::<f32>() / total
            })
            .collect()
    };
    let alpha: Vec<f32> = text.chunks_exact(4).map(|p| f32::from(p[3]) / 255.0).collect();
    let soft = blur(&blur(&alpha, 1, 0), 0, 1);
    let down = (size * 0.03).round() as usize;
    let mut out = vec![0u8; text.len()];
    for (i, p) in out.chunks_exact_mut(4).enumerate() {
        let shadow = if i >= down * w { soft[i - down * w] * 0.9 } else { 0.0 };
        let mut c = [0.0f32; 4];
        for _ in 0..2 {
            c = c.map(|v| v * (1.0 - shadow));
            c[3] += shadow;
            for k in 0..4 {
                c[k] = f32::from(text[i * 4 + k]) / 255.0 + c[k] * (1.0 - alpha[i]);
            }
        }
        for k in 0..4 {
            p[k] = (c[k] * 255.0).round().clamp(0.0, 255.0) as u8;
        }
    }
    out
}
