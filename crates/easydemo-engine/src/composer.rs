//! Ties a project to its media and renders composed frames at arbitrary times.

use std::path::Path;

use anyhow::Context as _;
use easydemo_core::camera::CameraTrack;
use easydemo_core::cursor::{CursorTrack, SmoothedCursor};
use easydemo_core::layout::{OutputLayout, output_layout};
use easydemo_core::project::{Project, ProjectPaths};
use objc2_core_video::CVPixelBuffer;

use crate::media::reader::FrameCursor;
use crate::render::{FrameInputs, Renderer};

pub struct Composer {
    pub project: Project,
    pub paths: ProjectPaths,
    cursor_track: CursorTrack,
    cursor: SmoothedCursor,
    camera_track: CameraTrack,
    screen: FrameCursor,
    cam: Option<FrameCursor>,
    renderer: Renderer,
    tracks_key: (String, u32),
}

unsafe impl Send for Composer {}

impl Composer {
    pub fn open(dir: &Path) -> anyhow::Result<Self> {
        let paths = ProjectPaths::new(dir);
        let project = Project::load(dir)?;
        Self::with_project(paths, project)
    }

    pub fn with_project(paths: ProjectPaths, project: Project) -> anyhow::Result<Self> {
        let cursor_track = paths.load_cursor().context("loading cursor data")?;
        let screen = FrameCursor::new(&paths.screen());
        let cam = (project.recording.has_camera && paths.camera().exists()).then(|| FrameCursor::new(&paths.camera()));
        let renderer = Renderer::new()?;
        let mut c = Self {
            project,
            paths,
            cursor_track,
            cursor: SmoothedCursor::default(),
            camera_track: CameraTrack::default(),
            screen,
            cam,
            renderer,
            tracks_key: (String::new(), 0),
        };
        c.refresh_tracks();
        Ok(c)
    }

    /// Replace the edit state (style/timeline). Motion tracks are recomputed only when needed.
    pub fn set_project(&mut self, project: Project) {
        self.project = project;
        self.refresh_tracks();
    }

    fn refresh_tracks(&mut self) {
        let key = (
            serde_json::to_string(&self.project.timeline.zooms).unwrap_or_default(),
            (self.project.style.cursor.smoothing * 1000.0) as u32,
        );
        if key == self.tracks_key {
            return;
        }
        let dur = self.project.recording.duration;
        self.cursor = SmoothedCursor::new(&self.cursor_track, self.project.style.cursor.smoothing, dur);
        self.camera_track = CameraTrack::compute(&self.project.timeline, &self.cursor);
        self.tracks_key = key;
    }

    pub fn layout(&self, height: u32) -> OutputLayout {
        let r = &self.project.recording;
        let mut l = output_layout(r.width, r.height, &self.project.style, height);
        l.radius = l.radius.max((r.corner_px / r.width.max(1) as f64) as f32 * l.screen.2);
        l
    }

    pub fn cursor(&self) -> &SmoothedCursor {
        &self.cursor
    }

    pub fn camera_at(&self, s: f64) -> easydemo_core::CameraFrame {
        self.camera_track.at(s)
    }

    /// Render the frame at *source* time `s` into `target` using `layout`.
    pub fn render_source(&mut self, s: f64, layout: OutputLayout, target: &CVPixelBuffer) -> anyhow::Result<()> {
        self.render_inner(s, layout, target, false)
    }

    /// Like `render_source` but into a 4:2:0 YCbCr buffer (see `create_yuv_pixel_buffer`).
    pub fn render_source_yuv(&mut self, s: f64, layout: OutputLayout, target: &CVPixelBuffer) -> anyhow::Result<()> {
        self.render_inner(s, layout, target, true)
    }

    pub fn recording(&self) -> &easydemo_core::project::RecordingMeta {
        &self.project.recording
    }

    fn render_inner(&mut self, s: f64, layout: OutputLayout, target: &CVPixelBuffer, yuv: bool) -> anyhow::Result<()> {
        let style = self.project.style.clone();
        let cursor = self.cursor.frame(s, &style.cursor);
        let camera_frame = self.camera_track.at(s);
        let cam_offset = self.project.recording.camera_offset;
        let cam_frame = match self.cam.as_mut() {
            Some(c) if style.camera.visible => c.frame_at((s - cam_offset).max(0.0)).ok().flatten().cloned(),
            _ => None,
        };
        let frame = self.screen.frame_at(s)?.context("no video frame")?.clone();
        let inputs = FrameInputs {
            screen: &frame.buffer,
            camera: cam_frame.as_ref().map(|f| &*f.buffer),
            style: &style,
            layout,
            camera_frame,
            cursor,
        };
        if yuv { self.renderer.render_yuv(&inputs, target) } else { self.renderer.render(&inputs, target) }
    }
}
