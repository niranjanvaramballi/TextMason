//! The plan of an interactive rebase: an action for every commit, in the order they are applied. Keys: P R E S F D
//! choose the action of the selected commit, Alt+Up and Alt+Down move it.
use super::actions::{MoveLineDown, MoveLineUp};
use super::diff_pane::{bar, tool};
use super::editor_element::{hex, mono_font};
use super::panes;
use super::text_input::{field_keys, FieldKey};
use super::workbench::Workbench;
use crate::editor::Motion;
use crate::scm::refs::{short, Action, Step};
use crate::state::EditCmd;
use gpui::prelude::*;
use gpui::{div, px, App, Context, FocusHandle, Focusable, FontWeight, KeyDownEvent, MouseButton, WeakEntity, Window};

pub struct RebasePane {
    wb: WeakEntity<Workbench>,
    base: String,
    pub steps: Vec<Step>,
    pub selected: usize,
    focus_handle: FocusHandle,
}

impl RebasePane {
    pub fn new(wb: WeakEntity<Workbench>, base: String, steps: Vec<Step>, cx: &mut Context<Self>) -> Self {
        Self { wb, base, steps, selected: 0, focus_handle: cx.focus_handle() }
    }

    fn tell(&self, cx: &mut Context<Self>, f: impl FnOnce(&mut Workbench, u64, &mut Context<Workbench>) + 'static) {
        let (wb, me) = (self.wb.clone(), cx.entity_id());
        // the workbench may be drawing this view right now
        cx.defer(move |cx| {
            let _ = wb.update(cx, |w, cx| {
                let id = w.panes_of::<Self>().into_iter().find(|(_, p)| p.entity_id() == me).map(|(id, _)| id);
                if let Some(id) = id {
                    f(w, id, cx);
                }
            });
        });
    }

    pub fn act(&mut self, i: usize, action: Action, cx: &mut Context<Self>) {
        self.selected = i;
        let Some(s) = self.steps.get_mut(i) else { return };
        s.action = action;
        cx.notify();
        if action != Action::Reword {
            return;
        }
        let (current, title, me) = (s.message.clone().unwrap_or_else(|| s.subject.clone()), format!("New message for {}", s.short), cx.entity().downgrade());
        let hash = s.hash.clone();
        self.tell(cx, move |w, _, cx| {
            w.flow(cx, move |f| async move {
                let text = f.input(title, current).await?;
                f.update(|_, cx| {
                    let _ = me.update(cx, |p, cx| {
                        p.steps.iter_mut().filter(|s| s.hash == hash).for_each(|s| s.message = Some(text.clone()));
                        cx.notify();
                    });
                })
            });
        });
    }

    /// Move the selected commit; upwards is applied earlier.
    pub fn shift(&mut self, i: usize, down: bool, cx: &mut Context<Self>) {
        let to = if down { i + 1 } else { i.wrapping_sub(1) };
        if i < self.steps.len() && to < self.steps.len() {
            self.steps.swap(i, to);
            self.selected = to;
            cx.notify();
        }
    }

    pub fn start(&mut self, cx: &mut Context<Self>) {
        let (base, steps) = (self.base.clone(), self.steps.clone());
        self.tell(cx, move |w, id, cx| w.git_start_rebase(id, base, steps, cx));
    }

    fn key(&mut self, key: FieldKey, _: &mut Window, cx: &mut Context<Self>) {
        let last = self.steps.len().saturating_sub(1);
        self.selected = match key {
            FieldKey::Edit(EditCmd::Move(Motion::Up, _)) => self.selected.saturating_sub(1),
            FieldKey::Edit(EditCmd::Move(Motion::Down, _)) => (self.selected + 1).min(last),
            FieldKey::Edit(EditCmd::Move(Motion::DocStart | Motion::LineStart, _)) => 0,
            FieldKey::Edit(EditCmd::Move(Motion::DocEnd | Motion::LineEnd, _)) => last,
            _ => return,
        };
        cx.notify();
    }
}

impl Render for RebasePane {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = panes::theme(cx);
        let head = bar(&t)
            .child(div().font_weight(FontWeight::BOLD).child("Interactive rebase"))
            .child(div().text_color(hex(t.muted)).child(format!("onto {} · top is applied first", short(&self.base))))
            .child(div().flex_1())
            .child(tool("rebase-cancel", "Cancel", false, &t).on_click(cx.listener(|p, _, _, cx| p.tell(cx, |w, id, cx| w.drop_pane(id, cx)))))
            .child(tool("rebase-start", "Start Rebase", true, &t).on_click(cx.listener(|p, _, _, cx| p.start(cx))));
        let rows = self.steps.iter().enumerate().map(|(i, s)| {
            let dropped = s.action == Action::Drop;
            let button = |id: &'static str, label: &'static str| div().id((id, i)).px_1().rounded_sm().cursor_pointer().hover(|d| d.bg(hex(t.hover))).child(label);
            div()
                .id(("rebase", i))
                .h(px(28.))
                .flex_none()
                .px_3()
                .flex()
                .items_center()
                .gap_3()
                .whitespace_nowrap()
                .when(i == self.selected, |d| d.bg(hex(t.selection)))
                .on_mouse_down(MouseButton::Left, cx.listener(move |p, _, _, cx| {
                    p.selected = i;
                    cx.notify();
                }))
                .child(
                    div()
                        .id(("rebase-action", i))
                        .debug_selector(|| format!("rebase-action-{i}"))
                        .w(px(70.))
                        .px_2()
                        .rounded_sm()
                        .border_1()
                        .border_color(hex(t.border))
                        .bg(hex(t.input_bg))
                        .cursor_pointer()
                        .child(s.action.name())
                        .on_click(cx.listener(move |p, _, _, cx| p.act(i, p.steps[i].action.next(), cx))),
                )
                .child(div().font(mono_font()).text_size(px(12.)).text_color(hex(t.muted)).child(s.short.clone()))
                .child(div().flex_1().min_w_0().overflow_hidden().when(dropped, |d| d.line_through().text_color(hex(t.muted))).child(s.message.clone().filter(|_| s.action == Action::Reword).unwrap_or_else(|| s.subject.clone())))
                .child(button("rebase-up", "↑").on_click(cx.listener(move |p, _, _, cx| p.shift(i, false, cx))))
                .child(button("rebase-down", "↓").on_click(cx.listener(move |p, _, _, cx| p.shift(i, true, cx))))
        });
        let list = div().id("rebase-steps").flex_1().min_h_0().overflow_y_scroll().flex().flex_col().children(rows);
        let root = div().id("rebase-pane").track_focus(&self.focus_handle).flex_1().min_h_0().flex().flex_col().text_size(px(13.));
        field_keys(root, cx, Self::key)
            .on_action(cx.listener(|p, _: &MoveLineUp, _, cx| p.shift(p.selected, false, cx)))
            .on_action(cx.listener(|p, _: &MoveLineDown, _, cx| p.shift(p.selected, true, cx)))
            .on_key_down(cx.listener(|p, e: &KeyDownEvent, _, cx| {
                if let Some(a) = Action::from_key(&e.keystroke.key).filter(|_| !e.keystroke.modifiers.modified()) {
                    p.act(p.selected, a, cx);
                }
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(|p, _, w, cx| w.focus(&p.focus_handle, cx)))
            .child(head)
            .child(list)
    }
}

impl Focusable for RebasePane {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}
