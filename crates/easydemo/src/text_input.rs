//! One-line text field with selection, clipboard and accents (input methods).

use std::ops::Range;

use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, ElementId, ElementInputHandler, Entity, EntityInputHandler,
    EventEmitter, FocusHandle, GlobalElementId, KeyDownEvent, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, PaintQuad, Pixels, Point, ShapedLine, SharedString, Style, TextRun, UTF16Selection, UnderlineStyle,
    Window, div, fill, point, prelude::*, px, relative, size,
};
use unicode_segmentation::UnicodeSegmentation;

use crate::theme::*;

pub enum InputEvent {
    /// Return was pressed.
    Submit,
    /// Escape was pressed.
    Cancel,
}

pub struct TextInput {
    pub focus: FocusHandle,
    text: SharedString,
    selection: Range<usize>,
    reversed: bool,
    /// Text still being composed, e.g. an accent waiting for its letter.
    marked: Option<Range<usize>>,
    line: Option<ShapedLine>,
    /// Where the text starts, including how far it is scrolled.
    origin: Point<Pixels>,
    scroll: Pixels,
    selecting: bool,
}

impl EventEmitter<InputEvent> for TextInput {}

impl TextInput {
    pub fn new(text: String, cx: &mut Context<Self>) -> Self {
        let end = text.len();
        Self {
            focus: cx.focus_handle(),
            text: text.into(),
            selection: end..end,
            reversed: false,
            marked: None,
            line: None,
            origin: Point::default(),
            scroll: px(0.),
            selecting: false,
        }
    }

    /// Typing replaces everything.
    pub fn all_selected(mut self) -> Self {
        self.selection = 0..self.text.len();
        self
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    fn caret(&self) -> usize {
        if self.reversed { self.selection.start } else { self.selection.end }
    }

    /// Move the caret; `extend` keeps the other end of the selection.
    fn go(&mut self, to: usize, extend: bool, cx: &mut Context<Self>) {
        if extend {
            let anchor = if self.reversed { self.selection.end } else { self.selection.start };
            self.reversed = to < anchor;
            self.selection = anchor.min(to)..anchor.max(to);
        } else {
            self.reversed = false;
            self.selection = to..to;
        }
        cx.notify();
    }

    fn before(&self, at: usize, word: bool) -> usize {
        let t = &self.text[..at];
        let last = if word { t.unicode_word_indices().next_back() } else { t.grapheme_indices(true).next_back() };
        last.map_or(0, |(i, _)| i)
    }

    fn after(&self, at: usize, word: bool) -> usize {
        let t = &self.text[at..];
        let first = if word { t.unicode_word_indices().next() } else { t.grapheme_indices(true).next() };
        first.map_or(self.text.len(), |(i, s)| at + i + s.len())
    }

    fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.marked.is_some() {
            return; // the input method decides
        }
        let m = ev.keystroke.modifiers;
        let cmd = m.secondary(cx);
        // Windows moves by words with Ctrl, macOS with ⌥. Only macOS has a key for the whole line.
        let mac = cfg!(target_os = "macos");
        let (line, word) = (mac && cmd, if mac { m.alt } else { cmd });
        let empty = self.selection.is_empty();
        match ev.keystroke.key.as_str() {
            "enter" => cx.emit(InputEvent::Submit),
            "escape" => cx.emit(InputEvent::Cancel),
            "left" if line => self.go(0, m.shift, cx),
            "right" if line => self.go(self.text.len(), m.shift, cx),
            "home" | "up" => self.go(0, m.shift, cx),
            "end" | "down" => self.go(self.text.len(), m.shift, cx),
            "left" if !empty && !m.shift => self.go(self.selection.start, false, cx),
            "right" if !empty && !m.shift => self.go(self.selection.end, false, cx),
            "left" => self.go(self.before(self.caret(), word), m.shift, cx),
            "right" => self.go(self.after(self.caret(), word), m.shift, cx),
            "backspace" | "delete" => {
                if empty {
                    let to = match ev.keystroke.key.as_str() {
                        "backspace" if line => 0,
                        "backspace" => self.before(self.caret(), word),
                        _ => self.after(self.caret(), word),
                    };
                    self.go(to, true, cx);
                }
                self.replace_text_in_range(None, "", window, cx);
            }
            "a" if cmd => {
                self.selection = 0..self.text.len();
                self.reversed = false;
                cx.notify();
            }
            k @ ("c" | "x") if cmd => {
                if !empty {
                    cx.write_to_clipboard(ClipboardItem::new_string(self.text[self.selection.clone()].to_string()));
                    if k == "x" {
                        self.replace_text_in_range(None, "", window, cx);
                    }
                }
            }
            "v" if cmd => {
                if let Some(t) = cx.read_from_clipboard().and_then(|i| i.text()) {
                    self.replace_text_in_range(None, &t.replace(['\n', '\r'], " "), window, cx);
                }
            }
            // Letters continue to the input method.
            _ => return,
        }
        cx.stop_propagation();
    }

