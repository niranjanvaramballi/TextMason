//! Recording and playing macros, and the side bar view "Macros & Tools".
use super::actions;
use super::editor_element::hex;
use super::features::{action_button, note};
use super::quick_pick::PickItem;
use super::workbench::Workbench;
use crate::form::Form;
use crate::macros::{key_command, key_id, saved, Place, Recorder, Rounds, Saved, Step, Times};
use crate::menu;
use crate::state::{EditCmd, Focus};
use crate::theme::Theme;
use gpui::prelude::*;
use gpui::{div, px, Action, Context, Div, MouseButton, Window};
use serde_json::{json, Value};

/// Run a saved macro by its command id (`macro.run.<name>`), for shortcuts of the user's own.
#[derive(Clone, Debug, PartialEq, Action)]
#[action(namespace = textmason, no_json)]
pub struct RunSavedMacroById(pub String);

pub(super) fn register(el: Div, cx: &mut Context<Workbench>) -> Div {
    el.on_action(cx.listener(|w, a: &RunSavedMacroById, window, cx| {
        if !w.run_command(&a.0, window, cx) {
            w.report("This macro does not exist any more", true, cx);
        }
    }))
}

#[derive(Default)]
pub struct Macros {
    pub recorder: Recorder,
    pub last: Vec<Step>,
    playing: bool,
    /// Inside a command that is recorded as a whole.
    inside: usize,
}

impl Workbench {
    // ---- recording (called for every command and key)

    pub(super) fn command_starts(&mut self, title: &'static str) {
        let m = &mut self.ed.macros;
        if m.recorder.on && m.inside == 0 && !m.playing {
            if let Some(id) = menu::id_of(title) {
                m.recorder.command(&id);
            }
        }
        m.inside += usize::from(!title.is_empty());
    }

    pub(super) fn command_ends(&mut self, title: &'static str) {
        self.ed.macros.inside -= usize::from(!title.is_empty());
    }

    fn records(&self) -> bool {
        let m = &self.ed.macros;
        m.recorder.on && m.inside == 0 && !m.playing && self.state.focus == Focus::Editor
    }

    pub(super) fn record_key(&mut self, cmd: EditCmd) {
        if self.records() {
            match cmd {
                EditCmd::Enter | EditCmd::ShiftEnter => self.ed.macros.recorder.typed("\n"),
                cmd => key_id(cmd).into_iter().for_each(|id| self.ed.macros.recorder.command(id)),
            }
        }
    }

    pub(super) fn record_typing(&mut self, text: &str) {
        if self.records() {
            self.ed.macros.recorder.typed(text);
        }
    }

    // ---- commands

    pub fn toggle_recording(&mut self, cx: &mut Context<Self>) {
        let m = &mut self.ed.macros;
        let text = if m.recorder.on {
            m.last = m.recorder.stop();
            format!("Macro recorded: {} step(s)", m.last.len())
        } else {
            m.recorder.start();
            "Recording macro… run Start/Stop Macro Recording again to stop".into()
        };
        self.report(text, false, cx);
    }

    /// Play once per selected line instead of once in a row.
    pub fn play_macro(&mut self, steps: Vec<Step>, times: Times, per_line: bool, window: &mut Window, cx: &mut Context<Self>) {
        let m = &self.ed.macros;
        let refusal = if steps.is_empty() {
            Some("No macro recorded yet: run Start/Stop Macro Recording first")
        } else if m.recorder.on {
            Some("Stop recording before playing a macro.")
        } else if m.playing {
            Some("A macro is already playing.")
        } else {
            None
        };
        if let Some(r) = refusal {
            return self.report(r, true, cx);
        }
        let Some(id) = self.state.doc().map(|d| d.id) else { return };
        self.ed.macros.playing = true;
        self.state.focus = Focus::Editor;
        self.with_doc(id, |m| m.begin_group());
        let quiet = times == Times::Count(1) && !per_line;
        let mut played = 0;
        if per_line {
            // from the bottom up, so the lines above keep their numbers
            let lines = self.state.doc().map(|d| d.doc.model.selected_lines()).unwrap_or_default();
            for l in lines.into_iter().rev() {
                self.with_doc(id, |m| m.set_caret(m.pos(l, 0)));
                self.play_once(&steps, window, cx);
                played += 1;
            }
        } else {
            let mut rounds = Rounds::new(times);
            while let Some(place) = self.place_of_caret(id) {
                if !rounds.next(place) {
                    break;
                }
                self.play_once(&steps, window, cx);
            }
            played = rounds.done;
        }
        self.with_doc(id, |m| m.end_group());
        self.ed.macros.playing = false;
        if !quiet {
            self.report(format!("Macro played {played} time(s)"), false, cx);
        }
        cx.notify();
    }

