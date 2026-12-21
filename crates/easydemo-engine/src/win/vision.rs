//! Person mask and face position.

use anyhow::{Context as _, bail};
use windows::AI::MachineLearning::{
    LearningModel, LearningModelBinding, LearningModelDevice, LearningModelDeviceKind, LearningModelSession, TensorFloat,
};
use windows::Storage::Streams::{DataWriter, InMemoryRandomAccessStream, RandomAccessStreamReference};
use windows::core::{HSTRING, Interface};
use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
use windows::Media::FaceAnalysis::FaceDetector;
use windows::Security::Cryptography::CryptographicBuffer;

use super::renderer::read_rows;
use crate::render::{Mask, Picture};

/// The model that finds the person: MediaPipe Selfie Segmentation, landscape (see `models/README.md`).
const SELFIE_MODEL: &[u8] = include_bytes!("../../models/selfie_segmentation_landscape.onnx");
const MODEL_W: usize = 256;
const MODEL_H: usize = 144;

/// Separates the person from the room, frame by frame, with the machine learning that comes with Windows.
pub struct PersonMask {
    session: LearningModelSession,
}

impl PersonMask {
    pub fn new() -> anyhow::Result<Self> {
        let stream = InMemoryRandomAccessStream::new()?;
        let writer = DataWriter::CreateDataWriter(&stream)?;
        writer.WriteBytes(SELFIE_MODEL)?;
        writer.StoreAsync()?.join()?;
        writer.DetachStream()?;
        stream.Seek(0)?;
        let model = LearningModel::LoadFromStream(&RandomAccessStreamReference::CreateFromStream(&stream)?)
            .context("loading the person model")?;
        // The graphics card when there is one that can, else the processor.
        let session = LearningModelDevice::Create(LearningModelDeviceKind::DirectXHighPerformance)
            .and_then(|d| LearningModelSession::CreateFromModelOnDevice(&model, &d))
            .or_else(|e| {
                log::info!("person mask on the processor: {e}");
                LearningModelSession::CreateFromModel(&model)
            })?;
        Ok(Self { session })
    }

    /// 8-bit mask, white where the person is.
    pub fn mask(&mut self, frame: &Picture) -> anyhow::Result<Mask> {
        let input = model_input(frame)?;
        let shape = [1i64, 3, MODEL_H as i64, MODEL_W as i64];
        let binding = LearningModelBinding::CreateFromSession(&self.session)?;
        binding.Bind(&HSTRING::from("pixel_values"), &TensorFloat::CreateFromShapeArrayAndDataArray(&shape, &input)?)?;
        let result = self.session.Evaluate(&binding, &HSTRING::new())?;
        let alphas: TensorFloat = result.Outputs()?.Lookup(&HSTRING::from("alphas"))?.cast()?;
        let view = alphas.GetAsVectorView()?;
        let mut alpha = vec![0f32; view.Size()? as usize];
        view.GetMany(0, &mut alpha)?;
        if alpha.len() != MODEL_W * MODEL_H {
            bail!("the person model gave {} values", alpha.len());
        }
        // The model is unsure along the edges; a steeper curve gives a cleaner outline.
        let edge = |a: f32| {
            let x = ((a - 0.25) / 0.5).clamp(0.0, 1.0);
            x * x * (3.0 - 2.0 * x)
        };
        let bytes: Vec<u8> = alpha.iter().map(|a| (edge(*a) * 255.0).round() as u8).collect();
        super::renderer::mask_from(MODEL_W as u32, MODEL_H as u32, &bytes)
    }
}

/// The picture made 256 × 144, as red, green and blue planes from 0 to 1. Each value is the average of the
/// pixels it covers.
fn model_input(p: &Picture) -> anyhow::Result<Vec<f32>> {
    let (w, h) = (p.width as usize, p.height as usize);
    let mut sum = vec![0f32; 3 * MODEL_W * MODEL_H];
    let mut count = vec![0u32; MODEL_W * MODEL_H];
    let columns: Vec<usize> = (0..w).map(|x| x * MODEL_W / w).collect();
    let mut y = 0;
    read_rows(p, |row| {
        let my = y * MODEL_H / h;
        y += 1;
        for (x, px) in row.chunks_exact(4).enumerate().take(w) {
            let i = my * MODEL_W + columns[x];
            count[i] += 1;
            sum[i] += px[2] as f32;
            sum[MODEL_W * MODEL_H + i] += px[1] as f32;
            sum[2 * MODEL_W * MODEL_H + i] += px[0] as f32;
        }
    })?;
    for (i, v) in sum.iter_mut().enumerate() {
        *v /= 255.0 * count[i % (MODEL_W * MODEL_H)].max(1) as f32;
    }
    Ok(sum)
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
