//! Direct3D 11 compositor.

use std::ffi::c_void;
use std::sync::OnceLock;

use anyhow::{Context as _, anyhow, bail};
use easydemo_core::layout::RectF;
use easydemo_core::style::{Background, CameraStyle};
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D::Fxc::{D3DCOMPILE_OPTIMIZATION_LEVEL3, D3DCompile};
use windows::Win32::Graphics::Direct3D::{
    D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP, D3D_SRV_DIMENSION_TEXTURE2D, ID3DBlob,
};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_NV12, DXGI_FORMAT_R8_UNORM, DXGI_FORMAT_R8G8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::core::PCSTR;

use super::gpu::{Gpu, gpu};
use crate::render::{Bg, Draw, FrameInputs, Grade, Pipe, Quad, Sizes, Tex, background_picture, caption, cursor_art, plan};

const SHADERS: &str = include_str!("shaders.hlsl");

/// A picture the graphics chip can read and draw into. Copies share the same pixels.
#[derive(Clone)]
pub struct Picture {
    pub(crate) tex: ID3D11Texture2D,
    pub(crate) width: u32,
    pub(crate) height: u32,
}

/// Where the person is, 8 bits per pixel.
pub type Mask = Picture;

// Textures are free-threaded; using them on the context takes the lock.
unsafe impl Send for Picture {}
unsafe impl Sync for Picture {}

type View = ID3D11ShaderResourceView;

struct Shaders {
    quad: ID3D11VertexShader,
    background: ID3D11PixelShader,
    shadow: ID3D11PixelShader,
    screen: ID3D11PixelShader,
    sprite: ID3D11PixelShader,
    ring: ID3D11PixelShader,
    camera: ID3D11PixelShader,
    from_yuv: ID3D11PixelShader,
    to_y: ID3D11PixelShader,
    to_c: ID3D11PixelShader,
    sampler: ID3D11SamplerState,
    blend: ID3D11BlendState,
    replace: ID3D11BlendState,
    raster: ID3D11RasterizerState,
    /// Constants of the quad, the background and the look.
    buffers: [ID3D11Buffer; 3],
}

unsafe impl Send for Shaders {}
unsafe impl Sync for Shaders {}

/// Compiled once for the whole app.
fn shaders() -> anyhow::Result<&'static Shaders> {
    static ALL: OnceLock<Result<Shaders, String>> = OnceLock::new();
    ALL.get_or_init(|| Shaders::new(gpu().map_err(|e| format!("{e:#}"))?).map_err(|e| format!("{e:#}")))
        .as_ref()
        .map_err(|e| anyhow!(e.clone()))
}

fn compile(entry: &str, target: &str) -> anyhow::Result<Vec<u8>> {
    let (entry_z, target_z) = (format!("{entry}\0"), format!("{target}\0"));
    let (mut code, mut errors): (Option<ID3DBlob>, Option<ID3DBlob>) = (None, None);
    let bytes = |b: &ID3DBlob| unsafe { std::slice::from_raw_parts(b.GetBufferPointer() as *const u8, b.GetBufferSize()).to_vec() };
    let r = unsafe {
        D3DCompile(
            SHADERS.as_ptr() as *const c_void,
            SHADERS.len(),
            None,
            None,
            None,
            PCSTR(entry_z.as_ptr()),
            PCSTR(target_z.as_ptr()),
            D3DCOMPILE_OPTIMIZATION_LEVEL3,
            0,
            &mut code,
            Some(&mut errors),
        )
    };
    if let Err(e) = r {
        let text = errors.map(|b| String::from_utf8_lossy(&bytes(&b)).into_owned()).unwrap_or_default();
        bail!("shader {entry}: {e} {text}");
    }
    Ok(bytes(&code.context("no shader code")?))
}

