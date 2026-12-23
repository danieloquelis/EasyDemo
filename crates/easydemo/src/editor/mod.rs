//! Editor window: preview, inspector, timeline and export.

mod camera_ui;
mod captions_ui;
mod export_sheet;
mod inspector;
mod preview;
mod timeline_view;

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use easydemo_core::captions::Transcript;
use easydemo_core::project::Project;
use easydemo_core::style::{AspectRatio, EditStyle, SceneKind};
use easydemo_core::timeline::{SCENE_SECONDS, Timeline, Track};
use easydemo_engine::composer::Composer;
use gpui::{
    App, Bounds, Context, Entity, FocusHandle, FontWeight, InteractiveElement, IntoElement, KeyDownEvent, MouseButton,
    MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, Render, StatefulInteractiveElement, Styled,
    TitlebarOptions, Window, WindowBounds, WindowControlArea, WindowOptions, canvas, div, point, prelude::*, px, size,
};

use crate::icons::{Icon, icon};
use crate::text_input::{InputEvent, TextInput};
use crate::theme::*;
use crate::widgets::{Handler, tip};

pub use export_sheet::ExportState;

thread_local! {
    static CURRENT: std::cell::RefCell<Option<gpui::WeakEntity<Editor>>> = const { std::cell::RefCell::new(None) };
}

thread_local! {
    static WINDOW: std::cell::Cell<Option<gpui::AnyWindowHandle>> = const { std::cell::Cell::new(None) };
}

pub fn debug_window() -> Option<gpui::AnyWindowHandle> {
    WINDOW.with(|w| w.get())
}

/// Drive the most recently opened editor from debug scenes (EASYDEMO_SCENE).
pub fn debug_action(cmd: &str, cx: &mut App) {
    let Some(e) = CURRENT.with(|c| c.borrow().clone()) else { return };
    let cmd = cmd.to_string();
    let _ = e.update(cx, |this, cx| {
        let (name, arg) = cmd.split_once(':').unwrap_or((cmd.as_str(), ""));
        match name {
            "play" => this.toggle_play(cx),
            "seek" => this.seek(arg.parse().unwrap_or(0.0), cx),
            "select-zoom" => this.selected_zoom = this.project.timeline.zooms.first().map(|z| z.id),
            "manual" => {
                if let Some(id) = this.selected_zoom {
                    this.edit("zoom-mode", cx, |p| {
                        if let Some(z) = p.timeline.zooms.iter_mut().find(|z| z.id == id) {
                            z.target = easydemo_core::timeline::ZoomTarget::Manual { x: 0.3, y: 0.3 };
                        }
                    });
                }
            }
            "tab" => {
                this.tab = match arg {
                    "cursor" => Tab::Cursor,
                    "layout" => Tab::Layout,
                    "camera" => Tab::Camera,
                    "animation" => Tab::Animation,
                    "audio" => Tab::Audio,
                    "captions" => Tab::Captions,
                    _ => Tab::Background,
                }
            }
            "wallpaper" => {
                let i: usize = arg.parse().unwrap_or(0);
                this.edit("wallpaper", cx, |p| p.style.background = easydemo_core::style::Background::Wallpaper { index: i })
            }
            "aspect" => this.edit("aspect", cx, |p| p.style.aspect = AspectRatio::Vertical9x16),
            "layout" => {
                let k = SceneKind::ALL[arg.parse::<usize>().unwrap_or(0).min(4)];
                let s = this.source_time();
                this.add_layout_at(s, k, cx)
            }
            "timeline-zoom" => this.set_timeline_zoom(arg.parse().unwrap_or(1.0), cx),
            "captions" => this.make_captions(cx),
            "crop-open" => this.camera_ui.screen_crop = true,
            "split" => this.split_at_playhead(cx),
            "select-clip" => {
                let i: usize = arg.parse().unwrap_or(0);
                this.clear_selection();
                this.selected_clip = this.project.timeline.clips.get(i).map(|c| c.id);
            }
            "speed" => {
                if let Some(id) = this.selected_clip {
                    this.set_clip_speed(id, arg.parse().unwrap_or(1.0), cx)
                }
            }
            "delete" => this.delete_selected(cx),
            "undo" => this.undo(cx),
            "export-open" => this.export.open = true,
            "export" => {
                this.export.open = true;
                this.start_export(cx)
            }
            _ => log::warn!("unknown editor debug action {name}"),
        }
        cx.notify();
    });
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tab {
    Background,
    Cursor,
    /// How camera and screen are arranged.
    Layout,
    /// The camera picture itself.
    Camera,
    Audio,
    Captions,
    Animation,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Quality {
    Low,
    Standard,
    High,
}

impl Quality {
    fn height(self) -> u32 {
        match self {
            Quality::Low => 720,
            Quality::Standard => 1080,
            Quality::High => 1440,
        }
    }
}

/// Open drop-down above the preview.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Menu {
    Aspect,
    Quality,
    Presets,
}

/// An in-progress drag on the timeline.
#[derive(Clone, Copy, Debug)]
pub enum TimelineDrag {
    Playhead,
    BlockMove { track: Track, id: u64, grab: f64 },
    BlockStart { track: Track, id: u64 },
    BlockEnd { track: Track, id: u64 },
    ClipStart { id: u64, orig: f64, anchor: f64 },
    ClipEnd { id: u64, orig: f64, anchor: f64 },
}

/// What undo brings back.
type Snapshot = (EditStyle, Timeline, Option<Arc<Transcript>>);

pub struct Editor {
    pub dir: PathBuf,
    pub project: Project,
    composer: Option<Composer>,
    pub error: Option<String>,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    last_edit: Option<(Instant, &'static str)>,
    save_scheduled: bool,
    /// Playhead in output seconds.
    pub playhead: f64,
    playing: Option<(Instant, f64)>,
    frame_dirty: bool,
    /// The person model is loading; the preview is drawn again when it is there.
    cutout_loading: bool,
    /// Preview pictures drawn since playback started.
    played_frames: u32,
    preview: preview::Preview,
    pub tab: Tab,
    pub selected_zoom: Option<u64>,
    pub selected_clip: Option<u64>,
    pub selected_layout: Option<u64>,
    presets: Vec<crate::presets::Preset>,
    pub quality: Quality,
    pub export: ExportState,
    pub drag: Option<TimelineDrag>,
    /// Timeline length frozen while trimming, so the scale doesn't shift under the pointer.
    trim_scale: Option<f64>,
    pub timeline_bounds: Rc<Cell<Bounds<Pixels>>>,
    /// How many times wider than the window the timeline is.
    timeline_zoom: f32,
    pub timeline_scroll: gpui::ScrollHandle,
    pub manual_dot_bounds: Rc<Cell<Bounds<Pixels>>>,
    camera_ui: camera_ui::CameraUi,
    captions: captions_ui::CaptionsUi,
    menu: Option<Menu>,
    focus: FocusHandle,
    focused_once: bool,
    audio: easydemo_engine::preview_audio::PreviewAudio,
    /// The sound drawn on the clips, once it has been read.
    waveform: Option<Rc<easydemo_engine::waveform::Waveform>>,
    renaming: Option<Renaming>,
    /// The mouse button went down on the empty part of the top bar.
    moving: bool,
}

/// The project name while it is being typed.
struct Renaming {
    input: Entity<TextInput>,
    _subscriptions: [gpui::Subscription; 2],
}

pub fn open_editor(dir: PathBuf, cx: &mut App) {
    // Two editors for one project would overwrite each other's changes.
    for w in cx.windows() {
        let Some(w) = w.downcast::<Editor>() else { continue };
        if w.read(cx).is_ok_and(|e| e.dir == dir) {
            let _ = w.update(cx, |_, window, _| window.activate_window());
            return;
        }
    }
    let project = match Project::load(&dir) {
        Ok(p) => p,
        Err(e) => {
            log::error!("can't open project {}: {e:#}", dir.display());
            crate::platform::reveal(&dir);
            return;
        }
    };
    let bounds = match cx.primary_display() {
        Some(d) => {
            let b = d.bounds();
            let w = (b.size.width * 0.86).min(px(1500.));
            let h = (b.size.height * 0.86).min(px(980.));
            Bounds { origin: point((b.size.width - w) / 2.0, (b.size.height - h) / 2.0), size: size(w, h) }
        }
        None => Bounds { origin: point(px(80.), px(60.)), size: size(px(1400.), px(900.)) },
    };
    let opts = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions {
            title: Some("EasyDemo".into()),
            appears_transparent: true,
            traffic_light_position: Some(point(px(16.), px(18.))),
        }),
        focus: true,
        show: true,
        window_min_size: Some(size(px(1000.), px(680.))),
        ..Default::default()
    };
    cx.open_window(opts, move |window, cx| {
        window.set_window_title("EasyDemo");
        let ed = cx.new(|cx| Editor::new(dir, project, cx));
        CURRENT.with(|c| *c.borrow_mut() = Some(ed.downgrade()));
        WINDOW.with(|w| w.set(Some(window.window_handle())));
        ed
    })
    .detach_and_log_err(cx);
    cx.activate(true);
}

