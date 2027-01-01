//! What language servers do on request: rename, references, formatting, code actions, signature help, symbols, and the
//! edits a server asks for itself. The document queue that keeps servers in step is in [`super::lsp_view`].
use super::editor_element::hex;
use super::flow::Flow;
use super::markdown_view;
use super::quick_pick::PickItem;
use super::results_view::RowKind;
use super::workbench::Workbench;
use crate::debug::same_path;
use crate::lsp::{parse_edits, parse_locations, Location};
use crate::lsp_actions::{code_actions, command_params, ranges_touch, signature, symbol_kind, symbols, text_edits, workspace_edits, Signature, Symbol};
use crate::markdown::Block;
use crate::editor::Motion;
use crate::state::{EditCmd, Focus};
use crate::theme::Theme;
use futures::FutureExt;
use gpui::prelude::*;
use gpui::{div, px, AnyElement, Context, FontWeight, HighlightStyle, StyledText};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;

const LOG_LINES: usize = 5000;

/// The open signature help box.
pub struct SignatureHelp {
    doc: u64,
    answer: Value,
    pub shown: Signature,
    /// Line and position the call starts at: the box closes when the caret leaves the line or moves before it.
    line: usize,
    from: usize,
}

#[derive(Default)]
pub struct LspActions {
    pub signature: Option<SignatureHelp>,
    signature_seq: u64,
    pub log: Vec<String>,
    /// Problems by file, including files that are not open.
    pub problems: BTreeMap<String, Vec<Value>>,
    /// Which server reported the problems of a file.
    owners: BTreeMap<String, String>,
}

impl LspActions {
    pub(super) fn set_problems(&mut self, path: &str, server: &str, list: &Value) {
        let list = list.as_array().cloned().unwrap_or_default();
        if list.is_empty() {
            self.problems.remove(path);
            self.owners.remove(path);
        } else {
            self.problems.insert(path.into(), list);
            self.owners.insert(path.into(), server.into());
        }
    }

    pub(super) fn forget_server(&mut self, key: &str) {
        self.problems.retain(|p, _| self.owners.get(p).is_none_or(|k| k != key));
        self.owners.retain(|_, k| k != key);
    }
}

/// Outcome of applying a workspace edit.
struct Applied {
    files: usize,
    failure: Option<String>,
}

impl Flow {
    /// Ask the server of document `id` for the user, who sees an error.
    async fn lsp(&self, id: u64, method: &'static str, params: Value) -> Option<Value> {
        match self.ask_server(id, method, params).await? {
            Ok(v) => Some(v).filter(|v| !v.is_null()),
            Err(e) => {
                self.fail(e);
                None
            }
        }
    }

    /// A question the user did not ask for, such as signature help while typing: an error only goes to the log.
    async fn lsp_quietly(&self, id: u64, method: &'static str, params: Value) -> Option<Value> {
        self.ask_server(id, method, params).await?.ok().filter(|v| !v.is_null())
    }

    async fn ask_server(&self, id: u64, method: &'static str, params: Value) -> Option<tm_core::Res> {
        let answer = self.update(|w, cx| w.lsp_request(id, method, params, cx))??.await.ok()?;
        if let Err(e) = &answer {
            self.update(|w, _| w.lsp_log(&[format!("{method} failed: {e}")]));
        }
        Some(answer)
    }

