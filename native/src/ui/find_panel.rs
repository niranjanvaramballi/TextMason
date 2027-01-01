//! Advanced find and replace over the active document or all open ones: list, count, replace, preview, or bookmark
//! the matches of a pattern in the ways the Search view of the web UI knows.
use super::changes_pane::{ChangesPane, Entry};
use super::diff_pane::Side;
use super::editor_element::hex;
use super::features::action_button;
use super::results_view::{ResultRow, RowKind, Target};
use super::text_field::{FieldEvent, TextField};
use super::workbench::Workbench;
use crate::editor::model::normalize_eol;
use crate::editor::{EditorModel, FindOptions, Reach};
use crate::text::replace::{self, Mode};
use crate::theme::Theme;
use gpui::prelude::*;
use gpui::{div, px, Context, Div, Entity, FocusHandle, Subscription};
use serde_json::{json, Value};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

const REMEMBERED: usize = 25;
/// Matches listed per document.
const LISTED: usize = 5_000;
/// Files a replacement in the folder reads.
const MAX_FILES: usize = 2_000;
const POLL: Duration = Duration::from_millis(40);
const PREVIEW: &str = "Replace preview";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FindAction {
    List,
    Replace,
    Preview,
    Count,
    Bookmark,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Document,
    AllOpen,
    /// The open folder, with the filters of Find in Files.
    Folder,
}

pub struct FindPanel {
    pub open: bool,
    pub find: Entity<TextField>,
    pub with: Entity<TextField>,
    pub mode: Mode,
    pub in_selection: bool,
    pub scope: Scope,
    /// The `history` store, and how far back each field is in it.
    history: Value,
    back: [usize; 2],
    _events: Vec<Subscription>,
}

impl FindPanel {
    pub fn new(workbench_focus: &FocusHandle, theme: Theme, history: Value, cx: &mut Context<Workbench>) -> Self {
        let mut events = vec![];
        let mut field = |hint: &'static str, at: usize| {
            let back = workbench_focus.clone();
            let f = cx.new(|cx| {
                let mut f = TextField::new(Some(back), theme, cx);
                f.placeholder = hint.into();
                f.cols = 48;
                f
            });
            events.push(cx.subscribe(&f, move |w, _, e: &FieldEvent, cx| match e {
                FieldEvent::Submit => w.advanced_find(if at == 0 { FindAction::List } else { FindAction::Replace }, cx),
                FieldEvent::Cancel => w.close_advanced_find(cx),
                FieldEvent::Up | FieldEvent::Down => w.recall(at, *e == FieldEvent::Up, cx),
                FieldEvent::Next | FieldEvent::Previous => [&w.ed.find.with, &w.ed.find.find][at].update(cx, |f, cx| f.focus_soon(cx)),
                _ => cx.notify(),
            }));
            f
        };
        let (find, with) = (field("Find", 0), field("Replace (regular expressions: $1 or \\1, \\U…\\E, \\L…\\E)", 1));
        Self { open: false, find, with, mode: Mode::default(), in_selection: false, scope: Scope::Document, history, back: [0; 2], _events: events }
    }
}

/// What Replace makes of one document or file. Applying it writes exactly this text.
struct Change {
    name: String,
    /// The open document and the version `old` is of; a file on disk otherwise, with what `fs:read` said about it.
    from: Result<(u64, u64), Value>,
    old: String,
    new: String,
    count: usize,
}

/// A document, its text and the matches with their replacements.
struct Found {
    id: u64,
    text: String,
    /// Where the searched part begins.
    base: usize,
    matches: Vec<(Range<usize>, String)>,
}

/// The text of an answer of `fs:read` with the line ends the editor uses; `None` for a file that writing back could
/// damage.
fn file_text(read: &Value) -> Option<String> {
    let text = read["text"].as_str().filter(|_| read["lossless"] != false)?;
    Some(if read["mixedEol"] == true { text.to_string() } else { normalize_eol(text) })
}

