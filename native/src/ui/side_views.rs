//! The side bar view Outline, and what it shares with Clip Library and Macros & Tools: the head line, the filter field
//! and showing a view.
use super::editor_element::hex;
use super::features::{action_button, note};
use super::text_field::{FieldEvent, TextField};
use super::workbench::Workbench;
use crate::outline::outline;
use crate::state::{Focus, SideView};
use crate::theme::Theme;
use gpui::prelude::*;
use gpui::{div, px, Context, Div, Entity, FocusHandle, Stateful, Subscription, Task};
use std::time::Duration;

/// Typing goes on before the outline is worked out again.
const PAUSE: Duration = Duration::from_millis(400);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutlineRow {
    pub name: String,
    pub kind: String,
    pub line: usize,
    pub col: usize,
    /// Columns the name is moved to the right.
    pub indent: usize,
}

pub struct OutlineUi {
    pub filter: Entity<TextField>,
    pub rows: Vec<OutlineRow>,
    /// Document, version and language `rows` belong to.
    of: Option<(u64, u64, String)>,
    timer: Option<Task<()>>,
    _events: Subscription,
}

impl OutlineUi {
    pub fn new(workbench_focus: &FocusHandle, theme: Theme, cx: &mut Context<Workbench>) -> Self {
        let (filter, events) = filter_field("Filter symbols", workbench_focus, theme, cx);
        Self { filter, rows: vec![], of: None, timer: None, _events: events }
    }
}

/// A field above a list; the workbench is drawn again when its text changes.
pub(super) fn filter_field(hint: &'static str, workbench_focus: &FocusHandle, theme: Theme, cx: &mut Context<Workbench>) -> (Entity<TextField>, Subscription) {
    let back = workbench_focus.clone();
    let field = cx.new(|cx| {
        let mut f = TextField::new(Some(back), theme, cx);
        f.placeholder = hint.into();
        f.cols = 32;
        f
    });
    let events = cx.subscribe(&field, |w, f, e: &FieldEvent, cx| {
        if *e == FieldEvent::Cancel {
            f.update(cx, |f, cx| f.set_text("", cx));
            w.features.dialog.update(cx, |d, cx| d.return_focus(cx));
        }
        cx.notify();
    });
    (field, events)
}

pub(super) fn title(text: &'static str, t: &Theme) -> Div {
    div().h(px(30.)).flex_none().px_3().flex().items_center().justify_between().text_size(px(11.)).text_color(hex(t.muted)).child(text)
}

/// A line of a side bar list.
pub(super) fn row(id: impl Into<gpui::ElementId>, t: &Theme) -> Stateful<Div> {
    div().id(id).h(px(24.)).px_3().flex_none().flex().items_center().gap_2().whitespace_nowrap().overflow_hidden().cursor_pointer().hover(|s| s.bg(hex(t.hover)))
}

impl Workbench {
    pub(super) fn show_side_view(&mut self, view: SideView, cx: &mut Context<Self>) {
        self.state.sidebar = true;
        self.state.side_view = view;
        cx.notify();
    }

    pub fn show_outline(&mut self, cx: &mut Context<Self>) {
        self.show_side_view(SideView::Outline, cx);
    }

    pub fn show_clips(&mut self, cx: &mut Context<Self>) {
        self.show_side_view(SideView::Clips, cx);
    }

    pub fn show_macros(&mut self, cx: &mut Context<Self>) {
        self.show_side_view(SideView::Macros, cx);
    }