impl Shaders {
    fn new(g: &Gpu) -> anyhow::Result<Self> {
        let d = &g.device;
        // Compiling is slow, so all at the same time.
        const PIXEL: [&str; 9] =
            ["background_fs", "shadow_fs", "screen_fs", "sprite_fs", "ring_fs", "camera_fs", "from_yuv_fs", "to_y_fs", "to_c_fs"];
        let (vertex, pixel) = std::thread::scope(|sc| {
            let jobs: Vec<_> = PIXEL.iter().map(|n| sc.spawn(move || compile(n, "ps_5_0"))).collect();
            let vertex = compile("quad_vs", "vs_5_0");
            (vertex, jobs.into_iter().map(|j| j.join().unwrap_or_else(|_| bail!("shader compiler"))).collect::<Vec<_>>())
        });
        let mut pixel = pixel.into_iter();
        let mut next = || -> anyhow::Result<ID3D11PixelShader> {
            let code = pixel.next().context("shader")??;
            let mut out = None;
            unsafe { d.CreatePixelShader(&code, None, Some(&mut out))? };
            out.context("pixel shader")
        };
        unsafe {
            let mut quad = None;
            d.CreateVertexShader(&vertex?, None, Some(&mut quad))?;
            let mut sampler = None;
            d.CreateSamplerState(
                &D3D11_SAMPLER_DESC {
                    Filter: D3D11_FILTER_ANISOTROPIC,
                    AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
                    AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
                    AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
                    MaxAnisotropy: 4,
                    ComparisonFunc: D3D11_COMPARISON_NEVER,
                    MaxLOD: f32::MAX,
                    ..Default::default()
                },
                Some(&mut sampler),
            )?;
            let blend = |on: bool| -> anyhow::Result<ID3D11BlendState> {
                let mut desc = D3D11_BLEND_DESC::default();
                desc.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
                    BlendEnable: on.into(),
                    SrcBlend: D3D11_BLEND_ONE,
                    DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
                    BlendOp: D3D11_BLEND_OP_ADD,
                    SrcBlendAlpha: D3D11_BLEND_ONE,
                    DestBlendAlpha: D3D11_BLEND_INV_SRC_ALPHA,
                    BlendOpAlpha: D3D11_BLEND_OP_ADD,
                    RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
                };
                let mut out = None;
                d.CreateBlendState(&desc, Some(&mut out))?;
                out.context("blend state")
            };
            let mut raster = None;
            d.CreateRasterizerState(
                &D3D11_RASTERIZER_DESC {
                    FillMode: D3D11_FILL_SOLID,
                    CullMode: D3D11_CULL_NONE,
                    DepthClipEnable: true.into(),
                    ScissorEnable: true.into(),
                    ..Default::default()
                },
                Some(&mut raster),
            )?;
            let buffer = |size: usize| -> anyhow::Result<ID3D11Buffer> {
                let desc = D3D11_BUFFER_DESC {
                    ByteWidth: size as u32,
                    Usage: D3D11_USAGE_DYNAMIC,
                    BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                    CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
                    ..Default::default()
                };
                let mut out = None;
                d.CreateBuffer(&desc, None, Some(&mut out))?;
                out.context("constant buffer")
            };
            Ok(Self {
                quad: quad.context("vertex shader")?,
                background: next()?,
                shadow: next()?,
                screen: next()?,
                sprite: next()?,
                ring: next()?,
                camera: next()?,
                from_yuv: next()?,
                to_y: next()?,
                to_c: next()?,
                sampler: sampler.context("sampler")?,
                blend: blend(true)?,
                replace: blend(false)?,
                raster: raster.context("rasterizer")?,
                buffers: [buffer(size_of::<Quad>())?, buffer(size_of::<Bg>())?, buffer(size_of::<Grade>())?],
            })
        }
    }

    /// Get ready to draw into `target`. The caller holds the lock.
    unsafe fn begin(&self, ctx: &ID3D11DeviceContext, target: &ID3D11RenderTargetView, w: u32, h: u32, blend: bool) {
        unsafe {
            ctx.ClearState();
            ctx.OMSetRenderTargets(Some(&[Some(target.clone())]), None);
            ctx.OMSetBlendState(if blend { &self.blend } else { &self.replace }, None, u32::MAX);
            ctx.RSSetState(&self.raster);
            let (width, height) = (w as f32, h as f32);
            ctx.RSSetViewports(Some(&[D3D11_VIEWPORT { Width: width, Height: height, MaxDepth: 1.0, ..Default::default() }]));
            ctx.RSSetScissorRects(Some(&[RECT { left: 0, top: 0, right: w as i32, bottom: h as i32 }]));
            ctx.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            ctx.VSSetShader(&self.quad, None);
            let all = self.buffers.each_ref().map(|b| Some(b.clone()));
            ctx.VSSetConstantBuffers(0, Some(&all));
            ctx.PSSetConstantBuffers(0, Some(&all));
            ctx.PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));
        }
    }

    unsafe fn set<T: Copy>(&self, ctx: &ID3D11DeviceContext, slot: usize, value: &T) -> anyhow::Result<()> {
        unsafe {
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            ctx.Map(&self.buffers[slot], 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut m))?;
            std::ptr::copy_nonoverlapping(value, m.pData as *mut T, 1);
            ctx.Unmap(&self.buffers[slot], 0);
        }
        Ok(())
    }

    unsafe fn quad(
        &self,
        ctx: &ID3D11DeviceContext,
        shader: &ID3D11PixelShader,
        q: &Quad,
        tex: [Option<View>; 2],
    ) -> anyhow::Result<()> {
        unsafe {
            self.set(ctx, 0, q)?;
            ctx.PSSetShader(shader, None);
            ctx.PSSetShaderResources(0, Some(&tex));
            ctx.Draw(4, 0);
        }
        Ok(())
    }
}

