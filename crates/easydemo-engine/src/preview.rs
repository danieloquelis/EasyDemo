//! Checking the camera and the microphone before recording. Nothing is saved.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use anyhow::{Context as _, anyhow, bail};
use dispatch2::{DispatchQueue, DispatchRetained};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{AllocAnyThread, DefinedClass, define_class, msg_send};
use objc2_av_foundation::{
    AVCaptureAudioDataOutput, AVCaptureAudioDataOutputSampleBufferDelegate, AVCaptureConnection, AVCaptureDevice,
    AVCaptureDeviceInput, AVCaptureOutput, AVCaptureSession, AVCaptureVideoPreviewLayer,
    AVLayerVideoGravityResizeAspectFill,
};
use objc2_core_media::CMSampleBuffer;
use objc2_foundation::NSString;

use crate::camera::{camera_permission, microphone_permission, open_camera};
use crate::util::{dict, num_b, num_i};

/// A capture session that starts and stops in the background, because both can take a while.
struct Session {
    session: Retained<AVCaptureSession>,
    queue: DispatchRetained<DispatchQueue>,
}

/// AVCaptureSession may be started and stopped from any thread.
struct SendSession(Retained<AVCaptureSession>);
unsafe impl Send for SendSession {}

impl Session {
    fn new(session: Retained<AVCaptureSession>) -> Self {
        // Serial, so a quick stop can't overtake the start.
        Self { session, queue: DispatchQueue::new("easydemo.preview", None) }
    }

    fn start(&self) {
        let s = SendSession(self.session.clone());
        self.queue.exec_async(move || {
            let s = s;
            unsafe { s.0.startRunning() }
        });
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let s = SendSession(self.session.clone());
        self.queue.exec_async(move || {
            let s = s;
            unsafe { s.0.stopRunning() }
        });
    }
}

/// Live camera picture. The camera is on for as long as this exists.
pub struct CameraPreview {
    session: Session,
    layer: Retained<AVCaptureVideoPreviewLayer>,
}

impl CameraPreview {
    /// Prepares the camera without switching it on.
    pub fn new(device_id: &str) -> anyhow::Result<Self> {
        if camera_permission() != Some(true) {
            bail!("no camera permission");
        }
        unsafe {
            // Same settings as while recording, so that nothing changes when it starts.
            let session = open_camera(device_id)?;
            session.commitConfiguration();
            let layer = AVCaptureVideoPreviewLayer::layerWithSession(&session);
            if let Some(gravity) = AVLayerVideoGravityResizeAspectFill {
                layer.setVideoGravity(gravity);
            }
            // Like a mirror, which is also how the editor shows it.
            let link = layer.connection().context("camera has no picture")?;
            if link.isVideoMirroringSupported() {
                link.setAutomaticallyAdjustsVideoMirroring(false);
                link.setVideoMirrored(true);
            }
            Ok(Self { session: Session::new(session), layer })
        }
    }

    pub fn start(&self) {
        self.session.start();
    }

    /// The CALayer with the picture.
    pub fn layer(&self) -> Retained<AnyObject> {
        self.layer.clone().into()
    }
}

struct MeterIvars {
    peak: Arc<AtomicU32>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "EasyDemoMeterDelegate"]
    #[ivars = MeterIvars]
    struct MeterDelegate;

    unsafe impl NSObjectProtocol for MeterDelegate {}

    unsafe impl AVCaptureAudioDataOutputSampleBufferDelegate for MeterDelegate {
        #[unsafe(method(captureOutput:didOutputSampleBuffer:fromConnection:))]
        fn did_output(&self, _output: &AVCaptureOutput, sb: &CMSampleBuffer, _conn: &AVCaptureConnection) {
            let mut pcm = Vec::new();
            if let Some(bb) = unsafe { sb.data_buffer() } {
                unsafe { crate::media::reader::append_block(&bb, &mut pcm) };
            }
            let peak = pcm.iter().fold(0.0f32, |m, s| s.abs().max(m));
            // Bits of positive floats sort like the floats themselves.
            self.ivars().peak.fetch_max(peak.to_bits(), Ordering::Relaxed);
        }
    }
);