    fn with_doc(&mut self, id: u64, f: impl FnOnce(&mut crate::editor::EditorModel)) {
        if let Some(i) = self.state.index_of(id) {
            f(&mut self.state.docs[i].doc.model);
        }
    }

    /// `None` when another document came to the front.
    fn place_of_caret(&self, id: u64) -> Option<Place> {
        let m = &self.state.doc().filter(|d| d.id == id)?.doc.model;
        let (line, col) = m.line_col(m.primary().head);
        let last_line = line + 1 == m.line_count();
        Some(Place { line, col, last_line, at_end: last_line && m.line(line).is_empty() })
    }

    fn play_once(&mut self, steps: &[Step], window: &mut Window, cx: &mut Context<Self>) {
        for s in steps {
            match s {
                Step::Type(t) => {
                    // as one paste would be: line breaks without automatic indentation
                    for (i, part) in t.split('\n').enumerate() {
                        if i > 0 {
                            self.state.edit(EditCmd::Enter);
                        }
                        if !part.is_empty() {
                            self.state.type_text(part);
                        }
                    }
                }
                Step::Command(id, _) => {
                    if let Some(cmd) = key_command(id) {
                        self.state.edit(cmd);
                    } else {
                        self.run_command(id, window, cx);
                    }
                }
            }
        }
    }

    /// Run a command by its id. False when there is none.
    pub fn run_command(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if let Some(slug) = id.strip_prefix("macro.run.") {
            let Some(m) = self.saved_macros().into_iter().find(|m| crate::macros::slug(&m.name) == slug) else { return false };
            self.play_macro(m.steps, Times::Count(1), false, window, cx);
            return true;
        }
        menu::title_of(id).is_some_and(|t| actions::run(t, self, window, cx))
    }

    pub fn play_last(&mut self, times: Times, per_line: bool, window: &mut Window, cx: &mut Context<Self>) {
        let steps = self.ed.macros.last.clone();
        self.play_macro(steps, times, per_line, window, cx);
    }

    pub fn play_several(&mut self, cx: &mut Context<Self>) {
        self.flow(cx, |f| async move {
            let n: usize = f.input("Number of times to play the macro", "10").await?.parse().ok().filter(|n| *n > 0)?;
            f.update(|w, cx| w.in_window(cx, move |w, win, cx| w.play_last(Times::Count(n), false, win, cx)))
        });
    }

    pub fn saved_macros(&self) -> Vec<Saved> {
        saved(&super::editing::load_store(&self.services, "macros"))
    }

    /// Change the saved macros; `f` gets the current list.
    fn change_macros(&mut self, f: impl FnOnce(&mut Vec<Value>), cx: &mut Context<Self>) {
        let mut store = super::editing::load_store(&self.services, "macros");
        let mut list = store["macros"].as_array().cloned().unwrap_or_default();
        f(&mut list);
        store["macros"] = Value::Array(list);
        // at once, so that the next read sees it
        if let Err(e) = self.services.call_blocking("store:set", vec![json!("macros"), store]) {
            self.report(format!("Could not save the macros: {e}"), true, cx);
        }
        cx.notify();
    }