/// Byte ranges in ascending order as character ranges.
fn in_chars(text: &str, matches: Vec<(Range<usize>, String)>) -> Vec<(Range<usize>, String)> {
    let (mut byte, mut chars) = (0, 0);
    let mut to = |b: usize| {
        chars += text[byte..b].chars().count();
        byte = b;
        chars
    };
    matches.into_iter().map(|(r, t)| (to(r.start)..to(r.end), t)).collect()
}

impl Workbench {
    pub fn open_advanced_find(&mut self, scope: Scope, cx: &mut Context<Self>) {
        let chosen = self.state.doc().map(|d| d.doc.model.slice(d.doc.model.primary().range())).filter(|t| !t.is_empty() && !t.contains('\n'));
        let p = &mut self.ed.find;
        (p.open, p.scope) = (true, scope);
        p.find.update(cx, |f, cx| {
            if let Some(t) = chosen {
                f.set_text(&t, cx);
            }
            f.model.select_all();
            f.focus_soon(cx);
        });
        self.state.find.open = false;
        self.state.find.matches.clear();
        cx.notify();
    }

    pub fn close_advanced_find(&mut self, cx: &mut Context<Self>) {
        self.ed.find.open = false;
        self.features.dialog.update(cx, |d, cx| d.return_focus(cx));
        cx.notify();
    }

    /// Up and Down in a field go through what was searched for before.
    fn recall(&mut self, field: usize, older: bool, cx: &mut Context<Self>) {
        let p = &mut self.ed.find;
        let list = p.history[["find", "replace"][field]].as_array().cloned().unwrap_or_default();
        let at = if older { (p.back[field] + 1).min(list.len()) } else { p.back[field].saturating_sub(1) };
        p.back[field] = at;
        let text = at.checked_sub(1).and_then(|i| list[i].as_str()).unwrap_or_default().to_string();
        [&p.find, &p.with][field].update(cx, |f, cx| f.set_text(&text, cx));
    }

    fn remember_search(&mut self, kind: &str, text: &str) {
        if text.is_empty() {
            return;
        }
        let h = &mut self.ed.find.history;
        if !h.is_object() {
            *h = json!({});
        }
        let mut list = vec![json!(text)];
        list.extend(h[kind].as_array().into_iter().flatten().filter(|v| *v != text).take(REMEMBERED - 1).cloned());
        h[kind] = Value::Array(list);
        self.ed.save("history", self.ed.find.history.clone());
    }

    /// The matches in every document of the scope that has any. `None` when the pattern cannot be used.
    fn find_everywhere(&mut self, writable: bool, cx: &mut Context<Self>) -> Option<Vec<Found>> {
        let p = &self.ed.find;
        let (query, with, mode) = (p.find.read(cx).text(), p.with.read(cx).text(), p.mode);
        if query.is_empty() {
            p.find.update(cx, |f, cx| f.focus_soon(cx));
            return None;
        }
        let active = self.state.doc().map(|d| d.id);
        let (all, selected) = (p.scope == Scope::AllOpen, p.in_selection && p.scope == Scope::Document);
        let work = || -> Result<Vec<Found>, String> {
            let re = replace::build(&query, mode)?;
            let mut out = vec![];
            for d in self.state.docs.iter().filter(|d| (all || Some(d.id) == active) && !(writable && d.doc.model.read_only)) {
                let m = &d.doc.model;
                let parts = if selected { m.reach(Reach::Selection) } else { vec![] };
                let parts = if parts.is_empty() { vec![0..m.len_chars()] } else { parts };
                for r in parts {
                    let text = m.slice(r.clone());
                    let matches = in_chars(&text, replace::matches(&text, &re, Some((&with, mode)))?);
                    if !matches.is_empty() {
                        out.push(Found { id: d.id, text, base: r.start, matches });
                    }
                }
            }
            Ok(out)
        };
        match work() {
            Ok(f) => Some(f),
            Err(e) => {
                self.report(e, true, cx);
                None
            }
        }
    }

