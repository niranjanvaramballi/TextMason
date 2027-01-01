//! Files and the session: opening and closing groups of files, recent files, templates, auto save, properties, and
//! bringing back the folder, tabs, unsaved text and carets at the next start.
use super::flow::Flow;
use super::quick_pick::PickItem;
use super::workbench::{apply_settings, load_document, load_document_as, Workbench};
use crate::document::{Document, ENCODINGS};
use crate::editor::{DisplayMap, EditorModel, Selection};
use crate::form::Form;
use crate::hot_exit::Recovered;
use crate::instance::{self, Request, Target};
use crate::services::Services;
use chrono::{DateTime, Local};
use futures::{channel::mpsc::UnboundedReceiver, StreamExt};
use gpui::{AppContext, AsyncApp, Context, ExternalPaths, Task, WeakEntity, WindowHandle};
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::time::Duration;

const SESSION_DELAY: Duration = Duration::from_millis(1500);
/// Closed files that can be reopened.
const MAX_CLOSED: usize = 100;

pub struct Files {
    /// The `recent` store: `files` and `folders`, latest first.
    pub recent: Value,
    /// Documents of the last frame with their paths, to notice opening, renaming and closing however it happened.
    known: HashMap<u64, Option<PathBuf>>,
    folder: Option<String>,
    closed: VecDeque<PathBuf>,
    /// Session keeping starts with [`Workbench::start`], once the last session is back.
    pub(super) keeping: bool,
    saved: Value,
    timer: Option<Task<()>>,
    /// Document id to the version its auto save waits for.
    auto: HashMap<u64, (u64, Task<()>)>,
    /// Files in the large file viewer.
    large: Vec<PathBuf>,
}

impl Files {
    pub fn new(services: &Services) -> Self {
        Self { recent: super::editing::load_store(services, "recent"), known: HashMap::new(), folder: None, closed: VecDeque::new(), keeping: false, saved: Value::Null, timer: None, auto: HashMap::new(), large: vec![] }
    }
}

/// `list` with `path` in front, at most `limit` long.
fn push_recent(list: &Value, path: &str, limit: usize) -> Value {
    let same = |p: &str| crate::debug::same_path(p, path, !cfg!(target_os = "linux"));
    let old = list.as_array().into_iter().flatten().filter_map(Value::as_str).filter(|p| !same(p));
    json!(std::iter::once(path).chain(old).take(limit.max(1)).collect::<Vec<_>>())
}

fn name_of(path: &str) -> String {
    path.rsplit(['/', '\\']).next().unwrap_or(path).to_string()
}

/// `file:12:5` on the command line, unless a file has that very name.
pub fn split_position(arg: &str, exists: impl Fn(&str) -> bool) -> (String, Option<(usize, usize)>) {
    if exists(arg) {
        return (arg.to_string(), None);
    }
    let number = |s: &str| s.parse::<usize>().ok().filter(|n| *n > 0);
    let Some((rest, last)) = arg.rsplit_once(':').and_then(|(r, n)| Some((r, number(n)?))) else { return (arg.to_string(), None) };
    match rest.rsplit_once(':').and_then(|(r, n)| Some((r, number(n)?))) {
        Some((file, line)) => (file.to_string(), Some((line, last))),
        // "C:3" is a drive, not a file
        None if rest.len() > 1 => (rest.to_string(), Some((last, 1))),
        None => (arg.to_string(), None),
    }
}

/// Carets and scrolling in the form the session file has always had.
fn view_json(m: &EditorModel, sels: &[Selection], view: &DisplayMap, scroll_top: f32) -> Value {
    let place = |pos: usize| {
        let (l, c) = m.utf16_pos(pos);
        json!({ "lineNumber": l + 1, "column": c + 1 })
    };
    let carets: Vec<Value> = sels.iter().map(|s| json!({ "inSelectionMode": !s.is_empty(), "selectionStart": place(s.anchor), "position": place(s.head) })).collect();
    let top = view.at_row(scroll_top as usize, m.rope()).0;
    json!({ "cursorState": carets, "viewState": { "scrollLeft": 0, "firstPosition": { "lineNumber": top + 1, "column": 1 }, "firstPositionDeltaTop": 0 }, "contributionsState": {} })
}

