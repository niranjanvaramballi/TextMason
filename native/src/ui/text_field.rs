//! One text box as a view of its own: focus, typing, IME, clipboard, masking and wrapping. The settings screen, the
//! AI message box, the marketplace search and every dialog field are [`TextField`]s; their owners subscribe to
//! [`FieldEvent`].
use super::editor_element::{hex, mono_font};
use super::text_input::{apply_field_key, chars_to_utf16, field_keeps, field_keys, replace_in_field, utf16_to_chars, FieldKey, FocusInput};
use crate::editor::{EditorModel, Motion};
use crate::form::{visible_slice, wrap_rows};
use crate::state::EditCmd;
use crate::theme::Theme;
use gpui::prelude::*;
use gpui::{div, px, App, Bounds, Context, EventEmitter, FocusHandle, Focusable, MouseButton, Pixels, SharedString, Subscription, UTF16Selection, Window};
use std::ops::Range;

const FONT_SIZE: f32 = 12.0;
const ROW: f32 = 17.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldEvent {
    Changed,
    Submit,
    Cancel,
    Next,
    Previous,
    /// The arrow keys in a field of one line.
    Up,
    Down,
    Blur,
}

pub struct TextField {
    pub model: EditorModel,
    pub theme: Theme,
    pub placeholder: SharedString,
    pub secret: bool,
    /// Several rows; Enter submits and Shift+Enter starts a new line.
    pub multiline: bool,
    /// Width in characters, for wrapping and for keeping the caret in view.
    pub cols: usize,
    /// Code, paths and patterns; otherwise the font of the rest of the app.
    pub mono: bool,
    focus_handle: FocusHandle,
    needs_focus: bool,
    blur: Option<Subscription>,
    _intercept: Option<Subscription>,
}

impl EventEmitter<FieldEvent> for TextField {}

impl TextField {
    /// `workbench_focus` gets the keyboard when a workbench shortcut (command palette, Go to File …) is pressed in
    /// the field; dialogs pass `None` and keep it.
    pub fn new(workbench_focus: Option<FocusHandle>, theme: Theme, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle();
        let intercept = workbench_focus.map(|back| {
            let me = focus_handle.clone();
            cx.intercept_keystrokes(move |e, window, cx| {
                if me.is_focused(window) && !field_keeps(&e.keystroke, crate::keymap::MAC) {
                    window.focus(&back, cx);
                }
            })
        });
        Self { model: EditorModel::default(), theme, placeholder: SharedString::default(), secret: false, multiline: false, cols: 60, mono: true, focus_handle, needs_focus: false, blur: None, _intercept: intercept }
    }

    pub fn text(&self) -> String {
        self.model.text()
    }

    pub fn set_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.model = EditorModel::new(text);
        self.model.move_carets(Motion::DocEnd, false);
        cx.notify();
    }

    /// Take the keyboard at the next frame (callers often have no window at hand).
    pub fn focus_soon(&mut self, cx: &mut Context<Self>) {
        self.needs_focus = true;
        cx.notify();
    }

    fn key(&mut self, key: FieldKey, _: &mut Window, cx: &mut Context<Self>) {
        match key {
            FieldKey::Edit(EditCmd::Enter) => cx.emit(FieldEvent::Submit),
            FieldKey::Edit(EditCmd::ShiftEnter) if !self.multiline => cx.emit(FieldEvent::Submit),
            FieldKey::Edit(EditCmd::Escape) => cx.emit(FieldEvent::Cancel),
            FieldKey::Edit(EditCmd::Tab) => cx.emit(FieldEvent::Next),
            FieldKey::Edit(EditCmd::Outdent) => cx.emit(FieldEvent::Previous),
            FieldKey::Copy | FieldKey::Cut if self.secret => {}
            other => {
                match other {
                    FieldKey::Edit(EditCmd::Move(Motion::Up, false)) if !self.multiline => cx.emit(FieldEvent::Up),
                    FieldKey::Edit(EditCmd::Move(Motion::Down, false)) if !self.multiline => cx.emit(FieldEvent::Down),
                    _ => {}
                }
                let before = self.model.version();
                apply_field_key(&mut self.model, other, self.multiline, cx);
                if self.model.version() != before {
                    cx.emit(FieldEvent::Changed);
                }
            }
        }
        cx.notify();
    }
}