    pub fn advanced_find(&mut self, action: FindAction, cx: &mut Context<Self>) {
        self.ed.find.back = [0; 2];
        let writes = matches!(action, FindAction::Replace | FindAction::Preview);
        let (query, with) = (self.ed.find.find.read(cx).text(), self.ed.find.with.read(cx).text());
        let folder = self.ed.find.scope == Scope::Folder;
        // the pattern is checked in any case
        let Some(found) = self.find_everywhere(writes, cx) else { return };
        self.remember_search("find", &query);
        if writes {
            self.remember_search("replace", &with);
        }
        if folder {
            return self.find_in_folder(action, query, with, cx);
        }
        let total: usize = found.iter().map(|f| f.matches.len()).sum();
        match action {
            FindAction::List => self.list_found(&query, total, found, cx),
            FindAction::Count => self.report(format!("{total} match(es)"), false, cx),
            FindAction::Bookmark => {
                let mut lines = 0;
                for f in found {
                    let Some(i) = self.state.index_of(f.id) else { continue };
                    let d = &mut self.state.docs[i].doc;
                    let mut hits: Vec<usize> = f.matches.iter().map(|(r, _)| d.model.line_col(f.base + r.start).0).collect();
                    hits.dedup();
                    lines += hits.len();
                    d.add_bookmarks(hits);
                }
                self.report(format!("Bookmarked {lines} line(s)"), false, cx);
            }
            FindAction::Replace => {
                self.apply_found(found);
                self.report(format!("Replaced {total} occurrence(s)"), false, cx);
            }
            FindAction::Preview if self.ed.find.in_selection && self.ed.find.scope == Scope::Document => self.report("Preview works on whole documents. Turn off “In selection” to preview.", false, cx),
            FindAction::Preview => {
                let changes = found.into_iter().filter_map(|f| self.change_of(f)).collect();
                self.preview_changes(&query, &with, changes, 0, cx);
            }
        }
    }

    /// One undo step per document.
    fn apply_found(&mut self, found: Vec<Found>) {
        let mut edits: Vec<(u64, Vec<(Range<usize>, String)>)> = vec![];
        for f in found {
            let new = f.matches.into_iter().map(|(r, t)| (r.start + f.base..r.end + f.base, t));
            match edits.last_mut().filter(|(id, _)| *id == f.id) {
                Some((_, e)) => e.extend(new),
                None => edits.push((f.id, new.collect())),
            }
        }
        for (id, e) in edits {
            if let Some(i) = self.state.index_of(id) {
                self.state.docs[i].doc.model.apply_edits(e);
                self.state.docs[i].doc.sync_syntax();
            }
        }
        self.state.settle_carets(None);
        self.state.refresh_matches();
    }

    fn list_found(&mut self, query: &str, total: usize, found: Vec<Found>, cx: &mut Context<Self>) {
        let n = if self.ed.find.scope == Scope::AllOpen { self.state.docs.len() } else { 1 };
        self.tools.results.start(format!("{total} match(es) for “{query}” in {n} document(s)"));
        let mut last = None;
        for f in &found {
            let Some(d) = self.state.index_of(f.id).map(|i| &self.state.docs[i]) else { continue };
            // a document without a file is found again by its title
            let path = d.doc.path.clone().unwrap_or_else(|| PathBuf::from(d.doc.title()));
            if last.replace(f.id) != Some(f.id) {
                self.tools.results.rows.push(ResultRow { text: path.to_string_lossy().into_owned(), kind: RowKind::File, target: None });
            }
            for (r, _) in f.matches.iter().take(LISTED) {
                let (line, col) = d.doc.model.line_col(f.base + r.start);
                let text = d.doc.model.line(line);
                let shown: String = text.chars().skip(col.saturating_sub(100)).take(400).collect();
                let units = |from: usize, n: usize| text.chars().skip(from).take(n).map(char::len_utf16).sum();
                self.tools.results.rows.push(ResultRow { text: format!("{:>6}: {}", line + 1, shown.trim()), kind: RowKind::Line, target: Some(Target { path: path.clone(), line, col16: units(0, col), len16: units(col, r.len()) }) });
            }
        }
        cx.notify();
    }