impl Editor {
    fn new(dir: PathBuf, project: Project, cx: &mut Context<Self>) -> Self {
        let paths = easydemo_core::project::ProjectPaths::new(&dir);
        let (composer, error) = match Composer::with_project(paths, project.clone()) {
            Ok(c) => (Some(c), None),
            Err(e) => {
                log::error!("open project {}: {e:#}", dir.display());
                (None, Some(format!("Couldn't open recording: {e}")))
            }
        };
        let audio_dir = dir.clone();
        let export = ExportState::for_recording(project.recording.width, project.recording.height);
        // Never lose the last edit, and never leave the user without a window.
        cx.on_release(|this, cx| {
            this.keep_name(cx);
            this.save_now();
            crate::recorder_ui::open_bar(cx);
        })
        .detach();
        cx.on_app_quit(|this, cx| {
            this.keep_name(cx);
            this.save_now();
            async {}
        })
        .detach();
        let mut this = Self {
            dir,
            project,
            composer,
            error,
            undo: Vec::new(),
            redo: Vec::new(),
            last_edit: None,
            save_scheduled: false,
            playhead: 0.0,
            playing: None,
            frame_dirty: true,
            cutout_loading: false,
            played_frames: 0,
            preview: Default::default(),
            tab: Tab::Background,
            selected_zoom: None,
            selected_clip: None,
            selected_layout: None,
            presets: crate::presets::load(),
            quality: Quality::High,
            export,
            drag: None,
            trim_scale: None,
            timeline_bounds: Rc::new(Cell::new(Bounds::default())),
            timeline_zoom: 1.0,
            timeline_scroll: gpui::ScrollHandle::new(),
            manual_dot_bounds: Rc::new(Cell::new(Bounds::default())),
            camera_ui: Default::default(),
            captions: Default::default(),
            menu: None,
            focus: cx.focus_handle(),
            focused_once: false,
            audio: easydemo_engine::preview_audio::PreviewAudio::new(&audio_dir),
            waveform: None,
            renaming: None,
            moving: false,
        };
        this.load_faces(cx);
        this.load_waveform(cx);
        this
    }

