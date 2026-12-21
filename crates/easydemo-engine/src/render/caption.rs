//! Caption text as a picture for the compositor.

use easydemo_core::style::{CAPTION_WIDTH, CaptionLook, CaptionStyle};

pub use crate::sys::caption::draw;

/// What to show: the words, and which of them is being spoken.
#[derive(Clone, Debug, PartialEq)]
pub struct Caption {
    pub words: Vec<String>,
    pub spoken: usize,
}

/// Everything the picture depends on.
#[derive(Clone, PartialEq)]
pub struct CaptionKey {
    pub(crate) caption: Caption,
    pub(crate) size: f32,
    pub(crate) max_width: f32,
    pub(crate) scale: f32,
    pub(crate) look: CaptionLook,
    pub(crate) color: Option<[f32; 4]>,
}

impl CaptionKey {
    pub fn new(caption: &Caption, style: &CaptionStyle, width: f32, scale: f32) -> Self {
        let mut caption = caption.clone();
        if !style.highlight {
            caption.spoken = 0; // same picture for the whole caption
        }
        Self {
            caption,
            size: (style.size * scale).max(6.0),
            max_width: width * CAPTION_WIDTH,
            scale,
            look: style.look,
            color: style.highlight.then_some(style.highlight_color.0),
        }
    }
}

pub struct CaptionArt {
    pub width: u32,
    pub height: u32,
    /// Straight alpha.
    pub rgba: Vec<u8>,
}

/// Break words into the fewest lines that fit, all about equally long. `width` measures a line.
pub(crate) fn wrap(
    words: &[String],
    max: f64,
    width: impl Fn(&[String]) -> anyhow::Result<f64>,
) -> anyhow::Result<Vec<std::ops::Range<usize>>> {
    let total = width(words)?;
    if total <= max {
        return Ok(vec![0..words.len()]);
    }
    let break_at = |limit: f64| -> anyhow::Result<Vec<std::ops::Range<usize>>> {
        let (mut out, mut from) = (Vec::new(), 0);
        for i in 1..words.len() {
            if width(&words[from..=i])? > limit {
                out.push(from..i);
                from = i;
            }
        }
        out.push(from..words.len());
        Ok(out)
    };
    let mut best = break_at(max)?;
    let (mut lo, mut hi) = (total / best.len() as f64, max);
    for _ in 0..6 {
        let mid = (lo + hi) / 2.0;
        let l = break_at(mid)?;
        if l.len() <= best.len() {
            (best, hi) = (l, mid);
        } else {
            lo = mid;
        }
    }
    Ok(best)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn art(text: &str, spoken: usize, style: &CaptionStyle, width: f32) -> CaptionArt {
        let c = Caption { words: text.split(' ').map(String::from).collect(), spoken };
        draw(&CaptionKey::new(&c, style, width, 1.0)).unwrap()
    }

    #[test]
    fn wraps_and_marks_the_spoken_word() {
        let st = CaptionStyle::default();
        let one = art("Welcome to the show", 0, &st, 1920.0);
        let two = art("Welcome to the show", 0, &st, 340.0);
        assert!(two.height > one.height * 3 / 2 && two.width < one.width && two.width as f32 <= 340.0);
        // Orange is left for the first word and right for the last.
        let side = |a: &CaptionArt| {
            let xs: Vec<usize> = a.rgba.chunks(4).enumerate().filter(|(_, p)| p[0] > 230 && p[2] < 120 && p[3] > 200).map(|(i, _)| i % a.width as usize).collect();
            xs.iter().sum::<usize>() as f32 / xs.len().max(1) as f32 / a.width as f32
        };
        assert!((0.1..0.4).contains(&side(&one)), "{}", side(&one));
        assert!(side(&art("Welcome to the show", 3, &st, 1920.0)) > 0.7);
        assert_eq!(side(&art("Welcome to the show", 3, &CaptionStyle { highlight: false, ..st }, 1920.0)), 0.0);
    }

    #[test]
    fn draws_any_language_and_long_words() {
        let st = CaptionStyle { look: CaptionLook::Shadow, ..Default::default() };
        for t in ["¿Qué tal? 😀 über", "Donaudampfschifffahrtsgesellschaftskapitänsmützenabzeichen", "你好 世界", ""] {
            let a = art(t, 0, &st, 300.0);
            assert_eq!(a.rgba.len(), (a.width * a.height * 4) as usize);
            assert!(a.width < 400);
        }
    }
}