struct BgImage {
    key: (String, u32),
    tex: Picture,
}

pub struct Renderer {
    cursor_tex: Picture,
    cursor_size: (f32, f32),
    cursor_hotspot: (f32, f32),
    mip_tex: Option<Picture>,
    mip_cam: Option<Picture>,
    bg_image: Option<BgImage>,
    caption: Option<(caption::CaptionKey, Picture)>,
    /// Where the last frame's caption was drawn.
    pub caption_rect: Option<RectF>,
    dummy: Picture,
}

impl Renderer {
    pub fn new() -> anyhow::Result<Self> {
        shaders()?;
        let art = cursor_art::arrow(4.0)?;
        Ok(Self {
            cursor_tex: upload_rgba(art.width, art.height, &art.rgba, false)?,
            cursor_size: (art.logical_w, art.logical_h),
            cursor_hotspot: art.hotspot,
            mip_tex: None,
            mip_cam: None,
            bg_image: None,
            caption: None,
            caption_rect: None,
            dummy: upload_rgba(1, 1, &[0, 0, 0, 255], false)?,
        })
    }

    fn background_texture(&mut self, path: &str, blur: f32) -> Option<Picture> {
        let key = (path.to_string(), (blur * 100.0) as u32);
        if self.bg_image.as_ref().is_none_or(|b| b.key != key) {
            let img = background_picture(path, blur)?;
            let tex = upload_rgba(img.width(), img.height(), &img, true).ok()?;
            self.bg_image = Some(BgImage { key, tex });
        }
        self.bg_image.as_ref().map(|b| b.tex.clone())
    }