    /// Read the sound in the background, to draw it on the clips.
    fn load_waveform(&mut self, cx: &mut Context<Self>) {
        let paths = easydemo_core::project::ProjectPaths::new(&self.dir);
        let rec = self.project.recording.clone();
        let work = cx.background_executor().spawn(async move {
            let started = Instant::now();
            let wave = easydemo_engine::waveform::Waveform::load(&paths, &rec);
            log::debug!("waveform read in {:.2}s", started.elapsed().as_secs_f32());
            wave
        });
        cx.spawn(async move |this, cx| {
            let wave = work.await.unwrap_or_else(|e| {
                log::warn!("waveform: {e:#}");
                None
            });
            let _ = this.update(cx, |this, cx| {
                this.waveform = wave.map(Rc::new);
                cx.notify();
            });
        })
        .detach();
    }

    pub fn duration(&self) -> f64 {
        self.project.timeline.output_duration()
    }

    /// Seconds spanned by the timeline's full width.
    pub fn view_duration(&self) -> f64 {
        self.trim_scale.unwrap_or_else(|| self.duration())
    }

    /// Closest timeline zoom: about four seconds across the window.
    pub fn max_timeline_zoom(&self) -> f32 {
        (self.duration() / 4.0).clamp(1.0, 1000.0) as f32
    }

    pub fn timeline_zoom(&self) -> f32 {
        self.timeline_zoom.clamp(1.0, self.max_timeline_zoom())
    }

    pub fn set_timeline_zoom(&mut self, zoom: f32, cx: &mut Context<Self>) {
        self.timeline_zoom = zoom.clamp(1.0, self.max_timeline_zoom());
        self.scroll_to_playhead(0.5);
        cx.notify();
    }

    /// Scroll the timeline so the playhead sits at `place` (0 left, 1 right) of the window.
    fn scroll_to_playhead(&self, place: f32) {
        let view = self.timeline_scroll.bounds().size.width;
        let at = view * self.timeline_zoom() * (self.playhead / self.view_duration().max(0.001)) as f32;
        let end = view * (self.timeline_zoom() - 1.0);
        let x = (at - view * place).min(end).max(px(0.));
        self.timeline_scroll.set_offset(gpui::point(-x, px(0.)));
    }

    /// Follow the playhead when it leaves the visible part of the timeline.
    fn follow_playhead(&self) {
        let (view, track) = (self.timeline_scroll.bounds(), self.timeline_bounds.get());
        if self.timeline_zoom() <= 1.0 || view.size.width <= px(1.) {
            return;
        }
        let x = track.origin.x + track.size.width * (self.playhead / self.view_duration().max(0.001)) as f32;
        if x < view.origin.x || x > view.origin.x + view.size.width {
            self.scroll_to_playhead(0.08);
        }
    }

    pub fn begin_trim(&mut self, drag: TimelineDrag) {
        self.pause();
        self.trim_scale = Some(self.duration());
        self.drag = Some(drag);
    }