    fn index_at(&self, x: Pixels) -> usize {
        self.line.as_ref().map_or(0, |l| l.closest_index_for_x(x - self.origin.x)).min(self.text.len())
    }

    fn from_utf16(&self, r: &Range<usize>) -> Range<usize> {
        let at = |n: usize| {
            let mut units = 0;
            self.text.char_indices().find(|(_, c)| {
                let here = units >= n;
                units += c.len_utf16();
                here
            })
            .map_or(self.text.len(), |(i, _)| i)
        };
        at(r.start)..at(r.end)
    }

    fn to_utf16(&self, r: &Range<usize>) -> Range<usize> {
        let at = |n: usize| self.text[..n].encode_utf16().count();
        at(r.start)..at(r.end)
    }

    fn replace(&mut self, range: Option<Range<usize>>, new: &str) -> usize {
        let r = range.map(|r| self.from_utf16(&r)).or(self.marked.take()).unwrap_or(self.selection.clone());
        self.text = format!("{}{new}{}", &self.text[..r.start], &self.text[r.end..]).into();
        self.selection = r.start + new.len()..r.start + new.len();
        self.reversed = false;
        r.start
    }
}

impl EntityInputHandler for TextInput {
    fn text_for_range(&mut self, range: Range<usize>, actual: &mut Option<Range<usize>>, _: &mut Window, _: &mut Context<Self>) -> Option<String> {
        let r = self.from_utf16(&range);
        actual.replace(self.to_utf16(&r));
        Some(self.text[r].to_string())
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        Some(UTF16Selection { range: self.to_utf16(&self.selection), reversed: self.reversed })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.as_ref().map(|r| self.to_utf16(r))
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        cx.notify();
    }

    fn replace_text_in_range(&mut self, range: Option<Range<usize>>, new: &str, _: &mut Window, cx: &mut Context<Self>) {
        self.replace(range, new);
        self.marked = None;
        cx.notify();
    }

    fn replace_and_mark_text_in_range(&mut self, range: Option<Range<usize>>, new: &str, select: Option<Range<usize>>, _: &mut Window, cx: &mut Context<Self>) {
        let start = self.replace(range, new);
        self.marked = (!new.is_empty()).then(|| start..start + new.len());
        if let Some(s) = select {
            let base = self.text[..start].encode_utf16().count();
            self.selection = self.from_utf16(&(base + s.start..base + s.end));
        }
        cx.notify();
    }

    fn bounds_for_range(&mut self, range: Range<usize>, bounds: Bounds<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<Bounds<Pixels>> {
        let r = self.from_utf16(&range);
        let l = self.line.as_ref()?;
        Some(Bounds::from_corners(
            point(self.origin.x + l.x_for_index(r.start), bounds.top()),
            point(self.origin.x + l.x_for_index(r.end), bounds.bottom()),
        ))
    }

    fn character_index_for_point(&mut self, p: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.to_utf16(&(0..self.index_at(p.x))).end)
    }
}