    pub fn save_macro(&mut self, cx: &mut Context<Self>) {
        if self.ed.macros.last.is_empty() {
            return self.report("Record a macro first.", true, cx);
        }
        self.flow(cx, |f| async move {
            let name = f.input("Macro name", "").await?;
            f.update(|w, cx| {
                let steps: Vec<Value> = w.ed.macros.last.iter().map(Step::to_json).collect();
                let entry = json!({ "name": name, "steps": steps, "created": chrono::Utc::now().timestamp_millis() });
                w.change_macros(
                    |l| {
                        l.retain(|m| m["name"] != *name);
                        l.push(entry);
                    },
                    cx,
                );
                w.report(format!("Saved macro “{name}”. Its command for a keyboard shortcut is macro.run.{}", crate::macros::slug(&name)), false, cx);
            })
        });
    }

    pub fn run_saved_macro(&mut self, cx: &mut Context<Self>) {
        let list = self.saved_macros();
        if list.is_empty() {
            return self.report("No saved macros", false, cx);
        }
        let items = list.iter().enumerate().map(|(i, m)| PickItem::new(m.name.clone(), format!("{} steps", m.steps.len()), i as u64)).collect();
        self.flow(cx, |f| async move {
            let i = f.pick("Run saved macro", items).await?.value.as_u64()? as usize;
            let steps = list.into_iter().nth(i)?.steps;
            f.update(|w, cx| w.in_window(cx, move |w, win, cx| w.play_macro(steps, Times::Count(1), false, win, cx)))
        });
    }

    pub fn show_macro_steps(&mut self, cx: &mut Context<Self>) {
        let text: String = self.ed.macros.last.iter().enumerate().map(|(i, s)| format!("{:>3}. {}\n", i + 1, s.describe())).collect();
        self.show_text("Recorded Macro", if text.is_empty() { "(empty)\n" } else { &text }, cx);
    }

    /// What can be done with one saved macro.
    fn macro_menu(&mut self, m: Saved, cx: &mut Context<Self>) {
        let items = [("Play", "play"), ("Play on Each Selected Line", "lines"), ("Play to End of File", "end"), ("Load as Current Macro", "load"), ("Rename…", "rename"), ("Move to Group…", "group"), ("Delete", "delete")];
        self.flow(cx, move |f| async move {
            let what = f.pick(m.name.clone(), items.map(|(l, id)| PickItem::new(l, "", id)).to_vec()).await?.text();
            let raw = m.raw.clone();
            match what.as_str() {
                "load" => f.update(|w, _| w.ed.macros.last = m.steps),
                "delete" => f.update(|w, cx| w.change_macros(|l| l.retain(|x| *x != raw), cx)),
                "rename" => {
                    let name = f.input("New name", m.name.clone()).await.filter(|n| *n != m.name)?;
                    f.update(|w, cx| {
                        if w.saved_macros().iter().any(|x| x.name == name) {
                            return w.report(format!("A macro named \"{name}\" already exists."), true, cx);
                        }
                        w.change_macros(|l| l.iter_mut().filter(|x| **x == raw).for_each(|x| x["name"] = json!(name)), cx);
                    })
                }
                "group" => {
                    let a = f.form(Form::new("Move to Group", "OK").text("group", "Group name (empty for General)", m.group.unwrap_or_default())).await?;
                    let group = a.trimmed("group");
                    f.update(|w, cx| w.change_macros(|l| l.iter_mut().filter(|x| **x == raw).for_each(|x| x["group"] = if group.is_empty() { Value::Null } else { json!(group) }), cx))
                }
                _ => {
                    let (times, per_line) = if what == "end" { (Times::UntilEnd, false) } else { (Times::Count(1), what == "lines") };
                    f.update(|w, cx| w.in_window(cx, move |w, win, cx| w.play_macro(m.steps, times, per_line, win, cx)))
                }
            }
        });
    }

    // ---- the side bar view