impl Focusable for TextField {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for TextField {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.blur.is_none() {
            let fh = self.focus_handle.clone();
            self.blur = Some(cx.on_blur(&fh, window, |_, _, cx| cx.emit(FieldEvent::Blur)));
        }
        if std::mem::take(&mut self.needs_focus) {
            let fh = self.focus_handle.clone();
            window.defer(cx, move |w, cx| w.focus(&fh, cx));
        }
        let t = self.theme;
        let focused = self.focus_handle.is_focused(window);
        let real = self.model.text();
        let text: Vec<char> = if self.secret { real.chars().map(|_| '•').collect() } else { real.chars().collect() };
        let sel = self.model.primary();
        let (a, b, caret) = (sel.start().min(text.len()), sel.end().min(text.len()), sel.head.min(text.len()));
        let rows = if self.multiline { wrap_rows(&text, self.cols) } else { vec![visible_slice(text.len(), if focused { caret } else { 0 }, self.cols)] };
        let part = |r: Range<usize>| text[r].iter().collect::<String>();
        let bar = || div().flex_none().w(px(1.5)).h(px(15.)).bg(hex(t.cursor));
        let mut caret_drawn = !focused || a != b;
        let mut lines = vec![];
        for (k, r) in rows.iter().enumerate() {
            // at a soft wrap the caret belongs to the start of the next row, not the end of this one
            let here = !caret_drawn && r.start <= caret && (caret < r.end || (caret == r.end && rows.get(k + 1).is_none_or(|n| n.start > caret)));
            let (sa, sb) = (a.clamp(r.start, r.end), b.clamp(r.start, r.end));
            let mut row = div().h(px(ROW)).flex().items_center().whitespace_nowrap().overflow_hidden();
            if here {
                caret_drawn = true;
                row = row.child(part(r.start..caret)).child(bar()).child(part(caret..r.end));
            } else {
                row = row.child(part(r.start..sa)).child(div().bg(hex(t.selection)).child(part(sa..sb))).child(part(sb..r.end));
            }
            if text.is_empty() {
                row = row.child(div().min_w_0().truncate().text_color(hex(t.muted)).child(self.placeholder.clone()));
            }
            lines.push(row);
        }
        field_keys(
            div()
                .id("text-field")
                .track_focus(&self.focus_handle)
                .w_full()
                .px_2()
                .py(px(3.))
                .flex()
                .flex_col()
                .overflow_hidden()
                .cursor(gpui::CursorStyle::IBeam)
                .bg(hex(t.input_bg))
                .border_1()
                .border_color(if focused { hex(t.accent) } else { hex(t.border) })
                .rounded_sm()
                .when(self.mono, |d| d.font(mono_font()))
                .text_color(hex(t.fg))
                .text_size(px(FONT_SIZE))
                .when(self.multiline, |d| d.min_h(px(ROW * 3. + 8.)))
                .child(FocusInput { view: cx.entity(), focus: self.focus_handle.clone() })
                .children(lines)
                .on_mouse_down(MouseButton::Left, cx.listener(|f, _, w, cx| {
                    cx.stop_propagation();
                    w.focus(&f.focus_handle, cx);
                    cx.notify();
                })),
            cx,
            Self::key,
        )
    }
}

impl gpui::EntityInputHandler for TextField {
    fn text_for_range(&mut self, range: Range<usize>, adjusted: &mut Option<Range<usize>>, _: &mut Window, _: &mut Context<Self>) -> Option<String> {
        if self.secret {
            return None;
        }
        let chars = utf16_to_chars(&self.model, range);
        *adjusted = Some(chars_to_utf16(&self.model, chars.clone()));
        Some(self.model.slice(chars))
    }
    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        let s = self.model.primary();
        Some(UTF16Selection { range: chars_to_utf16(&self.model, s.range()), reversed: s.reversed() })
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        None
    }
    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {}
    fn replace_text_in_range(&mut self, range: Option<Range<usize>>, text: &str, _: &mut Window, cx: &mut Context<Self>) {
        replace_in_field(&mut self.model, range, text, self.multiline);
        cx.emit(FieldEvent::Changed);
        cx.notify();
    }
    /// The input method shows its own composition; the field gets the committed text.
    fn replace_and_mark_text_in_range(&mut self, _: Option<Range<usize>>, _: &str, _: Option<Range<usize>>, _: &mut Window, _: &mut Context<Self>) {}
    fn bounds_for_range(&mut self, _: Range<usize>, element: Bounds<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<Bounds<Pixels>> {
        Some(element)
    }
    fn character_index_for_point(&mut self, _: gpui::Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        None
    }
}
