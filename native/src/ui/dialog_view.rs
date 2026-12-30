//! The modal dialog: draws a [`Form`], owns the keyboard while it is open and answers through a channel, so async
//! code can ask and wait. Dialogs asked for while one is open wait their turn.
use super::editor_element::hex;
use super::features::action_button;
use super::text_field::{FieldEvent, TextField};
use super::text_input::{field_keeps, field_keys, FieldKey, FocusInput};
use crate::editor::Motion;
use crate::form::{step_choice, Answers, Form, Input};
use crate::state::EditCmd;
use crate::theme::Theme;
use futures::channel::oneshot;
use gpui::prelude::*;
use gpui::{div, px, relative, App, Bounds, Context, Entity, FocusHandle, Focusable, KeyDownEvent, MouseButton, Pixels, ScrollHandle, SharedString, Stateful, Subscription, UTF16Selection, Window};
use std::collections::VecDeque;
use std::ops::Range;

type Reply = oneshot::Sender<Option<Answers>>;

struct Open {
    form: Form,
    /// One per form field; `None` for check boxes and choices.
    inputs: Vec<Option<Entity<TextField>>>,
    /// Index of the field with the keyboard; `fields.len()` is the dialog itself (nothing to type in).
    at: usize,
    reply: Reply,
    _events: Vec<Subscription>,
}

pub struct DialogView {
    pub theme: Theme,
    focus_handle: FocusHandle,
    workbench_focus: FocusHandle,
    open: Option<Open>,
    waiting: VecDeque<(Form, Reply)>,
    needs_focus: bool,
    /// Who had the keyboard before the dialog, to give it back.
    back: Option<FocusHandle>,
    /// The fields scroll when the window is too low for them; the buttons stay in view.
    scroll: ScrollHandle,
    _intercept: Subscription,
}

impl DialogView {
    pub fn new(workbench_focus: FocusHandle, theme: Theme, cx: &mut Context<Self>) -> Self {
        let view = cx.entity().downgrade();
        let intercept = cx.intercept_keystrokes(move |e, window, cx| {
            // the dialog is modal: workbench shortcuts do nothing until it is answered
            let modal = view.upgrade().is_some_and(|v| v.read(cx).has_keyboard(window, cx));
            if modal && !field_keeps(&e.keystroke, cfg!(target_os = "macos")) {
                cx.stop_propagation();
            }
        });
        Self { theme, focus_handle: cx.focus_handle(), workbench_focus, open: None, waiting: VecDeque::new(), needs_focus: false, back: None, scroll: ScrollHandle::new(), _intercept: intercept }
    }

    fn has_keyboard(&self, window: &Window, cx: &App) -> bool {
        let Some(o) = &self.open else { return false };
        self.focus_handle.is_focused(window) || o.inputs.iter().flatten().any(|f| f.focus_handle(cx).is_focused(window))
    }

    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    /// The form being shown (its text fields' current contents are in their own views).
    pub fn form(&self) -> Option<&Form> {
        self.open.as_ref().map(|o| &o.form)
    }

    /// Show a form. The receiver gets `None` when the user cancels.
    pub fn ask(&mut self, form: Form, cx: &mut Context<Self>) -> oneshot::Receiver<Option<Answers>> {
        let (tx, rx) = oneshot::channel();
        self.waiting.push_back((form, tx));
        self.show_next(cx);
        rx
    }

    fn show_next(&mut self, cx: &mut Context<Self>) {
        if self.open.is_some() {
            return;
        }
        let Some((form, reply)) = self.waiting.pop_front() else { return };
        let theme = self.theme;
        let mut events = vec![];
        let inputs: Vec<Option<Entity<TextField>>> = form
            .fields
            .iter()
            .map(|f| {
                matches!(f.input, Input::Text | Input::Area | Input::Secret).then(|| {
                    let e = cx.new(|cx| {
                        let mut t = TextField::new(None, theme, cx);
                        t.secret = f.input == Input::Secret;
                        t.multiline = f.input == Input::Area;
                        t.placeholder = SharedString::from(f.placeholder.clone());
                        t.cols = 66;
                        t.set_text(&f.value, cx);
                        t
                    });
                    events.push(cx.subscribe(&e, |d: &mut Self, _, ev: &FieldEvent, cx| match ev {
                        FieldEvent::Submit => d.finish(true, cx),
                        FieldEvent::Cancel => d.finish(false, cx),
                        FieldEvent::Next => d.step(true, cx),
                        FieldEvent::Previous => d.step(false, cx),
                        FieldEvent::Changed | FieldEvent::Up | FieldEvent::Down | FieldEvent::Blur => {}
                    }));
                    e
                })
            })
            .collect();
        let at = inputs.iter().position(Option::is_some).unwrap_or(0);
        self.open = Some(Open { form, inputs, at, reply, _events: events });
        self.needs_focus = true;
        cx.notify();
    }