/// (selections, first line on screen) of a view in the session file.
fn read_view(m: &EditorModel, v: &Value) -> (Vec<Selection>, usize) {
    let place = |p: &Value| Some(m.pos_from_utf16((p["lineNumber"].as_u64()? as usize).saturating_sub(1), (p["column"].as_u64()? as usize).saturating_sub(1)));
    let sels = v["cursorState"].as_array().into_iter().flatten().filter_map(|c| Some(Selection::new(place(&c["selectionStart"])?, place(&c["position"])?))).collect();
    (sels, (v["viewState"]["firstPosition"]["lineNumber"].as_u64().unwrap_or(1) as usize).saturating_sub(1))
}

impl Workbench {
    /// Start-up: the last session, text left over from a crash, and the files on the command line.
    pub fn start(&mut self, args: Vec<String>, cx: &mut Context<Self>) {
        self.load_shortcuts(cx);
        // ---- a copy of what was printed last is not kept (ui::help)
        let _ = std::fs::remove_dir_all(super::help::print_dir(&self.services));
        let (svc, hot) = (self.services.clone(), self.lifecycle.hot_exit.clone());
        let restore = self.ed.settings["window.restoreSession"] != false;
        cx.spawn(async move |this, cx| {
            let kept = svc.call("store:get", vec![json!("session")]).await.unwrap_or(Value::Null);
            // the layout of the window comes back with or without the files
            let panel = kept["panel"].clone();
            let session = if restore { kept } else { Value::Null };
            let h = hot.clone();
            let mut left = cx.background_spawn(async move { h.left_over() }).await;
            restore_session(&this, &svc, &session, &mut left, cx).await;
            if let Ok(rest) = this.update(cx, |w, cx| w.restore_left(left, cx)) {
                rest.await;
            }
            let kept_folder = session["folder"].as_str().filter(|f| Path::new(f).is_dir()).map(String::from);
            let folder = open_targets(&this, &svc, instance::targets(&args, &std::env::current_dir().unwrap_or_default()), cx).await.or(kept_folder);
            let _ = this.update(cx, |w, cx| {
                w.restore_panel(&panel, folder, cx);
                w.ed.files.keeping = true;
                w.watch_open_files();
                cx.notify();
            });
        })
        .detach();
    }

    /// The folder, the groups with their tabs, and the carets.
    pub(super) fn session(&self) -> Value {
        let tab = |g: usize, id: &u64| {
            let d = &self.state.docs[self.state.index_of(*id)?];
            let path = d.doc.path.as_ref().map(|p| p.to_string_lossy());
            let dirty = d.doc.is_dirty();
            if d.doc.scratch || (path.is_none() && !dirty) || (!dirty && path.as_ref().is_some_and(|p| p.contains("://"))) {
                return None;
            }
            let own = g == self.state.groups.focused || d.doc.parked.is_none();
            let view = match d.doc.parked.as_ref().filter(|_| !own) {
                Some(p) => view_json(&d.doc.model, &p.sels, &p.view, p.scroll_top),
                None => view_json(&d.doc.model, d.doc.model.selections(), &d.doc.view, d.scroll_top),
            };
            let mut t = json!({ "path": path, "title": d.doc.title(), "view": view, "language": d.doc.mode.id });
            if dirty {
                t["hot"] = json!(self.lifecycle.hot_exit.id_for(*id));
            } else {
                t["kind"] = json!("text");
            }
            if d.doc.mode_chosen {
                t["languageChosen"] = json!(true);
            }
            Some((*id, t))
        };
        let groups: Vec<Value> = self
            .state
            .groups
            .list
            .iter()
            .enumerate()
            .map(|(g, l)| {
                let tabs: Vec<(u64, Value)> = l.tabs.iter().filter_map(|id| tab(g, id)).collect();
                let active = tabs.iter().position(|(id, _)| Some(*id) == l.active).map_or(-1, |i| i as i64);
                json!({ "tabs": tabs.into_iter().map(|t| t.1).collect::<Vec<_>>(), "active": active })
            })
            .collect();
        let mut groups = groups;
        // ---- the large file viewer's tabs come last (ui::large_view)
        if let Some(tabs) = groups.first_mut().and_then(|g| g["tabs"].as_array_mut()) {
            tabs.extend(self.ed.files.large.iter().map(|p| json!({ "path": p, "title": name_of(&p.to_string_lossy()), "kind": "large" })));
        }
        json!({ "folder": self.state.explorer.root, "orientation": if self.state.groups.stacked { "column" } else { "row" }, "groups": groups, "focused": self.state.groups.focused, "blockSelect": self.state.look.block_select, "panel": self.panel_kept })
    }

