//! Keeping the user's text safe: saving (with the questions a save can raise), closing tabs and the window with unsaved
//! changes, and the crash-recovery journals of [`crate::hot_exit`].
use super::workbench::{apply_settings, load_document_as, Workbench};
use crate::document::{disk_sig, parse_write, DiskSig, Document, SaveAnswer, WriteChoice, ENCODINGS};
use crate::hot_exit::{journal_of, HotExit, Recovered};
use crate::prompt::{PromptKind, PromptState};
use crate::win_state::{self, WinState};
use futures::channel::oneshot;
use gpui::{AnyWindowHandle, AppContext, AsyncWindowContext, Context, PromptLevel, Task, WeakEntity, Window};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;
use tm_core::Host;

const JOURNAL_DELAY: Duration = Duration::from_secs(1);
/// Above this size a journal is written less often: it is the whole text each time.
const BIG_JOURNAL_CHARS: usize = 8 << 20;
const BIG_JOURNAL_DELAY: Duration = Duration::from_secs(10);

pub struct Lifecycle {
    pub hot_exit: HotExit,
    /// Saves of one document run one after another, so an older text never lands on top of a newer one.
    save_locks: HashMap<u64, Rc<futures::lock::Mutex<()>>>,
    /// Document id to the text version its journal holds.
    journaled: HashMap<u64, u64>,
    /// Recovered journals whose text this window has not journaled itself yet: document id to old journal id.
    recovered: HashMap<u64, String>,
    timer: Option<Task<()>>,
    asking_to_close: bool,
    window: Option<AnyWindowHandle>,
    /// Where the window is, for the next start.
    place: Option<WinState>,
}

impl Lifecycle {
    pub fn new(hot_exit: HotExit) -> Self {
        Self { hot_exit, save_locks: HashMap::new(), journaled: HashMap::new(), recovered: HashMap::new(), timer: None, asking_to_close: false, window: None, place: None }
    }
}

