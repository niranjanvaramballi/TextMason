//! The Compare commands: two documents, the saved file, the clipboard, selections, folders and binary files.
use super::changes_pane::{size_text, BinaryPane, ChangesPane, Entry};
use super::diff_pane::{DiffPane, Prefs, Side};
use super::flow::Flow;
use super::quick_pick::PickItem;
use super::workbench::Workbench;
use gpui::{AppContext, Context};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::rc::Rc;

fn name_of(p: &Path) -> String {
    p.file_name().map_or_else(|| p.to_string_lossy().into_owned(), |n| n.to_string_lossy().into_owned())
}

impl Workbench {
    pub fn open_diff(&mut self, title: impl Into<String>, left: Side, right: Side, cx: &mut Context<Self>) -> u64 {
        let title = title.into();
        let prefs = Prefs::from_settings(&tm_files::settings(self.services.host()));
        let wb = cx.entity().downgrade();
        let t = title.clone();
        let pane = cx.new(|cx| DiffPane::new(wb, t, left, right, prefs, cx));
        self.open_pane(title, pane, cx)
    }

    pub fn open_changes(&mut self, title: String, heading: &str, subtitle: String, entries: Vec<Entry>, refresh: Option<super::changes_pane::Open>, cx: &mut Context<Self>) -> u64 {
        let wb = cx.entity().downgrade();
        let pane = cx.new(|cx| ChangesPane::new(wb, heading, subtitle, entries, refresh, cx));
        self.open_pane(title, pane, cx)
    }

    pub fn close_front_pane(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.pane_in_front().map(|p| p.id) {
            self.close_pane(id, cx);
        }
    }

    /// The text of an open document as it would be saved, for a comparison that follows its edits.
    pub(super) fn doc_side(&self, i: usize, name: Option<String>) -> Side {
        let d = &self.state.docs[i];
        let name = name.unwrap_or_else(|| d.doc.path.as_ref().map_or_else(|| d.doc.title(), |p| p.to_string_lossy().into_owned()));
        Side { name, text: with_eol(d.doc.model.text(), d.doc.eol), doc: Some((d.id, d.doc.model.version())) }
    }

    /// Per frame: the comparison in front shows the current text of its documents.
    pub(super) fn compare_sync(&mut self, cx: &mut Context<Self>) {
        let Some(pane) = self.front::<DiffPane>() else { return };
        let sides = pane.read_with(cx, |p, _| [(true, p.left.doc), (false, p.right.doc)]);
        for (left, doc) in sides {
            let Some((id, version)) = doc else { continue };
            let Some(d) = self.state.index_of(id).map(|i| &self.state.docs[i].doc).filter(|d| d.model.version() != version) else { continue };
            let (text, version) = (with_eol(d.model.text(), d.eol), d.model.version());
            pane.update(cx, |p, cx| p.follow(left, text, version, cx));
        }
    }

    pub fn compare_step(&mut self, forward: bool, cx: &mut Context<Self>) {
        match self.front::<DiffPane>() {
            Some(p) => p.update(cx, |p, cx| p.step(forward, cx)),
            None => self.report("Open a comparison first.", true, cx),
        }
    }

    pub fn compare_export(&mut self, cx: &mut Context<Self>) {
        let Some(html) = self.front::<DiffPane>().map(|p| p.read(cx).report()) else { return self.report("Open a comparison first.", true, cx) };
        let folder = self.state.explorer.root.clone().unwrap_or_else(|| ".".into());
        self.flow(cx, move |f| async move {
            let path = f.choose_new(&Path::new(&folder).join("comparison-report.html")).await?;
            match f.call("fs:write", vec![json!(path.to_string_lossy()), json!(html), json!({ "encoding": "utf8", "eol": "LF" })]).await {
                Ok(v) if v["ok"] == true => f.note(format!("Comparison report saved: {}", name_of(&path))),
                Ok(v) => f.fail(v["message"].as_str().unwrap_or("The report could not be saved")),
                Err(e) => f.fail(e),
            }
            Some(())
        });
    }

    pub fn compare_with_saved(&mut self, cx: &mut Context<Self>) {
        let Some(i) = self.state.active.filter(|i| self.state.docs[*i].doc.path.is_some()) else { return self.report("Compare with saved needs a saved file.", true, cx) };
        let d = &self.state.docs[i].doc;
        let (path, encoding) = (d.path.clone().unwrap_or_default(), d.encoding.clone());
        let right = self.doc_side(i, Some(format!("{} (editor)", d.title())));
        self.flow(cx, move |f| async move {
            let r = f.call("fs:read", vec![json!(path.to_string_lossy()), json!({ "encoding": encoding, "force": true })]).await;
            let text = match r {
                Ok(v) => f.whole_text(v).await,
                Err(e) => Err(e),
            };
            match text {
                Ok(t) => f.update(|w, cx| w.open_diff(format!("{} (on disk) ↔ (editor)", name_of(&path)), Side::text(format!("{} (on disk)", path.display()), t), right, cx))?,
                Err(e) => {
                    f.fail(e);
                    return None;
                }
            };
            Some(())
        });
    }

