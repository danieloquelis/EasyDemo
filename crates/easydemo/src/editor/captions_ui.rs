//! Captions panel: making them from the recorded sound, how they look, and correcting the words.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::time::Duration;

use easydemo_core::captions::{Cue, Transcript};
use easydemo_core::project::ProjectPaths;
use easydemo_core::style::{CaptionLength, CaptionLook, CaptionStyle, Rgba as CoreRgba};
use easydemo_engine::transcribe;
use gpui::{
    AnyElement, Context, Entity, FontWeight, InteractiveElement, IntoElement, ParentElement, ScrollStrategy,
    StatefulInteractiveElement, Styled, Subscription, UniformListScrollHandle, Window, div, prelude::*, px, relative,
    uniform_list,
};

use super::Editor;
use super::inspector::{grid, swatch, toggle_line};
use crate::icons::{Icon, icon};
use crate::text_input::{InputEvent, TextInput};
use crate::theme::*;
use crate::widgets::{divider, hint, labeled_slider, section_label, segmented};

const HIGHLIGHTS: [u32; 6] = [0xFFB054, 0xFFE066, 0x7FE08A, 0x7FC4FF, 0xFF8A75, 0xFFFFFF];

/// Shared with the thread that listens to the recording.
#[derive(Default)]
struct Job {
    /// Thousandths.
    progress: AtomicU32,
    cancel: AtomicBool,
}

struct Editing {
    /// Words `first..last` of the transcript.
    words: (usize, usize),
    input: Entity<TextInput>,
    _subscriptions: [Subscription; 2],
}

#[derive(Default)]
pub struct CaptionsUi {
    /// Languages this Mac can recognize; None until loaded.
    languages: Option<Vec<(String, String)>>,
    loading: bool,
    language: Option<String>,
    choosing: bool,
    job: Option<Arc<Job>>,
    message: Option<String>,
    /// macOS doesn't let us recognize speech.
    denied: bool,
    editing: Option<Editing>,
    list: UniformListScrollHandle,
    /// Row last scrolled to during playback.
    row: Option<usize>,
}

impl CaptionsUi {
    pub fn stop_editing(&mut self) {
        self.editing = None;
    }

    pub fn is_typing(&self, window: &Window, cx: &gpui::App) -> bool {
        self.editing.as_ref().is_some_and(|e| e.input.read(cx).focus.is_focused(window))
    }
}

impl Drop for CaptionsUi {
    fn drop(&mut self) {
        if let Some(j) = &self.job {
            j.cancel.store(true, Relaxed);
        }
    }
}

impl Editor {
    fn load_languages(&mut self, cx: &mut Context<Self>) {
        if self.captions.loading || self.captions.languages.is_some() {
            return;
        }
        self.captions.loading = true;
        let work = cx.background_executor().spawn(async {
            let all = transcribe::languages();
            let first = transcribe::default_language(&all);
            (all, first)
        });
        cx.spawn(async move |this, cx| {
            let (all, first) = work.await;
            let _ = this.update(cx, |this, cx| {
                this.captions.loading = false;
                let used = this.project.transcript.as_ref().map(|t| t.language.clone());
                this.captions.language = used.filter(|u| all.iter().any(|l| l.0 == *u)).or(first);
                this.captions.languages = Some(all);
                cx.notify();
            });
        })
        .detach();
    }

