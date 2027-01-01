//! The menu of the right mouse button: in the editor the usual commands and what extensions add, on a tab those of
//! `tab_menu`. Up, Down, Enter and Escape work while it is open.
use super::actions;
use super::editor_element::hex;
use super::workbench::Workbench;
use crate::editor::Motion;
use crate::state::{EditCmd, Focus};
use crate::theme::Theme;
use gpui::prelude::*;
use gpui::{anchored, deferred, div, px, Action, AnyElement, Context, MouseButton, MouseDownEvent, Pixels, Point, Window};

/// Titles of the commands in the menu; an empty one is a line between groups.
const EDITOR: [&str; 15] = [
    "Go: Go to Definition", "Go: Peek Definition", "Language Servers: Find All References", "Language Servers: Rename Symbol", "Edit: Code Actions…", "", "Language: Format Document", "Language: Format Selection", "", "Edit: Cut", "Edit: Copy", "Edit: Paste", "",
    "Compare: Compare Selections", "View: Command Palette…",
];

pub struct Entry {
    /// Empty: a line between groups.
    pub label: String,
    keys: String,
    run: Option<Run>,
}

type Call = Box<dyn FnOnce(&mut Workbench, &mut Window, &mut Context<Workbench>)>;

enum Run {
    Command(Box<dyn Action>),
    Call(Call),
}

impl Entry {
    pub fn line() -> Self {
        Self { label: String::new(), keys: String::new(), run: None }
    }

    pub fn call(label: &str, f: impl FnOnce(&mut Workbench, &mut Window, &mut Context<Workbench>) + 'static) -> Self {
        Self { label: label.into(), keys: String::new(), run: Some(Run::Call(Box::new(f))) }
    }
}

pub struct ContextMenu {
    at: Point<Pixels>,
    pub entries: Vec<Entry>,
    selected: Option<usize>,
}

impl ContextMenu {
    pub fn new(at: Point<Pixels>, entries: Vec<Entry>) -> Self {
        Self { at, entries, selected: None }
    }
}

impl Workbench {
    /// The right mouse button over the text: the caret goes there unless it is on a selection.
    pub(super) fn editor_menu(&mut self, e: &MouseDownEvent, cx: &mut Context<Self>) {
        let Some(pos) = self.pos_at(e.position) else { return };
        self.state.focus = Focus::Editor;
        if let Some(d) = self.state.doc_mut() {
            if !d.doc.model.selections().iter().any(|s| s.range().contains(&pos)) {
                d.doc.model.set_caret(pos);
            }
        }
        self.close_completion();
        let table = actions::palette(crate::keymap::MAC);
        let mut entries: Vec<Entry> = EDITOR
            .iter()
            .map(|title| {
                let found = table.iter().find(|c| c.0 == *title);
                Entry { label: title.split_once(": ").map_or("", |t| t.1).into(), keys: found.map_or(String::new(), |c| c.1.clone()), run: found.map(|c| Run::Command((c.2)())) }
            })
            .collect();
        let extra = self.ext_menu();
        if !extra.is_empty() {
            entries.push(Entry::line());
        }
        entries.extend(extra.into_iter().map(|(label, keys, action)| Entry { label, keys, run: Some(Run::Command(action)) }));
        self.tools.menu = Some(ContextMenu::new(e.position, entries));
        cx.notify();
    }

    /// Keys of the open menu. True when the key is used up.
    pub(super) fn menu_key(&mut self, cmd: EditCmd, cx: &mut Context<Self>) -> bool {
        let Some(m) = self.tools.menu.as_mut() else { return false };
        let n = m.entries.len();
        let step = |from: Option<usize>, down: bool| {
            let mut i = from.unwrap_or(if down { n - 1 } else { 0 });
            for _ in 0..n {
                i = if down { (i + 1) % n } else { (i + n - 1) % n };
                if m.entries[i].run.is_some() {
                    return Some(i);
                }
            }
            None
        };
        match cmd {
            EditCmd::Move(Motion::Down, _) => m.selected = step(m.selected, true),
            EditCmd::Move(Motion::Up, _) => m.selected = step(m.selected, false),
            EditCmd::Enter => match m.selected {
                Some(i) => self.run_menu(i, cx),
                None => self.tools.menu = None,
            },
            _ => self.tools.menu = None,
        }
        cx.notify();
        cmd == EditCmd::Escape || cmd == EditCmd::Enter || matches!(cmd, EditCmd::Move(Motion::Up | Motion::Down, _))
    }

    fn run_menu(&mut self, i: usize, cx: &mut Context<Self>) {
        let run = self.tools.menu.take().and_then(|mut m| m.entries.swap_remove(i).run);
        if let Some(run) = run {
            self.in_window(cx, move |w, window, cx| {
                window.focus(&w.focus_handle, cx);
                match run {
                    Run::Command(a) => window.dispatch_action(a, cx),
                    Run::Call(f) => f(w, window, cx),
                }
            });
        }
        cx.notify();
    }

    pub(super) fn context_menu_view(&self, t: &Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let m = self.tools.menu.as_ref()?;
        let rows: Vec<AnyElement> = m
            .entries
            .iter()
            .enumerate()
            .map(|(i, e)| {
                if e.label.is_empty() {
                    return div().h(px(1.)).my_1().bg(hex(t.border)).into_any_element();
                }
                div()
                    .id(("menu", i))
                    .debug_selector(|| format!("menu-{}", e.label))
                    .h(px(24.))
                    .px_3()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_6()
                    .rounded_sm()
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .when(m.selected == Some(i), |d| d.bg(hex(t.selection)))
                    .hover(|d| d.bg(hex(t.hover)))
                    .child(e.label.clone())
                    .child(div().text_size(px(11.)).text_color(hex(if m.selected == Some(i) { t.on_selection(t.muted) } else { t.muted })).child(e.keys.clone()))
                    .on_click(cx.listener(move |w, _, _, cx| w.run_menu(i, cx)))
                    .into_any_element()
            })
            .collect();
        let panel = div()
            .id("context-menu")
            .occlude()
            .min_w(px(240.))
            .p_1()
            .flex()
            .flex_col()
            .bg(hex(t.sidebar_bg))
            .border_1()
            .border_color(hex(t.border))
            .rounded_md()
            .shadow_lg()
            .text_size(px(13.))
            .text_color(hex(t.fg))
            .children(rows)
            .on_mouse_down_out(cx.listener(|w, _, _, cx| {
                w.tools.menu = None;
                cx.notify();
            }));
        Some(deferred(anchored().position(m.at).snap_to_window().child(panel)).with_priority(2).into_any_element())
    }

    #[cfg(test)]
    pub(super) fn menu_labels(&self) -> Vec<&str> {
        self.tools.menu.iter().flat_map(|m| m.entries.iter().map(|e| e.label.as_str())).filter(|l| !l.is_empty()).collect()
    }

    pub(super) fn editor_right_button(&mut self, e: &MouseDownEvent, cx: &mut Context<Self>) {
        debug_assert_eq!(e.button, MouseButton::Right);
        if !self.gutter_menu(e.position, cx) {
            self.editor_menu(e, cx);
        }
    }
}