    /// Hand the keyboard back to the workbench at the next frame (for callers without a window).
    pub fn return_focus(&mut self, cx: &mut Context<Self>) {
        self.back = None;
        self.needs_focus = true;
        cx.notify();
    }

    fn step(&mut self, forward: bool, cx: &mut Context<Self>) {
        if let Some(o) = self.open.as_mut().filter(|o| !o.form.fields.is_empty()) {
            let n = o.form.fields.len();
            o.at = if forward { (o.at + 1) % n } else { (o.at + n - 1) % n };
            self.scroll.scroll_to_item(o.at);
            self.needs_focus = true;
            cx.notify();
        }
    }

    /// Answer the open dialog.
    pub fn finish(&mut self, accept: bool, cx: &mut Context<Self>) {
        let Some(o) = self.open.take() else { return };
        let answers = accept.then(|| {
            let mut a = o.form.answers();
            for (f, input) in o.form.fields.iter().zip(&o.inputs) {
                if let Some(i) = input {
                    a.0.insert(f.id, i.read(cx).text());
                }
            }
            a
        });
        // the asking task may be gone (window closing); then nobody needs the answer
        let _ = o.reply.send(answers);
        self.needs_focus = true;
        self.show_next(cx);
        cx.notify();
    }

    /// Fill in a field by id, as typing or clicking would.
    pub fn set(&mut self, id: &str, value: &str, cx: &mut Context<Self>) {
        let Some(o) = &mut self.open else { return };
        let Some(i) = o.form.fields.iter().position(|f| f.id == id) else { return };
        match &o.inputs[i] {
            Some(e) => e.update(cx, |t, cx| t.set_text(value, cx)),
            None => o.form.fields[i].value = value.to_string(),
        }
        cx.notify();
    }

    /// Change the check box or choice at `i`: Space toggles, arrows move through the options.
    fn change(&mut self, i: usize, forward: bool, cx: &mut Context<Self>) {
        if let Some(f) = self.open.as_mut().and_then(|o| o.form.fields.get_mut(i)) {
            match f.input {
                Input::Check => f.value = (f.value != "true").to_string(),
                Input::Choice => f.value = step_choice(&f.options, &f.value, forward),
                Input::Text | Input::Area | Input::Secret => {}
            }
        }
        cx.notify();
    }

    fn key(&mut self, key: FieldKey, _: &mut Window, cx: &mut Context<Self>) {
        let at = self.open.as_ref().map_or(0, |o| o.at);
        let choice = self.open.as_ref().and_then(|o| o.form.fields.get(at)).is_some_and(|f| f.input == Input::Choice);
        match key {
            FieldKey::Edit(EditCmd::Enter | EditCmd::ShiftEnter) => self.finish(true, cx),
            FieldKey::Edit(EditCmd::Escape) => self.finish(false, cx),
            FieldKey::Edit(EditCmd::Tab) => self.step(true, cx),
            FieldKey::Edit(EditCmd::Outdent) => self.step(false, cx),
            FieldKey::Edit(EditCmd::Move(Motion::Down | Motion::Right, _)) if choice => self.change(at, true, cx),
            FieldKey::Edit(EditCmd::Move(Motion::Up | Motion::Left, _)) if choice => self.change(at, false, cx),
            _ => {}
        }
    }

    fn field(&self, i: usize, o: &Open, focused: bool, t: &Theme, cx: &mut Context<Self>) -> gpui::Div {
        let f = &o.form.fields[i];
        let active = focused && o.at == i;
        let ring = if active { hex(t.accent) } else { hex(t.border) };
        let mut col = div().flex().flex_col().gap_1();
        match f.input {
            Input::Text | Input::Area | Input::Secret => {
                col = col.child(div().text_size(px(12.)).text_color(hex(t.muted)).child(f.label.clone())).children(o.inputs[i].clone());
            }
            Input::Check => {
                let on = f.value == "true";
                col = col.child(
                    div()
                        .id(("dialog-check", i))
                        .debug_selector(|| format!("dialog-{}", f.id))
                        .flex()
                        .items_center()
                        .gap_2()
                        .cursor_pointer()
                        .child(div().size(px(14.)).flex_none().flex().items_center().justify_center().rounded_sm().border_1().border_color(ring).bg(hex(t.input_bg)).text_size(px(11.)).child(if on { "✓" } else { "" }))
                        .child(f.label.clone())
                        .on_click(cx.listener(move |d, _, _, cx| d.change(i, true, cx))),
                );
            }
            Input::Choice => {
                let options = f.options.iter().enumerate().map(|(k, (value, label))| {
                    let on = *value == f.value;
                    let v = value.clone();
                    div()
                        .id(("dialog-option", i * 1000 + k))
                        .px_2()
                        .py(px(2.))
                        .rounded_sm()
                        .cursor_pointer()
                        .when(on, |d| d.bg(hex(t.selection)))
                        .hover(|d| d.bg(hex(t.hover)))
                        .child(label.clone())
                        .on_click(cx.listener(move |d, _, _, cx| {
                            if let Some(f) = d.open.as_mut().and_then(|o| o.form.fields.get_mut(i)) {
                                f.value = v.clone();
                            }
                            cx.notify();
                        }))
                });
                let mut list = div().id(("dialog-choice", i)).p_1().flex().border_1().border_color(ring).rounded_sm();
                // a few short options sit side by side, a long list scrolls
                list = if f.options.len() <= 3 { list.gap_1().flex_wrap() } else { list.flex_col().max_h(px(220.)).overflow_y_scroll() };
                col = col.when(!f.label.is_empty(), |d| d.child(div().text_size(px(12.)).text_color(hex(t.muted)).child(f.label.clone()))).child(list.children(options));
            }
        }
        col.when(!f.hint.is_empty(), |d| d.child(div().text_size(px(11.)).text_color(hex(t.muted)).child(f.hint.clone())))
    }