    /// Build a widget callback that runs `f` on this editor.
    pub fn handler<T: 'static>(
        cx: &mut Context<Self>,
        f: impl Fn(&mut Editor, T, &mut Context<Editor>) + 'static,
    ) -> Handler<T> {
        let e = cx.entity().downgrade();
        Rc::new(move |v, _, cx| {
            let _ = e.update(cx, |this, cx| f(this, v, cx));
        })
    }

    /// Apply an undoable edit. Rapid edits with the same key (e.g. slider drags) coalesce into one step.
    pub fn edit(&mut self, key: &'static str, cx: &mut Context<Self>, f: impl FnOnce(&mut Project)) {
        let now = Instant::now();
        let coalesce = matches!(self.last_edit, Some((t, k)) if k == key
            && (now - t < Duration::from_millis(600) || self.drag.is_some() || self.camera_ui.drag.is_some()));
        if !coalesce {
            self.undo.push(self.snapshot());
            if self.undo.len() > 200 {
                self.undo.remove(0);
            }
            self.redo.clear();
        }
        self.last_edit = Some((now, key));
        f(&mut self.project);
        self.project.timeline.normalize_zooms();
        self.project.timeline.normalize_layouts();
        self.after_change(cx);
    }

    fn snapshot(&self) -> Snapshot {
        (self.project.style.clone(), self.project.timeline.clone(), self.project.transcript.clone())
    }

    fn restore(&mut self, s: Snapshot, cx: &mut Context<Self>) {
        (self.project.style, self.project.timeline, self.project.transcript) = s;
        self.captions.stop_editing();
        self.last_edit = None;
        self.after_change(cx);
    }

    fn after_change(&mut self, cx: &mut Context<Self>) {
        if self.playing.is_some() && self.drag.is_none() {
            self.playing = None;
            self.audio.stop();
        }
        if let Some(c) = self.composer.as_mut() {
            c.set_project(self.project.clone());
        }
        if let Some(id) = self.selected_zoom {
            if !self.project.timeline.zooms.iter().any(|z| z.id == id) {
                self.selected_zoom = None;
            }
        }
        if let Some(id) = self.selected_clip {
            if !self.project.timeline.clips.iter().any(|c| c.id == id) {
                self.selected_clip = None;
            }
        }
        if let Some(id) = self.selected_layout {
            if !self.project.timeline.layouts.iter().any(|b| b.id == id) {
                self.selected_layout = None;
            }
        }
        self.playhead = self.playhead.min(self.duration());
        self.frame_dirty = true;
        self.schedule_save(cx);
        cx.notify();
    }

    pub fn undo(&mut self, cx: &mut Context<Self>) {
        if let Some(s) = self.undo.pop() {
            self.redo.push(self.snapshot());
            self.restore(s, cx);
        }
    }

    pub fn redo(&mut self, cx: &mut Context<Self>) {
        if let Some(s) = self.redo.pop() {
            self.undo.push(self.snapshot());
            self.restore(s, cx);
        }
    }

    fn schedule_save(&mut self, cx: &mut Context<Self>) {
        if self.save_scheduled {
            return;
        }
        self.save_scheduled = true;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(500)).await;
            let _ = this.update(cx, |this, _| this.save_now());
        })
        .detach();
    }

    /// Write pending edits to disk, if any.
    fn save_now(&mut self) {
        if std::mem::take(&mut self.save_scheduled) {
            if let Err(e) = self.project.save(&self.dir) {
                log::error!("saving project: {e:#}");
            }
        }
    }

    pub fn seek(&mut self, t: f64, cx: &mut Context<Self>) {
        self.playhead = t.clamp(0.0, self.duration());
        if let Some((_, _)) = self.playing {
            self.playing = Some((Instant::now(), self.playhead));
            self.audio.play_from(self.playhead);
        }
        if self.drag.is_none() {
            self.follow_playhead();
        }
        self.frame_dirty = true;
        cx.notify();
    }

    pub fn toggle_play(&mut self, cx: &mut Context<Self>) {
        if self.playing.is_some() {
            self.pause();
            cx.notify();
            return;
        }
        if self.playhead >= self.duration() - 0.02 {
            self.playhead = 0.0;
        }
        if let Err(e) = self.audio.sync(&self.project) {
            log::warn!("preview audio: {e:#}");
        }
        self.audio.play_from(self.playhead);
        self.playing = Some((Instant::now(), self.playhead));
        self.played_frames = 0;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(16)).await;
                let keep = this
                    .update(cx, |this, cx| {
                        let Some((t0, base)) = this.playing else { return false };
                        let t = base + t0.elapsed().as_secs_f64();
                        let dur = this.duration();
                        if t >= dur {
                            this.playhead = dur;
                            this.playing = None;
                            this.audio.stop();
                        } else {
                            this.playhead = t;
                            if this.drag.is_none() {
                                this.follow_playhead();
                            }
                        }
                        this.frame_dirty = true;
                        cx.notify();
                        this.playing.is_some()
                    })
                    .unwrap_or(false);
                if !keep {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    pub fn pause(&mut self) {
        if let Some((t0, _)) = self.playing.take() {
            let secs = t0.elapsed().as_secs_f64();
            log::debug!("played {secs:.1}s at {:.0} pictures/s", f64::from(self.played_frames) / secs.max(0.001));
            // Playback may trail a little; show the exact picture now.
            self.frame_dirty = true;
        }
        self.audio.stop();
    }

    pub fn is_playing(&self) -> bool {
        self.playing.is_some()
    }

    /// Current source time under the playhead.
    pub fn source_time(&self) -> f64 {
        self.project.timeline.to_source(self.playhead).map(|(_, s)| s).unwrap_or(0.0)
    }

    fn ensure_frame(&mut self) {
        if !self.frame_dirty {
            return;
        }
        let Some(comp) = self.composer.as_mut() else { return };
        let layout = comp.layout(self.quality.height());
        let s = self.project.timeline.to_source(self.playhead).map(|(_, s)| s).unwrap_or(0.0);
        comp.live = self.playing.is_some();
        comp.wait_for_person = false;
        match self.preview.draw(comp, s, layout) {
            Ok(()) => {
                self.played_frames += 1;
                self.frame_dirty = false;
            }
            Err(e) => {
                log::warn!("preview render at {s:.3}: {e:#}");
                self.frame_dirty = false;
            }
        }
    }

    pub fn split_at_playhead(&mut self, cx: &mut Context<Self>) {
        let t = self.playhead;
        self.edit("split", cx, |p| {
            p.timeline.split_at(t);
        });
    }

    pub fn add_zoom_at(&mut self, s: f64, cx: &mut Context<Self>) {
        let dur = self.project.timeline.source_duration;
        let start = (s - 0.5).max(0.0);
        let end = (start + 2.5).min(dur);
        if end - start < 0.4 {
            return;
        }
        let mut new_id = 0;
        self.edit("add-zoom", cx, |p| {
            new_id = p.timeline.add_zoom(start, end, easydemo_core::timeline::DEFAULT_ZOOM, easydemo_core::timeline::ZoomTarget::Auto);
        });
        self.select_block(Track::Zoom, new_id);
        cx.notify();
    }

    pub fn clear_selection(&mut self) {
        self.selected_zoom = None;
        self.selected_clip = None;
        self.selected_layout = None;
    }

    pub fn has_selection(&self) -> bool {
        self.selected_zoom.is_some() || self.selected_clip.is_some() || self.selected_layout.is_some()
    }

    pub fn select_block(&mut self, track: Track, id: u64) {
        self.clear_selection();
        match track {
            Track::Zoom => self.selected_zoom = Some(id),
            Track::Layout => self.selected_layout = Some(id),
        }
    }

    /// Show another layout from the playhead on, or change the block under it.
    pub fn add_layout_at(&mut self, s: f64, scene: SceneKind, cx: &mut Context<Self>) {
        let mut id = None;
        self.edit("add-layout", cx, |p| id = p.timeline.add_layout(s, 3.0, scene));
        if let Some(id) = id {
            self.select_block(Track::Layout, id);
            // Show the new layout, not the first moment of moving to it.
            let block = self.project.timeline.layouts.iter().find(|b| b.id == id).copied();
            if let Some(b) = block.filter(|b| s < b.start + SCENE_SECONDS) {
                let to = (b.start + SCENE_SECONDS + 0.02).min(b.end - 0.02);
                if let Some(t) = self.project.timeline.to_output(to) {
                    self.seek(t, cx);
                }
            }
        }
        cx.notify();
    }

    pub fn delete_selected(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.selected_zoom.take() {
            self.edit("delete-zoom", cx, |p| p.timeline.remove_zoom(id));
        } else if let Some(id) = self.selected_layout.take() {
            self.edit("delete-layout", cx, |p| p.timeline.layouts.retain(|b| b.id != id));
        } else if let Some(id) = self.selected_clip {
            if self.project.timeline.clips.len() > 1 {
                self.selected_clip = None;
                self.edit("delete-clip", cx, |p| p.timeline.remove_clip(id));
            }
        }
    }

    pub fn set_clip_speed(&mut self, id: u64, speed: f64, cx: &mut Context<Self>) {
        self.edit("clip-speed", cx, |p| {
            if let Some(c) = p.timeline.clips.iter_mut().find(|c| c.id == id) {
                c.speed = speed.clamp(0.25, 8.0);
            }
        });
    }

    fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let renaming = self.renaming.as_ref().is_some_and(|r| r.input.read(cx).focus.is_focused(window));
        if renaming || self.captions.is_typing(window, cx) {
            return; // the letters belong to the text field
        }
        let k = &ev.keystroke;
        let cmd = k.modifiers.secondary(cx);
        match k.key.as_str() {
            "space" => self.toggle_play(cx),
            "z" if cmd && k.modifiers.shift => self.redo(cx),
            "z" if cmd => self.undo(cx),
            "backspace" | "delete" => self.delete_selected(cx),
            "s" if !cmd => self.split_at_playhead(cx),
            "e" if cmd => self.export.open = true,
            "left" => self.seek(self.playhead - if k.modifiers.shift { 1.0 } else { 1.0 / 30.0 }, cx),
            "right" => self.seek(self.playhead + if k.modifiers.shift { 1.0 } else { 1.0 / 30.0 }, cx),
            "escape" => {
                if self.camera_ui.screen_crop {
                    self.camera_ui.screen_crop = false;
                } else if self.export.open && !self.export.running() {
                    self.export.open = false;
                } else {
                    self.clear_selection();
                }
            }
            "w" if cmd => window.remove_window(),
            _ => return,
        }
        self.menu = None;
        cx.stop_propagation();
        cx.notify();
    }

    fn on_drag_move(&mut self, ev: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.camera_drag_move(ev, cx) {
            return;
        }
        let Some(drag) = self.drag else { return };
        if !ev.dragging() {
            self.drag = None;
            self.trim_scale = None;
            cx.notify();
            return;
        }
        let b = self.timeline_bounds.get();
        if b.size.width <= px(1.) {
            return;
        }
        let frac = f64::from((ev.position.x - b.origin.x) / b.size.width).clamp(0.0, 1.0);
        let t = frac * self.view_duration();
        let tl = &self.project.timeline;
        let s = tl.to_source(t).map(|(_, s)| s).unwrap_or(t);
        match drag {
            TimelineDrag::Playhead => self.seek(t, cx),
            TimelineDrag::BlockMove { track, id, grab } => {
                let src_dur = tl.source_duration;
                self.edit("block-drag", cx, |p| {
                    if let Some((start, end)) = p.timeline.block_mut(track, id) {
                        let len = *end - *start;
                        *start = (s - grab).clamp(0.0, (src_dur - len).max(0.0));
                        *end = *start + len;
                    }
                });
            }
            TimelineDrag::BlockStart { track, id } => self.edit("block-drag", cx, |p| {
                if let Some((start, end)) = p.timeline.block_mut(track, id) {
                    *start = s.min(*end - 0.4).max(0.0);
                }
            }),
            TimelineDrag::BlockEnd { track, id } => {
                let src_dur = tl.source_duration;
                self.edit("block-drag", cx, |p| {
                    if let Some((start, end)) = p.timeline.block_mut(track, id) {
                        *end = s.max(*start + 0.4).min(src_dur);
                    }
                })
            }
            TimelineDrag::ClipStart { id, orig, anchor } | TimelineDrag::ClipEnd { id, orig, anchor } => {
                let is_start = matches!(drag, TimelineDrag::ClipStart { .. });
                let clips = tl.clips.clone();
                let src_dur = tl.source_duration;
                let Some(i) = clips.iter().position(|c| c.id == id) else { return };
                let c = clips[i];
                let v = orig + (t - anchor) * c.speed;
                self.edit("clip-trim", cx, |p| {
                    let cl = &mut p.timeline.clips[i];
                    if is_start {
                        let lo = if i > 0 && clips[i - 1].end <= c.start { clips[i - 1].end } else { 0.0 };
                        cl.start = v.clamp(lo, cl.end - 0.3);
                    } else {
                        let hi = clips.get(i + 1).filter(|n| n.start >= c.end).map(|n| n.start).unwrap_or(src_dur);
                        cl.end = v.clamp(cl.start + 0.3, hi);
                    }
                });
            }
        }
    }

    fn render_name(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let name = div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).px(px(8.)).py(px(4.)).rounded(px(7.));
        match &self.renaming {
            Some(r) => div().w(px(340.)).child(r.input.clone()).into_any_element(),
            None => name
                .id("project-name")
                .max_w(px(420.))
                .truncate()
                .border_1()
                .border_color(gpui::transparent_black())
                .cursor_text()
                .hover(|s| s.bg(c(CONTROL_BG)))
                .tooltip(tip("Rename"))
                .child(self.project.name.clone())
                .on_click(cx.listener(|this, _, window, cx| this.start_renaming(window, cx)))
                .into_any_element(),
        }
    }

    /// Whether the name changed.
    fn set_name(&mut self, name: String) -> bool {
        let name = name.trim();
        let changed = !name.is_empty() && name != self.project.name;
        if changed {
            self.project.name = name.to_string();
        }
        changed
    }

    /// Keep a name that is still being typed when the window closes or the app quits.
    fn keep_name(&mut self, cx: &App) {
        if let Some(r) = self.renaming.take() {
            self.save_scheduled |= self.set_name(r.input.read(cx).text().to_string());
        }
    }

    fn start_renaming(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| TextInput::new(self.project.name.clone(), cx).all_selected());
        let focus = input.read(cx).focus.clone();
        let events = cx.subscribe_in(&input, window, |this, _, ev: &InputEvent, window, cx| {
            this.finish_renaming(matches!(ev, InputEvent::Submit), window, cx);
        });
        let blur = cx.on_blur(&focus, window, |this, window, cx| this.finish_renaming(true, window, cx));
        focus.focus(window, cx);
        self.renaming = Some(Renaming { input, _subscriptions: [events, blur] });
        cx.notify();
    }

    fn finish_renaming(&mut self, keep: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(r) = self.renaming.take() else { return };
        if r.input.read(cx).focus.is_focused(window) {
            self.focus.clone().focus(window, cx);
        }
        if keep && self.set_name(r.input.read(cx).text().to_string()) {
            self.schedule_save(cx);
        }
        cx.notify();
    }

    fn render_topbar(&mut self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let can_undo = !self.undo.is_empty();
        let can_redo = !self.redo.is_empty();
        div()
            .h(px(52.))
            .flex_none()
            .flex()
            .items_center()
            .pl(px(if NATIVE_BUTTONS { 92. } else { 16. }))
            .pr(px(if NATIVE_BUTTONS { 14. } else { 0. }))
            .gap(px(8.))
            .border_b_1()
            .border_color(c(PANEL_BORDER))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(icon(Icon::Record).size(px(16.)).text_color(c(ACCENT_SOFT)))
                    .child(self.render_name(cx)),
            )
            .child(
                // Acts like a normal title bar.
                div()
                    .id("title-space")
                    .flex_1()
                    .h_full()
                    .when(!NATIVE_BUTTONS, |d| d.window_control_area(WindowControlArea::Drag))
                    .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, _| this.moving = true))
                    .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, _| this.moving = false))
                    .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, window, _| {
                        if std::mem::take(&mut this.moving) && ev.dragging() && !crate::platform::is_self_test() {
                            window.start_window_move();
                        }
                    }))
                    .on_click(|ev, window, _| {
                        if ev.click_count() == 2 {
                            window.titlebar_double_click();
                        }
                    }),
            )
            .child(
                top_icon("undo", Icon::Undo, can_undo).on_click(cx.listener(|this, _, _, cx| this.undo(cx))),
            )
            .child(
                top_icon("redo", Icon::Redo, can_redo).on_click(cx.listener(|this, _, _, cx| this.redo(cx))),
            )
            .child(self.render_presets(cx))
            .child(
                top_icon("folder", Icon::Folder, true).tooltip(tip(crate::platform::words::REVEAL)).on_click(cx.listener(|this, _, _, cx| {
                    this.save_now();
                    crate::platform::reveal(&this.dir);
                    cx.notify();
                })),
            )
            .child(div().w(px(6.)))
            .child(
                div()
                    .id("new-recording")
                    .flex()
                    .items_center()
                    .h(px(34.))
                    .px(px(14.))
                    .rounded(px(9.))
                    .bg(c(CONTROL_BG))
                    .hover(|s| s.bg(c(CONTROL_HOVER)))
                    .cursor_pointer()
                    .text_size(px(13.5))
                    .child("New recording")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.pause();
                        crate::recorder_ui::open_bar(cx);
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .id("export-open")
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .h(px(34.))
                    .px(px(16.))
                    .rounded(px(9.))
                    .bg(c(ACCENT))
                    .hover(|s| s.bg(c(ACCENT_DARK)))
                    .cursor_pointer()
                    .child(icon(Icon::Export).size(px(16.)).text_color(white(1.0)))
                    .child(div().text_size(px(13.5)).font_weight(FontWeight::SEMIBOLD).child("Export"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.export.open = true;
                        this.pause();
                        cx.notify();
                    })),
            )
            .children((!NATIVE_BUTTONS).then(|| window_buttons(window)))
    }

    fn render_presets(&mut self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let open = self.menu == Some(Menu::Presets);
        let rows: Vec<_> = self
            .presets
            .iter()
            .enumerate()
            .map(|(i, p)| {
                div()
                    .id(("preset", i))
                    .flex()
                    .items_center()
                    .justify_between()
                    .h(px(30.))
                    .pl(px(10.))
                    .pr(px(4.))
                    .rounded(px(7.))
                    .cursor_pointer()
                    .text_size(px(13.))
                    .hover(|s| s.bg(c(ACCENT)))
                    .child(p.name.clone())
                    .child(
                        div()
                            .id(("preset-x", i))
                            .p(px(5.))
                            .rounded(px(6.))
                            .hover(|s| s.bg(white(0.2)))
                            .child(icon(Icon::Trash).size(px(13.)).text_color(white(0.7)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                if i < this.presets.len() {
                                    this.presets.remove(i);
                                    this.save_presets();
                                }
                                cx.notify();
                            })),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.menu = None;
                        if let Some(p) = this.presets.get(i).cloned() {
                            this.edit("preset", cx, |pr| crate::presets::apply(&p, &mut pr.style));
                            this.load_faces(cx);
                        }
                    }))
            })
            .collect();
        let empty = rows.is_empty();
        div()
            .relative()
            .child(menu_button("menu-presets", Icon::Wand, "Presets", "").on_click(cx.listener(|this, _, _, cx| {
                this.menu = Some(Menu::Presets);
                cx.notify();
            })))
            .when(open, |d| {
                d.child(gpui::deferred(
                    menu_list(true)
                        .w(px(220.))
                        .when(empty, |d| {
                            d.child(
                                div()
                                    .px(px(10.))
                                    .py(px(8.))
                                    .text_size(px(12.))
                                    .text_color(c(TEXT_DIM))
                                    .child("Save how this video looks, then use it on other recordings."),
                            )
                        })
                        .children(rows)
                        .child(div().h(px(1.)).my(px(5.)).bg(white(0.1)))
                        .child(menu_item("Save current look", false).on_click(cx.listener(|this, _, _, cx| {
                            this.menu = None;
                            let name = crate::presets::next_name(&this.presets);
                            this.presets.push(crate::presets::Preset { name, style: this.project.style.clone() });
                            this.save_presets();
                            cx.notify();
                        })))
                        .on_mouse_down_out(cx.listener(Self::close_menu)),
                ))
            })
    }

    fn save_presets(&self) {
        if let Err(e) = crate::presets::save(&self.presets) {
            log::error!("saving presets: {e:#}");
        }
    }

    fn close_menu(&mut self, _: &gpui::MouseDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        cx.stop_propagation();
        cx.notify();
    }

    /// True while the person model loads in the background (seconds on Windows). Draws the preview again when it is
    /// ready, without holding up the window meanwhile.
    fn watch_cutout(&mut self, cx: &mut Context<Self>) -> bool {
        let loading = self.composer.as_ref().is_some_and(|c| c.person_loading());
        if loading && !self.cutout_loading {
            self.cutout_loading = true;
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_millis(150)).await;
                    let ready = this
                        .update(cx, |this, cx| {
                            if this.composer.as_ref().is_some_and(|c| c.person_loading()) {
                                return false;
                            }
                            this.cutout_loading = false;
                            this.frame_dirty = true;
                            cx.notify();
                            true
                        })
                        .unwrap_or(true);
                    if ready {
                        break;
                    }
                }
            })
            .detach();
        }
        loading
    }

    fn render_preview(&mut self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        self.ensure_frame();
        let aspect = self.project.style.aspect;
        let aspects = [
            AspectRatio::Auto,
            AspectRatio::Wide16x9,
            AspectRatio::Vertical9x16,
            AspectRatio::Square,
            AspectRatio::Classic4x3,
        ];
        let content = match (&self.error, self.preview.element()) {
            (Some(err), _) => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_color(c(TEXT_DIM))
                .child(err.clone())
                .into_any_element(),
            (None, Some(picture)) => picture,
            (None, None) => div().into_any_element(),
        };
        let content = if self.watch_cutout(cx) {
            let note = div().px(px(14.)).py(px(6.)).rounded_full().bg(black(0.7)).text_size(px(12.)).text_color(white(0.9));
            let note = div().absolute().top(px(12.)).left_0().right_0().flex().justify_center().child(note.child("Preparing the cutout…"));
            div().relative().size_full().child(content).child(note).into_any_element()
        } else {
            content
        };
        let content = self.camera_overlay(content, cx);
        let quality_name = |q: Quality| match q {
            Quality::Low => "Low",
            Quality::Standard => "Medium",
            Quality::High => "High",
        };
        let aspect_items = aspects.map(|a| {
            menu_item(a.label(), a == aspect).on_click(cx.listener(move |this, _, _, cx| {
                this.menu = None;
                this.edit("aspect", cx, |p| p.style.aspect = a);
            }))
        });
        let quality = self.quality;
        let quality_items = [Quality::High, Quality::Standard, Quality::Low].map(|q| {
            menu_item(quality_name(q), q == quality).on_click(cx.listener(move |this, _, _, cx| {
                this.menu = None;
                this.quality = q;
                this.frame_dirty = true;
                cx.notify();
            }))
        });
        let open = self.menu;
        let cropped = self.project.style.screen_crop != [0.0, 0.0, 1.0, 1.0];
        div()
            .flex_1()
            .min_h(px(200.))
            .min_w(px(0.))
            .flex()
            .flex_col()
            .child(
                div()
                    .h(px(46.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(px(24.))
                    .child(
                        div()
                            .relative()
                            .flex()
                            .gap(px(4.))
                            .child(menu_button("menu-aspect", Icon::Layout, "Frame", aspect.label()).on_click(cx.listener(|this, _, _, cx| {
                                this.menu = Some(Menu::Aspect);
                                cx.notify();
                            })))
                            .when(open == Some(Menu::Aspect), |d| {
                                d.child(gpui::deferred(menu_list(false).children(aspect_items).on_mouse_down_out(cx.listener(Self::close_menu))))
                            })
                            .child(
                                div()
                                    .id("screen-crop")
                                    .flex()
                                    .items_center()
                                    .gap(px(7.))
                                    .h(px(32.))
                                    .px(px(10.))
                                    .rounded(px(8.))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(white(0.07)))
                                    .child(icon(Icon::Crop).size(px(16.)).text_color(c(if cropped { ACCENT_SOFT } else { TEXT })))
                                    .child(div().text_size(px(13.)).child("Crop"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.pause();
                                        this.camera_ui.screen_crop = true;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .relative()
                            .child(menu_button("menu-quality", Icon::Sparkles, "Preview quality", quality_name(quality)).on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.menu = Some(Menu::Quality);
                                    cx.notify();
                                }),
                            ))
                            .when(open == Some(Menu::Quality), |d| {
                                d.child(gpui::deferred(menu_list(true).children(quality_items).on_mouse_down_out(cx.listener(Self::close_menu))))
                            }),
                    ),
            )
            .child(div().flex_1().min_h(px(100.)).px(px(24.)).pb(px(16.)).child(content))
    }
}