    pub fn compare_with_clipboard(&mut self, cx: &mut Context<Self>) {
        let Some(i) = self.state.active else { return self.report("Open a text document first.", true, cx) };
        let left = cx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default();
        let right = self.doc_side(i, None);
        let title = format!("Clipboard ↔ {}", self.state.docs[i].doc.title());
        self.open_diff(title, Side::text("Clipboard", left), right, cx);
    }

    /// Two selections at once, or one now and one the next time.
    pub fn compare_selections(&mut self, cx: &mut Context<Self>) {
        let Some(d) = self.state.doc() else { return self.report("Select text in a document first.", true, cx) };
        let m = &d.doc.model;
        let mut sides: Vec<Side> = m
            .selections()
            .iter()
            .filter(|s| !s.is_empty())
            .take(2)
            .map(|s| Side::text(format!("{}:{}-{}", d.doc.title(), m.line_col(s.start()).0 + 1, m.line_col(s.end()).0 + 1), m.slice(s.range())))
            .collect();
        match (sides.len(), self.tools.pending_selection.take()) {
            (0, pending) => {
                self.tools.pending_selection = pending;
                return self.report("Select one or two blocks of text (Alt+click adds a second selection).", true, cx);
            }
            (1, None) => {
                self.tools.pending_selection = sides.pop();
                return self.report("First selection remembered. Select the second block and run Compare Selections again.", false, cx);
            }
            (1, Some(first)) => sides.insert(0, first),
            _ => {}
        }
        if let (Some(b), Some(a)) = (sides.pop(), sides.pop()) {
            self.open_diff(format!("{} ↔ {}", a.name, b.name), a, b, cx);
        }
    }

    pub fn compare_two(&mut self, cx: &mut Context<Self>) {
        self.flow(cx, |f| async move {
            let left = f.pick_document("First (left) document", None).await?;
            let right = f.pick_document("Second (right) document", Some(left)).await?;
            f.update(|w, cx| {
                let (Some(a), Some(b)) = (w.state.index_of(left), w.state.index_of(right)) else { return };
                let title = format!("{} ↔ {}", w.state.docs[a].doc.title(), w.state.docs[b].doc.title());
                let (a, b) = (w.doc_side(a, None), w.doc_side(b, None));
                w.open_diff(title, a, b, cx);
            })
        });
    }

    pub fn compare_folders(&mut self, folders: Option<(PathBuf, PathBuf)>, cx: &mut Context<Self>) {
        self.flow(cx, move |f| async move {
            let (left, right) = match folders {
                Some(x) => x,
                None => (f.choose_folder().await?, f.choose_folder().await?),
            };
            f.note("Comparing folders…");
            let r = match f.call("fs:compareFolders", vec![json!(left.to_string_lossy()), json!(right.to_string_lossy())]).await {
                Ok(r) => r,
                Err(e) => {
                    f.fail(e);
                    return None;
                }
            };
            let entries = r["entries"].as_array().into_iter().flatten().filter_map(|e| folder_entry(e, &left, &right)).collect();
            let n = |k: &str| r["counts"][k].as_u64().unwrap_or(0);
            let subtitle = format!("{} modified · {} only left · {} only right · {} identical", n("modified"), n("leftOnly"), n("rightOnly"), n("same"));
            f.note(subtitle.clone());
            f.update(|w, cx| {
                let title = format!("{} ↔ {}", name_of(&left), name_of(&right));
                let again: super::changes_pane::Open = Rc::new(move |w, cx| {
                    w.close_front_pane(cx);
                    w.compare_folders(Some((left.clone(), right.clone())), cx);
                });
                w.open_changes(title, "Folder compare", subtitle, entries, Some(again), cx);
            })
        });
    }

    /// Text files in the comparison view, others byte by byte.
    pub fn compare_paths(&mut self, a: PathBuf, b: PathBuf, cx: &mut Context<Self>) {
        self.flow(cx, move |f| async move {
            match (f.side_of(&a).await, f.side_of(&b).await) {
                (Some(l), Some(r)) => {
                    f.update(|w, cx| w.open_diff(format!("{} ↔ {}", name_of(&a), name_of(&b)), l, r, cx))?;
                }
                _ => f.update(|w, cx| w.compare_binary(Some((a, b)), cx))?,
            }
            Some(())
        });
    }

