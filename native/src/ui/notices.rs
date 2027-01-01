//! Messages with buttons in the lower right corner, for questions that must not interrupt typing: from extensions and
//! language servers. An unanswered one goes away after half a minute.
use super::editor_element::hex;
use super::features::action_button;
use super::workbench::Workbench;
use crate::theme::Theme;
use futures::channel::oneshot;
use gpui::prelude::*;
use gpui::{div, px, Context, Div};
use std::time::Duration;

const STAYS: Duration = Duration::from_secs(30);

pub struct Notice {
    pub id: u64,
    pub text: String,
    pub error: bool,
    pub buttons: Vec<String>,
    reply: oneshot::Sender<Option<usize>>,
}

#[derive(Default)]
pub struct Notices {
    pub open: Vec<Notice>,
    next: u64,
}

impl Workbench {
    /// Show a message; the receiver gets the number of the button, or `None` when it was dismissed or timed out.
    pub fn notice(&mut self, text: String, error: bool, buttons: Vec<String>, cx: &mut Context<Self>) -> oneshot::Receiver<Option<usize>> {
        let (reply, rx) = oneshot::channel();
        let n = &mut self.tools.notices;
        n.next += 1;
        let id = n.next;
        n.open.push(Notice { id, text, error, buttons, reply });
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(STAYS).await;
            let _ = this.update(cx, |w, cx| w.answer_notice(id, None, cx));
        })
        .detach();
        cx.notify();
        rx
    }

    pub fn answer_notice(&mut self, id: u64, button: Option<usize>, cx: &mut Context<Self>) {
        let open = &mut self.tools.notices.open;
        if let Some(i) = open.iter().position(|n| n.id == id) {
            // the one who asked may be gone
            let _ = open.remove(i).reply.send(button);
            cx.notify();
        }
    }

    pub(super) fn notices_view(&self, t: &Theme, cx: &mut Context<Self>) -> Option<Div> {
        let open = &self.tools.notices.open;
        if open.is_empty() {
            return None;
        }
        let cards = open.iter().map(|n| {
            let id = n.id;
            let buttons = n.buttons.iter().enumerate().map(|(i, b)| action_button(format!("notice-{b}"), b.clone(), i == 0, t).on_click(cx.listener(move |w, _, _, cx| w.answer_notice(id, Some(i), cx))));
            div()
                .occlude()
                .w(px(380.))
                .p_3()
                .flex()
                .flex_col()
                .gap_2()
                .bg(hex(t.sidebar_bg))
                .border_1()
                .border_color(hex(if n.error { t.error } else { t.border }))
                .rounded_md()
                .shadow_lg()
                .text_size(px(12.))
                .child(n.text.clone())
                .child(div().flex().flex_wrap().justify_end().gap_2().children(buttons).child(action_button("notice-dismiss", "Dismiss", false, t).on_click(cx.listener(move |w, _, _, cx| w.answer_notice(id, None, cx)))))
        });
        Some(div().absolute().right(px(16.)).bottom(px(36.)).flex().flex_col().gap_2().children(cards))
    }
}
