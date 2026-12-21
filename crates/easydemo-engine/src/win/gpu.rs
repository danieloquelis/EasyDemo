//! The graphics device shared by drawing, video files and capture.

use std::sync::OnceLock;

use anyhow::{Context as _, anyhow};
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE, D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_UNKNOWN, D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL_11_0,
    D3D_FEATURE_LEVEL_11_1,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_FLAG, D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_SDK_VERSION,
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Multithread,
};
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIAdapter, IDXGIDevice, IDXGIFactory1};
use windows::Win32::Media::MediaFoundation::{IMFDXGIDeviceManager, MFCreateDXGIDeviceManager};
use windows::core::Interface;

pub struct Gpu {
    pub device: ID3D11Device,
    pub ctx: ID3D11DeviceContext,
    multithread: ID3D11Multithread,
    /// Gives Media Foundation the same device, so video never leaves the graphics chip.
    pub manager: IMFDXGIDeviceManager,
}

// The device is free-threaded, and everything that uses the context holds the lock.
unsafe impl Send for Gpu {}
unsafe impl Sync for Gpu {}

/// Nobody else uses the context while this exists.
pub struct Locked<'a>(&'a Gpu);

impl Drop for Locked<'_> {
    fn drop(&mut self) {
        unsafe { self.0.multithread.Leave() };
    }
}

impl Gpu {
    pub fn lock(&self) -> Locked<'_> {
        unsafe { self.multithread.Enter() };
        Locked(self)
    }

    fn new() -> anyhow::Result<Self> {
        super::util::init();
        // For tests: `warp` is the software device, a number picks the graphics chip.
        let wish = std::env::var("EASYDEMO_GPU").ok();
        let (device, ctx) = match wish.as_deref() {
            Some("warp") => create(None, D3D_DRIVER_TYPE_WARP)?,
            Some(n) if n.parse::<u32>().is_ok() => {
                let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1()? };
                let adapter = unsafe { factory.EnumAdapters(n.parse()?) }.context("no such graphics chip")?;
                create(Some(&adapter), D3D_DRIVER_TYPE_UNKNOWN)?
            }
            _ => create(None, D3D_DRIVER_TYPE_HARDWARE).or_else(|e| {
                log::warn!("no graphics chip, drawing in software: {e:#}");
                create(None, D3D_DRIVER_TYPE_WARP)
            })?,
        };
        unsafe {
            let desc = device.cast::<IDXGIDevice>()?.GetAdapter()?.GetDesc()?;
            log::debug!("graphics: {}", String::from_utf16_lossy(&desc.Description).trim_end_matches('\0'));
            let multithread: ID3D11Multithread = device.cast()?;
            let _ = multithread.SetMultithreadProtected(true);
            let (mut token, mut manager) = (0, None);
            MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
            let manager = manager.context("device manager")?;
            manager.ResetDevice(&device, token)?;
            Ok(Self { device, ctx, multithread, manager })
        }
    }
}

fn create(adapter: Option<&IDXGIAdapter>, kind: D3D_DRIVER_TYPE) -> anyhow::Result<(ID3D11Device, ID3D11DeviceContext)> {
    let try_flags = |flags: D3D11_CREATE_DEVICE_FLAG| -> windows::core::Result<_> {
        let (mut device, mut ctx) = (None, None);
        unsafe {
            D3D11CreateDevice(
                adapter,
                kind,
                HMODULE::default(),
                flags,
                Some(&[D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0]),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut ctx),
            )?
        };
        Ok((device, ctx))
    };
    // Some drivers can draw but not decode video.
    let (device, ctx) = try_flags(D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT)
        .or_else(|_| try_flags(D3D11_CREATE_DEVICE_BGRA_SUPPORT))
        .context("creating the graphics device")?;
    Ok((device.context("no device")?, ctx.context("no context")?))
}

pub fn gpu() -> anyhow::Result<&'static Gpu> {
    static GPU: OnceLock<Result<Gpu, String>> = OnceLock::new();
    GPU.get_or_init(|| Gpu::new().map_err(|e| format!("{e:#}"))).as_ref().map_err(|e| anyhow!(e.clone()))
}