    fn change_of(&self, f: Found) -> Option<Change> {
        let d = &self.state.docs[self.state.index_of(f.id)?];
        let mut new = String::with_capacity(f.text.len());
        let chars: Vec<char> = f.text.chars().collect();
        let mut at = 0;
        for (r, t) in &f.matches {
            new.extend(&chars[at..r.start]);
            new.push_str(t);
            at = r.end;
        }
        new.extend(&chars[at..]);
        let name = d.doc.path.as_ref().map_or_else(|| d.doc.title(), |p| p.to_string_lossy().into_owned());
        Some(Change { name, from: Ok((f.id, d.doc.model.version())), old: f.text, new, count: f.matches.len() })
    }

    /// The same in the files of the open folder: the search service finds them, and its hits are shown in the side bar.
    fn find_in_folder(&mut self, action: FindAction, query: String, with: String, cx: &mut Context<Self>) {
        let mode = self.ed.find.mode;
        let escaped = mode.extended && !mode.regex;
        let search = &mut self.state.search;
        search.query = EditorModel::new(&if escaped { regex::escape(&replace::unescape_extended(&query)) } else { query.clone() });
        search.replacement = EditorModel::new(&with);
        search.opts = FindOptions { case_sensitive: mode.match_case, whole_word: mode.whole_word, regex: mode.regex || escaped };
        self.start_search(cx);
        self.show_side_view(crate::state::SideView::Search, cx);
        if let Some(e) = self.state.search.error.clone() {
            return self.report(e, true, cx);
        }
        cx.spawn(async move |this, cx| {
            // the hits arrive through the service's events
            while this.update(cx, |w, _| w.state.search.pending || w.state.search.running.is_some()).unwrap_or(false) {
                cx.background_executor().timer(POLL).await;
            }
            let Ok((paths, summary)) = this.update(cx, |w, _| (w.state.search.files.iter().map(|f| f.path.clone()).collect::<Vec<_>>(), w.state.search.summary.clone().unwrap_or_default())) else { return };
            if !matches!(action, FindAction::Replace | FindAction::Preview) {
                let _ = this.update(cx, |w, cx| w.report(summary, false, cx));
                return;
            }
            if paths.len() > MAX_FILES {
                let _ = this.update(cx, |w, cx| w.report(format!("{} files match. Narrow the search with the filters of Find in Files.", paths.len()), true, cx));
                return;
            }
            let Ok(re) = replace::build(&query, mode) else { return };
            let (mut changes, mut skipped) = (vec![], 0);
            for p in paths {
                let open = this.update(cx, |w, _| w.state.find_open_path(Path::new(&p)).map(|i| &w.state.docs[i]).map(|d| (d.id, d.doc.model.version(), d.doc.model.read_only, d.doc.model.text()))).ok().flatten();
                let (from, old) = match open {
                    Some((_, _, true, _)) => {
                        skipped += 1;
                        continue;
                    }
                    Some((id, version, _, text)) => (Ok((id, version)), text),
                    None => {
                        let Ok(svc) = this.update(cx, |w, _| w.services.clone()) else { return };
                        let read = svc.call("fs:read", vec![json!(p), json!({})]).await.unwrap_or(Value::Null);
                        match file_text(&read) {
                            Some(t) => (Err(read), t),
                            None => {
                                skipped += 1;
                                continue;
                            }
                        }
                    }
                };
                match replace::replace_all(&old, &re, &with, mode) {
                    Ok((_, 0)) => {}
                    Ok((new, count)) => changes.push(Change { name: p, from, old, new, count }),
                    Err(_) => skipped += 1,
                }
            }
            let _ = this.update(cx, |w, cx| {
                if action == FindAction::Preview || changes.is_empty() {
                    return w.preview_changes(&query, &with, changes, skipped, cx);
                }
                let total: usize = changes.iter().map(|c| c.count).sum();
                let question = format!("Replace {total} occurrence(s) in {} file(s) with “{with}”?", changes.len());
                w.flow(cx, move |f| async move {
                    if !f.confirm(question, "Replace All", "Open files are changed as undoable edits. Closed files are saved with their encoding and line endings; the previous version of each is kept in the Backups folder.").await {
                        return None;
                    }
                    f.update(|w, cx| w.apply_changes(Rc::new(changes), cx))
                });
            });
        })
        .detach();
    }