impl Workbench {
    /// First frame: from now on the window asks before it closes with unsaved changes.
    pub(super) fn attach_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.lifecycle.window.replace(window.window_handle()).is_some() {
            return;
        }
        self.attach_explorer(window, cx);
        self.note_place(window, cx);
        cx.observe_window_bounds(window, |this, window, cx| this.note_place(window, cx)).detach();
        let this = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| this.update(cx, |w, cx| w.may_close(window, cx)).unwrap_or(true));
        // ---- the window's own settings (ui::view_commands)
        if self.ed.settings["window.alwaysOnTop"] == true {
            self.ed.on_top = super::on_top::set(window, true).is_ok();
        }
        self.set_system_menus(cx);
        // the system can end the app without asking (log-out, shutdown): keep the unsaved text for the next start
        cx.on_app_quit(|this, cx| {
            this.panel_sync(cx);
            this.save_session_now();
            this.write_journals(cx)
        })
        .detach();
    }

    fn note_place(&mut self, window: &Window, cx: &Context<Self>) {
        let before = self.lifecycle.place.take().unwrap_or_else(|| win_state::load(&self.services.host().user_data()));
        let screen = window.display(cx).and_then(|d| d.uuid().ok()).map(|id| id.to_string());
        self.lifecycle.place = Some(before.after(window.window_bounds(), window.is_maximized(), screen));
    }

    pub(super) fn save_place(&self) {
        if let Some(p) = &self.lifecycle.place {
            win_state::save(&self.services.host().user_data(), p);
        }
    }

    /// A service waits for an answer (`NativeHost::ask`): show its question once there is a window.
    pub(super) fn on_question(&mut self, q: &Value, cx: &mut Context<Self>) {
        let (host, q) = (self.services.host().clone(), q.clone());
        cx.spawn(async move |this, cx| {
            let mut window = None;
            for _ in 0..200 {
                window = this.update(cx, |w, _| w.lifecycle.window).ok().flatten();
                if window.is_some() {
                    break;
                }
                cx.background_executor().timer(Duration::from_millis(50)).await;
            }
            let buttons: Vec<&str> = q["buttons"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
            let shown = window.and_then(|w| w.update(cx, |_, window, cx| window.prompt(PromptLevel::Info, q["title"].as_str().unwrap_or_default(), q["detail"].as_str(), &buttons, cx)).ok());
            let answer = match shown {
                Some(a) => a.await.ok(),
                None => None,
            };
            host.answer(q["id"].as_u64().unwrap_or(0), answer);
        })
        .detach();
    }

    /// Run something that needs the window from a handler that was not given it, right after that handler.
    pub(super) fn in_window(&self, cx: &mut Context<Self>, f: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static) {
        let (Some(handle), this) = (self.lifecycle.window, cx.weak_entity()) else { return };
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, cx| this.update(cx, |w, cx| f(w, window, cx)));
        });
    }

    // ---- closing

    /// True when the window can close now. Otherwise the user is asked, and the window closes once that is settled.
    pub fn may_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.panel_sync(cx);
        if self.lifecycle.asking_to_close {
            return false;
        }
        // ---- merges and hex views with unsaved changes (ui::panes)
        if self.panes_hold_window(cx) {
            return false;
        }
        if self.keeps_unsaved() {
            // ---- the unsaved text comes back with the session (ui::files)
            match self.write_journals_now() {
                Ok(()) => {
                    self.save_session_now();
                    self.lifecycle.hot_exit.keep();
                    return true;
                }
                Err(e) => self.state.set_status(format!("Unsaved text could not be kept: {e}"), true),
            }
        }
        if self.dirty_docs().is_empty() {
            self.save_session_now();
            self.lifecycle.hot_exit.finish();
            return true;
        }
        self.lifecycle.asking_to_close = true;
        cx.spawn_in(window, async move |this, cx| {
            let close = settle_unsaved(&this, cx).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.lifecycle.asking_to_close = false;
                if close {
                    this.save_session_now();
                    this.lifecycle.hot_exit.finish();
                    window.remove_window();
                }
                cx.notify();
            });
        })
        .detach();
        false
    }

    pub fn quit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.may_close(window, cx) {
            window.remove_window();
        }
    }

    pub(super) fn dirty_docs(&self) -> Vec<u64> {
        self.state.docs.iter().filter(|d| d.doc.is_dirty()).map(|d| d.id).collect()
    }

    pub fn close_active(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // ---- a comparison, merge or preview in front (ui::panes)
        if let Some(id) = self.pane_in_front().map(|p| p.id) {
            return self.close_pane(id, cx);
        }
        if let Some(i) = self.state.active {
            self.close_tab(i, window, cx);
        }
    }

    pub fn close_tab(&mut self, i: usize, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.state.docs.get(i).map(|d| d.id) else { return };
        // ---- a document in both editor groups only loses this tab (crate::groups)
        if self.state.remove_tab(id) {
            return cx.notify();
        }
        drop(self.close_doc(id, cx));
    }

    /// Close a document, asking about unsaved changes. The answer is true once it is closed.
    pub(super) fn close_doc(&mut self, id: u64, cx: &mut Context<Self>) -> oneshot::Receiver<bool> {
        let (tx, rx) = oneshot::channel();
        let Some(i) = self.state.index_of(id) else {
            let _ = tx.send(true);
            return rx;
        };
        if !self.state.docs[i].doc.is_dirty() {
            self.drop_doc(id, cx);
            let _ = tx.send(true);
            return rx;
        }
        let msg = format!("Do you want to save the changes you made to {}?", self.state.docs[i].doc.title());
        self.in_window(cx, move |_, window, cx| {
            cx.spawn_in(window, async move |this, cx| {
                let detail = detail_text("Your changes will be lost if you don't save them.");
                let close = match cx.prompt(PromptLevel::Warning, &msg, Some(&detail), &["Save", "Don't Save", "Cancel"]).await {
                    // typed on while the save ran: the tab stays open with the newer text
                    Ok(0) => save_flow(&this, id, false, cx).await && !is_dirty(&this, id, cx),
                    Ok(1) => true,
                    _ => false,
                };
                if close {
                    let _ = this.update(cx, |this, cx| this.drop_doc(id, cx));
                }
                let _ = tx.send(close);
            })
            .detach();
        });
        rx
    }

    pub(super) fn drop_doc(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some(i) = self.state.index_of(id) {
            self.state.close(i);
            self.lifecycle.save_locks.remove(&id);
            self.watch_open_files();
        }
        cx.notify();
    }

    // ---- saving

    pub fn save(&mut self, save_as: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.state.doc().map(|d| d.id) {
            cx.spawn_in(window, async move |this, cx| save_flow(&this, id, save_as, cx).await).detach();
        }
    }

    /// Save one document from code that has no window at hand. The answer is true once it is on disk.
    pub(super) fn save_doc(&mut self, id: u64, cx: &mut Context<Self>) -> oneshot::Receiver<bool> {
        let (tx, rx) = oneshot::channel();
        self.in_window(cx, move |_, window, cx| {
            cx.spawn_in(window, async move |this, cx| {
                let _ = tx.send(save_flow(&this, id, false, cx).await);
            })
            .detach();
        });
        rx
    }

    fn save_lock(&mut self, id: u64) -> Rc<futures::lock::Mutex<()>> {
        self.lifecycle.save_locks.entry(id).or_default().clone()
    }

    fn saved(&mut self, id: u64, path: PathBuf, answer: &Value, version: u64, cx: &mut Context<Self>) {
        let Some(i) = self.state.index_of(id) else { return };
        let d = &mut self.state.docs[i].doc;
        d.saved_as(path, answer, version);
        let title = d.title();
        self.state.set_status(format!("Saved {title}"), false);
        self.watch_open_files();
        self.lsp_saved(id);
        // ---- (ui::java_view)
        self.java_changed(id);
        // ---- extensions hear about it too (ui::ext_host)
        self.ext_saved(id, cx);
        // ---- Source Control refreshes after a save
        self.scm.update(cx, |s, cx| s.refresh(cx));
        cx.notify();
    }

    // ---- encodings

    /// Choose from the encoding list: to read the file again, or to save it in another encoding.
    pub fn pick_encoding(&mut self, save: bool, cx: &mut Context<Self>) {
        let Some(d) = self.state.doc().map(|d| &d.doc) else { return };
        if !save && d.path.is_none() {
            self.state.set_status("Only a saved file can be reopened with another encoding", false);
            return cx.notify();
        }
        let now = d.encoding.clone();
        // the current encoding first; a byte order mark is found by itself when reading
        let mut items: Vec<(String, String)> = ENCODINGS.iter().filter(|(_, id)| save || *id != "utf8bom").map(|(l, id)| (l.to_string(), id.to_string())).collect();
        items.sort_by_key(|(_, id)| *id != now);
        let (kind, title) = if save { (PromptKind::SaveWithEncoding, "Save with Encoding") } else { (PromptKind::ReopenWithEncoding, "Reopen with Encoding") };
        self.state.open_prompt(PromptState::list(kind, title, items));
        cx.notify();
    }

    pub(super) fn encoding_chosen(&mut self, save: bool, encoding: String, cx: &mut Context<Self>) {
        let Some(id) = self.state.doc().map(|d| d.id) else { return };
        self.in_window(cx, move |this, window, cx| {
            let Some(i) = this.state.index_of(id) else { return };
            if save {
                this.state.docs[i].doc.set_encoding(&encoding);
                // the bytes change even though the text does not
                this.state.docs[i].doc.model.mark_saved_version(u64::MAX);
                this.save(false, window, cx);
                return cx.notify();
            }
            let Some(path) = this.state.docs[i].doc.path.clone() else { return };
            let dirty = this.state.docs[i].doc.is_dirty();
            let svc = this.services.clone();
            cx.spawn_in(window, async move |this, cx| {
                if dirty {
                    let detail = "Reopening reads the file from disk again.";
                    if cx.prompt(PromptLevel::Warning, "Discard your unsaved changes?", Some(&detail_text(detail)), &["Discard and Reopen", "Cancel"]).await != Ok(0) {
                        return;
                    }
                }
                let loaded = load_document_as(&svc, path, Some(&encoding)).await;
                let _ = this.update(cx, |this, cx| {
                    match (loaded, this.state.index_of(id)) {
                        (Ok(fresh), Some(i)) => {
                            this.state.docs[i].doc.reloaded(fresh);
                            this.warn_lossy(id, cx);
                        }
                        (Err(e), _) => this.state.set_status(e, true),
                        _ => {}
                    }
                    cx.notify();
                });
            })
            .detach();
        });
    }

    // ---- changes by other programs

    /// A file open in the editor changed: clean documents show the new text, unsaved edits are kept.
    pub(super) fn changed_on_disk(&mut self, path: PathBuf, exists: bool, cx: &mut Context<Self>) {
        // ---- (ui::hex_pane)
        self.hex_changed_on_disk(&path, cx);
        let Some(i) = self.state.find_open_path(&path) else { return };
        let (id, title, dirty) = (self.state.docs[i].id, self.state.docs[i].doc.title(), self.state.docs[i].doc.is_dirty());
        cx.notify();
        if !exists {
            self.state.set_status(format!("{title} was deleted on disk; save it to write it again"), true);
            return;
        }
        if dirty {
            self.state.set_status(format!("{title} changed on disk; your unsaved edits are kept"), true);
            return;
        }
        let svc = self.services.clone();
        cx.spawn(async move |this, cx| {
            let loaded = load_document_as(&svc, path, None).await;
            let _ = this.update(cx, |this, cx| {
                let (Ok(fresh), Some(i)) = (loaded, this.state.index_of(id)) else { return };
                // typed while the new text was loading: the user's text wins, and saving asks first
                if this.state.docs[i].doc.is_dirty() {
                    return;
                }
                this.state.docs[i].doc.reloaded(fresh);
                // ---- Follow (Tail) Mode (ui::view_commands)
                this.show_end(id);
                if !this.state.docs[i].doc.tail {
                    this.state.set_status(format!("Reloaded {title}"), false);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Compare every open file with the disk (the watcher can miss changes on network drives or while asleep).
    pub(super) fn check_open_files(&mut self, cx: &mut Context<Self>) {
        let known: Vec<(PathBuf, DiskSig)> = self.state.docs.iter().filter_map(|d| Some((d.doc.path.clone()?, d.doc.disk?))).collect();
        let svc = self.services.clone();
        cx.spawn(async move |this, cx| {
            for (path, before) in known {
                let Ok(now) = svc.call("fs:stat", vec![json!(path.to_string_lossy())]).await else { continue };
                let _ = this.update(cx, |this, cx| {
                    // skip files that were saved or reloaded in the meantime
                    let same = this.state.find_open_path(&path).is_some_and(|i| this.state.docs[i].doc.disk == Some(before));
                    if same && disk_sig(&now) != Some(before) {
                        this.changed_on_disk(path, now["exists"].as_bool() != Some(false), cx);
                    }
                });
            }
        })
        .detach();
    }

    // ---- crash recovery

    /// Called on every frame: journals follow the text about a second behind.
    pub(super) fn schedule_journals(&mut self, cx: &mut Context<Self>) {
        if self.lifecycle.timer.is_some() || !self.journals_behind() {
            return;
        }
        let big = self.state.docs.iter().any(|d| d.doc.is_dirty() && d.doc.model.len_chars() > BIG_JOURNAL_CHARS);
        let delay = if big { BIG_JOURNAL_DELAY } else { JOURNAL_DELAY };
        self.lifecycle.timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            if let Ok(write) = this.update(cx, |this, cx| this.write_journals(cx)) {
                write.await;
            }
            let _ = this.update(cx, |this, cx| {
                this.lifecycle.timer = None;
                this.schedule_journals(cx);
            });
        }));
    }

    fn journals_behind(&self) -> bool {
        let docs = &self.state.docs;
        docs.iter().any(|d| d.doc.is_dirty() && self.lifecycle.journaled.get(&d.id) != Some(&d.doc.model.version()))
            || self.lifecycle.journaled.keys().any(|id| !docs.iter().any(|d| d.id == *id && d.doc.is_dirty()))
    }

    /// Bring the journals in line with the open documents.
    pub(super) fn write_journals(&mut self, cx: &mut Context<Self>) -> Task<()> {
        let hot = self.lifecycle.hot_exit.clone();
        let mut writes = vec![];
        let mut gone: Vec<u64> = self.lifecycle.journaled.keys().copied().collect();
        for d in self.state.docs.iter().filter(|d| d.doc.is_dirty()) {
            gone.retain(|id| *id != d.id);
            let version = d.doc.model.version();
            if self.lifecycle.journaled.insert(d.id, version) != Some(version) {
                let id = hot.id_for(d.id);
                // the rope is shared, not copied; turning it into text happens off the UI thread
                writes.push((id.clone(), journal_of(&id, &d.doc, String::new()), d.doc.model.rope().clone(), self.lifecycle.recovered.remove(&d.id)));
            }
        }
        for id in &gone {
            self.lifecycle.journaled.remove(id);
        }
        cx.background_spawn(async move {
            for (id, mut journal, rope, old) in writes {
                journal["text"] = json!(rope.to_string());
                match hot.write(&id, journal) {
                    Ok(()) => {
                        if let Some(old) = old {
                            hot.forget(&old);
                        }
                    }
                    Err(e) => eprintln!("Unsaved text could not be backed up: {e}"),
                }
            }
            for id in gone {
                hot.remove(&hot.id_for(id));
            }
        })
    }

    /// Bring the journals up to date before returning.
    fn write_journals_now(&mut self) -> Result<(), String> {
        let hot = self.lifecycle.hot_exit.clone();
        for d in self.state.docs.iter().filter(|d| d.doc.is_dirty()) {
            let version = d.doc.model.version();
            if self.lifecycle.journaled.get(&d.id) != Some(&version) || self.lifecycle.recovered.contains_key(&d.id) {
                let id = hot.id_for(d.id);
                hot.write(&id, journal_of(&id, &d.doc, d.doc.model.text()))?;
                self.lifecycle.journaled.insert(d.id, version);
                if let Some(old) = self.lifecycle.recovered.remove(&d.id) {
                    hot.forget(&old);
                }
            }
        }
        let clean: Vec<u64> = self.lifecycle.journaled.keys().filter(|id| !self.state.docs.iter().any(|d| d.id == **id && d.doc.is_dirty())).copied().collect();
        clean.iter().for_each(|id| hot.remove(&hot.id_for(*id)));
        Ok(())
    }

    /// Reopen the unsaved text of windows that ended without closing normally.
    pub fn restore_unsaved(&mut self, cx: &mut Context<Self>) {
        let hot = self.lifecycle.hot_exit.clone();
        cx.spawn(async move |this, cx| {
            let left = cx.background_spawn(async move { hot.left_over() }).await;
            if let Ok(rest) = this.update(cx, |this, cx| this.restore_left(left, cx)) {
                rest.await;
            }
        })
        .detach();
    }

    /// Journals that no tab of the session accounts for.
    pub(super) fn restore_left(&mut self, left: Vec<Recovered>, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            let mut n = 0;
            for j in left {
                let Ok(one) = this.update(cx, |this, cx| this.recover(j, cx)) else { return };
                n += usize::from(one.await.is_some());
            }
            if n > 0 {
                let _ = this.update(cx, |this, cx| {
                    this.state.set_status(format!("Restored unsaved changes in {n} file{} from the last session", if n == 1 { "" } else { "s" }), false);
                    this.watch_open_files();
                    cx.notify();
                });
            }
        })
    }

    /// Open one journal in a tab; `None` when the file already holds its text.
    pub(super) fn recover(&mut self, j: Recovered, cx: &mut Context<Self>) -> Task<Option<u64>> {
        let (hot, svc) = (self.lifecycle.hot_exit.clone(), self.services.clone());
        cx.spawn(async move |this, cx| {
            let on_disk = match &j.path {
                Some(p) => load_document_as(&svc, p.clone(), Some(&j.encoding)).await.ok(),
                None => None,
            };
            if on_disk.as_ref().is_some_and(|d| d.model.text() == crate::editor::model::normalize_eol(&j.text)) {
                // the text reached the disk after the journal was written: nothing to recover
                cx.background_spawn(async move { hot.forget(&j.id) }).await;
                return None;
            }
            this.update(cx, |this, cx| {
                this.add_recovered(j, on_disk);
                cx.notify();
                this.state.doc().map(|d| d.id)
            })
            .ok()?
        })
    }

    fn add_recovered(&mut self, j: Recovered, on_disk: Option<Document>) {
        if j.path.is_some() {
            let path = j.path.clone().unwrap_or_default();
            match self.state.find_open_path(&path) {
                None => self.state.add(on_disk.unwrap_or_else(|| Document::open(path, "", j.encoding.clone(), j.bom, j.eol))),
                Some(i) if !self.state.docs[i].doc.is_dirty() => self.state.activate(i),
                // that tab has unsaved text of its own; the recovered one opens beside it
                Some(_) => self.state.new_untitled(),
            }
        } else {
            self.state.new_untitled();
        }
        if j.path.is_none() {
            self.state.rename_untitled(&j.title);
        }
        let svc = self.services.clone();
        let Some(d) = self.state.doc_mut() else { return };
        apply_settings(&svc, &mut d.doc);
        // there are unsaved changes, so the user has already chosen to edit it
        d.doc.unlock();
        d.doc.model.replace_all_text(&j.text);
        d.doc.sync_syntax();
        // unsaved whatever the text is: it is not what the file holds
        d.doc.model.mark_saved_version(u64::MAX);
        (d.doc.encoding, d.doc.bom, d.doc.eol) = (j.encoding, j.bom, j.eol);
        // the file as the unsaved text knew it, so saving notices a change made since
        d.doc.disk = j.disk;
        let id = d.id;
        self.lifecycle.recovered.insert(id, j.id);
    }
}

