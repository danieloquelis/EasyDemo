//! Export sheet: format options, progress and result.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Duration;

use easydemo_engine::export::{ExportOptions, export};
use easydemo_engine::media::writer::VideoCodec;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement,
    Styled, div, prelude::*, px, relative,
};

use super::Editor;
use crate::icons::{Icon, icon};
use crate::theme::*;
use crate::widgets::{section_label, segmented};

const HEIGHTS: [u32; 4] = [720, 1080, 1440, 2160];
const HEIGHT_LABELS: [&str; 4] = ["720p", "1080p", "1440p", "4K"];
const FPS: [u32; 2] = [30, 60];

pub struct ExportState {
    pub open: bool,
    pub height_idx: usize,
    pub fps_idx: usize,
    pub hevc: bool,
    job: Option<Job>,
    pub result: Option<Result<PathBuf, String>>,
}

impl Default for ExportState {
    fn default() -> Self {
        Self { open: false, height_idx: 1, fps_idx: 1, hevc: false, job: None, result: None }
    }
}

struct Job {
    progress: Arc<AtomicU32>,
    cancel: Arc<AtomicBool>,
}

impl ExportState {
    /// Preselect the smallest size that keeps the recording's own resolution.
    pub fn for_recording(width: u32, height: u32) -> Self {
        // Padding takes part of the frame, so ask for a bit more than the recording.
        let wanted = (width.min(height) as f64 * 1.12) as u32;
        let height_idx = HEIGHTS.iter().position(|h| *h >= wanted).unwrap_or(HEIGHTS.len() - 1).max(1);
        Self { height_idx, ..Self::default() }
    }

    pub fn running(&self) -> bool {
        self.job.is_some()
    }

    fn progress(&self) -> f32 {
        self.job.as_ref().map(|j| f32::from_bits(j.progress.load(Ordering::Relaxed))).unwrap_or(0.0)
    }
}

impl Editor {
    pub fn start_export(&mut self, cx: &mut Context<Self>) {
        if self.export.running() {
            return;
        }
        let name = sanitize(&self.project.name);
        if let Some(out) = std::env::var_os("EASYDEMO_EXPORT_TO") {
            self.run_export(PathBuf::from(out), cx);
            return;
        }
        let dir = dirs_movies();
        let rx = cx.prompt_for_new_path(&dir, Some(&format!("{name}.mp4")));
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(path))) = rx.await {
                let _ = this.update(cx, |this, cx| this.run_export(path, cx));
            }
        })
        .detach();
    }

    fn run_export(&mut self, out: PathBuf, cx: &mut Context<Self>) {
        let out = if out.extension().is_none() { out.with_extension("mp4") } else { out };
        let opts = ExportOptions {
            out: out.clone(),
            height: HEIGHTS[self.export.height_idx.min(3)],
            fps: FPS[self.export.fps_idx.min(1)],
            codec: if self.export.hevc { VideoCodec::Hevc } else { VideoCodec::H264 },
            quality: 0.2,
        };
        let progress = Arc::new(AtomicU32::new(0f32.to_bits()));
        let cancel = Arc::new(AtomicBool::new(false));
        self.export.job = Some(Job { progress: progress.clone(), cancel: cancel.clone() });
        self.export.result = None;
        self.pause();
        let dir = self.dir.clone();
        let project = self.project.clone();
        let (done_tx, done_rx) = std::sync::mpsc::channel::<Result<PathBuf, String>>();
        std::thread::Builder::new()
            .name("export".into())
            .spawn(move || {
                let started = std::time::Instant::now();
                let r = export(&dir, &project, &opts, |p| {
                    progress.store(p.to_bits(), Ordering::Relaxed);
                    !cancel.load(Ordering::Relaxed)
                });
                log::info!("export finished in {:.1}s: {:?}", started.elapsed().as_secs_f32(), r.as_ref().err());
                let _ = done_tx.send(r.map(|_| opts.out.clone()).map_err(|e| format!("{e:#}")));
            })
            .ok();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(100)).await;
                let done = done_rx.try_recv().ok();
                let alive = this
                    .update(cx, |this, cx| {
                        if let Some(r) = done.clone() {
                            this.export.job = None;
                            this.export.result = Some(r);
                        }
                        cx.notify();
                    })
                    .is_ok();
                if done.is_some() || !alive {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }
}

fn dirs_movies() -> PathBuf {
    std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Movies")).unwrap_or_else(|| PathBuf::from("/tmp"))
}

fn sanitize(s: &str) -> String {
    s.chars().map(|c| if c == '/' || c == ':' { '-' } else { c }).collect()
}

fn button(id: &'static str, label: &'static str, primary: bool) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .h(px(34.))
        .px(px(16.))
        .rounded(px(9.))
        .cursor_pointer()
        .text_size(px(13.))
        .font_weight(FontWeight::MEDIUM)
        .when(primary, |d| d.bg(c(ACCENT)).hover(|s| s.bg(c(ACCENT_DARK))))
        .when(!primary, |d| d.bg(c(CONTROL_BG)).hover(|s| s.bg(c(CONTROL_HOVER))))
        .child(label)
}

