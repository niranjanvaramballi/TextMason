//! Questions on Linux, where GPUI has no message box of the system and its own stand-in cuts long lines and ignores the
//! keyboard.
use super::editor_element::hex;
use super::workbench::Workbench;
use crate::theme::Theme;
use gpui::prelude::*;
use gpui::{div, px, rgba, App, Context, Entity, EventEmitter, FocusHandle, Focusable, KeyDownEvent, PromptButton, PromptHandle, PromptLevel, PromptResponse, RenderablePromptHandle, SharedString, Window};

pub struct Question {
    message: SharedString,
    detail: Option<SharedString>,
    buttons: Vec<SharedString>,
    chosen: usize,
    focus: FocusHandle,
    workbench: Option<Entity<Workbench>>,
}

/// For `App::set_prompt_builder`.
pub fn build(level: PromptLevel, message: &str, detail: Option<&str>, buttons: &[PromptButton], handle: PromptHandle, window: &mut Window, cx: &mut App) -> RenderablePromptHandle {
    let workbench = window.root::<Workbench>().flatten();
    let view = cx.new(|cx| Question {
        message: message.to_string().into(),
        detail: detail.filter(|d| !d.is_empty()).map(|d| d.to_string().into()),
        buttons: buttons.iter().map(|b| b.label().clone()).collect(),
        // questions of the services come unasked, perhaps while the user types: Enter must not agree to anything
        chosen: if matches!(level, PromptLevel::Info) { buttons.len().saturating_sub(1) } else { 0 },
        focus: cx.focus_handle(),
        workbench,
    });
    handle.with_view(view, window, cx)
}

impl Question {
    fn key(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let n = self.buttons.len().max(1);
        match e.keystroke.key.as_str() {
            "enter" | "space" => cx.emit(PromptResponse(self.chosen)),
            // the last button is the one that changes nothing
            "escape" => cx.emit(PromptResponse(n - 1)),
            "tab" if e.keystroke.modifiers.shift => self.chosen = (self.chosen + n - 1) % n,
            "left" | "up" => self.chosen = (self.chosen + n - 1) % n,
            "tab" | "right" | "down" => self.chosen = (self.chosen + 1) % n,
            _ => {}
        }
        cx.stop_propagation();
        cx.notify();
    }
}

impl Render for Question {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.workbench.as_ref().map_or_else(Theme::dark, |w| w.read(cx).state.theme);
        let buttons = self.buttons.iter().enumerate().map(|(i, label)| {
            let chosen = i == self.chosen;
            div()
                .id(i)
                .px_3()
                .py_1()
                .rounded_sm()
                .border_1()
                .border_color(hex(if chosen { t.accent } else { t.border }))
                .bg(hex(if chosen { t.hover } else { t.input_bg }))
                .cursor_pointer()
                .child(label.clone())
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.emit(PromptResponse(i));
                    cx.stop_propagation();
                }))
        });
        let card = div()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .w(px(460.))
            .max_w_full()
            .p_4()
            .flex()
            .flex_col()
            .gap_3()
            .rounded_lg()
            .border_1()
            .border_color(hex(t.border))
            .bg(hex(t.sidebar_bg))
            .text_color(hex(t.fg))
            // the question is not drawn inside the workbench, which sets the font for everything else
            .font_family(super::panes::ui_font(cx))
            .text_size(px(13.))
            .child(div().w_full().text_size(px(15.)).child(self.message.clone()))
            .children(self.detail.clone().map(|d| div().w_full().text_color(hex(t.muted)).child(d)))
            .child(div().flex().flex_wrap().justify_end().gap_2().children(buttons));
        div().size_full().absolute().top_0().left_0().occlude().cursor_default().bg(rgba(0x00000080)).flex().items_center().justify_center().child(card)
    }
}

impl EventEmitter<PromptResponse> for Question {}

impl Focusable for Question {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}
