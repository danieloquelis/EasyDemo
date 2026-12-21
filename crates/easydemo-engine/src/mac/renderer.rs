//! Metal compositor.

use std::ffi::c_void;
use std::ptr::NonNull;

use anyhow::{Context as _, anyhow, bail};
use easydemo_core::layout::RectF;
use easydemo_core::style::{Background, CameraStyle};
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

use crate::render::{Bg, Draw, FrameInputs, Grade, Pipe, Quad, Sizes, Tex, background_picture, caption, cursor_art, plan};

/// A picture the graphics chip can read and draw into.
pub type Picture = CFRetained<CVPixelBuffer>;
/// Where the person is, 8 bits per pixel.
pub type Mask = Retained<CVPixelBuffer>;

type Device = Retained<ProtocolObject<dyn MTLDevice>>;
type Texture = Retained<ProtocolObject<dyn MTLTexture>>;
type Pipeline = Retained<ProtocolObject<dyn MTLRenderPipelineState>>;

const SHADER_SRC: &str = include_str!("shaders.metal");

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
    caption: Option<(caption::CaptionKey, Texture)>,
    /// Where the last frame's caption was drawn.
    pub caption_rect: Option<RectF>,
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
            caption: None,
            caption_rect: None,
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
            let img = background_picture(path, blur)?;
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
            desc.setStorageMode(upload_storage(&self.device));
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

        // ---- pictures made here
        let style = inp.style;
        let bg_image = match &style.background {
            Background::Image { path } => self.background_texture(path, style.background_blur),
            _ => None,
        };
        if let Some(cap) = &inp.caption {
            let key = caption::CaptionKey::new(cap, &style.captions, inp.layout.width as f32, inp.layout.scale);
            if self.caption.as_ref().is_none_or(|(k, _)| *k != key) {
                let art = caption::draw(&key)?;
                self.caption = Some((key, upload_rgba(&self.device, art.width, art.height, &art.rgba, false)?));
            }
        }
        let caption_tex = self.caption.as_ref().filter(|_| inp.caption.is_some()).map(|(_, t)| t.clone());
        let size = |t: &Texture| (t.width() as u32, t.height() as u32);
        let (steps, caption_rect) = plan(
            inp,
            &Sizes {
                screen: size(&screen_tex),
                camera: cam.as_ref().map(|(_, t)| size(t)),
                background: bg_image.as_ref().map(|b| (b.1, b.2)),
                caption: caption_tex.as_ref().map(size),
                cursor: self.cursor_size,
                hotspot: self.cursor_hotspot,
            },
        );
        self.caption_rect = caption_rect;
        let mask = match inp.person {
            Some(m) if steps.iter().any(|s| s.person) => Some(self.mask_texture(m)?),
            _ => None,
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

        for Draw { pipe, quad, tex, bg, grade, person, clip } in &steps {
            let [x, y, width, height] = clip.unwrap_or([0, 0, inp.layout.width as usize, inp.layout.height as usize]);
            enc.setScissorRect(MTLScissorRect { x, y, width, height });
            let tex = match tex {
                Tex::None => None,
                Tex::Blank => Some(&self.dummy),
                Tex::Background => bg_image.as_ref().map(|b| &b.0),
                Tex::Screen => Some(&mip),
                Tex::Cursor => Some(&self.cursor_tex),
                Tex::Camera => cam_mip.as_ref(),
                Tex::Caption => caption_tex.as_ref(),
            };
            let pipe = match pipe {
                Pipe::Background => &self.pipelines.background,
                Pipe::Shadow => &self.pipelines.shadow,
                Pipe::Screen => &self.pipelines.screen,
                Pipe::Sprite => &self.pipelines.sprite,
                Pipe::Ring => &self.pipelines.ring,
                Pipe::Camera => {
                    if let (Some(grade), Some(camera)) = (grade, tex) {
                        self.draw_camera(&enc, quad, grade, camera, mask.as_ref().filter(|_| *person));
                    }
                    continue;
                }
            };
            draw(&enc, pipe, quad, tex, bg.as_ref());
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

/// Storage for textures filled from the CPU. Graphics chips with their own memory can't share textures.
fn upload_storage(device: &Device) -> MTLStorageMode {
    if device.hasUnifiedMemory() { MTLStorageMode::Shared } else { MTLStorageMode::Managed }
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
    desc.setStorageMode(upload_storage(device));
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
    let attrs = super::writer::pixel_buffer_attributes(width, height);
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
    let attrs = super::writer::pixel_buffer_attributes_fmt(width, height, kCVPixelFormatType_420YpCbCr8BiPlanarFullRange);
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


pub fn picture_size(p: &Picture) -> (u32, u32) {
    (CVPixelBufferGetWidth(p) as u32, CVPixelBufferGetHeight(p) as u32)
}

/// A new picture filled by `draw`, which gets the BGRA bytes and the length of a row.
pub fn paint(width: u32, height: u32, draw: impl FnOnce(&mut [u8], usize)) -> anyhow::Result<Picture> {
    use objc2_core_video::{
        CVPixelBufferGetBaseAddress, CVPixelBufferGetBytesPerRow, CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags,
        CVPixelBufferUnlockBaseAddress,
    };
    let pb = create_pixel_buffer(width, height)?;
    unsafe {
        CVPixelBufferLockBaseAddress(&pb, CVPixelBufferLockFlags(0));
        let base = CVPixelBufferGetBaseAddress(&pb) as *mut u8;
        let stride = CVPixelBufferGetBytesPerRow(&pb);
        if base.is_null() {
            bail!("no base address");
        }
        draw(std::slice::from_raw_parts_mut(base, stride * height as usize), stride);
        CVPixelBufferUnlockBaseAddress(&pb, CVPixelBufferLockFlags(0));
    }
    Ok(pb)
}