    /// Write the session at once; the app is about to end.
    pub(super) fn save_session_now(&mut self) {
        self.save_place();
        if self.ed.files.keeping {
            let s = self.session();
            if let Err(e) = self.services.call_blocking("store:set", vec![json!("session"), s]) {
                eprintln!("The session could not be saved: {e}");
            }
        }
    }

    /// With the session kept, closing never asks: unsaved text comes back at the next start.
    pub(super) fn keeps_unsaved(&self) -> bool {
        self.ed.files.keeping && self.ed.settings["window.restoreSession"] != false
    }

    pub(super) fn files_sync(&mut self, cx: &mut Context<Self>) {
        let now: HashMap<u64, Option<PathBuf>> = self.state.docs.iter().map(|d| (d.id, d.doc.path.clone())).collect();
        if now != self.ed.files.known {
            let known = std::mem::replace(&mut self.ed.files.known, now.clone());
            for (id, path) in &now {
                let before = known.get(id);
                if before == Some(path) {
                    continue;
                }
                if let Some(p) = path {
                    self.remember("files", &p.to_string_lossy());
                }
                if before.is_none() {
                    self.warn_lossy(*id, cx);
                }
                // another name can mean another language and other rules
                if before.is_some() {
                    let svc = self.services.clone();
                    if let Some(i) = self.state.index_of(*id) {
                        apply_settings(&svc, &mut self.state.docs[i].doc);
                    }
                }
            }
            for path in known.into_iter().filter(|(id, _)| !now.contains_key(id)).filter_map(|(_, p)| p) {
                self.ed.files.closed.push_back(path);
                if self.ed.files.closed.len() > MAX_CLOSED {
                    self.ed.files.closed.pop_front();
                }
            }
        }
        if self.state.explorer.root != self.ed.files.folder {
            self.ed.files.folder = self.state.explorer.root.clone();
            if let Some(f) = self.ed.files.folder.clone() {
                self.remember("folders", &f);
            }
        }
        if let Some(title) = self.state.doc_mut().and_then(|d| d.doc.model.take_refused().then(|| d.doc.title())) {
            self.state.set_status(format!("{title} is read-only"), true);
        }
        let large: Vec<PathBuf> = self.panes_of::<super::large_view::LargeView>().into_iter().map(|(_, v)| v.read(cx).path.clone()).collect();
        if large != self.ed.files.large {
            for p in large.iter().filter(|p| !self.ed.files.large.contains(p)).cloned().collect::<Vec<_>>() {
                self.remember("files", &p.to_string_lossy());
            }
            self.ed.files.large = large;
        }
        self.schedule_auto_save(cx);
        self.schedule_session(cx);
    }