    /// Open documents get one undoable edit each; other files are rewritten with their encoding and line endings.
    /// Edits a server sends on its own were already limited to the workspace by tm-lsp; for edits the user asked for,
    /// closed files outside the workspace need a yes first.
    async fn apply_workspace_edit(&self, edit: &Value, confirm_outside: bool) -> Applied {
        let mut entries: Vec<(Option<PathBuf>, String, Vec<Value>)> = vec![];
        for (uri, edits) in workspace_edits(edit) {
            let path = tm_lsp::uri_to_path(&uri, tm_core::platform()).map(PathBuf::from);
            entries.push((path.and_then(|p| self.update(|w, _| w.open_path_like(p))), uri, edits));
        }
        if confirm_outside {
            let closed: Vec<Value> = self.update(|w, _| entries.iter().filter_map(|e| e.0.as_ref()).filter(|p| w.state.find_open_path(p).is_none()).map(|p| json!(p.to_string_lossy())).collect()).unwrap_or_default();
            let outside = if closed.is_empty() { Ok(json!([])) } else { self.call("lsp:outside", vec![json!(closed)]).await };
            let names = match outside {
                Ok(v) => v.as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>().join("\n"),
                Err(e) => return Applied { files: 0, failure: Some(e) },
            };
            if !names.is_empty() && !self.confirm("The language server also wants to change files outside the workspace:", "Change These Files", names).await {
                return Applied { files: 0, failure: Some("cancelled".into()) };
            }
        }
        let (mut files, mut failed) = (0, vec![]);
        for (path, uri, edits) in entries {
            let Some(path) = path else {
                failed.push(uri);
                continue;
            };
            let done = match self.update(|w, _| w.edit_open_document(&path, &edits)).flatten() {
                Some(done) => done,
                None => self.edit_closed_file(&path, &edits).await,
            };
            match done {
                Ok(()) => files += 1,
                Err(e) => failed.push(format!("{}: {e}", file_name(&path))),
            }
        }
        if !failed.is_empty() {
            self.fail(format!("Some edits were not applied: {}", failed.join("; ")));
        }
        Applied { files, failure: (!failed.is_empty()).then(|| failed.join("; ")) }
    }

    async fn edit_closed_file(&self, path: &std::path::Path, edits: &[Value]) -> Result<(), String> {
        let p = json!(path.to_string_lossy());
        let r = self.call("fs:read", vec![p.clone(), json!({})]).await?;
        let text = r["text"].as_str().filter(|_| r["lossless"] == true).ok_or("cannot be edited safely (binary, large or not cleanly decoded)")?;
        let text = tm_lsp::apply_text_edits(text, &text_edits(edits))?;
        let w = self.call("fs:write", vec![p, json!(text), json!({ "encoding": r["encoding"], "eol": r["eol"], "bom": r["bom"] })]).await?;
        if w["ok"] == true { Ok(()) } else { Err(w["message"].as_str().or(w["error"].as_str()).unwrap_or("could not be written").into()) }
    }
}

fn file_name(p: &std::path::Path) -> String {
    p.file_name().map_or_else(|| p.to_string_lossy().into_owned(), |n| n.to_string_lossy().into_owned())
}

impl Workbench {
    pub(super) fn lsp_log(&mut self, lines: &[String]) {
        let log = &mut self.lsp.actions.log;
        log.extend_from_slice(lines);
        let extra = log.len().saturating_sub(LOG_LINES);
        log.drain(..extra);
    }

    /// False when the file is not open.
    /// `None` when the file is not open.
    fn edit_open_document(&mut self, path: &std::path::Path, edits: &[Value]) -> Option<Result<(), String>> {
        let i = self.state.find_open_path(path)?;
        let d = &mut self.state.docs[i].doc;
        if d.model.read_only {
            return Some(Err("read-only".into()));
        }
        d.model.apply_edits(parse_edits(edits, &d.model));
        d.sync_syntax();
        if self.state.active == Some(i) {
            self.state.document_edited();
        }
        Some(Ok(()))
    }

    /// The active document and the caret as an LSP position.
    fn lsp_here(&self) -> Option<(u64, Value)> {
        let d = self.state.doc()?;
        let (line, character) = d.doc.model.utf16_pos(d.doc.model.primary().head);
        Some((d.id, json!({ "line": line, "character": character })))
    }

    /// Like [`Self::lsp_here`] when the server can do `capability`; otherwise says that it cannot.
    fn lsp_ready_here(&mut self, capability: &str, what: &str) -> Option<(u64, Value)> {
        let (id, at) = self.lsp_here()?;
        if !self.can(id, capability) {
            self.state.set_status(format!("No language server is ready to {what} in this file"), false);
            return None;
        }
        Some((id, at))
    }

