//! Person mask and face position.

use anyhow::bail;
use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
use windows::Media::FaceAnalysis::FaceDetector;
use windows::Security::Cryptography::CryptographicBuffer;

use super::renderer::read_rows;
use crate::render::{Mask, Picture};

pub struct PersonMask {}

impl PersonMask {
    pub fn new() -> anyhow::Result<Self> {
        bail!("removing the background isn't supported on Windows yet")
    }

    pub fn mask(&mut self, _frame: &Picture) -> anyhow::Result<Mask> {
        bail!("no person mask")
    }
}

/// Finds the presenter's face with the face detector that comes with Windows.
pub struct FaceFinder {
    detector: FaceDetector,
}

/// Faces are found in a picture at most this wide; smaller is faster and still finds a presenter.
const FACE_WIDTH: u32 = 720;

impl FaceFinder {
    pub fn new() -> anyhow::Result<Self> {
        if !FaceDetector::IsSupported()? {
            bail!("this Windows can't find faces");
        }
        Ok(Self { detector: FaceDetector::CreateAsync()?.join()? })
    }

    /// Center and height of the largest face, 0..1 with a top-left origin.
    pub fn largest(&mut self, frame: &Picture) -> Option<(f32, f32, f32)> {
        let (w, h, gray) = gray(frame, FACE_WIDTH).inspect_err(|e| log::warn!("faces: {e:#}")).ok()?;
        let bitmap = (|| {
            let buffer = CryptographicBuffer::CreateFromByteArray(&gray)?;
            SoftwareBitmap::CreateCopyFromBuffer(&buffer, BitmapPixelFormat::Gray8, w as i32, h as i32)
        })()
        .inspect_err(|e| log::warn!("faces: {e}"))
        .ok()?;
        let faces = self.detector.DetectFacesAsync(&bitmap).and_then(|a| a.join()).ok()?;
        let b = faces.into_iter().filter_map(|f| f.FaceBox().ok()).max_by_key(|b| b.Height)?;
        let (w, h) = (w as f32, h as f32);
        Some(((b.X as f32 + b.Width as f32 / 2.0) / w, (b.Y as f32 + b.Height as f32 / 2.0) / h, b.Height as f32 / h))
    }
}

/// The brightness of a picture, made smaller by a whole factor until it is at most `max_width` wide.
fn gray(p: &Picture, max_width: u32) -> anyhow::Result<(u32, u32, Vec<u8>)> {
    let step = p.width.div_ceil(max_width).max(1) as usize;
    let (w, h) = (p.width as usize / step, p.height as usize / step);
    let mut out = Vec::with_capacity(w * h);
    let mut y = 0;
    read_rows(p, |row| {
        if y % step == 0 && y / step < h {
            out.extend(row.chunks_exact(4 * step).take(w).map(|px| ((px[2] as u32 * 77 + px[1] as u32 * 150 + px[0] as u32 * 29) >> 8) as u8));
        }
        y += 1;
    })?;
    Ok((w as u32, h as u32, out))
}