    pub fn compare_binary(&mut self, files: Option<(PathBuf, PathBuf)>, cx: &mut Context<Self>) {
        self.flow(cx, move |f| async move {
            let (a, b) = match files {
                Some(x) => x,
                None => (f.choose_file().await?, f.choose_file().await?),
            };
            let (l, r) = (a.to_string_lossy().into_owned(), b.to_string_lossy().into_owned());
            match f.call("fs:compareBinary", vec![json!(l), json!(r)]).await {
                Ok(v) => f.update(|w, cx| {
                    let pane = cx.new(|cx| BinaryPane::new(&l, &r, &v, cx));
                    w.open_pane(format!("{} ↔ {} [binary]", name_of(&a), name_of(&b)), pane, cx);
                })?,
                Err(e) => f.fail(e),
            }
            Some(())
        });
    }
}

pub(super) fn with_eol(text: String, eol: &str) -> String {
    match eol {
        "CRLF" => text.replace('\n', "\r\n"),
        "CR" => text.replace('\n', "\r"),
        _ => text,
    }
}

fn folder_entry(e: &Value, left: &Path, right: &Path) -> Option<Entry> {
    let (rel, status) = (e["rel"].as_str()?.to_string(), e["status"].as_str()?.to_string());
    let size = |s: &str| size_text(e[s]["size"].as_u64().unwrap_or(0));
    let at = |root: &Path| rel.split('/').fold(root.to_path_buf(), |p, part| p.join(part));
    let (a, b) = (at(left), at(right));
    let detail = match status.as_str() {
        "modified" => format!("{} → {}", size("left"), size("right")),
        "same" => size("left"),
        _ => String::new(),
    };
    let open: super::changes_pane::Open = match status.as_str() {
        "leftOnly" => Rc::new(move |w, cx| w.open_path(a.clone(), cx)),
        "rightOnly" => Rc::new(move |w, cx| w.open_path(b.clone(), cx)),
        _ => Rc::new(move |w, cx| w.compare_paths(a.clone(), b.clone(), cx)),
    };
    Some(Entry { label: rel, status, detail, open })
}

impl Flow {
    /// The text of an `fs:read` answer, fetching the pieces of a long one.
    pub(super) async fn whole_text(&self, v: Value) -> Result<String, String> {
        if let Some(t) = v["text"].as_str() {
            return Ok(t.to_string());
        }
        let (Some(id), Some(count)) = (v["chunked"]["id"].as_str(), v["chunked"]["count"].as_u64()) else { return Err("This is not a text file".into()) };
        let mut out = String::new();
        for i in 0..count {
            out.push_str(self.call("fs:readChunk", vec![json!(id), json!(i)]).await?.as_str().unwrap_or_default());
        }
        Ok(out)
    }

    /// A file as one side of a comparison: its tab when it is open, else its text on disk. `None` for binary files.
    async fn side_of(&self, path: &Path) -> Option<Side> {
        if let Some(side) = self.update(|w, _| w.state.find_open_path(path).map(|i| w.doc_side(i, None)))? {
            return Some(side);
        }
        let v = self.call("fs:read", vec![json!(path.to_string_lossy()), json!({})]).await.ok()?;
        let text = self.whole_text(v).await.ok()?;
        Some(Side::text(path.to_string_lossy(), text))
    }

    /// An open document, or a file to open.
    pub(super) async fn pick_document(&self, placeholder: &str, except: Option<u64>) -> Option<u64> {
        let mut items = self.update(|w, _| w.state.docs.iter().filter(|d| Some(d.id) != except).map(|d| PickItem::new(d.doc.title(), d.doc.path.as_ref().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default(), d.id)).collect::<Vec<_>>())?;
        items.push(PickItem::new("Browse for a file…", "", Value::Null));
        if let Some(id) = self.pick(placeholder, items).await?.value.as_u64() {
            return Some(id);
        }
        let path = self.choose_file().await?;
        self.open_document(path).await
    }

    /// Open a file in a tab and wait for it. Returns the id of its document.
    pub(super) async fn open_document(&self, path: PathBuf) -> Option<u64> {
        if let Some(id) = self.update(|w, _| w.state.find_open_path(&path).map(|i| w.state.docs[i].id))? {
            return Some(id);
        }
        let svc = self.update(|w, _| w.services.clone())?;
        match super::workbench::load_document(&svc, path).await {
            Ok(mut doc) => self.update(|w, _| {
                super::workbench::apply_settings(&w.services, &mut doc);
                w.state.add(doc);
                w.watch_open_files();
                w.state.doc().map(|d| d.id)
            })?,
            Err(e) => {
                self.fail(e);
                None
            }
        }
    }
}

#[cfg(all(test, feature = "test-support"))]
#[path = "compare_tests.rs"]
pub(super) mod tests;
