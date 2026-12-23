//! Ties a project to its media and renders composed frames at arbitrary times.

use std::path::Path;
use std::sync::Arc;

use anyhow::Context as _;
use easydemo_core::camera::CameraTrack;
use easydemo_core::captions::{Cue, Transcript, cue_at};
use easydemo_core::cursor::{CursorTrack, SmoothedCursor};
use easydemo_core::layout::{OutputLayout, output_layout};
use easydemo_core::project::{Project, ProjectPaths};
use easydemo_core::speech::Speech;
use easydemo_core::style::{SceneKind, ScreenMotion};
use easydemo_core::timeline::{Clip, SceneMix};

use crate::media::{CHANNELS, Frame, FrameCursor, SAMPLE_RATE};
use crate::render::caption::Caption;
use crate::render::{FrameInputs, Picture, Renderer, picture_size};
use crate::vision::{FaceTrack, MaskedFrame, PersonWorker};

/// Motion blur exposure at full strength, in seconds.
const EXPOSURE: f64 = 1.0 / 30.0;

/// How far the cutout may trail during playback, in seconds.
const MAX_LAG: f64 = 0.12;

/// Captions grouped for one length, cut and transcript.
struct Cues {
    max_chars: usize,
    clips: Vec<Clip>,
    transcript: Arc<Transcript>,
    list: Arc<Vec<Cue>>,
}