/// The box GPUI draws where the system has no message boxes (Linux) cuts long lines off, so they are broken here.
fn detail_text(text: &str) -> String {
    if cfg!(any(windows, target_os = "macos")) { text.to_string() } else { break_lines(text, 38) }
}

fn break_lines(text: &str, cols: usize) -> String {
    let broken = text.lines().map(|l| {
        let chars: Vec<char> = l.chars().collect();
        let mut points = crate::editor::display::wrap_points(l, cols, 4);
        points.insert(0, 0);
        points.push(chars.len());
        points.windows(2).map(|w| chars[w[0]..w[1]].iter().collect::<String>().trim_end().to_string()).collect::<Vec<_>>().join("\n")
    });
    broken.collect::<Vec<_>>().join("\n")
}

fn is_dirty(this: &WeakEntity<Workbench>, id: u64, cx: &mut AsyncWindowContext) -> bool {
    this.update(cx, |w, _| w.state.index_of(id).is_some_and(|i| w.state.docs[i].doc.is_dirty())).unwrap_or(false)
}

/// Ask about unsaved documents until none is left or the user cancels. True when the window may close.
async fn settle_unsaved(this: &WeakEntity<Workbench>, cx: &mut AsyncWindowContext) -> bool {
    loop {
        let Ok(dirty) = this.update(cx, |w, _| w.dirty_docs().into_iter().filter_map(|id| Some((id, w.state.docs.get(w.state.index_of(id)?)?.doc.title()))).collect::<Vec<_>>()) else {
            return true;
        };
        let (msg, detail, save) = match dirty.as_slice() {
            [] => return true,
            [(_, title)] => (format!("Do you want to save the changes you made to {title}?"), "Your changes will be lost if you don't save them.".to_string(), "Save"),
            many => {
                let names: Vec<&str> = many.iter().map(|(_, t)| t.as_str()).take(10).collect();
                let more = if many.len() > 10 { format!("\n… and {} more", many.len() - 10) } else { String::new() };
                (format!("Do you want to save the changes to {} files?", many.len()), format!("{}{more}\n\nYour changes will be lost if you don't save them.", names.join("\n")), "Save All")
            }
        };
        match cx.prompt(PromptLevel::Warning, &msg, Some(&detail_text(&detail)), &[save, "Don't Save", "Cancel"]).await {
            Ok(0) => {
                for (id, _) in dirty {
                    // questions about a file make more sense with that file in view
                    let _ = this.update(cx, |w, cx| {
                        if let Some(i) = w.state.index_of(id) {
                            w.state.activate(i);
                            cx.notify();
                        }
                    });
                    if !save_flow(this, id, false, cx).await {
                        return false;
                    }
                }
            }
            Ok(1) => return true,
            _ => return false,
        }
    }
}

