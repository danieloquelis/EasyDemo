//! The picture in the middle of the editor: from the compositor to the window.

use std::sync::Arc;

use easydemo_core::layout::OutputLayout;
use easydemo_engine::composer::Composer;
use easydemo_engine::render::Picture;
use gpui::{AnyElement, IntoElement, ObjectFit, RenderImage, Styled};
#[cfg(target_os = "windows")]
use gpui::StyledImage as _;

#[derive(Default)]
pub struct Preview {
    /// macOS draws into one while the window still shows the other.
    pictures: Vec<Picture>,
    size: (u32, u32),
    #[cfg(target_os = "macos")]
    current: usize,
    /// Windows has no way to show a graphics texture, so the picture takes a detour through memory.
    #[cfg(target_os = "windows")]
    image: Option<Arc<RenderImage>>,
    /// Pictures the window can forget.
    pub stale: Vec<Arc<RenderImage>>,
}

#[cfg(target_os = "macos")]
impl Preview {
    pub fn draw(&mut self, comp: &mut Composer, s: f64, layout: OutputLayout) -> anyhow::Result<()> {
        let (w, h) = (layout.width, layout.height);
        if self.size != (w, h) || self.pictures.is_empty() {
            let new = || easydemo_engine::render::create_yuv_pixel_buffer(w, h);
            self.pictures = vec![new()?, new()?];
            (self.size, self.current) = ((w, h), 0);
        }
        let next = (self.current + 1) % self.pictures.len();
        comp.render_source_yuv(s, layout, &self.pictures[next])?;
        self.current = next;
        Ok(())
    }

    pub fn element(&self) -> Option<AnyElement> {
        let p = self.pictures.get(self.current)?.clone();
        Some(gpui::surface(p).object_fit(ObjectFit::Contain).size_full().into_any_element())
    }
}

#[cfg(target_os = "windows")]
impl Preview {
    pub fn draw(&mut self, comp: &mut Composer, s: f64, layout: OutputLayout) -> anyhow::Result<()> {
        use easydemo_engine::render::{create_pixel_buffer, picture_to_bgra};
        let (w, h) = (layout.width, layout.height);
        if self.size != (w, h) || self.pictures.is_empty() {
            self.pictures = vec![create_pixel_buffer(w, h)?];
            self.size = (w, h);
        }
        comp.render_source(s, layout, &self.pictures[0])?;
        // GPUI wants BGRA too.
        let frame = image::Frame::new(picture_to_bgra(&self.pictures[0])?);
        self.stale.extend(self.image.replace(Arc::new(RenderImage::new(vec![frame]))));
        Ok(())
    }

    pub fn element(&self) -> Option<AnyElement> {
        // Out of the flow: in the flow, img takes the picture's aspect ratio, grows taller than the preview's box
        // and slides under the timeline (the camera handles, which use the box, then miss the camera).
        let img = gpui::img(self.image.clone()?).object_fit(ObjectFit::Contain);
        Some(img.absolute().top_0().left_0().size_full().into_any_element())
    }
}
