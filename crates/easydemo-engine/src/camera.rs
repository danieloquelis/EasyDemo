//! Webcam: device listing and recording (AVCaptureSession → camera.mov via AVAssetWriter).

use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc;
use std::time::Duration;

use anyhow::{Context as _, anyhow, bail};
use block2::RcBlock;
use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{AllocAnyThread, DefinedClass, define_class, msg_send};
use objc2_av_foundation::{
    AVAuthorizationStatus, AVCaptureConnection, AVCaptureDevice, AVCaptureDeviceDiscoverySession, AVCaptureDeviceInput,
    AVCaptureDevicePosition, AVCaptureDeviceTypeBuiltInWideAngleCamera, AVCaptureDeviceTypeContinuityCamera,
    AVCaptureDeviceTypeExternal, AVCaptureOutput, AVCaptureSession, AVCaptureSessionPreset1280x720,
    AVCaptureVideoDataOutput, AVCaptureVideoDataOutputSampleBufferDelegate, AVMediaType, AVMediaTypeAudio, AVMediaTypeVideo,
};
use objc2_core_media::CMSampleBuffer;
use objc2_core_video::{kCVPixelBufferPixelFormatTypeKey, kCVPixelFormatType_32BGRA};
use objc2_foundation::{NSArray, NSString};
use parking_lot::Mutex;

use crate::media::writer::{AssetWriter, VideoCodec, VideoSettings};
use crate::util::{cmtime_to_seconds, dict, num_i};

#[derive(Clone, Debug, PartialEq)]
pub struct CameraInfo {
    pub id: String,
    pub name: String,
}

pub fn list_cameras() -> Vec<CameraInfo> {
    unsafe {
        let types = NSArray::from_slice(&[
            AVCaptureDeviceTypeBuiltInWideAngleCamera,
            AVCaptureDeviceTypeExternal,
            AVCaptureDeviceTypeContinuityCamera,
        ]);
        let session = AVCaptureDeviceDiscoverySession::discoverySessionWithDeviceTypes_mediaType_position(
            &types,
            AVMediaTypeVideo,
            AVCaptureDevicePosition::Unspecified,
        );
        let mut cameras: Vec<CameraInfo> = session
            .devices()
            .iter()
            .map(|d| CameraInfo { id: d.uniqueID().to_string(), name: d.localizedName().to_string() })
            .collect();
        cameras.sort_by_key(|c| crate::content::is_phone(&c.name));
        cameras
    }
}

/// Camera permission: Some(true) granted, Some(false) denied, None not determined.
pub fn camera_permission() -> Option<bool> {
    media_permission(unsafe { AVMediaTypeVideo.unwrap() })
}

/// Microphone permission, same values as [`camera_permission`].
pub fn microphone_permission() -> Option<bool> {
    media_permission(unsafe { AVMediaTypeAudio.unwrap() })
}

/// Ask for camera access (shows the system prompt once). Blocks until answered.
pub fn request_camera_permission() -> bool {
    request_media_permission(unsafe { AVMediaTypeVideo.unwrap() })
}

/// Ask for microphone access (shows the system prompt once). Blocks until answered.
pub fn request_microphone_permission() -> bool {
    request_media_permission(unsafe { AVMediaTypeAudio.unwrap() })
}

fn media_permission(kind: &AVMediaType) -> Option<bool> {
    match unsafe { AVCaptureDevice::authorizationStatusForMediaType(kind) } {
        AVAuthorizationStatus::Authorized => Some(true),
        AVAuthorizationStatus::NotDetermined => None,
        _ => Some(false),
    }
}

fn request_media_permission(kind: &AVMediaType) -> bool {
    let (tx, rx) = mpsc::channel();
    let block = RcBlock::new(move |granted: Bool| {
        let _ = tx.send(granted.as_bool());
    });
    unsafe { AVCaptureDevice::requestAccessForMediaType_completionHandler(kind, &block) };
    rx.recv_timeout(Duration::from_secs(120)).unwrap_or(false)
}

/// Seconds of camera footage to record before the screen recording starts.
const WARM_UP: f64 = 0.9;

struct CamState {
    writer: Option<AssetWriter>,
    first_host: Option<f64>,
    frames: u64,
    width: u32,
    height: u32,
    path: std::path::PathBuf,
    error: Option<String>,
}