    /// A list of the documents with their changes; applying writes exactly what was shown.
    fn preview_changes(&mut self, query: &str, with: &str, changes: Vec<Change>, skipped: usize, cx: &mut Context<Self>) {
        if changes.is_empty() {
            return self.report("No matches to replace.", false, cx);
        }
        let total: usize = changes.iter().map(|c| c.count).sum();
        let left_out = if skipped > 0 { format!(" · {skipped} read-only or lossy file(s) skipped") } else { String::new() };
        let subtitle = format!("{total} replacement(s) in {} document(s) · “{query}” → “{with}”{left_out}", changes.len());
        let all = Rc::new(changes);
        let apply = all.clone();
        let mut entries = vec![Entry { label: "Apply all of these changes".into(), status: "A".into(), detail: format!("{total} replacement(s)"), open: Rc::new(move |w, cx| w.apply_changes(apply.clone(), cx)) }];
        for (i, c) in all.iter().enumerate() {
            let all = all.clone();
            entries.push(Entry {
                label: c.name.clone(),
                status: "M".into(),
                detail: format!("{} replacement(s)", c.count),
                open: Rc::new(move |w, cx| {
                    let c = &all[i];
                    let short = Path::new(&c.name).file_name().map_or_else(|| c.name.clone(), |n| n.to_string_lossy().into_owned());
                    w.open_diff(format!("Preview: {short}"), Side::text(format!("{} (current)", c.name), c.old.clone()), Side::text(format!("{} (after replace)", c.name), c.new.clone()), cx);
                }),
            });
        }
        let wb = cx.entity().downgrade();
        let view = cx.new(|cx| ChangesPane::new(wb, PREVIEW, subtitle, entries, None, cx));
        self.open_pane(PREVIEW, view, cx);
    }

    fn apply_changes(&mut self, changes: Rc<Vec<Change>>, cx: &mut Context<Self>) {
        if let Some((id, _)) = self.panes_of::<ChangesPane>().into_iter().find(|(_, p)| p.read(cx).heading == PREVIEW) {
            self.drop_pane(id, cx);
        }
        let svc = self.services.clone();
        cx.spawn(async move |this, cx| {
            let (mut done, mut stale) = (0, vec![]);
            for c in changes.iter() {
                let applied = match &c.from {
                    Ok((id, version)) => this.update(cx, |w, _| w.replace_document(*id, *version, &c.new)).unwrap_or(false),
                    Err(read) => {
                        // written only when the file still has the text that was looked at
                        let now = svc.call("fs:read", vec![json!(c.name), json!({})]).await.unwrap_or(Value::Null);
                        let mut o = json!({ "encoding": read["encoding"], "bom": read["bom"] == true });
                        if read["mixedEol"] != true {
                            o["eol"] = read["eol"].clone();
                        }
                        file_text(&now).as_ref() == Some(&c.old) && svc.call("fs:write", vec![json!(c.name), json!(c.new), o]).await.is_ok_and(|w| w["ok"] == true)
                    }
                };
                if applied { done += 1 } else { stale.push(Path::new(&c.name).file_name().map_or_else(|| c.name.clone(), |n| n.to_string_lossy().into_owned())) }
            }
            let _ = this.update(cx, |w, cx| {
                w.state.settle_carets(None);
                w.state.refresh_matches();
                let left = if stale.is_empty() { String::new() } else { format!("; not changed because they were edited since the preview or could not be saved: {}", stale.join(", ")) };
                w.report(format!("Replaced in {done} document(s){left}"), !stale.is_empty(), cx);
            });
        })
        .detach();
    }