struct Line(Entity<TextInput>);

struct Drawn {
    line: ShapedLine,
    origin: Point<Pixels>,
    mark: PaintQuad,
}

impl Element for Line {
    type RequestLayoutState = ();
    type PrepaintState = Drawn;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&gpui::InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = window.line_height().into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&gpui::InspectorElementId>, b: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) -> Drawn {
        let style = window.text_style();
        let (text, marked, selection, caret, mut scroll) = {
            let i = self.0.read(cx);
            (i.text.clone(), i.marked.clone(), i.selection.clone(), i.caret(), i.scroll)
        };
        let run = |len, underline| TextRun { len, font: style.font(), color: style.color, background_color: None, underline, strikethrough: None };
        let runs: Vec<TextRun> = match marked {
            Some(m) => {
                let line = UnderlineStyle { color: Some(style.color), thickness: px(1.), wavy: false };
                vec![run(m.start, None), run(m.end - m.start, Some(line)), run(text.len() - m.end, None)]
            }
            None => vec![run(text.len(), None)],
        };
        let runs: Vec<TextRun> = runs.into_iter().filter(|r| r.len > 0).collect();
        let line = window.text_system().shape_line(text, style.font_size.to_pixels(window.rem_size()), &runs, None);
        // Keep the caret in view.
        let x = line.x_for_index(caret);
        let room = b.size.width - px(3.);
        scroll = scroll.min(x).max(x - room).min((line.width() - room).max(px(0.))).max(px(0.));
        let origin = point(b.left() - scroll, b.top());
        let mark = if selection.is_empty() {
            fill(Bounds::new(point(origin.x + x, b.top() + px(1.)), size(px(1.5), b.size.height - px(2.))), c(ACCENT_SOFT))
        } else {
            let (from, to) = (line.x_for_index(selection.start), line.x_for_index(selection.end));
            fill(Bounds::from_corners(point(origin.x + from, b.top()), point(origin.x + to, b.bottom())), ca(ACCENT, 0.45))
        };
        self.0.update(cx, |i, _| i.scroll = scroll);
        Drawn { line, origin, mark }
    }

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&gpui::InspectorElementId>, b: Bounds<Pixels>, _: &mut (), d: &mut Drawn, window: &mut Window, cx: &mut App) {
        let focus = self.0.read(cx).focus.clone();
        window.handle_input(&focus, ElementInputHandler::new(b, self.0.clone()), cx);
        if focus.is_focused(window) {
            window.paint_quad(d.mark.clone());
        }
        let _ = d.line.paint(d.origin, window.line_height(), gpui::TextAlign::Left, None, window, cx);
        let (line, origin) = (d.line.clone(), d.origin);
        self.0.update(cx, |i, _| (i.line, i.origin) = (Some(line), origin));
    }
}

impl Render for TextInput {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("text-input")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .cursor(CursorStyle::IBeam)
            .w_full()
            .px(px(8.))
            .py(px(5.))
            .rounded(px(7.))
            .bg(black(0.35))
            .border_1()
            .border_color(c(ACCENT))
            .line_height(px(18.))
            .text_size(px(13.))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    this.focus.clone().focus(window, cx);
                    this.selecting = true;
                    if ev.click_count == 2 {
                        this.selection = 0..this.text.len();
                        this.reversed = false;
                        this.selecting = false;
                        cx.notify();
                    } else {
                        this.go(this.index_at(ev.position.x), ev.modifiers.shift, cx);
                    }
                    cx.stop_propagation();
                }),
            )
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                if this.selecting && ev.dragging() {
                    this.go(this.index_at(ev.position.x), true, cx);
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _: &MouseUpEvent, _, _| this.selecting = false))
            .on_mouse_up_out(MouseButton::Left, cx.listener(|this, _: &MouseUpEvent, _, _| this.selecting = false))
            .child(div().w_full().overflow_hidden().child(Line(cx.entity())))
    }
}
