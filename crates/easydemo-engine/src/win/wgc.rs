//! Windows.Graphics.Capture: pictures of a display or a window as they change.

use std::sync::Arc;
use std::sync::mpsc;
use std::time::Duration;

use anyhow::Context as _;
use parking_lot::Mutex;
use windows::Foundation::TypedEventHandler;
use windows::Graphics::Capture::{Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct3D11::{D3D11_BOX, ID3D11Texture2D};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Graphics::Gdi::HMONITOR;
use windows::Win32::System::WinRT::Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::core::{IInspectable, Interface, factory};

use super::gpu::gpu;
use crate::render::Picture;

/// Whether this Windows can capture at all. False in a session without a screen, such as SSH.
pub fn supported() -> bool {
    GraphicsCaptureSession::IsSupported().unwrap_or(false)
}

fn interop() -> windows::core::Result<IGraphicsCaptureItemInterop> {
    factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()
}

pub fn display_item(id: u32) -> anyhow::Result<GraphicsCaptureItem> {
    unsafe { interop()?.CreateForMonitor(HMONITOR(id as usize as _)) }.context("this display can't be recorded")
}

pub fn window_item(id: u32) -> anyhow::Result<GraphicsCaptureItem> {
    unsafe { interop()?.CreateForWindow(HWND(id as i32 as isize as _)) }.context("this window can't be recorded")
}

fn winrt_device() -> anyhow::Result<IDirect3DDevice> {
    let dxgi: IDXGIDevice = gpu()?.device.cast()?;
    let inspectable: IInspectable = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi)? };
    Ok(inspectable.cast()?)
}

/// One captured picture. Only valid during the call that receives it.
pub struct Frame<'a> {
    pub texture: &'a ID3D11Texture2D,
    /// The part of the texture that shows the content.
    pub width: u32,
    pub height: u32,
    /// Seconds on the [`super::util::host_seconds`] clock.
    pub time: f64,
}

pub struct Capture {
    session: GraphicsCaptureSession,
    pool: Direct3D11CaptureFramePool,
}

impl Capture {
    /// Start delivering pictures to `on_frame`, on a thread of the system's.
    pub fn start(item: &GraphicsCaptureItem, fps: u32, on_frame: impl FnMut(Frame) + Send + 'static) -> anyhow::Result<Self> {
        let device = winrt_device()?;
        let size = item.Size()?;
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&device, DirectXPixelFormat::B8G8R8A8UIntNormalized, 3, size)?;
        let session = pool.CreateCaptureSession(item)?;
        // We draw the pointer ourselves, and the yellow frame around what is recorded would show.
        let _ = session.SetIsCursorCaptureEnabled(false);
        if let Err(e) = session.SetIsBorderRequired(false) {
            log::debug!("capture border stays: {e}");
        }
        if fps > 0 {
            // Windows 11 24H2 and later. A bit under one frame, so that no refresh is missed.
            let _ = session.SetMinUpdateInterval(windows::Foundation::TimeSpan { Duration: 9_000_000 / fps as i64 });
        }
        let on_frame = Mutex::new(on_frame);
        let pool_size = Mutex::new(size);
        pool.FrameArrived(&TypedEventHandler::<Direct3D11CaptureFramePool, IInspectable>::new(move |pool, _| {
            let Some(pool) = pool.as_ref() else { return Ok(()) };
            let frame = pool.TryGetNextFrame()?;
            let content = frame.ContentSize()?;
            let time = frame.SystemRelativeTime()?.Duration as f64 / 1e7;
            let access: IDirect3DDxgiInterfaceAccess = frame.Surface()?.cast()?;
            let texture: ID3D11Texture2D = unsafe { access.GetInterface()? };
            let mut desc = Default::default();
            unsafe { texture.GetDesc(&mut desc) };
            let (width, height) = ((content.Width.max(1) as u32).min(desc.Width), (content.Height.max(1) as u32).min(desc.Height));
            (on_frame.lock())(Frame { texture: &texture, width, height, time });
            drop(texture);
            let _ = frame.Close();
            // A window that changed its size needs textures of the new size.
            let mut current = pool_size.lock();
            if content.Width != current.Width || content.Height != current.Height {
                let device = winrt_device().map_err(|e| windows::core::Error::new(windows::core::HRESULT(-1), e.to_string()))?;
                pool.Recreate(&device, DirectXPixelFormat::B8G8R8A8UIntNormalized, 3, content)?;
                *current = content;
            }
            Ok(())
        }))?;
        session.StartCapture()?;
        Ok(Self { session, pool })
    }

    pub fn stop(&self) {
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Copy a part of a captured picture into `to`, at its top left corner. Parts outside are skipped.
pub fn copy_part(from: &Frame, x: u32, y: u32, to: &Picture) -> anyhow::Result<()> {
    let g = gpu()?;
    let (w, h) = (to.width.min(from.width.saturating_sub(x)), to.height.min(from.height.saturating_sub(y)));
    if w == 0 || h == 0 {
        return Ok(());
    }
    let part = D3D11_BOX { left: x, top: y, front: 0, right: x + w, bottom: y + h, back: 1 };
    let _lock = g.lock();
    unsafe { g.ctx.CopySubresourceRegion(&to.tex, 0, 0, 0, 0, from.texture, 0, Some(&part)) };
    Ok(())
}

/// One picture of a display or window, for tests.
pub fn grab(item: &GraphicsCaptureItem) -> anyhow::Result<Picture> {
    let (tx, rx) = mpsc::channel::<Picture>();
    let tx = Arc::new(Mutex::new(Some(tx)));
    let c = Capture::start(item, 0, move |f| {
        let Some(tx) = tx.lock().take() else { return };
        let copy = crate::render::create_pixel_buffer(f.width, f.height).and_then(|p| copy_part(&f, 0, 0, &p).map(|_| p));
        match copy {
            Ok(p) => drop(tx.send(p)),
            Err(e) => log::warn!("grab: {e:#}"),
        }
    })?;
    let p = rx.recv_timeout(Duration::from_secs(3)).context("no picture arrived");
    c.stop();
    p
}

/// A Microsoft Store copy must ask the user before it may record without the yellow frame, which would be in the
/// recording. Windows asks once and remembers; other copies are simply allowed. The question is Windows' own window
/// and only appears while one of our windows is in front (otherwise the request waits unseen), so this does nothing
/// until then, and nothing waits for the answer.
pub fn ask_for_access() {
    use std::sync::atomic::{AtomicU8, Ordering};
    use windows::Win32::System::Threading::GetCurrentProcessId;
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
    // 0: not asked yet, 1: asking, 2: answered.
    static STATE: AtomicU8 = AtomicU8::new(0);
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid)) };
    if pid != unsafe { GetCurrentProcessId() } || STATE.compare_exchange(0, 1, Ordering::AcqRel, Ordering::Acquire).is_err() {
        return;
    }
    std::thread::spawn(|| {
        use windows::Graphics::Capture::{GraphicsCaptureAccess, GraphicsCaptureAccessKind};
        log::debug!("asking to record without the frame");
        match GraphicsCaptureAccess::RequestAccessAsync(GraphicsCaptureAccessKind::Borderless).and_then(|a| a.join()) {
            Ok(status) => log::debug!("recording without the frame: {status:?}"),
            Err(e) => log::debug!("recording without the frame can't be asked for: {e}"),
        }
        STATE.store(2, Ordering::Release);
    });
}
