//! Metal compositor: background, shadowed rounded screen, zoom camera, cursor, camera bubble.

mod cursor_art;

use std::ffi::c_void;
use std::path::Path;
use std::ptr::NonNull;

use anyhow::{Context as _, anyhow, bail};
use easydemo_core::camera::CameraFrame;
use easydemo_core::cursor::CursorFrame;
use easydemo_core::layout::{OutputLayout, RectF, SQUIRCLE_EXPONENT, camera_uv, floating_camera};
use easydemo_core::style::{Background, CameraLayout, CameraStyle, EditStyle, LOOKS, WALLPAPERS};
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_core_foundation::CFRetained;
use objc2_core_video::{
    CVMetalTexture, CVMetalTextureCache, CVMetalTextureGetTexture, CVPixelBuffer, CVPixelBufferGetHeight,
    CVPixelBufferGetWidth,
};
use objc2_foundation::NSString;
use objc2_metal::{
    MTLBlendFactor, MTLBlitCommandEncoder, MTLClearColor, MTLCommandBuffer, MTLCommandEncoder, MTLCommandQueue,
    MTLCreateSystemDefaultDevice, MTLDevice, MTLLibrary, MTLLoadAction, MTLOrigin, MTLPixelFormat, MTLPrimitiveType,
    MTLRegion, MTLRenderCommandEncoder, MTLScissorRect, MTLRenderPassDescriptor, MTLRenderPipelineDescriptor, MTLRenderPipelineState,
    MTLSamplerAddressMode, MTLSamplerDescriptor, MTLSamplerMinMagFilter, MTLSamplerMipFilter, MTLSamplerState, MTLSize,
    MTLStorageMode, MTLStoreAction, MTLTexture, MTLTextureDescriptor, MTLTextureUsage,
};

type Device = Retained<ProtocolObject<dyn MTLDevice>>;
type Texture = Retained<ProtocolObject<dyn MTLTexture>>;
type Pipeline = Retained<ProtocolObject<dyn MTLRenderPipelineState>>;

const SHADER_SRC: &str = include_str!("shaders.metal");