fn menu_button(id: &'static str, i: Icon, label: &'static str, value: &'static str) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(7.))
        .h(px(32.))
        .px(px(10.))
        .rounded(px(8.))
        .cursor_pointer()
        .hover(|s| s.bg(white(0.07)))
        .child(icon(i).size(px(16.)).text_color(c(TEXT)))
        .child(div().text_size(px(13.)).child(label))
        .child(div().text_size(px(13.)).text_color(c(TEXT_DIM)).child(value))
        .child(icon(Icon::ChevronDown).size(px(14.)).text_color(c(TEXT_DIM)))
}

fn menu_list(right: bool) -> gpui::Div {
    div()
        .absolute()
        .top(px(36.))
        .when(right, |d| d.right_0())
        .when(!right, |d| d.left_0())
        .w(px(180.))
        .p(px(5.))
        .rounded(px(11.))
        .bg(c(0x222226))
        .border_1()
        .border_color(white(0.1))
        .shadow_lg()
        .occlude()
        .flex()
        .flex_col()
}

fn menu_item(label: &'static str, active: bool) -> gpui::Stateful<gpui::Div> {
    div()
        .id(label)
        .flex()
        .items_center()
        .justify_between()
        .h(px(30.))
        .px(px(10.))
        .rounded(px(7.))
        .cursor_pointer()
        .text_size(px(13.))
        .hover(|s| s.bg(c(ACCENT)))
        .child(label)
        .when(active, |d| d.child(icon(Icon::Check).size(px(14.)).text_color(c(TEXT))))
}