    pub(super) fn macros_panel(&self, t: &Theme, cx: &mut Context<Self>) -> Div {
        let m = &self.ed.macros;
        let head = |text: String| div().px_3().pt_2().pb_1().text_size(px(11.)).text_color(hex(t.muted)).child(text);
        let play = |id: &'static str, label: &'static str, times: Times, per_line: bool, cx: &mut Context<Self>| action_button(id, label, false, t).on_click(cx.listener(move |w, _, win, cx| w.play_last(times.clone(), per_line, win, cx)));
        let mut body = div().id("macros-list").flex_1().min_h_0().overflow_y_scroll().flex().flex_col().text_size(px(12.)).child(head("RECORDER".into())).child(
            div()
                .px_3()
                .flex()
                .flex_wrap()
                .gap_1()
                .child(action_button("macro-record", if m.recorder.on { "■ Stop recording" } else { "● Record" }, m.recorder.on, t).on_click(cx.listener(|w, _, _, cx| w.toggle_recording(cx))))
                .when(!m.last.is_empty(), |d| {
                    d.child(play("macro-play", "▶ Play", Times::Count(1), false, cx))
                        .child(play("macro-play-end", "▶▶ To end of file", Times::UntilEnd, false, cx))
                        .child(play("macro-play-lines", "▶ Selected lines", Times::Count(1), true, cx))
                        .child(action_button("macro-save", "Save…", false, t).on_click(cx.listener(|w, _, _, cx| w.save_macro(cx))))
                }),
        );
        body = if m.last.is_empty() { body.child(note("No recorded macro.", t.muted)) } else { body.children(m.last.iter().take(200).enumerate().map(|(i, s)| note(format!("{}. {}", i + 1, s.describe()), t.muted))) };
        let row = || div().h(px(24.)).px_3().flex().items_center().gap_2().whitespace_nowrap().overflow_hidden().cursor_pointer().hover(|s| s.bg(hex(t.hover)));
        let mut list = self.saved_macros();
        let group_of = |m: &Saved| m.group.clone().unwrap_or_else(|| "General".into());
        list.sort_by_key(group_of);
        body = body.child(head(format!("SAVED MACROS ({})", list.len())));
        let groups = list.iter().map(group_of).collect::<std::collections::BTreeSet<_>>().len();
        let mut last_group = None;
        for (i, m) in list.into_iter().enumerate() {
            let g = group_of(&m);
            if groups > 1 && last_group.as_ref() != Some(&g) {
                body = body.child(div().px_3().text_color(hex(t.muted)).child(g.clone()));
                last_group = Some(g);
            }
            let (steps, menu) = (m.steps.clone(), m.clone());
            body = body.child(
                row()
                    .id(("saved-macro", i))
                    .debug_selector(|| format!("saved-macro-{i}"))
                    .child(format!("▶ {}", m.name))
                    .child(div().text_color(hex(t.muted)).child(format!("{} steps", m.steps.len())))
                    .on_click(cx.listener(move |w, _, win, cx| w.play_macro(steps.clone(), Times::Count(1), false, win, cx)))
                    .on_mouse_down(MouseButton::Right, cx.listener(move |w, _, _, cx| w.macro_menu(menu.clone(), cx))),
            );
        }
        let tools = self.user_tools();
        body = body.child(head(format!("USER TOOLS ({})", tools.len())));
        for (i, tool) in tools.into_iter().enumerate() {
            let shown = tool.name.clone();
            body = body.child(row().id(("user-tool", i)).debug_selector(|| format!("user-tool-{i}")).child(shown).child(div().text_color(hex(t.muted)).child(if i < 4 { format!("Ctrl+{}", i + 1) } else { tool.action.clone() })).on_click(cx.listener(move |w, _, _, cx| w.run_tool(tool.clone(), cx))));
        }
        body.child(
            div()
                .p_3()
                .flex()
                .flex_wrap()
                .gap_1()
                .child(action_button("tools-configure", "Configure tools…", false, t).on_click(cx.listener(|w, _, _, cx| w.open_store_file("tools", cx))))
                .child(action_button("tools-filter", "Run selection through command…", false, t).on_click(cx.listener(|w, _, _, cx| w.filter_through_command(cx)))),
        )
        .map(|b| div().flex_1().min_h_0().flex().flex_col().child(super::side_views::title("MACROS & TOOLS", t)).child(b))
    }
}

#[cfg(all(test, feature = "test-support"))]
#[path = "macros_tests.rs"]
mod tests;