    fn schedule_session(&mut self, cx: &mut Context<Self>) {
        if !self.ed.files.keeping || self.ed.files.timer.is_some() {
            return;
        }
        // what changes only by moving the caret is written when the app closes
        let sig = json!([self.ed.files.folder, self.state.groups.list.iter().map(|g| json!([g.tabs, g.active])).collect::<Vec<_>>(), self.dirty_docs(), self.state.groups.stacked, self.state.look.block_select, self.ed.files.large, self.panel_kept]);
        if sig == self.ed.files.saved {
            return;
        }
        self.ed.files.saved = sig;
        self.ed.files.timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SESSION_DELAY).await;
            let _ = this.update(cx, |w, cx| {
                w.ed.files.timer = None;
                let s = w.session();
                w.ed.save("session", s);
                w.schedule_session(cx);
            });
        }));
    }

    // ---- recent files

    fn remember(&mut self, kind: &str, path: &str) {
        if path.contains("://") {
            return;
        }
        let limit = self.ed.settings["files.recentLimit"].as_u64().unwrap_or(20) as usize;
        let r = &mut self.ed.files.recent;
        if !r.is_object() {
            *r = json!({ "files": [], "folders": [] });
        }
        r[kind] = push_recent(&r[kind], path, limit);
        self.ed.save("recent", self.ed.files.recent.clone());
    }

    /// (folders, files), latest first.
    pub(super) fn recent_paths(&self) -> (Vec<PathBuf>, Vec<PathBuf>) {
        let list = |kind: &str| self.ed.files.recent[kind].as_array().into_iter().flatten().filter_map(|p| p.as_str().map(PathBuf::from)).collect();
        (list("folders"), list("files"))
    }

    pub fn open_recent(&mut self, cx: &mut Context<Self>) {
        let text = |l: Vec<PathBuf>| l.into_iter().map(|p| p.to_string_lossy().into_owned()).collect::<Vec<_>>();
        let (folders, files) = self.recent_paths();
        let mut items: Vec<PickItem> = text(folders).into_iter().map(|p| PickItem::new(format!("{}/", name_of(&p)), p.clone(), json!({ "folder": p }))).collect();
        items.extend(text(files).into_iter().map(|p| PickItem::new(name_of(&p), p.clone(), json!({ "file": p }))));
        self.flow(cx, |f| async move {
            let v = f.pick("Open recent", items).await?.value;
            f.update(|w, cx| match (v["folder"].as_str(), v["file"].as_str()) {
                (Some(p), _) => w.open_folder(PathBuf::from(p), cx),
                (_, Some(p)) => w.open_path(PathBuf::from(p), cx),
                _ => {}
            })
        });
    }

    pub fn clear_recent(&mut self, cx: &mut Context<Self>) {
        self.ed.files.recent = json!({ "files": [], "folders": [] });
        self.ed.save("recent", self.ed.files.recent.clone());
        self.report("The list of recent files is empty", false, cx);
    }

    // ---- opening

    pub fn reopen_closed(&mut self, cx: &mut Context<Self>) {
        while let Some(p) = self.ed.files.closed.pop_back() {
            if self.state.find_open_path(&p).is_none() {
                return self.open_path(p, cx);
            }
        }
        self.report("No closed file to reopen", false, cx);
    }

    pub fn new_from_template(&mut self, cx: &mut Context<Self>) {
        self.flow(cx, |f| async move {
            let answer = match f.call("fs:templates", vec![]).await {
                Ok(v) => v,
                Err(e) => {
                    f.fail(e);
                    return None;
                }
            };
            let mut items: Vec<PickItem> = answer["files"].as_array().into_iter().flatten().filter_map(Value::as_str).map(|p| PickItem::new(name_of(p), "", p)).collect();
            items.push(PickItem::new("Open templates folder…", "", Value::Null));
            let path = f.pick("Choose a document template", items).await?.text();
            if path.is_empty() {
                return f.update(|w, cx| {
                    w.open_folder(PathBuf::from(answer["dir"].as_str().unwrap_or_default()), cx);
                    w.focus_explorer(cx);
                });
            }
            match f.call("fs:readText", vec![json!(path)]).await {
                Ok(Value::String(text)) => f.update(|w, cx| w.new_with(&text, Some(&path), cx)),
                Ok(_) => f.fail("This template is not a text file").into(),
                Err(e) => f.fail(e).into(),
            }
        });
    }

    /// A new, unsaved document with this text. `like` names a file whose language it gets.
    pub fn new_with(&mut self, text: &str, like: Option<&str>, cx: &mut Context<Self>) {
        self.new_file(cx);
        let Some(d) = self.state.doc_mut() else { return };
        d.doc.model.type_text(&crate::editor::model::normalize_eol(text));
        d.doc.model.set_caret(0);
        d.doc.sync_syntax();
        if let Some(l) = like {
            let first = text.lines().next().unwrap_or("");
            let mode = crate::languages::detect(l, first, &[]);
            d.doc.set_mode(mode);
            d.doc.mode_chosen = true;
        }
        d.scroll_top = 0.0;
        cx.notify();
    }

    /// Show text of the app's own in a tab: it can be searched and copied, but not changed.
    pub fn show_text(&mut self, title: &str, text: &str, cx: &mut Context<Self>) {
        if let Some(i) = self.state.docs.iter().position(|d| d.doc.scratch && d.doc.name.as_deref() == Some(title)) {
            self.state.docs[i].doc.model.read_only = false;
            self.state.docs[i].doc.model.replace_all_text(text);
            self.state.docs[i].doc.model.read_only = true;
            self.state.docs[i].doc.sync_syntax();
            self.state.activate(i);
        } else {
            self.state.new_untitled();
            if let Some(d) = self.state.doc_mut() {
                (d.doc.name, d.doc.scratch, d.doc.model) = (Some(title.into()), true, EditorModel::new(text));
                d.doc.model.read_only = true;
            }
        }
        self.features.settings.model.open = false;
        cx.notify();
    }

    pub(super) fn drop_paths(&mut self, paths: &ExternalPaths, cx: &mut Context<Self>) {
        for p in paths.paths() {
            if p.is_dir() { self.open_folder(p.clone(), cx) } else { self.open_path(p.clone(), cx) }
        }
    }

    pub fn close_folder(&mut self, cx: &mut Context<Self>) {
        self.state.explorer = Default::default();
        self.scm.update(cx, |s, cx| s.set_folder(None, cx));
        cx.notify();
    }

    // ---- saving and closing several

    pub fn save_all(&mut self, cx: &mut Context<Self>) {
        let ids = self.dirty_docs();
        self.flow(cx, |f| async move {
            for id in ids {
                f.save(id).await?;
            }
            Some(())
        });
    }

    /// Close every tab, or all but the active one, asking about unsaved changes; a cancelled question stops it.
    pub fn close_many(&mut self, keep_active: bool, cx: &mut Context<Self>) {
        self.state.settle_groups();
        let g = &self.state.groups;
        let ids: Vec<u64> = if keep_active {
            g.list[g.focused].tabs.iter().filter(|t| Some(**t) != g.list[g.focused].active).copied().collect()
        } else {
            self.state.docs.iter().map(|d| d.id).collect()
        };
        if !keep_active {
            self.tools_close_panes(cx);
        }
        self.close_tabs(ids, keep_active, cx);
    }

    /// Close these documents one after another. `here`: only their tabs in the group with the keyboard, when the other
    /// group shows them too.
    pub(super) fn close_tabs(&mut self, ids: Vec<u64>, here: bool, cx: &mut Context<Self>) {
        self.flow(cx, move |f| async move {
            for id in ids {
                let elsewhere = f.update(|w, _| here && w.state.groups.list.iter().enumerate().any(|(i, g)| i != w.state.groups.focused && g.tabs.contains(&id)))?;
                if elsewhere {
                    f.update(|w, _| w.state.remove_tab(id));
                } else if !f.close(id).await? {
                    return None;
                }
            }
            Some(())
        });
    }

    pub fn revert(&mut self, cx: &mut Context<Self>) {
        let Some((id, path, title, encoding)) = self.state.doc().and_then(|d| Some((d.id, d.doc.path.clone()?, d.doc.title(), d.doc.encoding.clone()))) else {
            return self.report("Only a saved file can be reverted", false, cx);
        };
        self.flow(cx, move |f| async move {
            if !f.confirm(format!("Revert {title} to the saved version?"), "Revert", "Undo brings your changes back.").await {
                return None;
            }
            let svc = f.update(|w, _| w.services.clone())?;
            match load_document_as(&svc, path, Some(&encoding)).await {
                Ok(fresh) => f.update(|w, cx| {
                    if let Some(i) = w.state.index_of(id) {
                        w.state.docs[i].doc.reloaded(fresh);
                        w.state.refresh_matches();
                    }
                    w.report(format!("Reverted {title}"), false, cx);
                }),
                Err(e) => f.fail(e).into(),
            }
        });
    }

    fn schedule_auto_save(&mut self, cx: &mut Context<Self>) {
        self.ed.files.auto.retain(|id, _| self.state.index_of(*id).is_some());
        if self.ed.settings["files.autoSave"] != "afterDelay" {
            return self.ed.files.auto.clear();
        }
        let delay = Duration::from_millis(self.ed.settings["files.autoSaveDelay"].as_u64().unwrap_or(1000).clamp(100, 3_600_000));
        let due: Vec<(u64, u64)> = self.state.docs.iter().filter(|d| d.doc.path.is_some() && d.doc.is_dirty()).map(|d| (d.id, d.doc.model.version())).collect();
        for (id, version) in due {
            if self.ed.files.auto.get(&id).is_some_and(|(v, _)| *v == version) {
                continue;
            }
            // a change starts the wait again; a save that was cancelled is not repeated until then
            let task = cx.spawn(async move |this, cx| {
                cx.background_executor().timer(delay).await;
                let _ = this.update(cx, |w, cx| {
                    if w.state.index_of(id).is_some_and(|i| w.state.docs[i].doc.is_dirty()) {
                        drop(w.save_doc(id, cx));
                    }
                });
            });
            self.ed.files.auto.insert(id, (version, task));
        }
    }

    /// The window lost the focus.
    pub(super) fn save_on_focus_change(&mut self, cx: &mut Context<Self>) {
        if self.ed.settings["files.autoSave"] == "onFocusChange" {
            let due: Vec<u64> = self.state.docs.iter().filter(|d| d.doc.path.is_some() && d.doc.is_dirty()).map(|d| d.id).collect();
            due.into_iter().for_each(|id| drop(self.save_doc(id, cx)));
        }
    }

    // ---- about the active file

    /// Say why a file that did not decode cleanly cannot be edited, and what can be done.
    pub(super) fn warn_lossy(&mut self, id: u64, cx: &mut Context<Self>) {
        let of_server = |d: &Document| d.path.as_ref().is_some_and(|p| p.to_string_lossy().contains("://"));
        let Some(d) = self.state.index_of(id).map(|i| &self.state.docs[i].doc).filter(|d| !d.lossless && d.locked && !of_server(d)) else { return };
        let text = format!("{}: this file did not decode cleanly as {}. It is read-only to protect its bytes.", d.title(), d.encoding_label());
        let answer = self.notice(text, true, ["Reopen with Encoding…", "Hex View", "Edit Anyway"].map(String::from).to_vec(), cx);
        self.flow(cx, move |f| async move {
            let button = answer.await.ok()??;
            f.update(|w, cx| {
                let Some(i) = w.state.index_of(id) else { return };
                w.state.activate(i);
                match button {
                    0 => w.pick_encoding(false, cx),
                    1 => w.toggle_hex(cx),
                    _ => w.state.docs[i].doc.unlock(),
                }
            })
        });
    }

    pub fn toggle_read_only(&mut self, cx: &mut Context<Self>) {
        let Some(d) = self.state.doc_mut().filter(|d| !d.doc.scratch) else { return };
        d.doc.model.read_only = !d.doc.model.read_only;
        d.doc.locked = false;
        let text = format!("{} is {}", d.doc.title(), if d.doc.model.read_only { "read-only" } else { "writable" });
        self.report(text, false, cx);
    }

    pub fn file_properties(&mut self, cx: &mut Context<Self>) {
        let Some(d) = self.state.doc().map(|d| &d.doc) else { return };
        let path = d.path.as_ref().map(|p| p.to_string_lossy().into_owned());
        let head = [format!("Name: {}", d.title()), format!("Path: {}", path.as_deref().unwrap_or("(unsaved)"))];
        let tail = [
            format!("Encoding: {}", d.encoding_label()),
            format!("Line endings: {}", d.eol),
            format!("Language: {}", d.mode.name),
            format!("Read-only: {}", if d.model.read_only { "yes" } else { "no" }),
        ];
        self.flow(cx, |f| async move {
            let st = match path {
                Some(p) if !p.contains("://") => f.call("fs:stat", vec![json!(p)]).await.unwrap_or(Value::Null),
                _ => Value::Null,
            };
            let time = |v: &Value| v.as_f64().and_then(|ms| DateTime::from_timestamp_millis(ms as i64)).map(|t| t.with_timezone(&Local).format("%x %X").to_string());
            let mut form = head.into_iter().fold(Form::new("File Properties", "Close"), Form::detail);
            if st["exists"] == true {
                form = form.detail(st["size"].as_u64().map_or(String::new(), |n| format!("Size on disk: {} bytes", group_digits(n))));
                form = form.detail(time(&st["mtime"]).map_or(String::new(), |t| format!("Modified: {t}")));
                form = form.detail(time(&st["ctime"]).map_or(String::new(), |t| format!("Created: {t}")));
            }
            f.form(tail.into_iter().fold(form, Form::detail)).await;
            Some(())
        });
    }

    pub fn change_eol(&mut self, cx: &mut Context<Self>) {
        let Some(now) = self.state.doc().map(|d| d.doc.eol) else { return };
        let items = [("CRLF", "Windows"), ("LF", "Unix / macOS"), ("CR", "Classic Mac")].map(|(id, l)| PickItem::new(id, if id == now { format!("{l} (current)") } else { l.into() }, id));
        self.flow(cx, move |f| async move {
            let id = f.pick("Line endings used when saving", items.to_vec()).await?.text();
            let eol = ["CRLF", "LF", "CR"].into_iter().find(|e| *e == id && *e != now)?;
            f.update(|w, _| {
                if let Some(d) = w.state.doc_mut().filter(|d| !d.doc.model.read_only) {
                    d.doc.eol = eol;
                    // it has to be saved although the text is the same
                    d.doc.model.mark_saved_version(u64::MAX);
                }
            })
        });
    }

    pub fn change_indent(&mut self, cx: &mut Context<Self>) {
        if self.state.doc().is_none() {
            return;
        }
        let items = [("Indent Using Spaces", "spaces"), ("Indent Using Tabs", "tabs"), ("Convert Indentation to Spaces", "to-spaces"), ("Convert Indentation to Tabs", "to-tabs"), ("Detect Indentation from Content", "detect")];
        self.flow(cx, move |f| async move {
            let what = f.pick("Indentation", items.map(|(l, id)| PickItem::new(l, "", id)).to_vec()).await?.text();
            let size = if matches!(what.as_str(), "spaces" | "tabs") {
                let sizes = [1, 2, 3, 4, 6, 8].map(|n: u64| PickItem::new(n.to_string(), "", n));
                f.pick("Tab size", sizes.to_vec()).await?.value.as_u64()? as usize
            } else {
                0
            };
            f.update(|w, cx| w.set_indent(&what, size, cx))
        });
    }

    fn set_indent(&mut self, what: &str, size: usize, cx: &mut Context<Self>) {
        self.change(cx, |doc| {
            let tab = doc.model.tab_size;
            let choice = match what {
                "spaces" | "tabs" => (what == "spaces", size),
                "detect" => {
                    let found = crate::file_rules::detect_indentation(doc.model.rope().lines().map(|l| l.to_string().into()));
                    found.map_or((doc.model.insert_spaces, tab), |(s, n)| (s, if n == 0 { tab } else { n }))
                }
                _ => {
                    let spaces = what == "to-spaces";
                    let text = doc.model.text();
                    let new: Vec<String> = text
                        .split('\n')
                        .map(|l| {
                            let l = crate::text::tools::spaces_to_tabs(l, tab);
                            let n = l.len() - l.trim_start_matches('\t').len();
                            if spaces { format!("{}{}", " ".repeat(n * tab), &l[n..]) } else { l }
                        })
                        .collect();
                    doc.model.replace_all_text(&new.join("\n"));
                    (spaces, tab)
                }
            };
            doc.indent_chosen = Some(choice);
            (doc.model.insert_spaces, doc.model.tab_size) = choice;
        });
    }

    /// The encoding of new documents.
    pub(super) fn default_encoding(&self) -> &'static str {
        ENCODINGS.iter().map(|(_, id)| *id).find(|id| self.ed.settings["files.defaultEncoding"] == *id).unwrap_or("utf8")
    }
}

