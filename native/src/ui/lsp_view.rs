//! Language servers in the editor: documents are kept in step with tm-lsp, problems are underlined, and there is a
//! completion list, hover text and go to definition. Parsing and filtering live in [`crate::lsp`].
//!
//! Every document has its own queue, worked off one message at a time. So the server sees the opening, each change and
//! each question in exactly the order they happened, and a slow start of one server does not hold up other documents.
use super::editor_element::{hex, severity_color};
use super::workbench::Workbench;
use crate::debug::same_path;
use crate::document::Severity;
use crate::editor::{Motion, TextChange};
use crate::lsp::{language_id, parse_diagnostics, parse_edits, Completion};
use crate::lsp_actions::markdown_blocks;
use crate::markdown::Block;
use crate::state::{EditCmd, Focus};
use crate::theme::Theme;
use futures::channel::mpsc::{unbounded, UnboundedReceiver, UnboundedSender};
use futures::channel::oneshot;
use futures::StreamExt;
use gpui::prelude::*;
use gpui::{anchored, deferred, div, px, Anchor, AnyElement, Context, MouseButton, MouseMoveEvent, Pixels, Point, Task};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::ops::Range;
use std::path::PathBuf;
use std::time::Duration;
use tm_core::Res;

const HOVER_DELAY: Duration = Duration::from_millis(450);
/// Bigger documents are not sent to language servers.
const MAX_CHARS: usize = 10 << 20;
const VISIBLE_ITEMS: usize = 10;

