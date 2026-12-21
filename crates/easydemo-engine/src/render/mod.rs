//! Metal compositor: background, shadowed rounded screen, zoom camera, cursor, camera bubble.

mod cursor_art;

use std::ffi::c_void;
use std::path::Path;
use std::ptr::NonNull;

use anyhow::{Context as _, anyhow, bail};
use easydemo_core::camera::CameraFrame;
use easydemo_core::cursor::CursorFrame;
use easydemo_core::layout::OutputLayout;
use easydemo_core::style::{Background, CameraShape, Corner, EditStyle, WALLPAPERS};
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
    MTLRegion, MTLRenderCommandEncoder, MTLRenderPassDescriptor, MTLRenderPipelineDescriptor, MTLRenderPipelineState,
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
    pub style: &'a EditStyle,
    pub layout: OutputLayout,
    pub camera_frame: CameraFrame,
    pub cursor: Option<CursorFrame>,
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
        let (sx, sy, sw, sh) = l.screen;
        let z = inp.camera_frame.zoom.max(1.0) as f32;
        let fx = sx + inp.camera_frame.cx as f32 * sw;
        let fy = sy + inp.camera_frame.cy as f32 * sh;
        let vw = w / z;
        let vh = h / z;
        let clamp_axis = |f: f32, s0: f32, slen: f32, v: f32| -> f32 {
            let e = (v - slen).max(0.0) / 2.0;
            let lo = s0 + v / 2.0 - e;
            let hi = s0 + slen - v / 2.0 + e;
            if lo > hi { s0 + slen / 2.0 } else { f.clamp(lo, hi) }
        };
        let ccx = clamp_axis(fx, sx, sw, vw);
        let ccy = clamp_axis(fy, sy, sh, vh);
        let map = |x: f32, y: f32| -> (f32, f32) { ((x - ccx) * z + w / 2.0, (y - ccy) * z + h / 2.0) };
        let map_rect = |x: f32, y: f32, rw: f32, rh: f32| -> [f32; 4] {
            let (ox, oy) = map(x, y);
            [ox, oy, rw * z, rh * z]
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
        let bg_rect = map_rect(0.0, 0.0, w, h);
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
        let srect = map_rect(sx, sy, sw, sh);
        let radius = l.radius * z;
        if style.shadow > 0.01 {
            let blur = (18.0 + 50.0 * style.shadow) * l.scale * z;
            let off_y = 10.0 * style.shadow * l.scale * z;
            let pad = blur * 2.0;
            let q = Quad {
                rect: [srect[0] - pad, srect[1] - pad + off_y, srect[2] + 2.0 * pad, srect[3] + 2.0 * pad],
                color: [0.0, 0.0, 0.0, 0.25 + 0.5 * style.shadow],
                params: [radius, blur, 0.0, 1.0],
                extra: [0.0, 0.0, srect[2], srect[3]],
                viewport,
                ..Default::default()
            };
            draw(&enc, &self.pipelines.shadow, &q, None, None);
        }

        // ---- screen
        let q = Quad {
            rect: srect,
            params: [radius, 0.75, 0.0, 1.0],
            uv: [0.0, 0.0, 1.0, 1.0],
            extra: [style.inset, (1.5 * l.scale * z).max(1.0), 0.0, 0.0],
            viewport,
            ..Default::default()
        };
        draw(&enc, &self.pipelines.screen, &q, Some(&mip), None);

        // ---- cursor
        if let Some(c) = inp.cursor.filter(|_| style.cursor.visible) {
            let px = sx + c.x as f32 * sw;
            let py = sy + c.y as f32 * sh;
            let (ox, oy) = map(px, py);
            // click ripple
            if let Some((rx, ry, p)) = c.ripple {
                let (rox, roy) = map(sx + rx as f32 * sw, sy + ry as f32 * sh);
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
            let q = Quad {
                rect: [ox - self.cursor_hotspot.0 * s, oy - self.cursor_hotspot.1 * s, cw, ch],
                uv: [0.0, 0.0, 1.0, 1.0],
                params: [0.0, 0.0, 0.0, c.opacity],
                viewport,
                ..Default::default()
            };
            draw(&enc, &self.pipelines.sprite, &q, Some(&self.cursor_tex), None);
        }

        // ---- camera bubble (not affected by zoom)
        if let (Some((_, ct)), Some(cm)) = (&cam, &cam_mip) {
            if style.camera.visible {
                let short = w.min(h);
                let size = style.camera.size.clamp(0.05, 0.6) * short;
                let margin = 0.035 * short;
                let (bx, by) = match style.camera.corner {
                    Corner::TopLeft => (margin, margin),
                    Corner::TopRight => (w - margin - size, margin),
                    Corner::BottomLeft => (margin, h - margin - size),
                    Corner::BottomRight => (w - margin - size, h - margin - size),
                };
                // center-crop camera to square
                let cwf = ct.width() as f32;
                let chf = ct.height() as f32;
                let mut uv = if cwf > chf {
                    let f = chf / cwf;
                    [(1.0 - f) / 2.0, 0.0, (1.0 + f) / 2.0, 1.0]
                } else {
                    let f = cwf / chf;
                    [0.0, (1.0 - f) / 2.0, 1.0, (1.0 + f) / 2.0]
                };
                if style.camera.mirror {
                    uv.swap(0, 2);
                }
                let radius = match style.camera.shape {
                    CameraShape::Circle => size / 2.0,
                    CameraShape::RoundedRect => size * 0.18,
                    CameraShape::Square => 0.0,
                };
                if style.camera.shadow > 0.01 {
                    let blur = 30.0 * l.scale;
                    let pad = blur * 2.0;
                    let q = Quad {
                        rect: [bx - pad, by - pad + 6.0 * l.scale, size + 2.0 * pad, size + 2.0 * pad],
                        color: [0.0, 0.0, 0.0, 0.5 * style.camera.shadow],
                        params: [radius, blur, 0.0, 1.0],
                        extra: [0.0, 0.0, size, size],
                        viewport,
                        ..Default::default()
                    };
                    draw(&enc, &self.pipelines.shadow, &q, None, None);
                }
                let q = Quad { rect: [bx, by, size, size], uv, params: [radius, 0.0, 0.0, 1.0], viewport, ..Default::default() };
                draw(&enc, &self.pipelines.camera, &q, Some(cm), None);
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