    /// Listen to the recording and turn it into captions.
    pub fn make_captions(&mut self, cx: &mut Context<Self>) {
        let Some(lang) = self.captions.language.clone() else { return };
        if self.captions.job.is_some() {
            return;
        }
        self.pause();
        let job = Arc::new(Job::default());
        self.captions.job = Some(job.clone());
        self.captions.message = None;
        self.captions.denied = false;
        self.captions.stop_editing();
        let paths = ProjectPaths::new(&self.dir);
        let (j, l) = (job.clone(), lang.clone());
        let work = cx.background_executor().spawn(async move {
            if !transcribe::request_permission() {
                return None;
            }
            Some(transcribe::transcribe(&paths, &l, |p| {
                j.progress.store((p * 1000.0) as u32, Relaxed);
                !j.cancel.load(Relaxed)
            }))
        });
        cx.spawn({
            let job = job.clone();
            async move |this, cx| {
                let result = work.await;
                let _ = this.update(cx, |this, cx| {
                    // Another run may have started after this one was cancelled.
                    if !this.captions.job.as_ref().is_some_and(|j| Arc::ptr_eq(j, &job)) {
                        return;
                    }
                    this.captions.job = None;
                    match result {
                        None => this.captions.denied = true,
                        Some(Ok(words)) if words.is_empty() => {
                            this.captions.message = Some("No speech was found in this recording.".into());
                        }
                        Some(Ok(words)) => {
                            log::info!("captions: {} words", words.len());
                            this.edit("captions-made", cx, |p| {
                                p.transcript = Some(Arc::new(Transcript { language: lang, words }));
                                p.style.captions.visible = true;
                            });
                        }
                        Some(Err(e)) => {
                            log::warn!("captions: {e:#}");
                            this.captions.message = Some(format!("Couldn't make captions: {e}"));
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
        // Move the progress bar.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(100)).await;
                let running = this.update(cx, |this, cx| {
                    cx.notify();
                    this.captions.job.as_ref().is_some_and(|j| Arc::ptr_eq(j, &job))
                });
                if !running.unwrap_or(false) {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    fn cancel_captions(&mut self, cx: &mut Context<Self>) {
        if let Some(j) = self.captions.job.take() {
            j.cancel.store(true, Relaxed);
        }
        cx.notify();
    }

    fn cues(&mut self) -> Arc<Vec<Cue>> {
        let Some(l) = self.output_layout() else { return Arc::default() };
        self.composer.as_mut().map(|c| c.cues(&l)).unwrap_or_default()
    }

    /// Edit the caption at source time `s`, and show it in the preview.
    pub fn edit_caption(&mut self, s: f64, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_caption(true, window, cx);
        self.pause();
        let cues = self.cues();
        let Some(cue) = cues.iter().rev().find(|c| c.start <= s + 1e-6).copied() else { return };
        let Some(t) = self.project.transcript.clone() else { return };
        // The middle of the first word is surely inside the video.
        let first = &t.words[cue.first];
        if let Some(at) = self.project.timeline.to_output((first.start + first.end) / 2.0) {
            self.seek(at, cx);
        }
        let input = cx.new(|cx| TextInput::new(t.text(&cue), cx));
        let focus = input.read(cx).focus.clone();
        let events = cx.subscribe_in(&input, window, |this, _, ev: &InputEvent, window, cx| {
            this.finish_caption(matches!(ev, InputEvent::Submit), window, cx);
        });
        let blur = cx.on_blur(&focus, window, |this, window, cx| this.finish_caption(true, window, cx));
        focus.focus(window, cx);
        self.captions.editing = Some(Editing { words: (cue.first, cue.last), input, _subscriptions: [events, blur] });
        cx.notify();
    }

    fn finish_caption(&mut self, keep: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(e) = self.captions.editing.take() else { return };
        if e.input.read(cx).focus.is_focused(window) {
            self.focus.clone().focus(window, cx);
        }
        let text = e.input.read(cx).text().to_string();
        let (first, last) = e.words;
        let same = self.project.transcript.as_ref().is_none_or(|t| {
            t.words.get(first..last).is_none_or(|w| w.iter().map(|w| w.text.as_str()).eq(text.split_whitespace()))
        });
        if keep && !same {
            self.last_edit = None;
            self.edit("caption-text", cx, |p| {
                if let Some(t) = &mut p.transcript {
                    Arc::make_mut(t).set_text(first, last, &text);
                }
            });
        }
        cx.notify();
    }
}

fn button(id: &'static str, label: &str, main: bool) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .gap(px(8.))
        .h(px(36.))
        .rounded(px(9.))
        .cursor_pointer()
        .text_size(px(13.))
        .font_weight(if main { FontWeight::SEMIBOLD } else { FontWeight::NORMAL })
        .bg(c(if main { ACCENT } else { CONTROL_BG }))
        .hover(move |s| s.bg(c(if main { ACCENT_DARK } else { CONTROL_HOVER })))
        .child(label.to_string())
}

/// Language, the button that starts, and progress.
fn maker(ed: &mut Editor, again: bool, cx: &mut Context<Editor>) -> gpui::Div {
    ed.load_languages(cx);
    let ui = &ed.captions;
    let col = div().flex().flex_col().gap(px(12.));
    if let Some(job) = &ui.job {
        let p = job.progress.load(Relaxed) as f32 / 1000.0;
        return col
            .child(div().text_size(px(13.)).child(format!("Listening to your recording… {:.0}%", p * 100.0)))
            .child(
                div().w_full().h(px(6.)).rounded(px(3.)).bg(white(0.12)).child(
                    div().h_full().rounded(px(3.)).bg(c(ACCENT)).w(relative(p.max(0.02))),
                ),
            )
            .child(button("captions-cancel", "Cancel", false).on_click(cx.listener(|this, _, _, cx| this.cancel_captions(cx))));
    }
    if ui.denied {
        return col
            .child(hint("EasyDemo isn't allowed to recognize speech. Turn it on in System Settings, then try again."))
            .child(button("captions-settings", crate::platform::words::OPEN_SETTINGS, true).on_click(|_, _, _| crate::platform::open_speech_settings()))
            .child(button("captions-retry", "Try again", false).on_click(cx.listener(|this, _, _, cx| this.make_captions(cx))));
    }
    let Some(all) = &ui.languages else { return col.child(hint("Looking for languages…")) };
    if all.is_empty() {
        return col.child(hint("This Mac has no language for captions yet. Turn on Dictation in System Settings › Keyboard to get one."));
    }
    let name = all.iter().find(|l| Some(&l.0) == ui.language.as_ref()).map(|l| l.1.clone()).unwrap_or_default();
    let choosing = ui.choosing;
    let rows: Vec<_> = if choosing { all.clone() } else { Vec::new() }
        .into_iter()
        .enumerate()
        .map(|(i, (id, label))| {
            let on = Some(&id) == ui.language.as_ref();
            div()
                .id(("caption-language", i))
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
                .when(on, |d| d.child(icon(Icon::Check).size(px(14.)).text_color(c(TEXT))))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.captions.language = Some(id.clone());
                    this.captions.choosing = false;
                    cx.notify();
                }))
        })
        .collect();
    let message = ui.message.clone();
    col.child(section_label("Spoken language"))
        .child(
            div()
                .rounded(px(9.))
                .bg(c(CONTROL_BG))
                .child(
                    div()
                        .id("caption-languages")
                        .flex()
                        .items_center()
                        .justify_between()
                        .h(px(36.))
                        .px(px(12.))
                        .cursor_pointer()
                        .text_size(px(13.))
                        .child(name)
                        .child(icon(Icon::ChevronDown).size(px(14.)).text_color(c(TEXT_DIM)))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.captions.choosing = !this.captions.choosing;
                            cx.notify();
                        })),
                )
                .when(choosing, |d| {
                    d.child(div().flex().flex_col().p(px(5.)).border_t_1().border_color(white(0.08)).children(rows))
                }),
        )
        .when(choosing, |d| d.child(hint("To get more languages, add them for Dictation in System Settings › Keyboard.")))
        .child(
            button("captions-make", if again { "Make captions again" } else { "Make captions" }, !again)
                .on_click(cx.listener(|this, _, _, cx| this.make_captions(cx))),
        )
        .when(again, |d| d.child(hint("This replaces your corrections. You can undo it.")))
        .children(message.map(|m| div().text_size(px(12.5)).text_color(c(CORAL_SOFT)).child(m)))
}

fn time_label(s: f64) -> String {
    format!("{}:{:02}", s as u64 / 60, s as u64 % 60)
}

/// The captions in order; click one to go there and correct it.
fn cue_list(ed: &mut Editor, cx: &mut Context<Editor>) -> AnyElement {
    let cues = ed.cues();
    let now = ed.source_time();
    let current = cues.iter().position(|c| now >= c.start && now < c.end);
    if ed.is_playing() && current.is_some() && current != ed.captions.row {
        ed.captions.row = current;
        ed.captions.list.scroll_to_item(current.unwrap_or(0), ScrollStrategy::Center);
    }
    let two = ed.project.style.captions.length == CaptionLength::TwoLines;
    let (row_h, lines) = if two { (px(66.), 3) } else { (px(48.), 2) };
    let rows = cx.processor(move |this: &mut Editor, range: std::ops::Range<usize>, _, cx| {
        let Some(t) = this.project.transcript.clone() else { return Vec::new() };
        range
            .filter_map(|i| cues.get(i).map(|c| (i, *c)))
            .map(|(i, cue)| {
                let at = this.project.timeline.to_output((t.words[cue.first].start + t.words[cue.first].end) / 2.0).unwrap_or(0.0);
                let editing = this.captions.editing.as_ref().filter(|e| e.words.0 == cue.first).map(|e| e.input.clone());
                let on = current == Some(i);
                div()
                    .id(("cue", i))
                    .h(row_h)
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(8.))
                    .rounded(px(8.))
                    .when(on, |d| d.bg(white(0.08)))
                    .child(div().w(px(34.)).flex_none().text_size(px(11.5)).text_color(c(if on { ACCENT_SOFT } else { TEXT_DIM })).child(time_label(at)))
                    .map(|d| match editing {
                        Some(input) => d.child(div().flex_1().min_w(px(0.)).child(input)),
                        None => d
                            .cursor_pointer()
                            .hover(|s| s.bg(white(0.06)))
                            .child(div().flex_1().min_w(px(0.)).text_size(px(13.)).line_height(px(17.)).line_clamp(lines).child(t.text(&cue)))
                            .on_click(cx.listener(move |this, _, window, cx| this.edit_caption(cue.start, window, cx))),
                    })
            })
            .collect::<Vec<_>>()
    });
    let n = ed.cues().len();
    let height = (row_h * n as f32).min(px(240.));
    div()
        .p(px(4.))
        .rounded(px(10.))
        .bg(black(0.22))
        .child(uniform_list("cues", n, rows).track_scroll(&ed.captions.list).h(height).w_full())
        .into_any_element()
}

pub fn panel(ed: &mut Editor, cx: &mut Context<Editor>) -> AnyElement {
    let r = &ed.project.recording;
    let col = div().flex().flex_col().gap(px(18.));
    if !r.has_mic && !r.has_system_audio {
        return col.child(hint("This recording has no sound, so there is nothing to caption.")).into_any_element();
    }
    if ed.project.transcript.is_none() {
        return col
            .child(hint(crate::platform::words::CAPTIONS_INTRO))
            .when(transcribe::needs_download(), |c| {
                c.child(hint("The first time, EasyDemo downloads a speech model (190 MB) from Hugging Face. After that, captions work offline."))
            })
            .child(maker(ed, false, cx))
            .into_any_element();
    }
    let st = ed.project.style.captions.clone();
    let def = CaptionStyle::default();
    let list = cue_list(ed, cx);
    let color = st.highlight_color.to_hex();
    let colors: Vec<_> = HIGHLIGHTS
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let v = *v;
            swatch(("caption-color", i), v == color).h(px(34.)).bg(c(v)).on_click(cx.listener(move |this, _, _, cx| {
                this.edit("caption-color", cx, |p| p.style.captions.highlight_color = CoreRgba::hex(v));
            }))
        })
        .collect();
    let moved = (st.x, st.y) != (def.x, def.y);
    col.child(toggle_line(
        "captions-on",
        "Show captions",
        st.visible,
        Editor::handler(cx, |this, v: bool, cx| this.edit("captions-on", cx, |p| p.style.captions.visible = v)),
    ))
    .child(section_label("Text"))
    .child(list)
    .child(hint("Click a caption to correct it. Return saves, Esc goes back."))
    .child(divider())
    .child(section_label("Words at a time"))
    .child(segmented(
        "caption-length",
        &["A few", "One line", "Two lines"],
        st.length as usize,
        Editor::handler(cx, |this, i: usize, cx| {
            this.captions.stop_editing();
            let v = [CaptionLength::Short, CaptionLength::Line, CaptionLength::TwoLines][i.min(2)];
            this.edit("caption-length", cx, |p| p.style.captions.length = v)
        }),
        false,
    ))
    .child(section_label("Look"))
    .child(segmented(
        "caption-look",
        &["Box", "Shadow"],
        st.look as usize,
        Editor::handler(cx, |this, i: usize, cx| {
            let v = [CaptionLook::Box, CaptionLook::Shadow][i.min(1)];
            this.edit("caption-look", cx, |p| p.style.captions.look = v)
        }),
        false,
    ))
    .child(labeled_slider(
        "caption-size",
        "Size",
        st.size,
        20.0,
        90.0,
        def.size,
        Editor::handler(cx, |this, v: f32, cx| {
            this.captions.stop_editing();
            this.edit("caption-size", cx, |p| p.style.captions.size = v)
        }),
    ))
    .child(toggle_line(
        "caption-highlight",
        "Highlight the spoken word",
        st.highlight,
        Editor::handler(cx, |this, v: bool, cx| this.edit("caption-highlight", cx, |p| p.style.captions.highlight = v)),
    ))
    .when(st.highlight, |d| d.child(grid(colors, 6)))
    .child(hint("Drag the caption in the preview to move it."))
    .when(moved, |d| {
        d.child(button("caption-home", "Move back to the bottom", false).on_click(cx.listener(|this, _, _, cx| {
            this.edit("caption-home", cx, |p| {
                let d = CaptionStyle::default();
                (p.style.captions.x, p.style.captions.y) = (d.x, d.y);
            })
        })))
    })
    .child(divider())
    .child(maker(ed, true, cx))
    .into_any_element()
}