/// Listens to a microphone, only to know how loud it is. It is on for as long as this exists.
pub struct MicMeter {
    session: Session,
    _delegate: Retained<MeterDelegate>,
    _queue: DispatchRetained<DispatchQueue>,
    peak: Arc<AtomicU32>,
}

impl MicMeter {
    /// Prepares the microphone without switching it on.
    pub fn new(device_id: &str) -> anyhow::Result<Self> {
        if microphone_permission() != Some(true) {
            bail!("no microphone permission");
        }
        unsafe {
            let device = AVCaptureDevice::deviceWithUniqueID(&NSString::from_str(device_id)).context("microphone not found")?;
            let input = AVCaptureDeviceInput::deviceInputWithDevice_error(&device)
                .map_err(|e| anyhow!("microphone input: {}", e.localizedDescription()))?;
            let session = AVCaptureSession::new();
            session.beginConfiguration();
            if !session.canAddInput(&input) {
                bail!("cannot add microphone input");
            }
            session.addInput(&input);
            let output = AVCaptureAudioDataOutput::new();
            let (pcm, bits, yes, no) = (num_i(0x6c70_636d), num_i(32), num_b(true), num_b(false));
            let key = NSString::from_str;
            output.setAudioSettings(Some(&dict(&[
                (&key("AVFormatIDKey"), &pcm),
                (&key("AVLinearPCMBitDepthKey"), &bits),
                (&key("AVLinearPCMIsFloatKey"), &yes),
                (&key("AVLinearPCMIsNonInterleaved"), &no),
                (&key("AVLinearPCMIsBigEndianKey"), &no),
            ])));
            let peak = Arc::new(AtomicU32::new(0));
            let delegate = MeterDelegate::alloc().set_ivars(MeterIvars { peak: peak.clone() });
            let delegate: Retained<MeterDelegate> = msg_send![super(delegate), init];
            let queue = DispatchQueue::new("easydemo.meter", None);
            output.setSampleBufferDelegate_queue(Some(ProtocolObject::from_ref(&*delegate)), Some(&queue));
            if !session.canAddOutput(&output) {
                bail!("cannot add microphone output");
            }
            session.addOutput(&output);
            session.commitConfiguration();
            Ok(Self { session: Session::new(session), _delegate: delegate, _queue: queue, peak })
        }
    }

    pub fn start(&self) {
        self.session.start();
    }

    /// The loudest sample since the last call.
    pub fn take_peak(&self) -> f32 {
        f32::from_bits(self.peak.swap(0, Ordering::Relaxed))
    }
}

/// What a level meter shows: how loud it is now, and the loudest moment a little while ago.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Level {
    pub now: f32,
    pub recent: f32,
}

impl Level {
    /// Rises at once and falls slowly. `peak` is a sample value, `dt` the seconds since the last call.
    pub fn update(&mut self, peak: f32, dt: f32) {
        // Ears hear loudness in steps of dB: -50 dB is silence in a normal room.
        let v = ((20.0 * peak.max(1e-6).log10() + 50.0) / 50.0).clamp(0.0, 1.0);
        self.now = v.max(self.now - 1.6 * dt);
        self.recent = self.now.max(self.recent - 0.35 * dt);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn level_rises_fast_and_falls_slowly() {
        let mut l = Level::default();
        l.update(0.001, 0.03);
        assert_eq!(l, Level::default());
        l.update(0.1, 0.03);
        assert!((l.now - 0.6).abs() < 0.01 && l.recent == l.now);
        for _ in 0..10 {
            l.update(0.0, 0.03);
        }
        assert!(l.now < 0.2 && l.recent > 0.45, "{l:?}");
        l.update(1.0, 0.03);
        assert_eq!(l.now, 1.0);
        for _ in 0..200 {
            l.update(0.0, 0.03);
        }
        assert_eq!(l, Level::default());
    }
}