    /// Render a frame into `target` (of the output size).
    pub fn render(&mut self, inp: &FrameInputs, target: &Picture) -> anyhow::Result<()> {
        let (g, sh) = (gpu()?, shaders()?);
        let style = inp.style;
        let bg_image = match &style.background {
            Background::Image { path } => self.background_texture(path, style.background_blur),
            _ => None,
        };
        if let Some(cap) = &inp.caption {
            let key = caption::CaptionKey::new(cap, &style.captions, inp.layout.width as f32, inp.layout.scale);
            if self.caption.as_ref().is_none_or(|(k, _)| *k != key) {
                let art = caption::draw(&key)?;
                self.caption = Some((key, upload_rgba(art.width, art.height, &art.rgba, false)?));
            }
        }
        let caption_tex = self.caption.as_ref().filter(|_| inp.caption.is_some()).map(|(_, t)| t.clone());
        let (steps, caption_rect) = plan(
            inp,
            &Sizes {
                screen: picture_size(inp.screen),
                camera: inp.camera.map(picture_size),
                background: bg_image.as_ref().map(picture_size),
                caption: caption_tex.as_ref().map(picture_size),
                cursor: self.cursor_size,
                hotspot: self.cursor_hotspot,
            },
        );
        self.caption_rect = caption_rect;

        let screen = with_mips(&mut self.mip_tex, inp.screen)?;
        let camera = inp.camera.map(|c| with_mips(&mut self.mip_cam, c)).transpose()?;
        let mask = inp.person.map(|m| view(m, DXGI_FORMAT_R8_UNORM)).transpose()?;
        let bgra = |p: &Picture| view(p, DXGI_FORMAT_B8G8R8A8_UNORM);
        let (blank, cursor) = (bgra(&self.dummy)?, bgra(&self.cursor_tex)?);
        let background = bg_image.as_ref().map(bgra).transpose()?;
        let caption = caption_tex.as_ref().map(bgra).transpose()?;
        let out = target_view(&target.tex, DXGI_FORMAT_B8G8R8A8_UNORM, None)?;

        let _lock = g.lock();
        let ctx = &g.ctx;
        unsafe {
            sh.begin(ctx, &out, inp.layout.width, inp.layout.height, true);
            ctx.ClearRenderTargetView(&out, &[0.0, 0.0, 0.0, 1.0]);
            for Draw { pipe, quad, tex, bg, grade, person, clip } in &steps {
                let [x, y, w, h] = clip.unwrap_or([0, 0, inp.layout.width as usize, inp.layout.height as usize]).map(|v| v as i32);
                ctx.RSSetScissorRects(Some(&[RECT { left: x, top: y, right: x + w, bottom: y + h }]));
                let tex = match tex {
                    Tex::None => None,
                    Tex::Blank => Some(blank.clone()),
                    Tex::Background => background.clone(),
                    Tex::Screen => Some(screen.clone()),
                    Tex::Cursor => Some(cursor.clone()),
                    Tex::Camera => camera.clone(),
                    Tex::Caption => caption.clone(),
                };
                let shader = match pipe {
                    Pipe::Background => &sh.background,
                    Pipe::Shadow => &sh.shadow,
                    Pipe::Screen => &sh.screen,
                    Pipe::Sprite => &sh.sprite,
                    Pipe::Ring => &sh.ring,
                    Pipe::Camera => &sh.camera,
                };
                if let Some(bg) = bg {
                    sh.set(ctx, 1, bg)?;
                }
                if let Some(grade) = grade {
                    sh.set(ctx, 2, grade)?;
                }
                let mask = if *person { mask.clone() } else { None };
                sh.quad(ctx, shader, quad, [tex, Some(mask.unwrap_or_else(|| blank.clone()))])?;
            }
            // Lets go of all pictures.
            ctx.ClearState();
            // Starts the work now, so a waiting encoder or window gets it soon.
            ctx.Flush();
        }
        Ok(())
    }

    /// Small pictures of a camera frame, one per look (`None` = unchanged).
    pub fn camera_thumbs(
        &mut self,
        frame: &Picture,
        cam: &CameraStyle,
        looks: &[Option<usize>],
        uv: [f32; 4],
        w: u32,
        h: u32,
    ) -> anyhow::Result<Vec<image::RgbaImage>> {
        let (g, sh) = (gpu()?, shaders()?);
        let flat = CameraStyle { sharpen: 0.0, look_strength: 1.0, ..cam.clone() };
        let uv = if cam.mirror { [uv[2], uv[1], uv[0], uv[3]] } else { uv };
        let small = with_mips(&mut None, frame)?;
        let blank = view(&self.dummy, DXGI_FORMAT_B8G8R8A8_UNORM)?;
        let mut out = Vec::new();
        for look in looks {
            let target = create_pixel_buffer(w, h)?;
            let rtv = target_view(&target.tex, DXGI_FORMAT_B8G8R8A8_UNORM, None)?;
            let (wf, hf) = (w as f32, h as f32);
            let q = Quad { rect: [0.0, 0.0, wf, hf], uv, params: [0.0, 2.0, 0.0, 1.0], viewport: [wf, hf], ..Default::default() };
            {
                let _lock = g.lock();
                unsafe {
                    sh.begin(&g.ctx, &rtv, w, h, true);
                    g.ctx.ClearRenderTargetView(&rtv, &[0.0, 0.0, 0.0, 1.0]);
                    sh.set(&g.ctx, 2, &Grade::new(&flat, *look, false))?;
                    sh.quad(&g.ctx, &sh.camera, &q, [Some(small.clone()), Some(blank.clone())])?;
                    g.ctx.ClearState();
                }
            }
            out.push(pixel_buffer_to_rgba(&target)?);
        }
        Ok(out)
    }
}

