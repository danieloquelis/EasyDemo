//! Vector cursor artwork rasterized at high resolution.

pub struct CursorArt {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    /// Size in logical points (the texture is `scale`× larger).
    pub logical_w: f32,
    pub logical_h: f32,
    /// Hotspot in logical points.
    pub hotspot: (f32, f32),
}

const ARROW_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32" viewBox="0 0 32 32">
  <defs>
    <filter id="s" x="-50%" y="-50%" width="200%" height="200%">
      <feDropShadow dx="0" dy="1" stdDeviation="1.1" flood-color="#000" flood-opacity="0.45"/>
    </filter>
  </defs>
  <path filter="url(#s)" d="M7 4.5 L7 25.2 L12.1 20.4 L15.6 28.3 L19.4 26.6 L15.9 18.9 L22.6 18.9 Z"
        fill="#ffffff" stroke="#ffffff" stroke-width="3.2" stroke-linejoin="round"/>
  <path d="M7 4.5 L7 25.2 L12.1 20.4 L15.6 28.3 L19.4 26.6 L15.9 18.9 L22.6 18.9 Z"
        fill="#111111" stroke="#111111" stroke-width="0.6" stroke-linejoin="round"/>
</svg>"##;

pub fn arrow(scale: f32) -> anyhow::Result<CursorArt> {
    let opt = usvg::Options::default();
    let tree = usvg::Tree::from_str(ARROW_SVG, &opt)?;
    let size = tree.size();
    let w = (size.width() * scale).ceil() as u32;
    let h = (size.height() * scale).ceil() as u32;
    let mut pixmap = tiny_skia::Pixmap::new(w, h).ok_or_else(|| anyhow::anyhow!("pixmap"))?;
    resvg::render(&tree, tiny_skia::Transform::from_scale(scale, scale), &mut pixmap.as_mut());
    // tiny-skia stores premultiplied RGBA; convert to straight alpha.
    let mut rgba = pixmap.take();
    for px in rgba.chunks_exact_mut(4) {
        let a = px[3] as f32 / 255.0;
        if a > 0.0 {
            for c in &mut px[..3] {
                *c = ((*c as f32 / a).min(255.0)) as u8;
            }
        }
    }
    Ok(CursorArt { width: w, height: h, rgba, logical_w: size.width(), logical_h: size.height(), hotspot: (7.0, 4.5) })
}