    // ---- rename

    /// F2. Where no server can rename, the key keeps its other meanings.
    pub fn rename_symbol(&mut self, cx: &mut Context<Self>) {
        let here = self.lsp_here().filter(|(id, _)| self.state.focus == Focus::Editor && self.can(*id, "renameProvider"));
        let Some((id, at)) = here else {
            cx.propagate();
            return;
        };
        let word = self.state.doc().map(|d| d.doc.model.slice(d.doc.model.word_at(d.doc.model.primary().head))).unwrap_or_default();
        let prepares = self.ready_server(id).is_some_and(|s| s["capabilities"]["renameProvider"]["prepareProvider"] == true);
        self.flow(cx, move |f| async move {
            let mut current = word;
            if prepares {
                let Some(p) = f.lsp(id, "textDocument/prepareRename", json!({ "position": at })).await else {
                    f.fail("This symbol cannot be renamed.");
                    return None;
                };
                let range = if p["range"].is_object() { p["range"].clone() } else { p.clone() };
                if let Some(name) = p["placeholder"].as_str() {
                    current = name.into();
                } else if range["start"].is_object() {
                    current = f.update(|w, _| {
                        let m = &w.state.doc()?.doc.model;
                        let pos = |v: &Value| Some(m.pos_from_utf16(v["line"].as_u64()? as usize, v["character"].as_u64()? as usize));
                        Some(m.slice(pos(&range["start"])?..pos(&range["end"])?))
                    })??;
                }
            }
            if current.is_empty() {
                f.note("Put the caret on a name to rename it.");
                return None;
            }
            let name = f.input(format!("Rename {current} to…"), current.clone()).await.filter(|n| *n != current)?;
            let Some(edit) = f.lsp(id, "textDocument/rename", json!({ "position": at, "newName": name })).await else {
                f.fail(format!("The language server could not rename {current}."));
                return None;
            };
            let done = f.apply_workspace_edit(&edit, true).await;
            if done.failure.is_none() {
                f.note(format!("Renamed {current} → {name} in {} file(s)", done.files));
            }
            Some(())
        });
    }

    // ---- places

    pub fn find_references(&mut self, cx: &mut Context<Self>) {
        let Some((id, at)) = self.lsp_ready_here("referencesProvider", "find references") else { return cx.notify() };
        let word = self.state.doc().map(|d| d.doc.model.slice(d.doc.model.word_at(d.doc.model.primary().head))).filter(|w| !w.is_empty()).unwrap_or_else(|| "symbol".into());
        self.flow(cx, move |f| async move {
            let list = f.lsp(id, "textDocument/references", json!({ "position": at, "context": { "includeDeclaration": true } })).await.unwrap_or(Value::Null);
            let ends: Vec<(u64, u64)> = list.as_array().into_iter().flatten().map(|l| (l["range"]["end"]["line"].as_u64().unwrap_or(0), l["range"]["end"]["character"].as_u64().unwrap_or(0))).collect();
            let places = parse_locations(&list, tm_core::platform());
            let mut files: Vec<(PathBuf, Vec<(usize, usize, usize)>)> = vec![];
            for (p, end) in places.iter().zip(ends) {
                let len = if end.0 as usize == p.line { (end.1 as usize).saturating_sub(p.col16) } else { 0 };
                match files.iter_mut().find(|(f, _)| *f == p.path) {
                    Some((_, l)) => l.push((p.line, p.col16, len)),
                    None => files.push((p.path.clone(), vec![(p.line, p.col16, len)])),
                }
            }
            f.update(|w, _| w.tools.results.start(format!("{} reference(s) to {word} in {} file(s)", places.len(), files.len())));
            for (path, places) in files {
                let lines = f.lines_of(&path).await;
                let rows = places.into_iter().map(|(l, c, n)| (l, c, n, lines.get(l).cloned().unwrap_or_default())).collect();
                f.update(|w, _| {
                    let label = w.relative_name(&path);
                    w.tools.results.file(path, label, rows)
                });
            }
            Some(())
        });
    }