fn texture(w: u32, h: u32, format: DXGI_FORMAT, bind: D3D11_BIND_FLAG, mips: bool, data: Option<(&[u8], u32)>) -> anyhow::Result<Picture> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: w,
        Height: h,
        MipLevels: if mips { 0 } else { 1 },
        ArraySize: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: bind.0 as u32,
        MiscFlags: if mips { D3D11_RESOURCE_MISC_GENERATE_MIPS.0 as u32 } else { 0 },
        ..Default::default()
    };
    let first = data.map(|(d, stride)| D3D11_SUBRESOURCE_DATA { pSysMem: d.as_ptr().cast(), SysMemPitch: stride, SysMemSlicePitch: 0 });
    let mut tex = None;
    unsafe { gpu()?.device.CreateTexture2D(&desc, first.as_ref().map(|f| f as *const _), Some(&mut tex)) }
        .with_context(|| format!("texture {w}x{h}"))?;
    Ok(Picture { tex: tex.context("texture")?, width: w, height: h })
}

const DRAWN: D3D11_BIND_FLAG = D3D11_BIND_FLAG(D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0);

/// A view for reading `p` as `format`; a video picture has one format for each of its two planes.
fn view(p: &Picture, format: DXGI_FORMAT) -> anyhow::Result<View> {
    let mut desc = D3D11_SHADER_RESOURCE_VIEW_DESC { Format: format, ViewDimension: D3D_SRV_DIMENSION_TEXTURE2D, ..Default::default() };
    desc.Anonymous.Texture2D = D3D11_TEX2D_SRV { MostDetailedMip: 0, MipLevels: u32::MAX };
    let mut out = None;
    unsafe { gpu()?.device.CreateShaderResourceView(&p.tex, Some(&desc), Some(&mut out)) }.context("texture view")?;
    out.context("texture view")
}

/// A view for drawing into a texture, or into one layer of a stack of them.
fn target_view(tex: &ID3D11Texture2D, format: DXGI_FORMAT, layer: Option<u32>) -> anyhow::Result<ID3D11RenderTargetView> {
    let mut desc = D3D11_RENDER_TARGET_VIEW_DESC { Format: format, ViewDimension: D3D11_RTV_DIMENSION_TEXTURE2D, ..Default::default() };
    if let Some(layer) = layer {
        desc.ViewDimension = D3D11_RTV_DIMENSION_TEXTURE2DARRAY;
        desc.Anonymous.Texture2DArray = D3D11_TEX2D_ARRAY_RTV { MipSlice: 0, FirstArraySlice: layer, ArraySize: 1 };
    }
    let mut out = None;
    unsafe { gpu()?.device.CreateRenderTargetView(tex, Some(&desc), Some(&mut out)) }.context("target view")?;
    out.context("target view")
}

/// Copy a picture into one with smaller versions of itself, kept in `slot`.
fn with_mips(slot: &mut Option<Picture>, p: &Picture) -> anyhow::Result<View> {
    if slot.as_ref().is_none_or(|t| picture_size(t) != picture_size(p)) {
        *slot = Some(texture(p.width, p.height, DXGI_FORMAT_B8G8R8A8_UNORM, DRAWN, true, None)?);
    }
    let mip = slot.as_ref().context("mip texture")?;
    let v = view(mip, DXGI_FORMAT_B8G8R8A8_UNORM)?;
    let g = gpu()?;
    let _lock = g.lock();
    unsafe {
        g.ctx.CopySubresourceRegion(&mip.tex, 0, 0, 0, 0, &p.tex, 0, None);
        g.ctx.GenerateMips(&v);
    }
    Ok(v)
}

fn upload_rgba(w: u32, h: u32, rgba: &[u8], mipmapped: bool) -> anyhow::Result<Picture> {
    let mut bgra = rgba.to_vec();
    for px in bgra.chunks_exact_mut(4) {
        px.swap(0, 2);
    }
    if !mipmapped {
        return texture(w, h, DXGI_FORMAT_B8G8R8A8_UNORM, D3D11_BIND_SHADER_RESOURCE, false, Some((&bgra, w * 4)));
    }
    let p = texture(w, h, DXGI_FORMAT_B8G8R8A8_UNORM, DRAWN, true, None)?;
    let v = view(&p, DXGI_FORMAT_B8G8R8A8_UNORM)?;
    let g = gpu()?;
    let _lock = g.lock();
    unsafe {
        g.ctx.UpdateSubresource(&p.tex, 0, None, bgra.as_ptr().cast(), w * 4, 0);
        g.ctx.GenerateMips(&v);
    }
    Ok(p)
}