/// Save one document, asking whatever the save needs to know. True when the text is on disk.
pub(super) async fn save_flow(this: &WeakEntity<Workbench>, id: u64, save_as: bool, cx: &mut AsyncWindowContext) -> bool {
    let Ok((lock, svc)) = this.update(cx, |w, _| (w.save_lock(id), w.services.clone())) else { return false };
    let _one_at_a_time = lock.lock().await;
    // ---- a file on a server is written there, never to a local path that looks like its address (ui::remote_view)
    if let Ok(Some(remote)) = this.update(cx, |w, cx| w.save_remote_doc(id, save_as, cx)) {
        return remote.await;
    }
    let mut pick = save_as;
    'target: loop {
        let Some(path) = target_path(this, id, pick, cx).await else { return false };
        let name = path.file_name().map_or_else(|| path.to_string_lossy().into_owned(), |n| n.to_string_lossy().into_owned());
        let Ok(Some((lossless, disk))) = this.update(cx, |w, _| w.state.index_of(id).map(|i| &w.state.docs[i].doc).map(|d| (d.lossless || d.path.as_ref() != Some(&path), d.disk.filter(|_| d.path.as_ref() == Some(&path))))) else {
            return false;
        };
        if !lossless {
            let detail = "Some bytes are not valid in the encoding it was opened with. Saving will change them.";
            match cx.prompt(PromptLevel::Warning, &format!("{name} did not decode cleanly."), Some(&detail_text(detail)), &["Save Anyway", "Save As…", "Cancel"]).await {
                Ok(0) => {}
                Ok(1) => {
                    pick = true;
                    continue 'target;
                }
                _ => return false,
            }
        }
        if let Some(known) = disk {
            let now = svc.call("fs:stat", vec![json!(path.to_string_lossy())]).await.ok().and_then(|v| disk_sig(&v));
            if now.is_some_and(|n| n != known) {
                let detail = "Another program changed the file since you opened it. Overwriting discards those changes.";
                match cx.prompt(PromptLevel::Warning, &format!("{name} changed on disk."), Some(&detail_text(detail)), &["Overwrite", "Save As…", "Cancel"]).await {
                    Ok(0) => {}
                    Ok(1) => {
                        pick = true;
                        continue 'target;
                    }
                    _ => return false,
                }
            }
        }
        // every question about the file itself is answered: only now is the text touched
        let _ = this.update(cx, |w, cx| {
            if let Some(i) = w.state.index_of(id) {
                w.state.docs[i].doc.prepare_save();
                w.state.refresh_matches();
                cx.notify();
            }
        });
        let mut choice = WriteChoice::default();
        loop {
            let Ok(Some((args, version))) = this.update(cx, |w, _| w.state.index_of(id).map(|i| &w.state.docs[i].doc).map(|d| (d.write_args(&path, choice), d.model.version()))) else {
                return false;
            };
            let answer = svc.call("fs:write", args).await;
            let problem = match answer.as_ref().map(parse_write).unwrap_or_else(|e| SaveAnswer::Failed(e.clone())) {
                SaveAnswer::Saved => {
                    let _ = this.update(cx, |w, cx| w.saved(id, path, &answer.unwrap_or(Value::Null), version, cx));
                    return true;
                }
                SaveAnswer::Unrepresentable(chars) if choice.on_unrepresentable.is_none() => {
                    let detail = format!("The file's encoding cannot store these characters: {}", chars.join(" "));
                    match cx.prompt(PromptLevel::Warning, &format!("Some characters in {name} cannot be saved."), Some(&detail_text(&detail)), &["Save as UTF-8", "Replace with ?", "Cancel"]).await {
                        Ok(0) => choice.on_unrepresentable = Some("utf8"),
                        Ok(1) => choice.on_unrepresentable = Some("replace"),
                        _ => return false,
                    }
                    continue;
                }
                SaveAnswer::ReadOnly if !choice.clear_readonly => {
                    match cx.prompt(PromptLevel::Warning, &format!("{name} is read-only."), Some(&detail_text("Overwriting makes the file writable first.")), &["Overwrite", "Save As…", "Cancel"]).await {
                        Ok(0) => choice.clear_readonly = true,
                        Ok(1) => {
                            pick = true;
                            continue 'target;
                        }
                        _ => return false,
                    }
                    continue;
                }
                SaveAnswer::Unrepresentable(_) => "the encoding cannot store some characters".to_string(),
                SaveAnswer::ReadOnly => "the file is still read-only".to_string(),
                SaveAnswer::Failed(m) => m,
            };
            let _ = this.update(cx, |w, cx| {
                w.state.set_status(format!("Could not save {name}: {problem}"), true);
                cx.notify();
            });
            return false;
        }
    }
}