    /// The path as shown to people: relative to the open folder when it is inside.
    pub(super) fn relative_name(&self, path: &std::path::Path) -> String {
        let p = path.to_string_lossy();
        self.state.explorer.root.as_ref().map_or_else(|| p.to_string(), |r| crate::workspace::relative(&p, r).to_string())
    }

    /// Declaration, type definition or implementation: the place itself, or a list when there are several.
    pub fn go_to_place(&mut self, method: &'static str, capability: &'static str, what: &'static str, cx: &mut Context<Self>) {
        let Some((id, at)) = self.lsp_ready_here(capability, &format!("find {what}s")) else { return cx.notify() };
        self.flow(cx, move |f| async move {
            let v = f.lsp(id, method, json!({ "position": at })).await.unwrap_or(Value::Null);
            let mut places = parse_locations(&v, tm_core::platform());
            let place: Location = match places.len() {
                0 => {
                    f.note(format!("No {what} found"));
                    return None;
                }
                1 => places.remove(0),
                _ => {
                    let items = f.update(|w, _| places.iter().enumerate().map(|(i, p)| PickItem::new(format!("{}:{}", w.relative_name(&p.path), p.line + 1), "", i)).collect::<Vec<_>>())?;
                    let i = f.pick(format!("{} {what}s", places.len()), items).await?.value.as_u64()? as usize;
                    places.remove(i)
                }
            };
            f.update(|w, cx| w.open_at(w.open_path_like(place.path), place.line, place.col16, 0, cx))
        });
    }