    /// One undo step. False when the document is gone or has other text by now.
    fn replace_document(&mut self, id: u64, version: u64, text: &str) -> bool {
        let Some(i) = self.state.index_of(id).filter(|i| self.state.docs[*i].doc.model.version() == version && !self.state.docs[*i].doc.model.read_only) else { return false };
        self.state.docs[i].doc.model.replace_all_text(text);
        self.state.docs[i].doc.sync_syntax();
        true
    }

    pub(super) fn find_panel(&self, t: &Theme, cx: &mut Context<Self>) -> Option<Div> {
        let p = &self.ed.find;
        if !p.open {
            return None;
        }
        type Flip = fn(&mut FindPanel);
        let toggle = |id: &'static str, label: &'static str, on: bool, flip: Flip| {
            action_button(id, label, on, t).on_click(cx.listener(move |w, _, _, cx| {
                flip(&mut w.ed.find);
                cx.notify();
            }))
        };
        let run = |id: &'static str, label: &'static str, a: FindAction| action_button(id, label, a == FindAction::List, t).on_click(cx.listener(move |w, _, _, cx| w.advanced_find(a, cx)));
        let line = || div().flex().flex_wrap().items_center().gap_1();
        Some(
            div()
                // a click on a button leaves the keyboard in the field, and not in the document behind
                .on_mouse_down(gpui::MouseButton::Left, |_, window, _| window.prevent_default())
                .flex_none()
                .flex()
                .flex_col()
                .gap_1()
                .px_2()
                .py_1()
                .bg(hex(t.sidebar_bg))
                .border_b_1()
                .border_color(hex(t.border))
                .child(
                    line()
                        .child(div().w(px(400.)).child(p.find.clone()))
                        .child(toggle("adv-case", "Aa", p.mode.match_case, |p| p.mode.match_case = !p.mode.match_case))
                        .child(toggle("adv-word", "ab|", p.mode.whole_word, |p| p.mode.whole_word = !p.mode.whole_word))
                        .child(toggle("adv-regex", ".*", p.mode.regex, |p| p.mode.regex = !p.mode.regex))
                        .child(toggle("adv-extended", "\\n", p.mode.extended, |p| p.mode.extended = !p.mode.extended))
                        .child(toggle("adv-selection", "In selection", p.in_selection, |p| p.in_selection = !p.in_selection))
                        .children([("adv-document", "Document", Scope::Document), ("adv-open", "All open", Scope::AllOpen), ("adv-folder", "Folder", Scope::Folder)].map(|(id, label, scope)| {
                            action_button(id, label, p.scope == scope, t).on_click(cx.listener(move |w, _, _, cx| {
                                w.ed.find.scope = scope;
                                cx.notify();
                            }))
                        }))
                        .child(action_button("adv-close", "×", false, t).on_click(cx.listener(|w, _, _, cx| w.close_advanced_find(cx)))),
                )
                .child(
                    line()
                        .child(div().w(px(400.)).child(p.with.clone()))
                        .child(run("adv-find", "Find All", FindAction::List))
                        .child(run("adv-replace", "Replace All", FindAction::Replace))
                        .child(run("adv-preview", "Preview Replace", FindAction::Preview))
                        .child(run("adv-count", "Count", FindAction::Count))
                        .child(run("adv-mark", "Bookmark Lines", FindAction::Bookmark)),
                ),
        )
    }
}

#[cfg(all(test, feature = "test-support"))]
#[path = "find_panel_tests.rs"]
mod tests;