pub struct CamIvars {
    state: Arc<Mutex<CamState>>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "EasyDemoCameraDelegate"]
    #[ivars = CamIvars]
    struct CamDelegate;

    unsafe impl NSObjectProtocol for CamDelegate {}

    unsafe impl AVCaptureVideoDataOutputSampleBufferDelegate for CamDelegate {
        #[unsafe(method(captureOutput:didOutputSampleBuffer:fromConnection:))]
        fn did_output(&self, _output: &AVCaptureOutput, sb: &CMSampleBuffer, _conn: &AVCaptureConnection) {
            let mut st = self.ivars().state.lock();
            if st.error.is_some() {
                return;
            }
            unsafe {
                let pts = sb.presentation_time_stamp();
                if st.writer.is_none() {
                    let Some(img) = sb.image_buffer() else { return };
                    let pb: &objc2_core_video::CVPixelBuffer = &*(&*img as *const _ as *const objc2_core_video::CVPixelBuffer);
                    let w = objc2_core_video::CVPixelBufferGetWidth(pb) as u32;
                    let h = objc2_core_video::CVPixelBufferGetHeight(pb) as u32;
                    st.width = w;
                    st.height = h;
                    let path = st.path.clone();
                    match AssetWriter::new(
                        &path,
                        Some(VideoSettings {
                            width: w,
                            height: h,
                            fps: 30,
                            codec: VideoCodec::H264,
                            bitrate: 6_000_000,
                            realtime: true,
                            adaptor: false,
                            srgb: false,
                        }),
                        None,
                    ) {
                        Ok(mut wr) => {
                            wr.start_session(pts);
                            st.writer = Some(wr);
                            st.first_host = Some(cmtime_to_seconds(pts));
                        }
                        Err(e) => {
                            st.error = Some(format!("{e:#}"));
                            return;
                        }
                    }
                }
                if let Some(wr) = st.writer.as_mut() {
                    if wr.append_video_sample(sb) {
                        st.frames += 1;
                    }
                }
            }
        }
    }
);

impl CamDelegate {
    fn new(state: Arc<Mutex<CamState>>) -> Retained<Self> {
        let this = Self::alloc().set_ivars(CamIvars { state });
        unsafe { msg_send![super(this), init] }
    }
}

/// A session with the camera as its input. Its configuration is still open, and it isn't running.
/// Uses another camera when this one is gone.
pub(crate) unsafe fn open_camera(device_id: &str) -> anyhow::Result<Retained<AVCaptureSession>> {
    unsafe {
        let device = AVCaptureDevice::deviceWithUniqueID(&NSString::from_str(device_id))
            .or_else(|| list_cameras().first().and_then(|c| AVCaptureDevice::deviceWithUniqueID(&NSString::from_str(&c.id))))
            .context("camera not found")?;
        let session = AVCaptureSession::new();
        session.beginConfiguration();
        if session.canSetSessionPreset(AVCaptureSessionPreset1280x720) {
            session.setSessionPreset(AVCaptureSessionPreset1280x720);
        }
        let input = AVCaptureDeviceInput::deviceInputWithDevice_error(&device)
            .map_err(|e| anyhow!("camera input: {}", e.localizedDescription()))?;
        if !session.canAddInput(&input) {
            bail!("cannot add camera input");
        }
        session.addInput(&input);
        Ok(session)
    }
}

pub struct CameraRecorder {
    session: Retained<AVCaptureSession>,
    _delegate: Retained<CamDelegate>,
    _queue: dispatch2::DispatchRetained<DispatchQueue>,
    state: Arc<Mutex<CamState>>,
}

unsafe impl Send for CameraRecorder {}

impl CameraRecorder {
    pub fn start(device_id: &str, path: &Path) -> anyhow::Result<Self> {
        match camera_permission() {
            Some(true) => {}
            Some(false) => bail!("camera access denied"),
            None => {
                if !request_camera_permission() {
                    bail!("camera access denied");
                }
            }
        }
        unsafe {
            let session = open_camera(device_id)?;
            let output = AVCaptureVideoDataOutput::new();
            let fmt = num_i(kCVPixelFormatType_32BGRA as i64);
            let key: &NSString = &*(kCVPixelBufferPixelFormatTypeKey as *const _ as *const NSString);
            let settings = dict(&[(key, &fmt as &AnyObject)]);
            output.setVideoSettings(Some(&settings));
            output.setAlwaysDiscardsLateVideoFrames(true);
            let state = Arc::new(Mutex::new(CamState {
                writer: None,
                first_host: None,
                frames: 0,
                width: 0,
                height: 0,
                path: path.to_path_buf(),
                error: None,
            }));
            let delegate = CamDelegate::new(state.clone());
            let queue = DispatchQueue::new("easydemo.camera", None);
            output.setSampleBufferDelegate_queue(Some(ProtocolObject::from_ref(&*delegate)), Some(&queue));
            if !session.canAddOutput(&output) {
                bail!("cannot add camera output");
            }
            session.addOutput(&output);
            session.commitConfiguration();
            session.startRunning();
            Ok(Self { session, _delegate: delegate, _queue: queue, state })
        }
    }

    /// True once frames have been arriving for long enough that the exposure has settled
    /// (the first frames are black).
    pub fn warmed_up(&self) -> bool {
        self.state.lock().first_host.is_some_and(|t| crate::util::host_seconds() - t >= WARM_UP)
    }

    /// Stop and finalize. Returns the host time (seconds) of the first frame.
    pub fn stop(self) -> anyhow::Result<f64> {
        unsafe { self.session.stopRunning() };
        std::thread::sleep(Duration::from_millis(100));
        let (writer, first, err) = {
            let mut st = self.state.lock();
            (st.writer.take(), st.first_host, st.error.take())
        };
        if let Some(e) = err {
            bail!(e);
        }
        let writer = writer.context("camera produced no frames")?;
        writer.finish()?;
        first.context("camera produced no frames")
    }
}

#[allow(dead_code)]
fn _ensure_nsobject(_: &NSObject) {}