    pub fn workspace_symbol(&mut self, cx: &mut Context<Self>) {
        let (svc, root) = (self.services.clone(), self.state.explorer.root.clone().unwrap_or_default());
        let source = Rc::new(move |q: String| {
            let (answer, root) = (svc.call("lsp:workspaceSymbol", vec![json!(q)]), root.clone());
            async move {
                let list = answer.await.unwrap_or(Value::Null);
                list.as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|s| {
                        let path = s["path"].as_str()?;
                        let at = &s["location"]["range"]["start"];
                        Some(PickItem::new(s["name"].as_str()?, format!("{} · {}", symbol_kind(&s["kind"]), crate::workspace::relative(path, &root)), json!([path, at["line"], at["character"]])))
                    })
                    .take(300)
                    .collect()
            }
            .boxed_local()
        });
        self.flow(cx, move |f| async move {
            let rx = f.update(|w, cx| w.tools.pick.update(cx, |p, cx| p.ask_live("Symbol name (from running language servers)".into(), source, cx)))?;
            let v = rx.await.ok()??.value;
            let n = |i: usize| v[i].as_u64().unwrap_or(0) as usize;
            f.update(|w, cx| w.open_at(w.open_path_like(PathBuf::from(v[0].as_str().unwrap_or_default())), n(1), n(2), 0, cx))
        });
    }

    /// The names in the active document as its language server sees them, for Go to Symbol and the outline.
    /// The receiver gets `None` when no server knows this document.
    pub fn document_symbols(&mut self, cx: &mut Context<Self>) -> futures::channel::oneshot::Receiver<Option<Vec<Symbol>>> {
        let (tx, rx) = futures::channel::oneshot::channel();
        match self.lsp_here().filter(|(id, _)| self.can(*id, "documentSymbolProvider")) {
            // the asking view may be closed by the time the answer comes
            None => drop(tx.send(None)),
            Some((id, _)) => self.flow(cx, move |f| async move {
                let v = f.lsp_quietly(id, "textDocument/documentSymbol", json!({})).await;
                drop(tx.send(v.as_ref().map(symbols)));
                Some(())
            }),
        }
        rx
    }

    // ---- formatting

    pub fn format_document(&mut self, cx: &mut Context<Self>) {
        let served = self.lsp_here().is_some_and(|(id, _)| self.can(id, "documentFormattingProvider"));
        // ---- without a server, an extension may know the language (ui::ext_host)
        if !served && self.ext_format(cx) {
            return;
        }
        self.format("documentFormattingProvider", "textDocument/formatting", Value::Null, cx);
    }

    pub fn format_selection(&mut self, cx: &mut Context<Self>) {
        let Some(range) = self.selection_range() else { return };
        self.format("documentRangeFormattingProvider", "textDocument/rangeFormatting", range, cx);
    }

    fn selection_range(&self) -> Option<Value> {
        let m = &self.state.doc()?.doc.model;
        let (a, b) = (m.utf16_pos(m.primary().start()), m.utf16_pos(m.primary().end()));
        Some(json!({ "start": { "line": a.0, "character": a.1 }, "end": { "line": b.0, "character": b.1 } }))
    }

    fn format(&mut self, capability: &'static str, method: &'static str, range: Value, cx: &mut Context<Self>) {
        let Some((id, _)) = self.lsp_ready_here(capability, "format text") else { return cx.notify() };
        let Some((version, options)) = self.state.doc().map(|d| (d.doc.model.version(), json!({ "tabSize": d.doc.model.tab_size, "insertSpaces": d.doc.model.insert_spaces }))) else { return };
        let mut params = json!({ "options": options });
        if range.is_object() {
            params["range"] = range;
        }
        self.flow(cx, move |f| async move {
            let edits = f.lsp(id, method, params).await?;
            f.update(|w, _| {
                let Some(i) = w.state.index_of(id) else { return };
                let d = &mut w.state.docs[i].doc;
                // the positions only fit the text the question was about
                if d.model.version() != version {
                    return w.state.set_status("The text changed while it was being formatted. Format again.", false);
                }
                d.model.apply_edits(parse_edits(edits.as_array().map_or(&[], Vec::as_slice), &d.model));
                d.sync_syntax();
                w.state.document_edited();
            })
        });
    }

    // ---- code actions

    pub fn show_code_actions(&mut self, cx: &mut Context<Self>) {
        // ---- a misspelled word at the caret (ui::spell_view)
        let word = self.misspelled_here();
        let served = self.state.doc().is_some_and(|d| self.can(d.id, "codeActionProvider"));
        if word.is_some() && !served {
            return self.spelling_suggestions(cx);
        }
        let Some((id, _)) = self.lsp_ready_here("codeActionProvider", "suggest changes") else { return cx.notify() };
        let Some(range) = self.selection_range() else { return };
        let path = self.state.doc().and_then(|d| d.doc.path.as_ref()).map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        let near: Vec<Value> = self.lsp.actions.problems.iter().filter(|(p, _)| same_path(p, &path, cfg!(windows))).flat_map(|(_, l)| l).filter(|d| ranges_touch(&d["range"], &range)).cloned().collect();
        self.flow(cx, move |f| async move {
            let list = f.lsp(id, "textDocument/codeAction", json!({ "range": range, "context": { "diagnostics": near, "triggerKind": 1 } })).await.unwrap_or(Value::Null);
            let list = code_actions(&list);
            let mut spelling = vec![];
            if let Some((w, _)) = &word {
                spelling = f.spelling_items(w).await;
            }
            if list.is_empty() && spelling.is_empty() {
                f.note("No code actions here");
                return None;
            }
            let items = list.iter().map(|a| PickItem::new(a["title"].as_str().unwrap_or_default().replace('\n', " "), a["kind"].as_str().unwrap_or_default(), a.clone())).chain(spelling).collect();
            let mut action = f.pick_at_caret("Code actions", items).await?.value;
            if let Some((w, at)) = word.filter(|_| ["spelling", "spellingAdd", "spellingIgnore"].iter().any(|k| !action[k].is_null())) {
                return f.spelling_chosen(id, &w, at, &action).await;
            }
            // a plain Command has its name in `command`, a CodeAction a Command object
            if action["command"].is_string() {
                f.lsp(id, "workspace/executeCommand", command_params(&action)).await;
                return None;
            }
            let resolves = f.update(|w, _| w.ready_server(id).is_some_and(|s| s["capabilities"]["codeActionProvider"]["resolveProvider"] == true))?;
            if !action["edit"].is_object() && resolves {
                action = f.lsp(id, "codeAction/resolve", action.clone()).await.unwrap_or(action);
            }
            if action["edit"].is_object() {
                let done = f.apply_workspace_edit(&action["edit"], true).await;
                if done.failure.is_some() {
                    return None;
                }
            }
            if action["command"].is_object() {
                f.lsp(id, "workspace/executeCommand", command_params(&action["command"])).await;
            }
            Some(())
        });
    }

    /// `workspace/applyEdit` and `window/showMessageRequest`.
    pub(super) fn lsp_server_request(&mut self, e: &Value, cx: &mut Context<Self>) {
        let e = e.clone();
        self.flow(cx, move |f| async move {
            let answer = if e["method"] == "workspace/applyEdit" {
                let done = f.apply_workspace_edit(&e["params"]["edit"], false).await;
                match done.failure {
                    None => json!({ "applied": true }),
                    Some(why) => json!({ "applied": false, "failureReason": why }),
                }
            } else {
                let text = format!("{}: {}", e["name"].as_str().unwrap_or("Language server"), e["params"]["message"].as_str().unwrap_or_default());
                let actions: Vec<Value> = e["params"]["actions"].as_array().into_iter().flatten().filter(|a| a["title"].is_string()).cloned().collect();
                let titles = actions.iter().filter_map(|a| a["title"].as_str().map(String::from)).collect();
                let answer = f.update(|w, cx| w.notice(text, e["params"]["type"] == 1, titles, cx))?;
                answer.await.ok().flatten().and_then(|i| actions.get(i).cloned()).unwrap_or(Value::Null)
            };
            drop(f.call("lsp:respond", vec![e["id"].clone(), answer]).await);
            Some(())
        });
    }

    // ---- signature help

    /// Ctrl+Shift+Space, or a character the server named while typing.
    pub fn show_signature(&mut self, trigger: Option<char>, cx: &mut Context<Self>) {
        let Some((id, at)) = self.lsp_here() else { return };
        if !self.can(id, "signatureHelpProvider") {
            return;
        }
        let Some(line) = self.state.doc().map(|d| d.doc.model.line_col(d.doc.model.primary().head).0) else { return };
        let caret = self.state.doc().map_or(0, |d| d.doc.model.primary().head);
        let again = self.lsp.actions.signature.is_some();
        self.lsp.actions.signature_seq += 1;
        let seq = self.lsp.actions.signature_seq;
        let kind = if trigger.is_some() { 2 } else if again { 3 } else { 1 };
        let mut context = json!({ "triggerKind": kind, "isRetrigger": again });
        // some servers reject null for a field that is merely optional
        if let Some(c) = trigger {
            context["triggerCharacter"] = json!(c.to_string());
        }
        self.flow(cx, move |f| async move {
            let answer = f.lsp_quietly(id, "textDocument/signatureHelp", json!({ "position": at, "context": context })).await.unwrap_or(Value::Null);
            f.update(|w, _| {
                if w.lsp.actions.signature_seq != seq {
                    return;
                }
                let from = w.lsp.actions.signature.as_ref().map_or(caret, |s| s.from.min(caret));
                w.lsp.actions.signature = signature(&answer, None).map(|shown| SignatureHelp { doc: id, answer, shown, line, from });
            })
        });
    }

    pub(super) fn close_signature(&mut self) {
        self.lsp.actions.signature = None;
        self.lsp.actions.signature_seq += 1;
    }

    /// After typing or moving: ask again, or close the box when the caret left the call.
    pub(super) fn signature_follow(&mut self, typed: Option<&str>, cx: &mut Context<Self>) {
        let Some((id, _)) = self.lsp_here() else { return };
        let one = typed.and_then(|t| t.chars().next().filter(|c| c.len_utf8() == t.len()));
        let trigger = one.filter(|c| {
            self.ready_server(id).is_some_and(|s| {
                let has = |k: &str| s["capabilities"]["signatureHelpProvider"][k].as_array().is_some_and(|l| l.iter().any(|x| x.as_str() == Some(&c.to_string())));
                has("triggerCharacters") || (self.lsp.actions.signature.is_some() && has("retriggerCharacters"))
            })
        });
        if trigger.is_some() {
            return self.show_signature(trigger, cx);
        }
        let Some(open) = &self.lsp.actions.signature else { return };
        let inside = self.state.doc().is_some_and(|d| {
            let m = &d.doc.model;
            let head = m.primary().head;
            d.id == open.doc && m.primary().is_empty() && head >= open.from && m.line_col(head).0 == open.line
        });
        if inside { self.show_signature(None, cx) } else { self.close_signature() }
    }

    /// Keys of the open box: Escape closes it, Up and Down go through the overloads. True when the key is used up.
    pub(super) fn signature_key(&mut self, cmd: EditCmd) -> bool {
        match cmd {
            EditCmd::Escape if self.lsp.actions.signature.is_some() => {
                self.close_signature();
                true
            }
            EditCmd::Move(Motion::Up, false) => self.signature_step(false),
            EditCmd::Move(Motion::Down, false) => self.signature_step(true),
            _ => false,
        }
    }

    fn signature_step(&mut self, down: bool) -> bool {
        let Some(s) = self.lsp.actions.signature.as_mut().filter(|s| s.shown.count > 1) else { return false };
        let n = s.shown.count;
        let i = if down { (s.shown.index + 1) % n } else { (s.shown.index + n - 1) % n };
        s.shown = signature(&s.answer, Some(i)).unwrap_or_else(|| s.shown.clone());
        true
    }

    pub(super) fn signature_box(&self, t: &Theme) -> Option<(usize, gpui::Div)> {
        let s = self.lsp.actions.signature.as_ref().filter(|s| self.state.doc().is_some_and(|d| d.id == s.doc) && self.state.focus == Focus::Editor)?;
        let strong = HighlightStyle { font_weight: Some(FontWeight::BOLD), color: Some(hex(t.accent)), ..Default::default() };
        let label = StyledText::new(s.shown.label.clone()).with_highlights(s.shown.active.clone().map(|r| (r, strong)));
        let count = (s.shown.count > 1).then(|| div().text_size(px(11.)).text_color(hex(t.muted)).child(format!("{} of {} (↑ ↓)", s.shown.index + 1, s.shown.count)));
        let body = div().px_3().py_2().max_w(px(640.)).flex().flex_col().gap_1().children(count).child(div().font(super::editor_element::mono_font()).text_size(px(12.)).child(label)).children(docs_view(&s.shown.docs, t));
        Some((self.state.doc()?.doc.model.primary().head, body))
    }

    // ---- problems, log and the servers themselves

    pub fn show_problems(&mut self, cx: &mut Context<Self>) {
        let lists: Vec<(PathBuf, Vec<Value>)> = self.lsp.actions.problems.iter().map(|(p, l)| (PathBuf::from(p), l.clone())).collect();
        let count = |n: u64| lists.iter().flat_map(|(_, l)| l).filter(|d| d["severity"].as_u64().unwrap_or(1) == n).count();
        let title = if lists.is_empty() { "No problems reported by language servers.".to_string() } else { format!("Problems: {} error(s), {} warning(s), {} file(s)", count(1), count(2), lists.len()) };
        self.tools.results.start(title);
        for (path, mut list) in lists {
            list.sort_by_key(|d| d["range"]["start"]["line"].as_u64());
            let rows = list
                .iter()
                .map(|d| {
                    let at = |k: &str| d["range"]["start"][k].as_u64().unwrap_or(0) as usize;
                    let kind = ["error", "error", "warning", "info", "hint"][d["severity"].as_u64().unwrap_or(1).min(4) as usize];
                    let source = d["source"].as_str().map(|s| format!(" ({s})")).unwrap_or_default();
                    (at("line"), at("character"), 0, format!("{kind}: {}{source}", d["message"].as_str().unwrap_or_default().replace('\n', " ")))
                })
                .collect();
            let label = self.relative_name(&path);
            self.tools.results.file(path, label, rows);
        }
        cx.notify();
    }

    pub fn show_lsp_log(&mut self, cx: &mut Context<Self>) {
        self.tools.results.start("Language Servers");
        let text = self.lsp.actions.log.join("\n");
        self.tools.results.print(&text, RowKind::Line);
        cx.notify();
    }

    pub fn server_actions(&mut self, cx: &mut Context<Self>) {
        let server = self.state.doc().and_then(|d| self.server_of(d.id)).cloned();
        let mut items = vec![];
        let mut title = "Language servers".to_string();
        if let Some(s) = &server {
            let name = s["name"].as_str().unwrap_or("server");
            title = format!("{name} ({}) — {}", s["state"].as_str().unwrap_or_default(), s["root"].as_str().unwrap_or_default());
            items.push(PickItem::new(format!("Restart {name}"), "", "lsp:restart"));
            items.push(PickItem::new(format!("Stop {name}"), "", "lsp:stop"));
        }
        items.extend([("Show Language Servers log", "log"), ("Show Problems", "problems"), ("List language servers…", "list")].map(|(l, v)| PickItem::new(l, "", v)));
        self.flow(cx, move |f| async move {
            match f.pick(title, items).await?.text().as_str() {
                "log" => f.update(|w, cx| w.show_lsp_log(cx))?,
                "problems" => f.update(|w, cx| w.show_problems(cx))?,
                "list" => f.update(|w, cx| w.list_servers(cx))?,
                channel => {
                    if let Err(e) = f.call(channel, vec![server?["key"].clone()]).await {
                        f.fail(e);
                    }
                }
            }
            Some(())
        });
    }

    /// Running and configured servers; choosing a running one restarts it.
    pub fn list_servers(&mut self, cx: &mut Context<Self>) {
        self.flow(cx, |f| async move {
            let v = f.call("lsp:servers", vec![]).await.ok()?;
            let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
            let running = v["running"].as_array().into_iter().flatten().map(|s| PickItem::new(format!("{}: {}", text(&s["name"]), text(&s["state"])), format!("{} document(s) · {}", s["documents"], text(&s["root"])), s["key"].clone()));
            let available = v["available"].as_array().into_iter().flatten().map(|c| {
                let languages = c["languages"].as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>().join(", ");
                let place = c["path"].as_str().map_or_else(|| format!("{} not found on PATH", text(&c["command"])), String::from);
                PickItem::new(text(&c["id"]), format!("{languages} · {place}"), Value::Null)
            });
            let chosen = f.pick("Running and configured language servers (setting lsp.servers)", running.chain(available).collect()).await?;
            if chosen.value.is_string() {
                f.call("lsp:restart", vec![chosen.value]).await.ok()?;
            }
            Some(())
        });
    }
}

impl Flow {
    /// The lines of a file as it is in its tab, or on disk.
    async fn lines_of(&self, path: &std::path::Path) -> Vec<String> {
        let open = self.update(|w, _| w.state.find_open_path(path).map(|i| w.state.docs[i].doc.model.text())).flatten();
        let text = match open {
            Some(t) => t,
            None => self.call("fs:readText", vec![json!(path.to_string_lossy())]).await.ok().and_then(|v| v.as_str().map(String::from)).unwrap_or_default(),
        };
        text.lines().map(String::from).collect()
    }
}

/// Documentation inside a small box; web links open in the browser.
pub(super) fn docs_view(docs: &[Block], t: &Theme) -> Vec<AnyElement> {
    let style = markdown_view::Style { theme: *t, size: 12., on_link: Rc::new(|url, _, cx| markdown_view::open_web(url, cx)), base: None };
    markdown_view::render(docs, &style)
}