/// An empty picture to draw into.
pub fn create_pixel_buffer(width: u32, height: u32) -> anyhow::Result<Picture> {
    texture(width, height, DXGI_FORMAT_B8G8R8A8_UNORM, DRAWN, false, None)
}

/// A mask from 8-bit values, a row of `width` after another.
pub(crate) fn mask_from(width: u32, height: u32, bytes: &[u8]) -> anyhow::Result<Mask> {
    texture(width, height, DXGI_FORMAT_R8_UNORM, D3D11_BIND_SHADER_RESOURCE, false, Some((bytes, width)))
}

pub fn picture_size(p: &Picture) -> (u32, u32) {
    (p.width, p.height)
}

/// A new picture filled by `draw`, which gets the BGRA bytes and the length of a row.
pub fn paint(width: u32, height: u32, draw: impl FnOnce(&mut [u8], usize)) -> anyhow::Result<Picture> {
    let stride = width as usize * 4;
    let mut bytes = vec![0u8; stride * height as usize];
    draw(&mut bytes, stride);
    texture(width, height, DXGI_FORMAT_B8G8R8A8_UNORM, DRAWN, false, Some((&bytes, stride as u32)))
}

/// Hand the rows of a picture's BGRA bytes to `f`, each `width * 4` long.
pub(crate) fn read_rows(p: &Picture, mut f: impl FnMut(&[u8])) -> anyhow::Result<()> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: p.width,
        Height: p.height,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_STAGING,
        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
        ..Default::default()
    };
    let g = gpu()?;
    let mut copy = None;
    unsafe { g.device.CreateTexture2D(&desc, None, Some(&mut copy))? };
    let copy = copy.context("staging texture")?;
    let _lock = g.lock();
    unsafe {
        g.ctx.CopySubresourceRegion(&copy, 0, 0, 0, 0, &p.tex, 0, None);
        let mut m = D3D11_MAPPED_SUBRESOURCE::default();
        g.ctx.Map(&copy, 0, D3D11_MAP_READ, 0, Some(&mut m))?;
        for y in 0..p.height as usize {
            f(std::slice::from_raw_parts((m.pData as *const u8).add(y * m.RowPitch as usize), p.width as usize * 4));
        }
        g.ctx.Unmap(&copy, 0);
    }
    Ok(())
}

/// Copy a picture's BGRA bytes, for showing it in a window. (The type is only a box for the bytes.)
pub fn picture_to_bgra(p: &Picture) -> anyhow::Result<image::RgbaImage> {
    let mut out = Vec::with_capacity(p.width as usize * p.height as usize * 4);
    read_rows(p, |row| out.extend_from_slice(row))?;
    image::RgbaImage::from_raw(p.width, p.height, out).context("image size")
}

/// Copy a picture into an RGBA image (for PNG snapshots / tests).
pub fn pixel_buffer_to_rgba(p: &Picture) -> anyhow::Result<image::RgbaImage> {
    let mut out = Vec::with_capacity(p.width as usize * p.height as usize * 4);
    read_rows(p, |row| {
        for px in row.chunks_exact(4) {
            out.extend_from_slice(&[px[2], px[1], px[0], 255]);
        }
    })?;
    image::RgbaImage::from_raw(p.width, p.height, out).context("image size")
}

/// How a video file stores colors.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct YuvKind {
    /// Weight of red and blue in the brightness.
    pub red: f32,
    pub blue: f32,
    pub full_range: bool,
}

impl YuvKind {
    pub const HD: Self = Self { red: 0.2126, blue: 0.0722, full_range: false };
    pub const SD: Self = Self { red: 0.299, blue: 0.114, full_range: false };
}

