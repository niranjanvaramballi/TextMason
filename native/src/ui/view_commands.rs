//! The View menu: editor groups, view settings, zoom, panels, full screen, statistics and following a growing file.
use super::files::group_digits;
use super::workbench::Workbench;
use crate::form::Form;
use crate::look::parse_rulers;
use gpui::{Context, Window};
use serde_json::{json, Value};

/// Which of the panels under the editor were open, to bring them back.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Panels {
    pub terminal: bool,
    pub results: bool,
    pub console: bool,
}

impl Workbench {
    // ---- editor groups

    pub fn split_editor(&mut self, cx: &mut Context<Self>) {
        self.state.split();
        cx.notify();
    }

    pub fn join_groups(&mut self, cx: &mut Context<Self>) {
        self.state.unsplit();
        cx.notify();
    }

    pub fn toggle_split_orientation(&mut self, cx: &mut Context<Self>) {
        self.state.groups.stacked = !self.state.groups.stacked;
        cx.notify();
    }

    pub fn clone_to_other_group(&mut self, cx: &mut Context<Self>) {
        self.state.clone_to_other();
        cx.notify();
    }

    pub fn move_to_other_group(&mut self, cx: &mut Context<Self>) {
        self.state.move_to_other();
        cx.notify();
    }

    pub fn focus_other_group(&mut self, cx: &mut Context<Self>) {
        if self.state.is_split() {
            self.state.focus_group(1 - self.state.groups.focused);
        }
        cx.notify();
    }

    pub fn toggle_sync_scroll(&mut self, cx: &mut Context<Self>) {
        let on = self.state.toggle_sync_scroll();
        self.report(format!("Synchronized scrolling {}", if on { "on" } else { "off" }), false, cx);
    }

    // ---- view settings

    /// Switch a setting between two values.
    pub fn toggle_view_setting(&mut self, key: &str, on: Value, off: Value, cx: &mut Context<Self>) {
        let value = if self.ed.settings[key] == on { off } else { on };
        // in effect at once; the saved settings follow a moment later
        self.ed.settings[key] = value.clone();
        let now = self.ed.settings.clone();
        self.state.look.apply(&now);
        self.save_settings(json!({ key: value }));
        cx.notify();
    }

    pub fn set_rulers(&mut self, cx: &mut Context<Self>) {
        let now = self.state.look.rulers.iter().map(usize::to_string).collect::<Vec<_>>().join(", ");
        self.flow(cx, |f| async move {
            let a = f.form(Form::new("Column Rulers", "OK").text("columns", "Columns separated by commas, such as 80, 120 (empty for none)", now)).await?;
            let columns = parse_rulers(a.text("columns"));
            f.update(|w, _| w.save_settings(json!({ "editor.rulers": columns })))
        });
    }

    /// `None` goes back to the size in the settings.
    pub fn zoom(&mut self, by: Option<i32>, cx: &mut Context<Self>) {
        let look = &mut self.state.look;
        look.zoom = by.map_or(0, |b| (look.zoom + b).clamp(-20, 60));
        self.state.reveal_caret();
        cx.notify();
    }

    // ---- window and panels

    pub fn toggle_full_screen(&mut self, window: &mut Window) {
        window.toggle_fullscreen();
    }

    pub fn toggle_on_top(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let on = !self.ed.on_top;
        match super::on_top::set(window, on) {
            Ok(()) => {
                self.ed.on_top = on;
                self.save_settings(json!({ "window.alwaysOnTop": on }));
                self.report(format!("Always on top {}", if on { "on" } else { "off" }), false, cx);
            }
            Err(e) => self.report(e, true, cx),
        }
    }

    /// Hide everything under the editor, or bring back what was there (the terminal the first time).
    pub fn toggle_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = Panels { terminal: self.terminal.read(cx).panel.visible, results: self.tools.results.open, console: self.state.debug.console_open };
        let wanted = if now != Panels::default() {
            self.ed.panels = now;
            Panels::default()
        } else if self.ed.panels == Panels::default() {
            Panels { terminal: true, ..Panels::default() }
        } else {
            self.ed.panels
        };
        if wanted.terminal && !now.terminal {
            self.toggle_terminal(window, cx);
        } else if now.terminal && !wanted.terminal {
            // whether or not it has the keyboard
            self.terminal.update(cx, |t, cx| {
                t.panel.visible = false;
                cx.notify();
            });
            window.focus(&self.focus_handle, cx);
        }
        self.tools.results.open = wanted.results;
        self.state.debug.console_open = wanted.console;
        cx.notify();
    }

    /// The panels that can come back at the next start, and the height of the terminal. What a command found is not kept.
    pub(super) fn panel_sync(&mut self, cx: &mut Context<Self>) {
        let t = self.terminal.read(cx);
        self.panel_kept = json!({ "terminal": t.panel.visible, "console": self.state.debug.console_open, "height": t.height });
    }

    /// The panels of the last session. The keyboard stays in the editor.
    pub(super) fn restore_panel(&mut self, kept: &Value, folder: Option<String>, cx: &mut Context<Self>) {
        self.state.debug.console_open |= kept["console"] == true;
        self.terminal.update(cx, |t, cx| {
            if let Some(h) = kept["height"].as_f64() {
                t.set_height(h as f32);
            }
            if kept["terminal"] == true && !t.panel.visible {
                t.new_terminal(folder, None, cx);
            }
        });
        self.panel_sync(cx);
        cx.notify();
    }

    // ---- about the document

    pub fn show_statistics(&mut self, cx: &mut Context<Self>) {
        let Some(s) = self.state.doc().map(|d| d.doc.model.statistics()) else { return };
        let n = |x: usize| group_digits(x as u64);
        let mut form = Form::new("Document Statistics", "Close")
            .detail(format!("Characters: {}", n(s.characters)))
            .detail(format!("Characters (no spaces): {}", n(s.without_blanks)))
            .detail(format!("Words: {}", n(s.words)))
            .detail(format!("Lines: {}", n(s.lines)))
            .detail(format!("Non-blank lines: {}", n(s.filled_lines)));
        if let Some((c, w, l)) = s.selected {
            form = form.detail(format!("Selection — characters: {}, words: {}, lines: {}", n(c), n(w), n(l)));
        }
        drop(self.ask(form, cx));
    }

    pub fn toggle_tail(&mut self, cx: &mut Context<Self>) {
        let Some(d) = self.state.doc_mut().filter(|d| d.doc.path.is_some()) else { return self.report("Follow mode needs a file on disk.", false, cx) };
        d.doc.tail = !d.doc.tail;
        let (on, id) = (d.doc.tail, d.id);
        if on {
            self.show_end(id);
        }
        self.report(if on { "Follow mode on — the view tracks the end of the file" } else { "Follow mode off" }, false, cx);
    }

    /// Scroll a document in follow mode to its end.
    pub(super) fn show_end(&mut self, id: u64) {
        let rows = self.state.viewport_lines;
        if let Some(i) = self.state.index_of(id).filter(|i| self.state.docs[*i].doc.tail) {
            let d = &mut self.state.docs[i];
            d.scroll_top = (d.doc.view.row_count(d.doc.model.rope()) as f32 - rows as f32).max(0.0);
        }
    }
}

#[cfg(all(test, feature = "test-support"))]
#[path = "view_commands_tests.rs"]
mod tests;