enum Msg {
    Open { language: &'static str, text: String, version: i64, folder: Option<String> },
    Change { version: i64, changes: Vec<TextChange> },
    Save,
    Close,
    Request { method: &'static str, params: Value, reply: oneshot::Sender<Res> },
}

struct Track {
    path: String,
    language: &'static str,
    version: i64,
    queue: UnboundedSender<Msg>,
    /// Key of the server that has the document; `None` while it opens, or when there is no server for it.
    server: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Hover {
    /// Characters the text is about; the box closes when the pointer leaves them.
    pub range: Range<usize>,
    pub text: String,
    pub problems: String,
    pub docs: Vec<Block>,
}

#[derive(Default)]
pub struct LspUi {
    tracked: HashMap<u64, Track>,
    /// Server key to its latest `state` event.
    servers: HashMap<String, Value>,
    progress: HashMap<String, String>,
    pub completion: Option<Completion>,
    /// Goes up with every completion request, so only the answer to the last one is shown.
    completion_seq: u64,
    pub hover: Option<Hover>,
    hover_at: Option<usize>,
    hover_task: Option<Task<()>>,
    /// The debugger's answer for the hovered expression (ui::debug_tools).
    pub(super) hover_value: Option<Task<()>>,
    /// `lsp.enabled`, read when a document opens.
    enabled: Option<bool>,
    /// The name at the caret, marked where else it is used (ui::occurrences).
    pub(super) occurrences: super::occurrences::Occurrences,
    /// Peek Definition (ui::peek).
    pub peek: Option<super::peek::Peek>,
    /// Signature help, problems of all files, the log (ui::lsp_actions).
    pub actions: super::lsp_actions::LspActions,
}

impl LspUi {
    /// Is any server up and answering?
    pub fn is_ready(&self) -> bool {
        self.servers.values().any(|s| s["state"] == "ready")
    }
}

impl Workbench {
    // ---- document sync

    /// Called on every frame: tell the servers about documents that opened, changed, moved or closed.
    pub(super) fn sync_documents(&mut self, cx: &mut Context<Self>) {
        self.state.sync_breakpoints();
        if !std::mem::take(&mut self.state.moved_breakpoints).is_empty() {
            self.persist_debug(cx);
        }
        let svc = self.services.clone();
        let enabled = *self.lsp.enabled.get_or_insert_with(|| tm_files::settings(svc.host())["lsp.enabled"].as_bool().unwrap_or(true));
        let folder = self.state.explorer.root.clone();
        let mut gone: Vec<u64> = self.lsp.tracked.keys().copied().collect();
        for d in &mut self.state.docs {
            let Some(path) = d.doc.path.as_ref().map(|p| p.to_string_lossy().into_owned()).filter(|p| enabled && !p.contains("://") && d.doc.model.len_chars() <= MAX_CHARS) else { continue };
            let language = language_id(&path);
            if let Some(t) = self.lsp.tracked.get_mut(&d.id).filter(|t| t.path == path && t.language == language) {
                gone.retain(|id| *id != d.id);
                if let Some(changes) = d.doc.lsp_changes.as_mut().filter(|c| !c.is_empty()).map(std::mem::take) {
                    t.version += 1;
                    let _ = t.queue.unbounded_send(Msg::Change { version: t.version, changes });
                }
                continue;
            }
            if let Some(old) = self.lsp.tracked.remove(&d.id) {
                let _ = old.queue.unbounded_send(Msg::Close);
            }
            gone.retain(|id| *id != d.id);
            let (queue, rx) = unbounded();
            let _ = queue.unbounded_send(Msg::Open { language, text: d.doc.model.text(), version: 1, folder: folder.clone() });
            // from this text on, every change is collected
            d.doc.lsp_changes = Some(vec![]);
            d.doc.diagnostics.clear();
            self.lsp.tracked.insert(d.id, Track { path: path.clone(), language, version: 1, queue, server: None });
            Self::work_off(svc.clone(), d.id, path, rx, cx);
        }
        for id in gone {
            if let Some(t) = self.lsp.tracked.remove(&id) {
                let _ = t.queue.unbounded_send(Msg::Close);
            }
        }
    }

    fn work_off(svc: crate::services::Services, id: u64, path: String, mut rx: UnboundedReceiver<Msg>, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let mut open = false;
            while let Some(msg) = rx.next().await {
                match msg {
                    Msg::Open { language, text, version, folder } => {
                        let info = svc.call("lsp:open", vec![json!({ "path": path, "languageId": language, "text": text, "version": version, "folder": folder })]).await.unwrap_or(Value::Null);
                        open = info.is_object();
                        let _ = this.update(cx, |this, cx| this.lsp_opened(id, &path, &info, cx));
                    }
                    Msg::Change { version, changes } if open => {
                        let _ = svc.call("lsp:change", vec![json!({ "path": path, "version": version, "changes": changes.iter().map(wire).collect::<Vec<_>>() })]).await;
                    }
                    Msg::Save if open => {
                        let _ = svc.call("lsp:save", vec![json!(path)]).await;
                    }
                    Msg::Request { method, params, reply } if open => {
                        // the question goes out after the changes before it; its answer does not hold up later changes
                        let answer = svc.call("lsp:request", vec![json!(path), json!(method), params]);
                        cx.spawn(async move |_| reply.send(answer.await)).detach();
                    }
                    Msg::Close => {
                        if open {
                            let _ = svc.call("lsp:close", vec![json!(path)]).await;
                        }
                        return;
                    }
                    _ => {}
                }
            }
        })
        .detach();
    }

    fn lsp_opened(&mut self, id: u64, path: &str, info: &Value, cx: &mut Context<Self>) {
        let Some(t) = self.lsp.tracked.get_mut(&id).filter(|t| t.path == path) else { return };
        match info["key"].as_str() {
            Some(key) => {
                t.server = Some(key.to_string());
                // the server may have reported a newer state while the call was on its way
                self.lsp.servers.entry(key.to_string()).or_insert_with(|| info.clone());
            }
            None => {
                // no server: stop collecting changes nobody will read
                if let Some(i) = self.state.index_of(id) {
                    self.state.docs[i].doc.lsp_changes = None;
                }
            }
        }
        cx.notify();
    }

    pub(super) fn lsp_saved(&self, id: u64) {
        if let Some(t) = self.lsp.tracked.get(&id) {
            let _ = t.queue.unbounded_send(Msg::Save);
        }
    }

    /// Start the servers of the open documents again, for example after installing one or changing the settings.
    pub fn lsp_restart(&mut self, cx: &mut Context<Self>) {
        for (_, t) in self.lsp.tracked.drain() {
            let _ = t.queue.unbounded_send(Msg::Close);
        }
        let keys: Vec<String> = self.lsp.servers.drain().map(|(k, _)| k).collect();
        self.lsp.progress.clear();
        self.lsp.enabled = None;
        let svc = self.services.clone();
        cx.spawn(async move |this, cx| {
            for k in keys {
                let _ = svc.call("lsp:stop", vec![json!(k)]).await;
            }
            let _ = svc.call("lsp:configure", vec![]).await;
            // the next frame opens every document again
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    /// `lsp.enabled` was switched while documents are open.
    pub(super) fn lsp_setting_changed(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.lsp.enabled.is_some_and(|e| e != enabled) {
            for d in &mut self.state.docs {
                d.doc.diagnostics.clear();
            }
            self.lsp_restart(cx);
        }
    }

    /// The latest state of the server that has a document, ready or not.
    pub(super) fn server_of(&self, id: u64) -> Option<&Value> {
        self.lsp.servers.get(self.lsp.tracked.get(&id)?.server.as_ref()?)
    }

    /// The server's state for a document, once it is ready to answer.
    pub(super) fn ready_server(&self, id: u64) -> Option<&Value> {
        let key = self.lsp.tracked.get(&id)?.server.as_ref()?;
        self.lsp.servers.get(key).filter(|s| s["state"] == "ready")
    }

    pub(super) fn can(&self, id: u64, capability: &str) -> bool {
        self.ready_server(id).is_some_and(|s| !matches!(s["capabilities"][capability], Value::Null | Value::Bool(false)))
    }

    /// Ask the server about the current text. `None` when no server has the document.
    pub(super) fn lsp_request(&mut self, id: u64, method: &'static str, params: Value, cx: &mut Context<Self>) -> Option<oneshot::Receiver<Res>> {
        // changes made since the last frame go first
        self.sync_documents(cx);
        let t = self.lsp.tracked.get(&id).filter(|t| t.server.is_some())?;
        let (reply, rx) = oneshot::channel();
        t.queue.unbounded_send(Msg::Request { method, params, reply }).ok()?;
        Some(rx)
    }

    // ---- events

    pub(super) fn on_lsp_event(&mut self, e: &Value, cx: &mut Context<Self>) {
        let key = e["key"].as_str().unwrap_or_default().to_string();
        match e["type"].as_str() {
            Some("diagnostics") => {
                let path = e["path"].as_str().unwrap_or_default();
                self.lsp.actions.set_problems(path, &key, &e["diagnostics"]);
                for d in &mut self.state.docs {
                    if d.doc.path.as_ref().is_some_and(|p| same_path(&p.to_string_lossy(), path, cfg!(windows))) {
                        d.doc.diagnostics = parse_diagnostics(&e["diagnostics"], &d.doc.model);
                    }
                }
            }
            Some("state") => {
                if e["state"] == "stopped" {
                    self.lsp.servers.remove(&key);
                    self.lsp.actions.forget_server(&key);
                    // the underlines in the open documents go with it
                    for d in &mut self.state.docs {
                        if self.lsp.tracked.get(&d.id).is_some_and(|t| t.server.as_ref() == Some(&key)) {
                            d.doc.diagnostics.clear();
                        }
                    }
                } else {
                    // a server that fails to start shows in its own place in the status bar, not over other messages
                    self.lsp.servers.insert(key.clone(), e.clone());
                }
                self.lsp.progress.remove(&key);
            }
            Some("progress") => {
                let v = &e["value"];
                if v["kind"] == "end" {
                    self.lsp.progress.remove(&key);
                } else {
                    let percent = v["percentage"].as_u64().map(|p| format!("{p}%"));
                    let text = [v["title"].as_str().map(String::from), v["message"].as_str().map(String::from), percent].into_iter().flatten().collect::<Vec<_>>().join(" ");
                    self.lsp.progress.insert(key, text);
                }
            }
            Some("message") => {
                if let Some(t) = e["text"].as_str() {
                    self.state.set_status(format!("{}: {t}", e["name"].as_str().unwrap_or("Language server")), e["level"].as_u64().is_some_and(|l| l <= 2));
                }
            }
            Some("request") => {
                self.lsp_server_request(e, cx);
            }
            Some("log") => {
                let lines: Vec<String> = e["lines"].as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from).collect();
                self.lsp_log(&lines);
            }
            _ => {}
        }
        cx.notify();
    }

    /// Server state and problem count of the document for the status bar.
    pub(super) fn lsp_status(&self) -> Option<String> {
        let d = self.state.doc()?;
        let t = self.lsp.tracked.get(&d.id)?;
        let s = self.lsp.servers.get(t.server.as_ref()?)?;
        let state = match self.lsp.progress.get(t.server.as_ref()?).filter(|p| !p.is_empty()) {
            Some(p) => p.clone(),
            None if s["state"] == "ready" => String::new(),
            None => s["state"].as_str().unwrap_or_default().to_string(),
        };
        let count = |s: Severity| d.doc.diagnostics.iter().filter(|x| x.severity == s).count();
        let mut out = s["name"].as_str().unwrap_or("LSP").to_string();
        if !state.is_empty() {
            out.push_str(&format!(" ({state})"));
        }
        for (n, one) in [(count(Severity::Error), "error"), (count(Severity::Warning), "warning")] {
            if n > 0 {
                out.push_str(&format!(" · {n} {one}{}", if n == 1 { "" } else { "s" }));
            }
        }
        Some(out)
    }

    // ---- completion

    /// Ctrl+Space, or typing.
    pub fn show_completion(&mut self, trigger: Option<char>, cx: &mut Context<Self>) {
        self.lsp.completion_seq += 1;
        let seq = self.lsp.completion_seq;
        let Some((id, pos, caret)) = self.state.doc().map(|d| (d.id, d.doc.model.utf16_pos(d.doc.model.primary().head), d.doc.model.primary().head)) else { return };
        if self.state.focus != Focus::Editor {
            return;
        }
        let context = match trigger {
            Some(c) => json!({ "triggerKind": 2, "triggerCharacter": c.to_string() }),
            None => json!({ "triggerKind": 1 }),
        };
        let params = json!({ "position": { "line": pos.0, "character": pos.1 }, "context": context });
        let server = if self.can(id, "completionProvider") { self.lsp_request(id, "textDocument/completion", params, cx) } else { None };
        // ---- extensions and snippets add to the list (ui::ext_host)
        let theirs = self.ext_completions(cx);
        let mut more = if trigger.is_none() { self.snippet_items() } else { vec![] };
        // ---- words of the open documents (ui::completions)
        if server.is_none() && trigger.is_none() {
            more.extend(self.word_items());
        }
        if server.is_none() && theirs.is_empty() && more.is_empty() {
            return;
        }
        cx.spawn(async move |this, cx| {
            let list = match server {
                Some(answer) => answer.await.ok().and_then(Res::ok).unwrap_or(Value::Null),
                None => Value::Null,
            };
            for answer in theirs {
                if let Ok(Ok(v)) = answer.await {
                    more.extend(super::ext_host::completion_items(&v));
                }
            }
            let _ = this.update(cx, |this, cx| {
                // servers answer out of order: a late answer must not close the list of a newer one
                if this.lsp.completion_seq != seq {
                    return;
                }
                let current = this.state.doc().filter(|d| d.id == id && this.state.focus == Focus::Editor);
                this.lsp.completion = current.and_then(|d| Completion::with(id, &list, &json!(more), &d.doc.model, caret));
                this.describe_chosen(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Many servers give the signature of an item only when asked about it: ask for the chosen one.
    fn describe_chosen(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.lsp.completion.as_ref().map(|c| c.doc) else { return };
        if !self.ready_server(id).is_some_and(|s| s["capabilities"]["completionProvider"]["resolveProvider"] == true) {
            return;
        }
        let Some((i, raw)) = self.lsp.completion.as_mut().and_then(Completion::undescribed) else { return };
        let Some(answer) = self.lsp_request(id, "completionItem/resolve", raw.clone(), cx) else { return };
        cx.spawn(async move |this, cx| {
            let Ok(Ok(full)) = answer.await else { return };
            let _ = this.update(cx, |this, cx| {
                if let Some(c) = this.lsp.completion.as_mut().filter(|c| c.doc == id) {
                    c.describe(i, &raw, &full);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn close_completion(&mut self) {
        self.lsp.completion = None;
        // an answer that is still on its way is not wanted any more
        self.lsp.completion_seq += 1;
    }

    /// Text was typed into the document: open, narrow or close the list.
    pub(super) fn completion_after_typing(&mut self, typed: &str, cx: &mut Context<Self>) {
        self.lsp.hover = None;
        self.signature_follow(Some(typed), cx);
        let mut chars = typed.chars();
        let (Some(c), None) = (chars.next(), chars.next()) else { return self.close_completion() };
        let Some(id) = self.state.doc().map(|d| d.id).filter(|_| self.state.focus == Focus::Editor) else { return };
        if c.is_alphanumeric() || c == '_' {
            let open = self.refilter_completion();
            self.describe_chosen(cx);
            if !open || self.lsp.completion.as_ref().is_some_and(|x| x.incomplete) {
                self.show_completion(None, cx);
            }
            return;
        }
        self.close_completion();
        let trigger = self.ready_server(id).and_then(|s| s["capabilities"]["completionProvider"]["triggerCharacters"].as_array()).is_some_and(|t| t.iter().any(|x| x.as_str() == Some(typed))) || self.ext_triggers(typed);
        if trigger {
            self.show_completion(Some(c), cx);
        }
    }

    fn refilter_completion(&mut self) -> bool {
        let Some(c) = self.lsp.completion.as_mut() else { return false };
        let keep = self.state.doc().is_some_and(|d| d.id == c.doc && c.refilter(&d.doc.model));
        if !keep {
            self.close_completion();
        }
        keep
    }

    /// Keys that belong to the open list. True when the key is used up.
    pub(super) fn completion_key(&mut self, cmd: EditCmd, cx: &mut Context<Self>) -> bool {
        self.lsp.hover = None;
        // ---- the menu of the right mouse button (ui::context_menu)
        if self.menu_key(cmd, cx) {
            return true;
        }
        // ---- the panel of Peek Definition (ui::peek)
        if self.peek_key(cmd, cx) {
            return true;
        }
        let here = self.state.focus == Focus::Editor;
        if here && self.lsp.completion.is_none() && self.signature_key(cmd) {
            cx.notify();
            return true;
        }
        let Some(c) = self.lsp.completion.as_mut().filter(|_| here) else { return false };
        match cmd {
            EditCmd::Move(Motion::Up, false) => c.step(-1),
            EditCmd::Move(Motion::Down, false) => c.step(1),
            EditCmd::Enter | EditCmd::Tab => self.accept_completion(cx),
            EditCmd::Escape => self.close_completion(),
            _ => return false,
        }
        self.describe_chosen(cx);
        cx.notify();
        true
    }

    pub(super) fn completion_after_key(&mut self, cmd: EditCmd, cx: &mut Context<Self>) {
        self.signature_follow(None, cx);
        match cmd {
            _ if self.lsp.completion.is_none() => {}
            EditCmd::Backspace => {
                self.refilter_completion();
            }
            _ => self.close_completion(),
        }
    }

    fn accept_completion(&mut self, cx: &mut Context<Self>) {
        let Some(c) = self.lsp.completion.take() else { return };
        self.close_completion();
        let Some(d) = self.state.doc_mut().filter(|d| d.id == c.doc) else { return };
        let (Some(ins), Some(item)) = (c.insertion(&d.doc.model), c.chosen().cloned()) else { return };
        let additional = item.additional.clone();
        let id = d.id;
        // edits elsewhere were computed for the text before the insertion and go first
        let line = d.doc.model.line_col(d.doc.model.primary().head).0;
        let above = parse_edits(&additional, &d.doc.model).into_iter().filter(|(r, _)| d.doc.model.line_col(r.end).0 < line).collect();
        d.doc.model.apply_edits(above);
        let at = d.doc.model.primary().head - ins.before;
        d.doc.model.complete(ins.before, ins.after, &ins.text, ins.select);
        // ---- Tab goes on to the next stop of a snippet (crate::look)
        d.doc.sync_syntax();
        d.doc.stops = (ins.stops.len() > 1).then(|| (ins.stops.iter().map(|r| r.start + at..r.end + at).collect(), 0));
        self.state.document_edited();
        if additional.is_empty() && item.raw["textmason"] != true && self.ready_server(id).is_some_and(|s| s["capabilities"]["completionProvider"]["resolveProvider"] == true) {
            self.resolve_completion(id, item.raw, line, cx);
        }
        cx.notify();
    }

    /// Some servers work out the import an item needs only when asked about that item.
    fn resolve_completion(&mut self, id: u64, item: Value, line: usize, cx: &mut Context<Self>) {
        let version = self.state.index_of(id).map(|i| self.state.docs[i].doc.model.version());
        let Some(answer) = self.lsp_request(id, "completionItem/resolve", item, cx) else { return };
        cx.spawn(async move |this, cx| {
            let Ok(Ok(full)) = answer.await else { return };
            let _ = this.update(cx, |this, cx| {
                let Some(i) = this.state.index_of(id) else { return };
                let m = &mut this.state.docs[i].doc.model;
                let edits: Vec<_> = parse_edits(full["additionalTextEdits"].as_array().map_or(&[], Vec::as_slice), m).into_iter().filter(|(r, _)| m.line_col(r.end).0 < line).collect();
                // the positions only fit the text the question was about
                if edits.is_empty() || Some(m.version()) != version {
                    return;
                }
                m.apply_edits(edits);
                this.state.docs[i].doc.sync_syntax();
                this.state.document_edited();
                cx.notify();
            });
        })
        .detach();
    }

    // ---- hover

    /// The pointer moved over the editor.
    pub(super) fn hover_moved(&mut self, e: &MouseMoveEvent, cx: &mut Context<Self>) {
        let pos = if e.pressed_button.is_none() { self.text_under(e.position) } else { None };
        if self.lsp.hover.as_ref().is_some_and(|h| !pos.is_some_and(|p| h.range.contains(&p))) {
            self.lsp.hover = None;
            cx.notify();
        }
        if pos == self.lsp.hover_at {
            return;
        }
        self.lsp.hover_at = pos;
        self.lsp.hover_task = pos.filter(|_| self.lsp.hover.is_none()).map(|p| {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(HOVER_DELAY).await;
                let _ = this.update(cx, |this, cx| this.show_hover_at(p, cx));
            })
        });
    }

    /// The character under the pointer; `None` in the gutter, outside, or right of the text.
    fn text_under(&self, p: Point<Pixels>) -> Option<usize> {
        let l = self.layout.as_ref()?;
        if !l.bounds.contains(&p) || p.x < l.text_left || self.state.palette.open || self.state.prompt.is_some() {
            return None;
        }
        let (row, between) = l.row_at(p.y);
        if between {
            return None;
        }
        let laid = l.lines.iter().find(|x| x.row == row)?;
        // the character the pointer is on, not the nearest gap between two characters
        let byte = laid.shaped.index_for_x(p.x - l.text_left + l.scroll_left_px)?;
        let col = laid.map.partition_point(|b| *b <= byte).checked_sub(1)?;
        Some(self.state.doc()?.doc.model.pos(laid.line, laid.from + col))
    }

    /// Ctrl+K Ctrl+I: about the text at the caret.
    pub fn show_hover(&mut self, cx: &mut Context<Self>) {
        if let Some(p) = self.state.doc().map(|d| d.doc.model.primary().head) {
            self.show_hover_at(p, cx);
        }
    }

    /// Problems at `pos`, and what the server knows about it.
    fn show_hover_at(&mut self, pos: usize, cx: &mut Context<Self>) {
        let Some(d) = self.state.doc() else { return };
        let (id, m) = (d.id, &d.doc.model);
        let word = m.word_at(pos);
        let hit: Vec<_> = d.doc.diagnostics.iter().filter(|x| x.range.contains(&pos) || x.range.start == pos).collect();
        let range = hit.iter().fold(if word.is_empty() { pos..pos + 1 } else { word }, |r, x| r.start.min(x.range.start)..r.end.max(x.range.end));
        // ---- who changed this line, while blame is shown (ui::git_view)
        let blamed = self.blame_of(id).and_then(|b| b.lines.get(m.line_col(pos).0)).map(|l| crate::markdown::parse(&l.1)).unwrap_or_default();
        let problems: Vec<String> = hit.iter().rev().map(|x| if x.source.is_empty() { x.message.clone() } else { format!("{} ({})", x.message, x.source) }).collect();
        let text = problems.join("\n");
        let (line, character) = m.utf16_pos(pos);
        let notes = crate::markdown::plain(&blamed);
        let known = [&text, &notes].into_iter().filter(|x| !x.is_empty()).cloned().collect::<Vec<_>>().join("\n\n");
        self.lsp.hover = (!known.is_empty()).then(|| Hover { range: range.clone(), text: known.clone(), problems: text.clone(), docs: blamed.clone() });
        cx.notify();
        // ---- while paused, the value comes first (ui::debug_tools)
        self.lsp.hover_value = None;
        if self.debug_hover(pos, cx) {
            return;
        }
        let theirs = self.ext_hovers(pos, cx);
        if !theirs.is_empty() {
            self.hover_more(id, range.clone(), theirs, cx);
        }
        if !self.can(id, "hoverProvider") {
            return;
        }
        let Some(answer) = self.lsp_request(id, "textDocument/hover", json!({ "position": { "line": line, "character": character } }), cx) else { return };
        self.lsp.hover_task = Some(cx.spawn(async move |this, cx| {
            let Ok(Ok(v)) = answer.await else { return };
            let mut docs = markdown_blocks(&v["contents"]);
            if docs.is_empty() {
                return;
            }
            docs.extend(blamed);
            let more = crate::markdown::plain(&docs);
            let _ = this.update(cx, |this, cx| {
                if this.state.doc().is_some_and(|d| d.id == id) {
                    let all = if text.is_empty() { more } else { format!("{text}\n\n{more}") };
                    this.lsp.hover = Some(Hover { range, text: all, problems: text, docs });
                    cx.notify();
                }
            });
        }));
    }

    /// What extensions know about the text under the pointer goes below the rest.
    fn hover_more(&mut self, id: u64, range: Range<usize>, answers: Vec<oneshot::Receiver<Res>>, cx: &mut Context<Self>) {
        self.lsp.hover_value = Some(cx.spawn(async move |this, cx| {
            let mut docs = vec![];
            for a in answers {
                if let Ok(Ok(v)) = a.await {
                    docs.extend(super::ext_host::hover_blocks(&v));
                }
            }
            if docs.is_empty() {
                return;
            }
            let _ = this.update(cx, |w, cx| {
                if w.state.doc().is_none_or(|d| d.id != id) {
                    return;
                }
                let more = crate::markdown::plain(&docs);
                let h = w.lsp.hover.get_or_insert(Hover { range, text: String::new(), problems: String::new(), docs: vec![] });
                h.text = if h.text.is_empty() { more } else { format!("{}\n\n{more}", h.text) };
                h.docs.extend(docs);
                cx.notify();
            });
        }));
    }

    // ---- go to definition

    /// F12, or a click with Ctrl (Cmd on macOS).
    pub fn go_to_definition(&mut self, cx: &mut Context<Self>) {
        // ---- the places come from ui::peek, which shows them when there are several
        self.find_definitions(false, cx);
    }

    /// The spelling an open document uses for a path (on Windows a server may answer `c:\` for `C:\`).
    pub(super) fn open_path_like(&self, path: PathBuf) -> PathBuf {
        let p = path.to_string_lossy();
        let open = self.state.docs.iter().filter_map(|d| d.doc.path.as_ref()).find(|o| same_path(&o.to_string_lossy(), &p, cfg!(windows))).cloned();
        open.unwrap_or(path)
    }

    // ---- drawing

    pub(super) fn lsp_popups(&self, t: &Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        self.completion_popup(t, cx).into_iter().chain(self.hover_popup(t)).chain(self.signature_popup(t)).collect()
    }

    fn signature_popup(&self, t: &Theme) -> Option<AnyElement> {
        let (pos, body) = self.signature_box(t).filter(|_| self.lsp.completion.is_none() && self.lsp.hover.is_none())?;
        // above the line, so the text being typed stays visible
        let at = self.place_of(pos)?;
        Some(deferred(anchored().anchor(Anchor::BottomLeft).position(at).child(popup(t).child(body))).with_priority(1).into_any_element())
    }

    /// Below a text position, or `None` when it is scrolled out of view.
    fn place_of(&self, pos: usize) -> Option<Point<Pixels>> {
        let l = self.layout.as_ref()?;
        let (line, col) = self.state.doc()?.doc.model.line_col(pos);
        let b = l.caret_bounds(line, col)?;
        (b.top() >= l.bounds.top() - px(1.) && b.bottom() <= l.bounds.bottom() + l.line_height).then_some(b.origin)
    }

    /// Top and bottom of the caret's line in the window.
    pub(super) fn caret_line(&self) -> Option<(Pixels, Pixels)> {
        let at = self.place_of(self.state.doc()?.doc.model.primary().head)?;
        Some((at.y, at.y + self.layout.as_ref()?.line_height))
    }

    fn completion_popup(&self, t: &Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let c = self.lsp.completion.as_ref().filter(|c| self.state.doc().is_some_and(|d| d.id == c.doc) && self.state.focus == Focus::Editor)?;
        let at = self.place_of(c.word_start)?;
        let first = c.selected.saturating_sub(VISIBLE_ITEMS - 1);
        let rows = c.shown.iter().enumerate().skip(first).take(VISIBLE_ITEMS).map(|(k, &i)| {
            let it = &c.items[i];
            let on = |x: u32| hex(if k == c.selected { t.on_selection(x) } else { x });
            div()
                .id(("completion", k))
                .debug_selector(|| format!("completion-{k}"))
                .h(px(22.))
                .px_2()
                .flex()
                .items_center()
                .gap_3()
                .rounded_sm()
                .when(k == c.selected, |s| s.bg(hex(t.selection)))
                .hover(|s| s.bg(hex(t.hover)))
                .child(div().w(px(70.)).flex_none().text_size(px(11.)).text_color(on(t.accent)).child(it.kind))
                .child(div().flex_none().flex().child(it.label.clone()).child(div().text_color(on(t.muted)).child(it.signature.clone())))
                .child(div().flex_1().min_w_0().truncate().text_size(px(11.)).text_color(on(t.muted)).child(it.detail.clone()))
                .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    if let Some(c) = this.lsp.completion.as_mut() {
                        c.selected = k;
                    }
                    this.accept_completion(cx);
                }))
        });
        let panel = popup(t).w(px(460.)).p_1().whitespace_nowrap().children(rows);
        Some(below(at, self.layout.as_ref()?.line_height, panel))
    }

    fn hover_popup(&self, t: &Theme) -> Option<AnyElement> {
        let h = self.lsp.hover.as_ref().filter(|_| self.lsp.completion.is_none())?;
        let at = self.place_of(h.range.start)?;
        let worst = self.state.doc()?.doc.diagnostics.iter().filter(|d| d.range.start < h.range.end && h.range.start <= d.range.end).map(|d| d.severity).min();
        let problems = h.problems.lines().map(|l| div().min_h(px(16.)).child(l.to_string()));
        let body = div().id("hover-text").max_h(px(320.)).overflow_y_scroll().flex().flex_col().gap_2().children(problems).children(super::lsp_actions::docs_view(&h.docs, t));
        let panel = popup(t).max_w(px(640.)).px_3().py_2().text_size(px(12.)).child(body).when_some(worst, |s, w| s.border_color(hex(severity_color(w, t))));
        Some(below(at, self.layout.as_ref()?.line_height, panel))
    }
}

fn popup(t: &Theme) -> gpui::Div {
    div().occlude().flex().flex_col().bg(hex(t.sidebar_bg)).border_1().border_color(hex(t.border)).rounded_md().shadow_lg().text_size(px(13.)).text_color(hex(t.fg))
}

/// Under the line at `at`, or above it when there is no room below.
fn below(at: Point<Pixels>, line_height: Pixels, panel: gpui::Div) -> AnyElement {
    let gap = line_height + px(2.);
    deferred(anchored().anchor(Anchor::TopLeft).position(at).child(div().py(gap).child(panel))).with_priority(1).into_any_element()
}

/// A change as `lsp:change` takes it.
fn wire(c: &TextChange) -> Value {
    json!({ "range": { "start": { "line": c.start.0, "character": c.start.1 }, "end": { "line": c.end.0, "character": c.end.1 } }, "text": c.text })
}