/// The document's own path, or one the user picks. `None` when the dialog was cancelled or the document is gone.
async fn target_path(this: &WeakEntity<Workbench>, id: u64, pick: bool, cx: &mut AsyncWindowContext) -> Option<PathBuf> {
    let (own, dir, name) = this
        .update(cx, |w, _| {
            let doc = &w.state.docs[w.state.index_of(id)?].doc;
            let dir = doc.path.as_ref().and_then(|p| p.parent().map(Path::to_path_buf)).or_else(|| w.state.explorer.root.as_ref().map(PathBuf::from)).unwrap_or_else(home_dir);
            let name = doc.path.as_ref().and_then(|p| p.file_name()).map_or_else(|| format!("{}.txt", doc.title()), |n| n.to_string_lossy().into_owned());
            Some((doc.path.clone(), dir, name))
        })
        .ok()??;
    if let Some(p) = own.filter(|_| !pick) {
        return Some(p);
    }
    let rx = cx.update(|_, cx| cx.prompt_for_new_path(&dir, Some(&name))).ok()?;
    match rx.await.ok()? {
        Ok(chosen) => chosen,
        Err(e) => {
            let _ = this.update(cx, |w, cx| {
                w.state.set_status(format!("The save dialog could not be opened: {e:#}"), true);
                cx.notify();
            });
            None
        }
    }
}

fn home_dir() -> PathBuf {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from).unwrap_or_else(std::env::temp_dir)
}

#[cfg(all(test, feature = "test-support"))]
#[path = "lifecycle_tests.rs"]
mod tests;