    fn panel(&self, o: &Open, focused: bool, t: &Theme, cx: &mut Context<Self>) -> Stateful<gpui::Div> {
        let fields: Vec<_> = (0..o.form.fields.len()).map(|i| self.field(i, o, focused, t, cx)).collect();
        div()
            .id("dialog")
            .track_focus(&self.focus_handle)
            .w(px(540.))
            .max_h(relative(0.9))
            .mt(px(32.))
            .p_4()
            .flex()
            .flex_col()
            .gap_3()
            .bg(hex(t.sidebar_bg))
            .border_1()
            .border_color(hex(t.border))
            .rounded_md()
            .shadow_lg()
            .text_size(px(13.))
            .text_color(hex(t.fg))
            .child(div().text_size(px(15.)).font_weight(gpui::FontWeight::BOLD).child(o.form.title.clone()))
            .children(o.form.detail.iter().map(|d| div().text_size(px(12.)).child(d.clone())))
            .when(!o.form.warning.is_empty(), |d| d.child(div().text_size(px(12.)).text_color(hex(t.error)).child(o.form.warning.clone())))
            .child(div().id("dialog-fields").flex_1().min_h_0().overflow_y_scroll().track_scroll(&self.scroll).flex().flex_col().gap_3().children(fields.into_iter().map(|f| f.flex_none())))
            .child(
                div()
                    .flex_none()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(action_button("dialog-cancel", "Cancel", false, t).on_click(cx.listener(|d, _, _, cx| d.finish(false, cx))))
                    .child(action_button("dialog-ok", o.form.ok.clone(), true, t).on_click(cx.listener(|d, _, _, cx| d.finish(true, cx)))),
            )
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_key_down(cx.listener(|d, e: &KeyDownEvent, w, cx| {
                if e.keystroke.key == "space" && d.focus_handle.is_focused(w) {
                    let at = d.open.as_ref().map_or(0, |o| o.at);
                    d.change(at, true, cx);
                    cx.stop_propagation();
                }
            }))
    }
}

impl Focusable for DialogView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for DialogView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if std::mem::take(&mut self.needs_focus) {
            if self.open.is_some() && self.back.is_none() {
                self.back = window.focused(cx);
            }
            let target = match &self.open {
                Some(o) => o.inputs.get(o.at).cloned().flatten().map_or_else(|| self.focus_handle.clone(), |f| f.focus_handle(cx)),
                None => self.back.take().unwrap_or_else(|| self.workbench_focus.clone()),
            };
            window.defer(cx, move |w, cx| w.focus(&target, cx));
        }
        let t = self.theme;
        let focused = self.focus_handle.is_focused(window);
        let Some(o) = &self.open else { return div() };
        let panel = field_keys(self.panel(o, focused, &t, cx), cx, Self::key);
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .justify_center()
            .items_start()
            .occlude()
            .child(FocusInput { view: cx.entity(), focus: self.focus_handle.clone() })
            .child(panel)
    }
}

/// Typed characters while no text field has the keyboard go nowhere (instead of into the document underneath).
impl gpui::EntityInputHandler for DialogView {
    fn text_for_range(&mut self, _: Range<usize>, _: &mut Option<Range<usize>>, _: &mut Window, _: &mut Context<Self>) -> Option<String> {
        None
    }
    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        Some(UTF16Selection { range: 0..0, reversed: false })
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        None
    }
    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {}
    fn replace_text_in_range(&mut self, _: Option<Range<usize>>, _: &str, _: &mut Window, _: &mut Context<Self>) {}
    fn replace_and_mark_text_in_range(&mut self, _: Option<Range<usize>>, _: &str, _: Option<Range<usize>>, _: &mut Window, _: &mut Context<Self>) {}
    fn bounds_for_range(&mut self, _: Range<usize>, element: Bounds<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<Bounds<Pixels>> {
        Some(element)
    }
    fn character_index_for_point(&mut self, _: gpui::Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        None
    }
}