fn top_icon(id: &'static str, i: Icon, enabled: bool) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .size(px(32.))
        .rounded(px(8.))
        .when(enabled, |d| d.cursor_pointer().hover(|s| s.bg(white(0.08))))
        .child(icon(i).size(px(17.)).text_color(if enabled { c(TEXT) } else { c(TEXT_FAINT) }))
}

/// macOS draws the buttons to close and resize the window itself.
const NATIVE_BUTTONS: bool = cfg!(target_os = "macos");

/// Minimize, maximize and close, as at the top right of every Windows window.
fn window_buttons(window: &Window) -> impl IntoElement + use<> {
    let button = |id: &'static str, glyph: &'static str, area: WindowControlArea| {
        let close = area == WindowControlArea::Close;
        div()
            .id(id)
            .flex()
            .items_center()
            .justify_center()
            .w(px(46.))
            .h_full()
            .text_size(px(10.))
            .font_family("Segoe MDL2 Assets")
            .hover(move |s| s.bg(if close { c(0xc42b1c) } else { white(0.08) }))
            .window_control_area(area)
            .child(glyph)
    };
    let max = if window.is_maximized() { "\u{e923}" } else { "\u{e922}" };
    div()
        .flex()
        .h_full()
        .ml(px(6.))
        .child(button("window-min", "\u{e921}", WindowControlArea::Min))
        .child(button("window-max", max, WindowControlArea::Max))
        .child(button("window-close", "\u{e8bb}", WindowControlArea::Close))
}