#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
struct Quad {
    rect: [f32; 4],
    color: [f32; 4],
    params: [f32; 4],
    uv: [f32; 4],
    extra: [f32; 4],
    extra2: [f32; 4],
    viewport: [f32; 2],
    _pad: [f32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
struct Bg {
    c0: [f32; 4],
    c1: [f32; 4],
    c2: [f32; 4],
    c3: [f32; 4],
    accent: [f32; 4],
    p: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
struct Grade {
    a: [f32; 4],
    b: [f32; 4],
    p: [f32; 4],
}

impl Grade {
    fn new(cam: &CameraStyle, look: Option<usize>, use_mask: bool) -> Self {
        let l = look.and_then(|i| LOOKS.get(i)).copied().unwrap_or_default();
        Self {
            a: [l.exposure, l.fill, l.contrast, l.saturation],
            b: [l.warmth, l.tint, l.fade, l.split],
            p: [if look.is_some() { cam.look_strength } else { 0.0 }, cam.sharpen, cam.edge_softness, use_mask as u8 as f32],
        }
    }
}

/// Corner radius and exponent of the camera picture: a squircle that turns into a true circle at 1.
fn camera_corner(roundness: f32, short: f32) -> (f32, f32) {
    let k = roundness.clamp(0.0, 1.0);
    let t = ((k - 0.8) / 0.2).clamp(0.0, 1.0);
    // The superellipse looks tighter than an arc of the same radius, so it gets a larger one.
    let radius = (k * (1.35 - 0.35 * t)).min(1.0) * short / 2.0;
    (radius, SQUIRCLE_EXPONENT + (2.0 - SQUIRCLE_EXPONENT) * t)
}

fn lerp_rect(a: RectF, b: RectF, t: f32) -> RectF {
    let l = |a: f32, b: f32| a + (b - a) * t;
    (l(a.0, b.0), l(a.1, b.1), l(a.2, b.2), l(a.3, b.3))
}

fn hex4(h: u32) -> [f32; 4] {
    [((h >> 16) & 0xff) as f32 / 255.0, ((h >> 8) & 0xff) as f32 / 255.0, (h & 0xff) as f32 / 255.0, 1.0]
}

struct Pipelines {
    background: Pipeline,
    shadow: Pipeline,
    screen: Pipeline,
    sprite: Pipeline,
    ring: Pipeline,
    camera: Pipeline,
}

struct BgImage {
    key: (String, u32),
    tex: Texture,
    w: u32,
    h: u32,
}

/// Everything needed to render one output frame.
pub struct FrameInputs<'a> {
    pub screen: &'a CVPixelBuffer,
    pub camera: Option<&'a CVPixelBuffer>,
    /// Person mask for the cutout layout.
    pub person: Option<&'a CVPixelBuffer>,
    /// Face center and height in the camera picture.
    pub face: Option<(f32, f32, f32)>,
    /// 0 hides the camera (used during silence).
    pub camera_visibility: f32,
    pub style: &'a EditStyle,
    pub layout: OutputLayout,
    pub camera_frame: CameraFrame,
    /// Zoom camera and pointer at the start of the exposure, for motion blur.
    pub before: CameraFrame,
    pub cursor: Option<CursorFrame>,
    pub cursor_before: Option<(f64, f64)>,
}

pub struct Renderer {
    device: Device,
    queue: Retained<ProtocolObject<dyn MTLCommandQueue>>,
    pipelines: Pipelines,
    sampler: Retained<ProtocolObject<dyn MTLSamplerState>>,
    cache: CFRetained<CVMetalTextureCache>,
    cursor_tex: Texture,
    cursor_size: (f32, f32),
    cursor_hotspot: (f32, f32),
    mip_tex: Option<Texture>,
    mip_cam: Option<Texture>,
    bg_image: Option<BgImage>,
    dummy: Texture,
    rgb_tex: Option<Texture>,
    yuv_y: Pipeline,
    yuv_c: Pipeline,
}

unsafe impl Send for Renderer {}

impl Renderer {
    pub fn new() -> anyhow::Result<Self> {
        let device = MTLCreateSystemDefaultDevice().context("no Metal device")?;
        let queue = device.newCommandQueue().context("no command queue")?;
        let library = device
            .newLibraryWithSource_options_error(&NSString::from_str(SHADER_SRC), None)
            .map_err(|e| anyhow!("shader compile: {}", e.localizedDescription()))?;
        let f = |name: &str| library.newFunctionWithName(&NSString::from_str(name)).with_context(|| format!("missing {name}"));
        let vs = f("quad_vs")?;
        let make = |frag: &str| -> anyhow::Result<Pipeline> {
            let fs = f(frag)?;
            let desc = MTLRenderPipelineDescriptor::new();
            desc.setVertexFunction(Some(&vs));
            desc.setFragmentFunction(Some(&fs));
            let ca = unsafe { desc.colorAttachments().objectAtIndexedSubscript(0) };
            ca.setPixelFormat(MTLPixelFormat::BGRA8Unorm);
            ca.setBlendingEnabled(true);
            ca.setSourceRGBBlendFactor(MTLBlendFactor::One);
            ca.setSourceAlphaBlendFactor(MTLBlendFactor::One);
            ca.setDestinationRGBBlendFactor(MTLBlendFactor::OneMinusSourceAlpha);
            ca.setDestinationAlphaBlendFactor(MTLBlendFactor::OneMinusSourceAlpha);
            device
                .newRenderPipelineStateWithDescriptor_error(&desc)
                .map_err(|e| anyhow!("pipeline {frag}: {}", e.localizedDescription()))
        };
        let pipelines = Pipelines {
            background: make("background_fs")?,
            shadow: make("shadow_fs")?,
            screen: make("screen_fs")?,
            sprite: make("sprite_fs")?,
            ring: make("ring_fs")?,
            camera: make("camera_fs")?,
        };
        let plain = |frag: &str, fmt: MTLPixelFormat| -> anyhow::Result<Pipeline> {
            let fs = f(frag)?;
            let desc = MTLRenderPipelineDescriptor::new();
            desc.setVertexFunction(Some(&vs));
            desc.setFragmentFunction(Some(&fs));
            let ca = unsafe { desc.colorAttachments().objectAtIndexedSubscript(0) };
            ca.setPixelFormat(fmt);
            device
                .newRenderPipelineStateWithDescriptor_error(&desc)
                .map_err(|e| anyhow!("pipeline {frag}: {}", e.localizedDescription()))
        };
        let yuv_y = plain("yuv_y_fs", MTLPixelFormat::R8Unorm)?;
        let yuv_c = plain("yuv_c_fs", MTLPixelFormat::RG8Unorm)?;
        let sd = MTLSamplerDescriptor::new();
        sd.setMinFilter(MTLSamplerMinMagFilter::Linear);
        sd.setMagFilter(MTLSamplerMinMagFilter::Linear);
        sd.setMipFilter(MTLSamplerMipFilter::Linear);
        sd.setSAddressMode(MTLSamplerAddressMode::ClampToEdge);
        sd.setTAddressMode(MTLSamplerAddressMode::ClampToEdge);
        sd.setMaxAnisotropy(4);
        let sampler = device.newSamplerStateWithDescriptor(&sd).context("sampler")?;

        let cache = unsafe {
            let mut out: *mut CVMetalTextureCache = std::ptr::null_mut();
            let r = CVMetalTextureCache::create(None, None, &device, None, NonNull::from(&mut out));
            if r != 0 || out.is_null() {
                bail!("CVMetalTextureCacheCreate failed: {r}");
            }
            CFRetained::from_raw(NonNull::new_unchecked(out))
        };

        let art = cursor_art::arrow(4.0)?;
        let cursor_tex = upload_rgba(&device, art.width, art.height, &art.rgba, false)?;
        let dummy = upload_rgba(&device, 1, 1, &[0, 0, 0, 255], false)?;

        Ok(Self {
            device,
            queue,
            pipelines,
            sampler,
            cache,
            cursor_tex,
            cursor_size: (art.logical_w, art.logical_h),
            cursor_hotspot: art.hotspot,
            mip_tex: None,
            mip_cam: None,
            bg_image: None,
            dummy,
            rgb_tex: None,
            yuv_y,
            yuv_c,
        })
    }

    /// Wrap a CVPixelBuffer as a Metal texture (zero copy). Keep the returned CVMetalTexture alive
    /// until the GPU is done with it.
    fn texture_for(&self, pb: &CVPixelBuffer) -> anyhow::Result<(CFRetained<CVMetalTexture>, Texture)> {
        unsafe {
            let w = CVPixelBufferGetWidth(pb);
            let h = CVPixelBufferGetHeight(pb);
            let mut out: *mut CVMetalTexture = std::ptr::null_mut();
            let r = CVMetalTextureCache::create_texture_from_image(
                None,
                &self.cache,
                pb,
                None,
                MTLPixelFormat::BGRA8Unorm,
                w,
                h,
                0,
                NonNull::from(&mut out),
            );
            if r != 0 || out.is_null() {
                bail!("CVMetalTextureCacheCreateTextureFromImage failed: {r}");
            }
            let cvt = CFRetained::from_raw(NonNull::new_unchecked(out));
            let tex = CVMetalTextureGetTexture(&cvt).context("no texture")?;
            Ok((cvt, tex))
        }
    }

    fn ensure_mip(slot: &mut Option<Texture>, device: &Device, w: usize, h: usize) -> anyhow::Result<Texture> {
        if let Some(t) = slot.as_ref() {
            if t.width() == w && t.height() == h {
                return Ok(t.clone());
            }
        }
        let desc = unsafe {
            MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(
                MTLPixelFormat::BGRA8Unorm,
                w,
                h,
                true,
            )
        };
        desc.setUsage(MTLTextureUsage::ShaderRead | MTLTextureUsage::RenderTarget);
        desc.setStorageMode(MTLStorageMode::Private);
        let t = device.newTextureWithDescriptor(&desc).context("mip texture")?;
        *slot = Some(t.clone());
        Ok(t)
    }

    fn background_texture(&mut self, path: &str, blur: f32) -> Option<(Texture, u32, u32)> {
        let key = (path.to_string(), (blur * 100.0) as u32);
        if self.bg_image.as_ref().map(|b| b.key != key).unwrap_or(true) {
            let img = image::open(path).ok()?;
            let mut img = img.resize(2560, 2560, image::imageops::FilterType::Triangle).to_rgba8();
            if blur > 0.01 {
                let small = image::imageops::resize(&img, img.width() / 4, img.height() / 4, image::imageops::FilterType::Triangle);
                let small = image::imageops::blur(&small, blur * 12.0);
                img = image::imageops::resize(&small, img.width(), img.height(), image::imageops::FilterType::Triangle);
            }
            let (w, h) = img.dimensions();
            let tex = upload_rgba(&self.device, w, h, &img, true).ok()?;
            self.bg_image = Some(BgImage { key, tex, w, h });
        }
        self.bg_image.as_ref().map(|b| (b.tex.clone(), b.w, b.h))
    }

    /// Render a frame into `target` (BGRA CVPixelBuffer of the output size).
    pub fn render(&mut self, inp: &FrameInputs, target: &CVPixelBuffer) -> anyhow::Result<()> {
        let (_t_keep, target_tex) = self.texture_for(target)?;
        self.render_to_texture(inp, &target_tex)
    }

    /// Render a frame into a 4:2:0 bi-planar full-range YCbCr pixel buffer (for GPUI `surface()`).
    pub fn render_yuv(&mut self, inp: &FrameInputs, target: &CVPixelBuffer) -> anyhow::Result<()> {
        let w = inp.layout.width as usize;
        let h = inp.layout.height as usize;
        let rgb = match self.rgb_tex.as_ref() {
            Some(t) if t.width() == w && t.height() == h => t.clone(),
            _ => {
                let desc = unsafe {
                    MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(
                        MTLPixelFormat::BGRA8Unorm,
                        w,
                        h,
                        false,
                    )
                };
                desc.setUsage(MTLTextureUsage::ShaderRead | MTLTextureUsage::RenderTarget);
                desc.setStorageMode(MTLStorageMode::Private);
                let t = self.device.newTextureWithDescriptor(&desc).context("rgb texture")?;
                self.rgb_tex = Some(t.clone());
                t
            }
        };
        self.render_to_texture(inp, &rgb)?;
        let (_yk, y_tex) = self.plane_texture(target, 0, MTLPixelFormat::R8Unorm)?;
        let (_ck, c_tex) = self.plane_texture(target, 1, MTLPixelFormat::RG8Unorm)?;
        let cb = self.queue.commandBuffer().context("command buffer")?;
        for (tex, pipe) in [(&y_tex, &self.yuv_y), (&c_tex, &self.yuv_c)] {
            let rpd = MTLRenderPassDescriptor::new();
            let ca = unsafe { rpd.colorAttachments().objectAtIndexedSubscript(0) };
            ca.setTexture(Some(tex));
            ca.setLoadAction(MTLLoadAction::DontCare);
            ca.setStoreAction(MTLStoreAction::Store);
            let enc = cb.renderCommandEncoderWithDescriptor(&rpd).context("render encoder")?;
            let vp = [tex.width() as f32, tex.height() as f32];
            let q = Quad { rect: [0.0, 0.0, vp[0], vp[1]], uv: [0.0, 0.0, 1.0, 1.0], viewport: vp, ..Default::default() };
            unsafe {
                enc.setRenderPipelineState(pipe);
                let qp = NonNull::new(&q as *const Quad as *mut c_void).unwrap();
                enc.setVertexBytes_length_atIndex(qp, std::mem::size_of::<Quad>(), 0);
                enc.setFragmentTexture_atIndex(Some(&rgb), 0);
                enc.setFragmentSamplerState_atIndex(Some(&self.sampler), 0);
                enc.drawPrimitives_vertexStart_vertexCount(MTLPrimitiveType::TriangleStrip, 0, 4);
            }
            enc.endEncoding();
        }
        cb.commit();
        cb.waitUntilCompleted();
        Ok(())
    }

    fn plane_texture(
        &self,
        pb: &CVPixelBuffer,
        plane: usize,
        format: MTLPixelFormat,
    ) -> anyhow::Result<(CFRetained<CVMetalTexture>, Texture)> {
        use objc2_core_video::{CVPixelBufferGetHeightOfPlane, CVPixelBufferGetWidthOfPlane};
        unsafe {
            let w = CVPixelBufferGetWidthOfPlane(pb, plane);
            let h = CVPixelBufferGetHeightOfPlane(pb, plane);
            let mut out: *mut CVMetalTexture = std::ptr::null_mut();
            let r = CVMetalTextureCache::create_texture_from_image(
                None,
                &self.cache,
                pb,
                None,
                format,
                w,
                h,
                plane,
                NonNull::from(&mut out),
            );
            if r != 0 || out.is_null() {
                bail!("plane texture failed: {r}");
            }
            let cvt = CFRetained::from_raw(NonNull::new_unchecked(out));
            let tex = CVMetalTextureGetTexture(&cvt).context("no texture")?;
            Ok((cvt, tex))
        }
    }

    fn draw_camera(
        &self,
        enc: &ProtocolObject<dyn MTLRenderCommandEncoder>,
        q: &Quad,
        grade: &Grade,
        camera: &Texture,
        person: Option<&Texture>,
    ) {
        unsafe {
            enc.setRenderPipelineState(&self.pipelines.camera);
            let qp = NonNull::new(q as *const Quad as *mut c_void).unwrap();
            enc.setVertexBytes_length_atIndex(qp, std::mem::size_of::<Quad>(), 0);
            enc.setFragmentBytes_length_atIndex(qp, std::mem::size_of::<Quad>(), 0);
            let gp = NonNull::new(grade as *const Grade as *mut c_void).unwrap();
            enc.setFragmentBytes_length_atIndex(gp, std::mem::size_of::<Grade>(), 1);
            enc.setFragmentTexture_atIndex(Some(camera), 0);
            enc.setFragmentTexture_atIndex(Some(person.unwrap_or(&self.dummy)), 1);
            enc.setFragmentSamplerState_atIndex(Some(&self.sampler), 0);
            enc.drawPrimitives_vertexStart_vertexCount(MTLPrimitiveType::TriangleStrip, 0, 4);
        }
    }

    /// Copy an 8-bit mask into a texture (Vision's buffers aren't always Metal compatible).
    fn mask_texture(&self, pb: &CVPixelBuffer) -> anyhow::Result<Texture> {
        use objc2_core_video::{
            CVPixelBufferGetBaseAddress, CVPixelBufferGetBytesPerRow, CVPixelBufferLockBaseAddress,
            CVPixelBufferLockFlags, CVPixelBufferUnlockBaseAddress,
        };
        let (w, h) = (CVPixelBufferGetWidth(pb), CVPixelBufferGetHeight(pb));
        unsafe {
            let desc = MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(
                MTLPixelFormat::R8Unorm,
                w,
                h,
                false,
            );
            desc.setUsage(MTLTextureUsage::ShaderRead);
            desc.setStorageMode(MTLStorageMode::Shared);
            let tex = self.device.newTextureWithDescriptor(&desc).context("mask texture")?;
            CVPixelBufferLockBaseAddress(pb, CVPixelBufferLockFlags::ReadOnly);
            if let Some(base) = NonNull::new(CVPixelBufferGetBaseAddress(pb)) {
                tex.replaceRegion_mipmapLevel_withBytes_bytesPerRow(
                    MTLRegion { origin: MTLOrigin { x: 0, y: 0, z: 0 }, size: MTLSize { width: w, height: h, depth: 1 } },
                    0,
                    base,
                    CVPixelBufferGetBytesPerRow(pb),
                );
            }
            CVPixelBufferUnlockBaseAddress(pb, CVPixelBufferLockFlags::ReadOnly);
            Ok(tex)
        }
    }

    /// Small square pictures of a camera frame, one per look (`None` = unchanged).
    pub fn camera_thumbs(&mut self, frame: &CVPixelBuffer, cam: &CameraStyle, looks: &[Option<usize>], uv: [f32; 4], w: u32, h: u32) -> anyhow::Result<Vec<image::RgbaImage>> {
        let (_keep, tex) = self.texture_for(frame)?;
        let flat = CameraStyle { sharpen: 0.0, look_strength: 1.0, ..cam.clone() };
        let uv = if cam.mirror { [uv[2], uv[1], uv[0], uv[3]] } else { uv };
        let small = self.with_mips(&tex)?;
        let mut out = Vec::new();
        for look in looks {
            let target = create_pixel_buffer(w, h)?;
            let (_tk, tt) = self.texture_for(&target)?;
            let cb = self.queue.commandBuffer().context("command buffer")?;
            let rpd = MTLRenderPassDescriptor::new();
            let ca = unsafe { rpd.colorAttachments().objectAtIndexedSubscript(0) };
            ca.setTexture(Some(&tt));
            ca.setLoadAction(MTLLoadAction::Clear);
            ca.setStoreAction(MTLStoreAction::Store);
            let enc = cb.renderCommandEncoderWithDescriptor(&rpd).context("render encoder")?;
            let (wf, hf) = (w as f32, h as f32);
            let q = Quad { rect: [0.0, 0.0, wf, hf], uv, params: [0.0, 2.0, 0.0, 1.0], viewport: [wf, hf], ..Default::default() };
            self.draw_camera(&enc, &q, &Grade::new(&flat, *look, false), &small, None);
            enc.endEncoding();
            cb.commit();
            cb.waitUntilCompleted();
            out.push(pixel_buffer_to_rgba(&target)?);
        }
        Ok(out)
    }

    /// Copy a texture into one with mipmaps.
    fn with_mips(&mut self, tex: &Texture) -> anyhow::Result<Texture> {
        let mut slot = None;
        let mip = Self::ensure_mip(&mut slot, &self.device, tex.width(), tex.height())?;
        let cb = self.queue.commandBuffer().context("command buffer")?;
        let blit = cb.blitCommandEncoder().context("blit encoder")?;
        unsafe {
            blit.copyFromTexture_sourceSlice_sourceLevel_sourceOrigin_sourceSize_toTexture_destinationSlice_destinationLevel_destinationOrigin(
                tex,
                0,
                0,
                MTLOrigin { x: 0, y: 0, z: 0 },
                MTLSize { width: tex.width(), height: tex.height(), depth: 1 },
                &mip,
                0,
                0,
                MTLOrigin { x: 0, y: 0, z: 0 },
            );
        }
        blit.generateMipmapsForTexture(&mip);
        blit.endEncoding();
        cb.commit();
        cb.waitUntilCompleted();
        Ok(mip)
    }

    fn render_to_texture(&mut self, inp: &FrameInputs, target_tex: &Texture) -> anyhow::Result<()> {
        let (_s_keep, screen_tex) = self.texture_for(inp.screen)?;
        let cam = match inp.camera {
            Some(pb) => Some(self.texture_for(pb)?),
            None => None,
        };

        let l = &inp.layout;
        let w = l.width as f32;
        let h = l.height as f32;
        let viewport = [w, h];
        let style = inp.style;

        // ---- view transform (zoom camera)
        let show = if cam.is_some() { inp.camera_visibility.clamp(0.0, 1.0) } else { 0.0 };
        let split = l.split_camera;
        // A split camera that hides gives its place to the screen.
        let (sx, sy, sw, sh) = if split.is_some() { lerp_rect(l.screen_alone, l.screen, show) } else { l.screen };
        let clamp_axis = |f: f32, s0: f32, slen: f32, v: f32| -> f32 {
            let e = (v - slen).max(0.0) / 2.0;
            let lo = s0 + v / 2.0 - e;
            let hi = s0 + slen - v / 2.0 + e;
            if lo > hi { s0 + slen / 2.0 } else { f.clamp(lo, hi) }
        };
        // Center of the visible part (output px at zoom 1) and zoom.
        let view = |f: &CameraFrame| -> (f32, f32, f32) {
            let z = f.zoom.max(1.0) as f32;
            let x = clamp_axis(sx + f.cx as f32 * sw, sx, sw, w / z);
            let y = clamp_axis(sy + f.cy as f32 * sh, sy, sh, h / z);
            (x, y, z)
        };
        let (ccx, ccy, z) = view(&inp.camera_frame);
        let map = |x: f32, y: f32| -> (f32, f32) { ((x - ccx) * z + w / 2.0, (y - ccy) * z + h / 2.0) };
        let map_rect = |x: f32, y: f32, rw: f32, rh: f32| -> [f32; 4] {
            let (ox, oy) = map(x, y);
            [ox, oy, rw * z, rh * z]
        };
        // The split layout zooms inside the screen's own frame, everything else zooms the whole picture.
        let inner_uv = |f: &CameraFrame| -> [f32; 4] {
            let half = 0.5 / f.zoom.max(1.0) as f32;
            let (x, y) = ((f.cx as f32).clamp(half, 1.0 - half), (f.cy as f32).clamp(half, 1.0 - half));
            [x - half, y - half, x + half, y + half]
        };
        let (srect, suv, suv_before) = if split.is_some() {
            ([sx, sy, sw, sh], inner_uv(&inp.camera_frame), inner_uv(&inp.before))
        } else {
            let r = map_rect(sx, sy, sw, sh);
            let (bx, by, bz) = view(&inp.before);
            let back = |px: f32, py: f32| [((px - w / 2.0) / bz + bx - sx) / sw, ((py - h / 2.0) / bz + by - sy) / sh];
            let (a, b) = (back(r[0], r[1]), back(r[0] + r[2], r[1] + r[3]));
            (r, [0.0, 0.0, 1.0, 1.0], [a[0], a[1], b[0], b[1]])
        };
        // Recording position (0..1) to output px.
        let on_screen = |x: f32, y: f32, uv: &[f32; 4]| -> (f32, f32) {
            (srect[0] + (x - uv[0]) / (uv[2] - uv[0]) * srect[2], srect[1] + (y - uv[1]) / (uv[3] - uv[1]) * srect[3])
        };

        // ---- prepare mipmapped screen copy
        let sw_px = screen_tex.width();
        let sh_px = screen_tex.height();
        let mip = Self::ensure_mip(&mut self.mip_tex, &self.device, sw_px, sh_px)?;
        let cam_mip = match &cam {
            Some((_, t)) => Some(Self::ensure_mip(&mut self.mip_cam, &self.device, t.width(), t.height())?),
            None => None,
        };

        let cb = self.queue.commandBuffer().context("command buffer")?;
        {
            let blit = cb.blitCommandEncoder().context("blit encoder")?;
            unsafe {
                blit.copyFromTexture_sourceSlice_sourceLevel_sourceOrigin_sourceSize_toTexture_destinationSlice_destinationLevel_destinationOrigin(
                    &screen_tex,
                    0,
                    0,
                    MTLOrigin { x: 0, y: 0, z: 0 },
                    MTLSize { width: sw_px, height: sh_px, depth: 1 },
                    &mip,
                    0,
                    0,
                    MTLOrigin { x: 0, y: 0, z: 0 },
                );
            }
            blit.generateMipmapsForTexture(&mip);
            if let (Some((_, ct)), Some(cm)) = (&cam, &cam_mip) {
                unsafe {
                    blit.copyFromTexture_sourceSlice_sourceLevel_sourceOrigin_sourceSize_toTexture_destinationSlice_destinationLevel_destinationOrigin(
                        ct,
                        0,
                        0,
                        MTLOrigin { x: 0, y: 0, z: 0 },
                        MTLSize { width: ct.width(), height: ct.height(), depth: 1 },
                        cm,
                        0,
                        0,
                        MTLOrigin { x: 0, y: 0, z: 0 },
                    );
                }
                blit.generateMipmapsForTexture(cm);
            }
            blit.endEncoding();
        }

        let rpd = MTLRenderPassDescriptor::new();
        let ca = unsafe { rpd.colorAttachments().objectAtIndexedSubscript(0) };
        ca.setTexture(Some(target_tex));
        ca.setLoadAction(MTLLoadAction::Clear);
        ca.setStoreAction(MTLStoreAction::Store);
        ca.setClearColor(MTLClearColor { red: 0.0, green: 0.0, blue: 0.0, alpha: 1.0 });
        let enc = cb.renderCommandEncoderWithDescriptor(&rpd).context("render encoder")?;

        let sampler = self.sampler.clone();
        let draw = |enc: &ProtocolObject<dyn MTLRenderCommandEncoder>, pipe: &Pipeline, q: &Quad, tex: Option<&Texture>, bg: Option<&Bg>| unsafe {
            enc.setRenderPipelineState(pipe);
            let qp = NonNull::new(q as *const Quad as *mut c_void).unwrap();
            enc.setVertexBytes_length_atIndex(qp, std::mem::size_of::<Quad>(), 0);
            enc.setFragmentBytes_length_atIndex(qp, std::mem::size_of::<Quad>(), 0);
            if let Some(bg) = bg {
                let bp = NonNull::new(bg as *const Bg as *mut c_void).unwrap();
                enc.setFragmentBytes_length_atIndex(bp, std::mem::size_of::<Bg>(), 1);
            }
            if let Some(t) = tex {
                enc.setFragmentTexture_atIndex(Some(t), 0);
            }
            enc.setFragmentSamplerState_atIndex(Some(&sampler), 0);
            enc.drawPrimitives_vertexStart_vertexCount(MTLPrimitiveType::TriangleStrip, 0, 4);
        };

        // ---- background (scaled with the view so zooming feels physical)
        let bg_rect = if split.is_some() { [0.0, 0.0, w, h] } else { map_rect(0.0, 0.0, w, h) };
        let mut bg = Bg::default();
        let mut bg_tex: Option<Texture> = None;
        let mut bg_uv = [0.0, 0.0, 1.0, 1.0];
        match &style.background {
            Background::Wallpaper { index } => {
                let wp = WALLPAPERS[*index % WALLPAPERS.len()];
                bg.c0 = hex4(wp.corners[0]);
                bg.c1 = hex4(wp.corners[1]);
                bg.c2 = hex4(wp.corners[2]);
                bg.c3 = hex4(wp.corners[3]);
                bg.accent = hex4(wp.accent);
                bg.p = [0.0, 0.0, wp.wave, *index as f32];
            }
            Background::Gradient { from, to, angle_deg } => {
                bg.c0 = from.0;
                bg.c1 = to.0;
                bg.p = [1.0, angle_deg.to_radians(), 0.0, 0.0];
            }
            Background::Color { color } => {
                bg.c0 = color.0;
                bg.p = [2.0, 0.0, 0.0, 0.0];
            }
            Background::Image { path } => match self.background_texture(path, style.background_blur) {
                Some((t, iw, ih)) => {
                    bg.p = [3.0, 0.0, 0.0, 0.0];
                    // cover fit
                    let ia = iw as f32 / ih as f32;
                    let oa = w / h;
                    if ia > oa {
                        let f = oa / ia;
                        bg_uv = [(1.0 - f) / 2.0, 0.0, (1.0 + f) / 2.0, 1.0];
                    } else {
                        let f = ia / oa;
                        bg_uv = [0.0, (1.0 - f) / 2.0, 1.0, (1.0 + f) / 2.0];
                    }
                    bg_tex = Some(t);
                }
                None => {
                    bg.c0 = hex4(0x1f2430);
                    bg.p = [2.0, 0.0, 0.0, 0.0];
                }
            },
        }
        let q = Quad { rect: bg_rect, uv: bg_uv, params: [0.0, 0.0, 0.0, 1.0], viewport, ..Default::default() };
        draw(&enc, &self.pipelines.background, &q, Some(bg_tex.as_ref().unwrap_or(&self.dummy)), Some(&bg));

        // ---- shadow
        // Scale of things attached to the frame around the screen.
        let fz = if split.is_some() { 1.0 } else { z };
        let radius = l.radius * fz;
        if style.shadow > 0.01 {
            let blur = (18.0 + 50.0 * style.shadow) * l.scale * fz;
            let off_y = 10.0 * style.shadow * l.scale * fz;
            let pad = blur * 2.0;
            let q = Quad {
                rect: [srect[0] - pad, srect[1] - pad + off_y, srect[2] + 2.0 * pad, srect[3] + 2.0 * pad],
                color: [0.0, 0.0, 0.0, 0.25 + 0.5 * style.shadow],
                params: [radius, blur, SQUIRCLE_EXPONENT, 1.0],
                extra: [0.0, 0.0, srect[2], srect[3]],
                viewport,
                ..Default::default()
            };
            draw(&enc, &self.pipelines.shadow, &q, None, None);
        }

        // ---- screen
        let q = Quad {
            rect: srect,
            params: [radius, 0.75, SQUIRCLE_EXPONENT, 1.0],
            uv: suv,
            extra: [style.inset, (1.5 * l.scale * fz).max(1.0), l.content_corner * sw * z, 0.0],
            extra2: suv_before,
            viewport,
            ..Default::default()
        };
        draw(&enc, &self.pipelines.screen, &q, Some(&mip), None);

        // ---- cursor
        if let Some(c) = inp.cursor.filter(|_| style.cursor.visible) {
            if split.is_some() {
                // Zoomed content must not spill over the camera.
                let x0 = srect[0].clamp(0.0, w - 1.0) as usize;
                let y0 = srect[1].clamp(0.0, h - 1.0) as usize;
                let x1 = (srect[0] + srect[2]).ceil().min(w) as usize;
                let y1 = (srect[1] + srect[3]).ceil().min(h) as usize;
                enc.setScissorRect(MTLScissorRect { x: x0, y: y0, width: (x1 - x0).max(1), height: (y1 - y0).max(1) });
            }
            let (ox, oy) = on_screen(c.x as f32, c.y as f32, &suv);
            // click ripple
            if let Some((rx, ry, p)) = c.ripple {
                let (rox, roy) = on_screen(rx as f32, ry as f32, &suv);
                let ease = 1.0 - (1.0 - p).powi(3);
                // Radius of the quad; the shader keeps a small rim for the soft edge.
                let r = (14.0 + 34.0 * ease) * l.scale * z * style.cursor.size.max(0.5) * 0.8;
                let k = style.cursor.click_color.0;
                // Stay strong at first, then fade.
                let fade = 1.0 - ((p - 0.35) / 0.65).clamp(0.0, 1.0).powi(2);
                let q = Quad {
                    rect: [rox - r, roy - r, 2.0 * r, 2.0 * r],
                    color: [k[0], k[1], k[2], k[3] * fade],
                    params: [0.0, ((5.0 - 2.5 * ease) * l.scale * z).max(1.5), 0.45 * (1.0 - ease) + 0.12, c.opacity],
                    viewport,
                    ..Default::default()
                };
                draw(&enc, &self.pipelines.ring, &q, None, None);
            }
            // The cursor scales with the content, sized relative to the recording's pixel density.
            let content_scale = sw / sw_px as f32 * 2.0; // logical px per recorded point (assumes 2x capture)
            let s = style.cursor.size * c.press_scale * content_scale * z;
            let cw = self.cursor_size.0 * s;
            let ch = self.cursor_size.1 * s;
            // How far the pointer moved across the picture during the exposure.
            let (mx, my) = match inp.cursor_before {
                Some((bx, by)) => {
                    let (px, py) = on_screen(bx as f32, by as f32, &suv_before);
                    (ox - px, oy - py)
                }
                None => (0.0, 0.0),
            };
            let trail = if mx.hypot(my) > 3.0 { [mx, my] } else { [0.0, 0.0] };
            let (gx, gy) = (trail[0].abs() / 2.0, trail[1].abs() / 2.0);
            let q = Quad {
                rect: [ox - self.cursor_hotspot.0 * s - gx, oy - self.cursor_hotspot.1 * s - gy, cw + 2.0 * gx, ch + 2.0 * gy],
                uv: [-gx / cw, -gy / ch, 1.0 + gx / cw, 1.0 + gy / ch],
                params: [0.0, 0.0, 0.0, c.opacity],
                extra: [trail[0] / cw, trail[1] / ch, 0.0, 0.0],
                viewport,
                ..Default::default()
            };
            draw(&enc, &self.pipelines.sprite, &q, Some(&self.cursor_tex), None);
            if split.is_some() {
                enc.setScissorRect(MTLScissorRect { x: 0, y: 0, width: l.width as usize, height: l.height as usize });
            }
        }

        // ---- camera (not affected by zoom)
        if let (Some((_, ct)), Some(cm)) = (&cam, &cam_mip) {
            let cs = &style.camera;
            let (cwf, chf) = (ct.width() as f32, ct.height() as f32);
            let cutout = cs.layout == CameraLayout::Cutout;
            let ((bx, by, bw, bh), corner) = match split {
                Some(mut r) => {
                    // Slide out while hiding.
                    let away = (1.0 - show) * 0.15;
                    if r.2 < w * 0.99 && r.3 > r.2 * 0.2 && l.screen.0 != r.0 {
                        r.0 += r.2 * if cs.flip { -away } else { away };
                    }
                    let c = if cs.padded { camera_corner(cs.roundness.min(0.55), r.2.min(r.3)) } else { (0.0, 2.0) };
                    (r, c)
                }
                None => {
                    let shape = (cs.crop[2] - cs.crop[0]) * cwf / ((cs.crop[3] - cs.crop[1]) * chf).max(1.0);
                    let r = floating_camera(cs, w, h, shape, inp.camera_frame.zoom as f32).rect;
                    (r, if cutout { (0.0, 2.0) } else { camera_corner(cs.roundness, r.2.min(r.3)) })
                }
            };
            if show > 0.001 {
                let mut uv = camera_uv(cs.crop, cwf, chf, bw / bh, inp.face);
                if cs.mirror {
                    uv.swap(0, 2);
                }
                if cs.shadow > 0.01 && !cutout && (split.is_none() || cs.padded) {
                    let blur = 30.0 * l.scale;
                    let pad = blur * 2.0;
                    let q = Quad {
                        rect: [bx - pad, by - pad + 6.0 * l.scale, bw + 2.0 * pad, bh + 2.0 * pad],
                        color: [0.0, 0.0, 0.0, 0.5 * cs.shadow],
                        params: [corner.0, blur, corner.1, show],
                        extra: [0.0, 0.0, bw, bh],
                        viewport,
                        ..Default::default()
                    };
                    draw(&enc, &self.pipelines.shadow, &q, None, None);
                }
                let person = if cutout { inp.person.map(|m| self.mask_texture(m)).transpose()? } else { None };
                let q = Quad { rect: [bx, by, bw, bh], uv, params: [corner.0, corner.1, 0.0, show], viewport, ..Default::default() };
                self.draw_camera(&enc, &q, &Grade::new(cs, cs.look, person.is_some()), cm, person.as_ref());
            }
        }

        enc.endEncoding();
        cb.commit();
        cb.waitUntilCompleted();
        if let Some(err) = cb.error() {
            bail!("GPU error: {}", err.localizedDescription());
        }
        Ok(())
    }
}

fn upload_rgba(device: &Device, w: u32, h: u32, rgba: &[u8], mipmapped: bool) -> anyhow::Result<Texture> {
    // Metal wants BGRA for our pipeline; swizzle on upload.
    let mut bgra = rgba.to_vec();
    for px in bgra.chunks_exact_mut(4) {
        px.swap(0, 2);
    }
    let desc = unsafe {
        MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(
            MTLPixelFormat::BGRA8Unorm,
            w as usize,
            h as usize,
            mipmapped,
        )
    };
    desc.setUsage(MTLTextureUsage::ShaderRead);
    desc.setStorageMode(MTLStorageMode::Shared);
    let tex = device.newTextureWithDescriptor(&desc).context("texture")?;
    unsafe {
        tex.replaceRegion_mipmapLevel_withBytes_bytesPerRow(
            MTLRegion { origin: MTLOrigin { x: 0, y: 0, z: 0 }, size: MTLSize { width: w as usize, height: h as usize, depth: 1 } },
            0,
            NonNull::new(bgra.as_ptr() as *mut c_void).unwrap(),
            (w * 4) as usize,
        );
    }
    Ok(tex)
}

/// Create an IOSurface-backed BGRA pixel buffer (for previews and offscreen rendering).
pub fn create_pixel_buffer(width: u32, height: u32) -> anyhow::Result<CFRetained<CVPixelBuffer>> {
    use objc2_core_video::{CVPixelBufferCreate, kCVPixelFormatType_32BGRA};
    let attrs = crate::media::writer::pixel_buffer_attributes(width, height);
    unsafe {
        let mut out: *mut CVPixelBuffer = std::ptr::null_mut();
        let cfattrs = &*(Retained::as_ptr(&attrs) as *const objc2_core_foundation::CFDictionary);
        let r = CVPixelBufferCreate(
            None,
            width as usize,
            height as usize,
            kCVPixelFormatType_32BGRA,
            Some(cfattrs),
            NonNull::from(&mut out),
        );
        if r != 0 || out.is_null() {
            bail!("CVPixelBufferCreate failed: {r}");
        }
        Ok(CFRetained::from_raw(NonNull::new_unchecked(out)))
    }
}

/// Create an IOSurface-backed 4:2:0 bi-planar full-range YCbCr pixel buffer (GPUI surface format).
pub fn create_yuv_pixel_buffer(width: u32, height: u32) -> anyhow::Result<CFRetained<CVPixelBuffer>> {
    use objc2_core_video::{CVPixelBufferCreate, kCVPixelFormatType_420YpCbCr8BiPlanarFullRange};
    let attrs = crate::media::writer::pixel_buffer_attributes_fmt(width, height, kCVPixelFormatType_420YpCbCr8BiPlanarFullRange);
    unsafe {
        let mut out: *mut CVPixelBuffer = std::ptr::null_mut();
        let cfattrs = &*(Retained::as_ptr(&attrs) as *const objc2_core_foundation::CFDictionary);
        let r = CVPixelBufferCreate(
            None,
            width as usize,
            height as usize,
            kCVPixelFormatType_420YpCbCr8BiPlanarFullRange,
            Some(cfattrs),
            NonNull::from(&mut out),
        );
        if r != 0 || out.is_null() {
            bail!("CVPixelBufferCreate (yuv) failed: {r}");
        }
        Ok(CFRetained::from_raw(NonNull::new_unchecked(out)))
    }
}

/// Copy a BGRA pixel buffer into an RGBA image (for PNG snapshots / tests).
pub fn pixel_buffer_to_rgba(pb: &CVPixelBuffer) -> anyhow::Result<image::RgbaImage> {
    use objc2_core_video::{
        CVPixelBufferGetBaseAddress, CVPixelBufferGetBytesPerRow, CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags,
        CVPixelBufferUnlockBaseAddress,
    };
    unsafe {
        let w = CVPixelBufferGetWidth(pb);
        let h = CVPixelBufferGetHeight(pb);
        CVPixelBufferLockBaseAddress(pb, CVPixelBufferLockFlags::ReadOnly);
        let base = CVPixelBufferGetBaseAddress(pb) as *const u8;
        let bpr = CVPixelBufferGetBytesPerRow(pb);
        let mut img = image::RgbaImage::new(w as u32, h as u32);
        for y in 0..h {
            let row = std::slice::from_raw_parts(base.add(y * bpr), w * 4);
            for x in 0..w {
                let p = &row[x * 4..x * 4 + 4];
                img.put_pixel(x as u32, y as u32, image::Rgba([p[2], p[1], p[0], 255]));
            }
        }
        CVPixelBufferUnlockBaseAddress(pb, CVPixelBufferLockFlags::ReadOnly);
        Ok(img)
    }
}

#[allow(dead_code)]
fn _unused(_: &Path) {}