pub fn render(ed: &mut Editor, cx: &mut Context<Editor>) -> Option<AnyElement> {
    if !ed.export.open {
        return None;
    }
    let st = &ed.export;
    let layout_note = {
        let r = &ed.project.recording;
        let l = easydemo_core::layout::output_layout(r.width, r.height, &ed.project.style, r.has_camera, HEIGHTS[st.height_idx]);
        format!("{} × {} · {} fps · {}", l.width, l.height, FPS[st.fps_idx], if st.hevc { "HEVC" } else { "H.264" })
    };

    let body: AnyElement = if let Some(_job) = &st.job {
        let p = st.progress();
        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(div().text_size(px(13.)).text_color(c(TEXT_DIM)).child(format!("Exporting… {:.0}%", p * 100.0)))
            .child(
                div()
                    .h(px(8.))
                    .rounded(px(4.))
                    .bg(white(0.08))
                    .child(div().h_full().rounded(px(4.)).bg(c(ACCENT)).w(relative(p.clamp(0.0, 1.0)))),
            )
            .child(div().flex().justify_end().child(button("export-cancel", "Cancel", false).on_click(cx.listener(
                |this, _, _, cx| {
                    if let Some(j) = &this.export.job {
                        j.cancel.store(true, Ordering::Relaxed);
                    }
                    cx.notify();
                },
            ))))
            .into_any_element()
    } else if let Some(result) = &st.result {
        match result {
            Ok(path) => {
                let p = path.clone();
                let p2 = path.clone();
                div()
                    .flex()
                    .flex_col()
                    .gap(px(14.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(icon(Icon::Check).size(px(18.)).text_color(c(0x34d399)))
                            .child(div().text_size(px(14.)).child("Export complete")),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(c(TEXT_DIM))
                            .overflow_hidden()
                            .child(path.to_string_lossy().to_string()),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(px(8.))
                            .child(button("export-close", "Done", false).on_click(cx.listener(|this, _, _, cx| {
                                this.export.open = false;
                                this.export.result = None;
                                cx.notify();
                            })))
                            .child(button("export-open-file", "Open", false).on_click(move |_, _, cx| {
                                cx.open_with_system(&p2);
                            }))
                            .child(button("export-reveal", "Show in Finder", true).on_click(move |_, _, cx| {
                                cx.reveal_path(&p);
                            })),
                    )
                    .into_any_element()
            }
            Err(e) => div()
                .flex()
                .flex_col()
                .gap(px(14.))
                .child(div().text_size(px(14.)).text_color(c(0xff8a80)).child("Export failed"))
                .child(div().text_size(px(12.)).text_color(c(TEXT_DIM)).child(e.clone()))
                .child(div().flex().justify_end().child(button("export-back", "Back", false).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.export.result = None;
                        cx.notify();
                    },
                ))))
                .into_any_element(),
        }
    } else {
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(section_label("Resolution"))
            .child(segmented(
                "exp-height",
                &HEIGHT_LABELS,
                st.height_idx,
                Editor::handler(cx, |this, i: usize, cx| {
                    this.export.height_idx = i;
                    cx.notify();
                }),
                false,
            ))
            .child(section_label("Frame rate"))
            .child(segmented(
                "exp-fps",
                &["30 fps", "60 fps"],
                st.fps_idx,
                Editor::handler(cx, |this, i: usize, cx| {
                    this.export.fps_idx = i;
                    cx.notify();
                }),
                false,
            ))
            .child(section_label("Format"))
            .child(segmented(
                "exp-codec",
                &["MP4 · H.264", "MP4 · HEVC"],
                if st.hevc { 1 } else { 0 },
                Editor::handler(cx, |this, i: usize, cx| {
                    this.export.hevc = i == 1;
                    cx.notify();
                }),
                false,
            ))
            .child(div().pt(px(4.)).text_size(px(12.)).text_color(c(TEXT_DIM)).child(layout_note))
            .child(
                div()
                    .pt(px(6.))
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(button("export-cancel-sheet", "Cancel", false).on_click(cx.listener(|this, _, _, cx| {
                        this.export.open = false;
                        cx.notify();
                    })))
                    .child(button("export-go", "Export", true).on_click(cx.listener(|this, _, _, cx| this.start_export(cx)))),
            )
            .into_any_element()
    };

    Some(
        div()
            .id("export-scrim")
            .occlude()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .bg(black(0.55))
            .flex()
            .items_center()
            .justify_center()
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .id("export-sheet")
                    .w(px(440.))
                    .p(px(22.))
                    .rounded(px(16.))
                    .bg(c(0x1b1b1f))
                    .border_1()
                    .border_color(white(0.1))
                    .shadow_lg()
                    .flex()
                    .flex_col()
                    .gap(px(16.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .child(icon(Icon::Export).size(px(18.)).text_color(c(ACCENT_SOFT)))
                            .child(div().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).child("Export video")),
                    )
                    .child(body),
            )
            .into_any_element(),
    )
}