pub fn fmt_time(t: f64) -> String {
    let t = t.max(0.0);
    let m = (t / 60.0).floor() as u32;
    let s = t - m as f64 * 60.0;
    format!("{m}:{:05.2}", s)
}

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.focused_once {
            self.focus.focus(window, cx);
            self.focused_once = true;
            crate::platform::use_srgb(window);
        }
        let tl_bounds = self.timeline_bounds.clone();
        let topbar = self.render_topbar(window, cx);
        let preview = self.render_preview(cx);
        for old in self.camera_ui.stale.drain(..).chain(self.preview.stale.drain(..)) {
            let _ = window.drop_image(old);
        }
        let rail = inspector::rail(self, cx);
        let inspector = inspector::render(self, cx);
        let timeline = timeline_view::render(self, cx);
        let toolbar = timeline_view::toolbar(self, cx);
        let crop_sheet = camera_ui::screen_crop_sheet(self, cx);
        let sheet = export_sheet::render(self, cx);
        let _ = tl_bounds;
        div()
            .id("editor")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .on_mouse_move(cx.listener(Self::on_drag_move))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| {
                    this.end_camera_drag(cx);
                    if this.drag.take().is_some() {
                        this.trim_scale = None;
                        cx.notify();
                    }
                }),
            )
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .bg(c(EDITOR_BG))
            .text_color(c(TEXT))
            .text_size(px(13.))
            .child(topbar)
            .child(
                div()
                    .flex_1()
                    .min_h(px(200.))
                    .flex()
                    .child(toolbar)
                    .child(preview)
                    .child(rail)
                    .child(inspector),
            )
            .child(timeline)
            .children(crop_sheet)
            .children(sheet)
            .child(canvas(|_, _, _| (), |_, _, _, _| ()).absolute().size_0())
    }
}