/// 1234567 as "1,234,567".
pub fn group_digits(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

impl Flow {
    /// Save one document; `None` when that failed or was cancelled.
    pub async fn save(&self, id: u64) -> Option<()> {
        self.update(|w, cx| w.save_doc(id, cx))?.await.ok()?.then_some(())
    }

    /// Close one document, asking about unsaved changes. False when the user cancelled.
    pub async fn close(&self, id: u64) -> Option<bool> {
        self.update(|w, cx| w.close_doc(id, cx))?.await.ok()
    }
}

/// Open one file in a tab. A file that does not exist yet becomes an empty document that is saved there.
async fn open_one(this: &WeakEntity<Workbench>, svc: &Services, path: PathBuf, cx: &mut AsyncApp) -> Option<u64> {
    let file = path.clone();
    // ---- very big files open in their own viewer (ui::large_view)
    let size = std::fs::metadata(&path).map_or(0, |m| m.len());
    if this.update(cx, |w, _| size >= w.large_threshold()).unwrap_or(false) {
        let _ = this.update(cx, |w, cx| w.open_large(path, None, cx));
        return None;
    }
    let doc = if path.exists() || path.to_string_lossy().contains("://") { load_document(svc, path).await } else { Ok(Document::open(path, "", "utf8".into(), false, if cfg!(windows) { "CRLF" } else { "LF" })) };
    this.update(cx, |w, cx| {
        cx.notify();
        match doc {
            // ---- binary files open in the hex view (ui::hex_pane)
            Err(e) if e.ends_with(super::workbench::BINARY) => {
                w.open_hex(file, cx);
                None
            }
            Ok(mut doc) => {
                apply_settings(&w.services, &mut doc);
                w.state.add(doc);
                w.state.doc().map(|d| d.id)
            }
            Err(e) => {
                w.state.set_status(e, true);
                None
            }
        }
    })
    .ok()?
}

/// Open what a command line named, and return the folder if there was one.
async fn open_targets(this: &WeakEntity<Workbench>, svc: &Services, targets: Vec<Target>, cx: &mut AsyncApp) -> Option<String> {
    let mut folder = None;
    for Target { path, at } in targets {
        if path.is_dir() {
            folder = Some(path.to_string_lossy().into_owned());
            let _ = this.update(cx, |w, cx| w.open_folder(path, cx));
            continue;
        }
        let _ = open_one(this, svc, path, cx).await;
        if let Some((line, col)) = at {
            let _ = this.update(cx, |w, cx| w.go_to(line - 1, col - 1, cx));
        }
    }
    folder
}

/// Files of later starts open in this window, which comes to the front (crate::instance).
pub(super) async fn take_requests(window: WindowHandle<Workbench>, mut requests: UnboundedReceiver<Request>, cx: &mut AsyncApp) {
    while let Some(r) = requests.next().await {
        let shown = window.update(cx, |w, window, cx| {
            window.activate_window();
            cx.activate(true);
            (cx.weak_entity(), w.services.clone())
        });
        // a closed window: `taken` is dropped, and the other start opens its own
        let Ok((this, svc)) = shown else { return };
        let _ = r.taken.send(());
        // the last session comes back first, or its tabs would cover the new ones
        while this.update(cx, |w, _| !w.ed.files.keeping).unwrap_or(false) {
            cx.background_executor().timer(Duration::from_millis(50)).await;
        }
        open_targets(&this, &svc, r.targets, cx).await;
        let _ = this.update(cx, |w, cx| {
            w.watch_open_files();
            cx.notify();
        });
    }
}

async fn restore_session(this: &WeakEntity<Workbench>, svc: &Services, session: &Value, left: &mut Vec<Recovered>, cx: &mut AsyncApp) {
    if let Some(folder) = session["folder"].as_str().filter(|f| Path::new(f).is_dir()) {
        let _ = this.update(cx, |w, cx| w.open_folder(PathBuf::from(folder), cx));
    }
    let mut fronts = vec![];
    for (g, group) in session["groups"].as_array().into_iter().flatten().take(2).enumerate() {
        let mut front = None;
        for (t, tab) in group["tabs"].as_array().into_iter().flatten().enumerate() {
            let known = this.update(cx, |w, _| w.state.docs.len()).unwrap_or(0);
            let hot = left.iter().position(|j| tab["hot"] == *j.id);
            let id = match (hot, tab["path"].as_str()) {
                (Some(i), _) => {
                    let j = left.remove(i);
                    let Ok(task) = this.update(cx, |w, cx| w.recover(j, cx)) else { return };
                    task.await
                }
                (None, Some(p)) if tab["kind"] == "large" && Path::new(p).is_file() => {
                    let _ = this.update(cx, |w, cx| w.open_large(PathBuf::from(p), None, cx));
                    None
                }
                (None, Some(p)) if Path::new(p).is_file() => open_one(this, svc, PathBuf::from(p), cx).await,
                _ => None,
            };
            let Some(id) = id else { continue };
            let _ = this.update(cx, |w, cx| {
                let fresh = w.state.docs.len() > known;
                w.state.open_in(g, id, fresh);
                if tab["languageChosen"] == true {
                    if let (Some(d), Some(m)) = (w.state.doc_mut(), tab["language"].as_str().and_then(crate::languages::by_id)) {
                        d.doc.set_mode(m.clone());
                        d.doc.mode_chosen = true;
                    }
                }
                w.show_view(&tab["view"]);
                cx.notify();
            });
            if group["active"].as_u64() == Some(t as u64) || front.is_none() {
                front = Some(id);
            }
        }
        fronts.push(front);
    }
    let _ = this.update(cx, |w, cx| {
        w.state.groups.stacked = session["orientation"] == "column";
        for (g, id) in fronts.into_iter().enumerate() {
            if let Some(id) = id.filter(|_| g < w.state.groups.list.len()) {
                w.state.open_in(g, id, false);
            }
        }
        w.state.focus_group(session["focused"].as_u64().unwrap_or(0) as usize);
        w.state.look.block_select = session["blockSelect"] == true;
        cx.notify();
    });
}

impl Workbench {
    /// Carets and scrolling of the active document from a session.
    fn show_view(&mut self, v: &Value) {
        let Some(d) = self.state.doc_mut() else { return };
        let (sels, top) = read_view(&d.doc.model, v);
        if !sels.is_empty() {
            let p = sels.len() - 1;
            d.doc.model.set_selections(sels, p);
        }
        d.scroll_top = d.doc.view.first_row(top.min(d.doc.model.line_count() - 1)) as f32;
    }
}

#[cfg(all(test, feature = "test-support"))]
#[path = "files_tests.rs"]
mod tests;