    /// Per-frame upkeep: the colours of the fields, and an outline that belongs to the text.
    pub(super) fn side_views_sync(&mut self, cx: &mut Context<Self>) {
        let t = self.state.theme;
        for f in [&self.ed.outline.filter, &self.ed.clips.filter] {
            f.update(cx, |f, _| f.theme = t);
        }
        if !self.state.sidebar || self.state.side_view != SideView::Outline {
            return;
        }
        let now = self.state.doc().map(|d| (d.id, d.doc.model.version(), d.doc.mode.id.to_string()));
        if now == self.ed.outline.of || self.ed.outline.timer.is_some() {
            return;
        }
        let other = now.as_ref().map(|n| (n.0, &n.2)) != self.ed.outline.of.as_ref().map(|n| (n.0, &n.2));
        if other {
            return self.refresh_outline(cx);
        }
        self.ed.outline.timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PAUSE).await;
            let _ = this.update(cx, |w, cx| {
                w.ed.outline.timer = None;
                w.refresh_outline(cx);
            });
        }));
    }

    pub(super) fn refresh_outline(&mut self, cx: &mut Context<Self>) {
        let of = self.state.doc().map(|d| (d.id, d.doc.model.version(), d.doc.mode.id.to_string()));
        self.ed.outline.rows = self.own_symbols();
        self.ed.outline.of.clone_from(&of);
        cx.notify();
        // a language server knows better, once it has answered
        let answer = self.document_symbols(cx);
        cx.spawn(async move |this, cx| {
            let Ok(Some(symbols)) = answer.await else { return };
            let _ = this.update(cx, |w, cx| {
                if w.ed.outline.of == of && !symbols.is_empty() {
                    w.ed.outline.rows = w.rows_of(symbols);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Symbols found by the patterns for the language.
    pub(super) fn own_symbols(&self) -> Vec<OutlineRow> {
        let Some(d) = self.state.doc() else { return vec![] };
        outline(&d.doc.model.text(), &d.doc.mode.id).into_iter().map(|s| OutlineRow { name: s.name, kind: s.kind.to_string(), line: s.line, col: 0, indent: s.indent }).collect()
    }

    pub(super) fn rows_of(&self, symbols: Vec<crate::lsp_actions::Symbol>) -> Vec<OutlineRow> {
        let Some(m) = self.state.doc().map(|d| &d.doc.model) else { return vec![] };
        symbols.into_iter().map(|s| OutlineRow { col: m.line_col(m.pos_from_utf16(s.line, s.col16)).1, name: s.name, kind: s.kind.to_string(), line: s.line, indent: s.depth * 4 }).collect()
    }

    pub(super) fn outline_panel(&self, t: &Theme, cx: &mut Context<Self>) -> Div {
        let ui = &self.ed.outline;
        let query = ui.filter.read(cx).text().to_lowercase();
        let shown: Vec<&OutlineRow> = ui.rows.iter().filter(|r| r.name.to_lowercase().contains(&query)).collect();
        let empty = match self.state.doc() {
            None => Some("No document.".to_string()),
            Some(_) if !ui.rows.is_empty() && shown.is_empty() => Some("No matches.".into()),
            Some(d) if shown.is_empty() => Some(format!("No symbol rules for “{}”, or none in this file.", d.doc.mode.name)),
            _ => None,
        };
        let rows: Vec<_> = shown
            .into_iter()
            .take(5000)
            .enumerate()
            .map(|(i, r)| {
                let (line, col) = (r.line, r.col);
                row(("outline", i), t)
                    .debug_selector(|| format!("outline-{}", r.name))
                    .pl(px(12. + r.indent.min(24) as f32 * 2.5))
                    .child(r.name.clone())
                    .child(div().text_color(hex(t.muted)).child(format!("{} · {}", r.kind, line + 1)))
                    .on_click(cx.listener(move |w, _, _, cx| {
                        w.remember_place();
                        w.go_to(line, col, cx);
                        w.state.focus = Focus::Editor;
                    }))
            })
            .collect();
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .text_size(px(12.))
            .child(title("OUTLINE / FUNCTION LIST", t).child(action_button("outline-refresh", "Refresh", false, t).on_click(cx.listener(|w, _, _, cx| w.refresh_outline(cx)))))
            .child(div().px_3().pb_2().child(ui.filter.clone()))
            .children(empty.map(|e| note(e, t.muted)))
            .child(div().id("outline-list").flex_1().min_h_0().overflow_y_scroll().children(rows))
    }
}