pub struct Composer {
    pub project: Project,
    pub paths: ProjectPaths,
    cursor_track: CursorTrack,
    cursor: SmoothedCursor,
    camera_track: CameraTrack,
    screen: FrameCursor,
    cam: Option<FrameCursor>,
    renderer: Renderer,
    tracks_key: (String, u32, ScreenMotion),
    person: Option<PersonWorker>,
    /// Playing back: a cutout may be a moment late rather than hold up the picture.
    pub live: bool,
    /// Exports wait for the person model to load; the editor's preview draws without the cutout meanwhile.
    pub wait_for_person: bool,
    cam_size: Option<(u32, u32)>,
    faces: Option<FaceTrack>,
    speech: Option<Speech>,
    cues: Option<Cues>,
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
            tracks_key: (String::new(), 0, ScreenMotion::default()),
            person: None,
            cam_size: None,
            live: false,
            wait_for_person: true,
            faces: None,
            speech: None,
            cues: None,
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
            self.project.style.screen_motion,
        );
        if key == self.tracks_key {
            return;
        }
        let dur = self.project.recording.duration;
        self.cursor = SmoothedCursor::new(&self.cursor_track, self.project.style.cursor.smoothing, dur);
        self.camera_track = CameraTrack::compute(&self.project.timeline, &self.cursor, self.project.style.screen_motion);
        self.tracks_key = key;
    }

    pub fn layout(&self, height: u32) -> OutputLayout {
        let r = &self.project.recording;
        let mut l = output_layout(r.width, r.height, &self.project.style, self.cam.is_some(), height);
        l.content_corner = (r.corner_px / r.width.max(1) as f64) as f32;
        l
    }

    /// Layout shown at source time `s`.
    pub fn scene_at(&self, s: f64) -> SceneMix {
        let default = self.project.style.camera.default_scene();
        if self.cam.is_none() {
            return SceneMix { from: SceneKind::Screen, to: SceneKind::Screen, t: 1.0 };
        }
        self.project.timeline.scene_at(s, default)
    }

    /// Whole recorded picture at source time `s`, for the crop editor.
    pub fn screen_thumb(&mut self, s: f64, w: u32, h: u32) -> anyhow::Result<image::RgbaImage> {
        let frame = self.screen.frame_at(s)?.context("no video frame")?.clone();
        let plain = easydemo_core::style::CameraStyle { mirror: false, ..Default::default() };
        let mut v = self.renderer.camera_thumbs(&frame.buffer, &plain, &[None], [0.0, 0.0, 1.0, 1.0], w, h)?;
        v.pop().context("no picture")
    }

    /// The captions as shown with `layout`.
    pub fn cues(&mut self, layout: &OutputLayout) -> Arc<Vec<Cue>> {
        let Some(t) = self.project.transcript.clone() else { return Arc::default() };
        let max_chars = self.project.style.captions.max_chars(layout.width as f32, layout.scale);
        let tl = &self.project.timeline;
        if let Some(c) = &self.cues {
            if c.max_chars == max_chars && Arc::ptr_eq(&c.transcript, &t) && c.clips == tl.clips {
                return c.list.clone();
            }
        }
        let list = Arc::new(t.cues(max_chars, |w| tl.to_output((w.start + w.end) / 2.0).is_some()));
        self.cues = Some(Cues { max_chars, clips: tl.clips.clone(), transcript: t, list: list.clone() });
        list
    }

    fn caption_at(&mut self, s: f64, layout: &OutputLayout) -> Option<Caption> {
        if !self.project.style.captions.visible {
            return None;
        }
        let t = self.project.transcript.clone()?;
        let cues = self.cues(layout);
        let (cue, spoken) = cue_at(&cues, &t, s)?;
        Some(Caption { words: t.words[cue.first..cue.last].iter().map(|w| w.text.clone()).collect(), spoken: spoken - 1 })
    }

    /// Where the last rendered frame shows a caption, in output pixels.
    pub fn caption_rect(&self) -> Option<easydemo_core::layout::RectF> {
        self.renderer.caption_rect
    }

    pub fn has_camera(&self) -> bool {
        self.cam.is_some()
    }

    /// Face tracking needs an analysis of the whole camera video first.
    pub fn needs_faces(&self) -> bool {
        self.project.style.camera.face_tracking && self.cam.is_some() && self.faces.is_none()
    }

    pub fn set_faces(&mut self, faces: FaceTrack) {
        self.faces = Some(faces);
    }

    /// Finish any missing analysis now (for export).
    pub fn prepare(&mut self) -> anyhow::Result<()> {
        if self.needs_faces() {
            self.faces = Some(FaceTrack::load_or_analyze(&self.paths.camera())?);
        }
        Ok(())
    }

    /// Camera picture at source time `s`, once per look and once without crop for the crop editor.
    pub fn camera_thumbs(&mut self, s: f64, looks: &[Option<usize>], uv: [f32; 4], w: u32, h: u32) -> anyhow::Result<Vec<image::RgbaImage>> {
        let t = (s - self.project.recording.camera_offset).max(0.0);
        let frame = self.cam.as_mut().context("no camera")?.frame_at(t)?.context("no camera frame")?.clone();
        self.renderer.camera_thumbs(&frame.buffer, &self.project.style.camera, looks, uv, w, h)
    }

    /// Pixel size of the camera video, known once a frame has been drawn.
    pub fn camera_size(&self) -> Option<(u32, u32)> {
        self.cam_size
    }

    /// Screen zoom at source time `s`.
    pub fn zoom_at(&self, s: f64) -> f64 {
        self.camera_track.at(s).zoom
    }

    /// 0..1, below 1 while the camera hides during silence.
    pub fn camera_visibility(&mut self, s: f64) -> f32 {
        if !self.project.style.camera.hide_in_silence || !self.project.recording.has_mic {
            return 1.0;
        }
        let path = self.paths.mic();
        self.speech
            .get_or_insert_with(|| {
                let pcm = crate::media::read_audio_pcm(&path).unwrap_or_default();
                Speech::new(&pcm, CHANNELS, SAMPLE_RATE)
            })
            .visibility(s)
    }

    /// The camera picture with the person's outline.
    fn person_mask(&mut self, frame: &Frame) -> Option<MaskedFrame> {
        if self.person.is_none() {
            self.person = PersonWorker::new().inspect_err(|e| log::warn!("person mask: {e:#}")).ok();
        }
        let live = self.live;
        let worker = self.person.as_mut()?;
        if !self.wait_for_person && worker.is_loading() {
            return None;
        }
        if live { worker.live(frame, MAX_LAG) } else { worker.exact(frame) }
    }

    /// The person model is still loading, so the cutout isn't in the picture yet.
    pub fn person_loading(&self) -> bool {
        self.person.as_ref().is_some_and(|w| w.is_loading())
    }

    pub fn cursor(&self) -> &SmoothedCursor {
        &self.cursor
    }

    pub fn camera_at(&self, s: f64) -> easydemo_core::CameraFrame {
        self.camera_track.at(s)
    }

    /// Render the frame at *source* time `s` into `target` using `layout`.
    pub fn render_source(&mut self, s: f64, layout: OutputLayout, target: &Picture) -> anyhow::Result<()> {
        self.render_inner(s, layout, |r, inp| r.render(inp, target))
    }

    /// Like `render_source` but into a 4:2:0 YCbCr buffer (see `create_yuv_pixel_buffer`).
    #[cfg(target_os = "macos")]
    pub fn render_source_yuv(&mut self, s: f64, layout: OutputLayout, target: &Picture) -> anyhow::Result<()> {
        self.render_inner(s, layout, |r, inp| r.render_yuv(inp, target))
    }

    pub fn recording(&self) -> &easydemo_core::project::RecordingMeta {
        &self.project.recording
    }

    fn render_inner(
        &mut self,
        s: f64,
        layout: OutputLayout,
        draw: impl FnOnce(&mut Renderer, &FrameInputs) -> anyhow::Result<()>,
    ) -> anyhow::Result<()> {
        let style = self.project.style.clone();
        let cursor = self.cursor.frame(s, &style.cursor);
        let camera_frame = self.camera_track.at(s);
        let cam_offset = self.project.recording.camera_offset;
        let scene = self.scene_at(s);
        let mut cam_frame = match self.cam.as_mut() {
            Some(c) if scene.any(|k| k != SceneKind::Screen) => c.frame_at((s - cam_offset).max(0.0)).ok().flatten().cloned(),
            _ => None,
        };
        if let Some(f) = &cam_frame {
            self.cam_size = Some(picture_size(&f.buffer));
        }
        let person = match &cam_frame {
            Some(f) if scene.any(|k| k == SceneKind::Cutout) => self.person_mask(f),
            _ => None,
        };
        // Always draw a mask with the picture it belongs to.
        if let Some(m) = &person {
            cam_frame = Some(m.frame.clone());
        }
        let face = match &self.faces {
            Some(f) if style.camera.face_tracking => f.at((s - cam_offset).max(0.0)),
            _ => None,
        };
        let camera_visibility = self.camera_visibility(s);
        let earlier = (s - EXPOSURE * style.motion_blur.clamp(0.0, 1.0) as f64).max(0.0);
        let frame = self.screen.frame_at(s)?.context("no video frame")?.clone();
        let caption = self.caption_at(s, &layout);
        let inputs = FrameInputs {
            screen: &frame.buffer,
            camera: cam_frame.as_ref().map(|f| &f.buffer),
            style: &style,
            layout,
            scene,
            person: person.as_ref().map(|m| &m.mask),
            face,
            camera_visibility,
            camera_frame,
            before: self.camera_track.at(earlier),
            cursor,
            cursor_before: self.cursor.position(earlier),
            caption,
        };
        draw(&mut self.renderer, &inputs)
    }
}