/// Where the pixels of a decoded frame are.
pub(crate) enum Decoded<'a> {
    /// A layer of the decoder's own textures.
    Texture(&'a ID3D11Texture2D, u32),
    /// Two planes in memory, brightness first, with the length of a row and the rows of the first plane.
    Memory(&'a [u8], u32, u32),
}

/// Turn a decoded 4:2:0 frame into a normal picture of `w` x `h`.
pub(crate) fn from_yuv(frame: Decoded, w: u32, h: u32, kind: YuvKind) -> anyhow::Result<Picture> {
    let (g, sh) = (gpu()?, shaders()?);
    let (y_tex, c_tex, tw, th);
    match frame {
        Decoded::Texture(src, layer) => {
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            unsafe { src.GetDesc(&mut desc) };
            if desc.Format != DXGI_FORMAT_NV12 {
                bail!("unexpected video format {:?}", desc.Format);
            }
            // The decoder's textures often can't be read by shaders.
            let copy = texture(desc.Width, desc.Height, DXGI_FORMAT_NV12, D3D11_BIND_SHADER_RESOURCE, false, None)?;
            {
                let _lock = g.lock();
                unsafe { g.ctx.CopySubresourceRegion(&copy.tex, 0, 0, 0, 0, src, layer * desc.MipLevels, None) };
            }
            (y_tex, c_tex) = (view(&copy, DXGI_FORMAT_R8_UNORM)?, view(&copy, DXGI_FORMAT_R8G8_UNORM)?);
            (tw, th) = (desc.Width as f32, desc.Height as f32);
        }
        Decoded::Memory(bytes, stride, rows) => {
            let split = (stride * rows) as usize;
            if bytes.len() < split + (stride * rows.div_ceil(2)) as usize {
                bail!("video frame is too short");
            }
            let read = D3D11_BIND_SHADER_RESOURCE;
            let y = texture(w, rows, DXGI_FORMAT_R8_UNORM, read, false, Some((&bytes[..split], stride)))?;
            let c = texture(w.div_ceil(2), rows.div_ceil(2), DXGI_FORMAT_R8G8_UNORM, read, false, Some((&bytes[split..], stride)))?;
            (y_tex, c_tex) = (view(&y, DXGI_FORMAT_R8_UNORM)?, view(&c, DXGI_FORMAT_R8G8_UNORM)?);
            (tw, th) = (w as f32, rows as f32);
        }
    }
    let out = create_pixel_buffer(w, h)?;
    let rtv = target_view(&out.tex, DXGI_FORMAT_B8G8R8A8_UNORM, None)?;
    let (wf, hf) = (w as f32, h as f32);
    let q = Quad {
        rect: [0.0, 0.0, wf, hf],
        uv: [0.0, 0.0, wf / tw, hf / th],
        params: [kind.red, kind.blue, kind.full_range as u8 as f32, 0.0],
        extra: [0.5 / tw, 0.0, 0.0, 0.0],
        viewport: [wf, hf],
        ..Default::default()
    };
    let _lock = g.lock();
    unsafe {
        sh.begin(&g.ctx, &rtv, w, h, false);
        sh.quad(&g.ctx, &sh.from_yuv, &q, [Some(y_tex), Some(c_tex)])?;
        g.ctx.ClearState();
    }
    Ok(out)
}

/// Draw a picture into a 4:2:0 video texture (one layer of it).
pub(crate) fn to_yuv(p: &Picture, target: &ID3D11Texture2D, layer: u32) -> anyhow::Result<()> {
    let (g, sh) = (gpu()?, shaders()?);
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    unsafe { target.GetDesc(&mut desc) };
    let layer = (desc.ArraySize > 1).then_some(layer);
    let src = view(p, DXGI_FORMAT_B8G8R8A8_UNORM)?;
    let y = target_view(target, DXGI_FORMAT_R8_UNORM, layer)?;
    let c = target_view(target, DXGI_FORMAT_R8G8_UNORM, layer)?;
    let kind = YuvKind::HD;
    let _lock = g.lock();
    for (rtv, shader, w, h) in [(&y, &sh.to_y, p.width, p.height), (&c, &sh.to_c, p.width / 2, p.height / 2)] {
        let (wf, hf) = (w as f32, h as f32);
        let q = Quad {
            rect: [0.0, 0.0, wf, hf],
            uv: [0.0, 0.0, 1.0, 1.0],
            params: [kind.red, kind.blue, 0.0, 0.0],
            viewport: [wf, hf],
            ..Default::default()
        };
        unsafe {
            sh.begin(&g.ctx, rtv, w, h, false);
            sh.quad(&g.ctx, shader, &q, [Some(src.clone()), None])?;
        }
    }
    unsafe {
        g.ctx.ClearState();
        g.ctx.Flush();
    }
    Ok(())
}

