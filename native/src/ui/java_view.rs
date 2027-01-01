//! Java without a language server: the index of the open folder, which finds classes, methods through the type of a
//! field, and static calls for Go to Definition and Peek Definition. The index itself is in `tm-search`.
use super::peek::Definitions;
use super::quick_pick::PickItem;
use super::workbench::Workbench;
use crate::document::Document;
use crate::lsp::Location;
use futures::FutureExt;
use gpui::{Context, Task};
use regex::Regex;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::OnceLock;
use std::time::Duration;

/// How long typing has to rest before the index hears about it.
const PUSH_DELAY: Duration = Duration::from_millis(300);
const MAX_PLACES: usize = 20;

#[derive(Default)]
pub struct JavaUi {
    /// The folder that was indexed last.
    folder: Option<String>,
    /// Goes up with every build that is asked for; only the answer to the last one counts.
    turn: u64,
    /// Id of the build whose events count; `None` until the service has told it.
    build: Option<u64>,
    /// Events that came before the id.
    early: Vec<Value>,
    /// The user asked for this build and wants to hear when it is done.
    announce: bool,
    pub indexing: bool,
    pub files: u64,
    /// Java documents and the version of their text in the index.
    known: HashMap<u64, u64>,
    push: Option<(Vec<(u64, u64)>, Task<()>)>,
}

/// What stands before the dot in front of a name: `repo` in `this.repo.save`, with everything before it.
pub fn qualifier(before: &str) -> Option<String> {
    static RE: OnceLock<Option<Regex>> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"((?:[A-Za-z_$][\w$]*\s*\.\s*)*[A-Za-z_$][\w$]*)\s*\.\s*$").ok()).as_ref()?;
    Some(re.captures(before)?[1].chars().filter(|c| !c.is_whitespace()).collect())
}

/// The places in an answer of `java.resolve`.
fn places(answer: &Value) -> Vec<Location> {
    let n = |v: &Value| (v.as_u64().unwrap_or(1) as usize).saturating_sub(1);
    answer["results"].as_array().into_iter().flatten().take(MAX_PLACES).filter_map(|r| Some(Location { path: r["file"].as_str()?.into(), line: n(&r["line"]), col16: n(&r["column"]) })).collect()
}

/// Java in a file of this computer; files on servers are not in the folder.
fn indexed(d: &Document) -> bool {
    d.mode.id == "java" && d.path.as_ref().is_some_and(|p| !p.to_string_lossy().contains("://"))
}

impl Workbench {
    // ---- the index

    /// Tools > Rebuild Java Index.
    pub fn rebuild_java_index(&mut self, cx: &mut Context<Self>) {
        if self.state.explorer.root.is_none() {
            return self.report("Open a folder containing Java sources first.", true, cx);
        }
        self.index_java(true, cx);
    }

    fn index_java(&mut self, announce: bool, cx: &mut Context<Self>) {
        let Some(root) = self.state.explorer.root.clone() else { return };
        let j = &mut self.ed.java;
        j.turn += 1;
        (j.build, j.announce, j.indexing) = (None, announce, true);
        j.early.clear();
        // unsaved text goes into the new index once more
        j.known.clear();
        let (turn, answer) = (j.turn, self.services.call("java.index", vec![json!(root)]));
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |w, cx| {
                if w.ed.java.turn != turn {
                    return;
                }
                match answer {
                    Ok(id) => {
                        w.ed.java.build = id.as_u64();
                        // a small folder can be done before its id is known
                        for e in std::mem::take(&mut w.ed.java.early) {
                            w.on_java_event(&e, cx);
                        }
                    }
                    Err(e) => {
                        w.ed.java.indexing = false;
                        w.report(format!("The Java index could not be built: {e}"), true, cx);
                    }
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn on_java_event(&mut self, e: &Value, cx: &mut Context<Self>) {
        let j = &mut self.ed.java;
        let Some(build) = j.build else {
            if j.indexing {
                j.early.push(e.clone());
            }
            return;
        };
        if e["id"].as_u64() != Some(build) {
            return;
        }
        match e["type"].as_str() {
            Some("progress") => j.files = e["files"].as_u64().unwrap_or(0),
            Some("done") => {
                (j.indexing, j.files) = (false, e["files"].as_u64().unwrap_or(0));
                if std::mem::take(&mut j.announce) {
                    let text = format!("Java index ready: {} file(s) in {:.1} s", j.files, e["ms"].as_f64().unwrap_or(0.0) / 1000.0);
                    self.report(text, false, cx);
                }
            }
            Some("error") => {
                j.indexing = false;
                self.report(format!("The Java index could not be built: {}", e["message"].as_str().unwrap_or_default()), true, cx);
            }
            _ => {}
        }
        cx.notify();
    }

    /// Before every frame: a new folder is indexed, and changed Java documents reach the index when typing rests.
    pub(super) fn java_sync(&mut self, cx: &mut Context<Self>) {
        if self.state.explorer.root != self.ed.java.folder {
            self.ed.java.folder = self.state.explorer.root.clone();
            if self.ed.java.folder.is_some() {
                self.index_java(false, cx);
            } else {
                (self.ed.java.files, self.ed.java.indexing) = (0, false);
            }
        }
        let open: Vec<(u64, u64, bool)> = self.state.docs.iter().filter(|d| indexed(&d.doc)).map(|d| (d.id, d.doc.model.version(), d.doc.is_dirty())).collect();
        let j = &mut self.ed.java;
        j.known.retain(|id, _| open.iter().any(|o| o.0 == *id));
        // the index reads files itself; only what is not on disk has to be told
        let behind: Vec<(u64, u64)> = open.into_iter().filter(|(id, version, dirty)| if *dirty || j.known.contains_key(id) { j.known.get(id) != Some(version) } else { j.known.insert(*id, *version); false }).map(|(id, version, _)| (id, version)).collect();
        if behind.is_empty() {
            j.push = None;
        } else if j.indexing || j.push.as_ref().is_some_and(|p| p.0 == behind) {
            // a build in progress would overwrite it with what is on disk
        } else {
            let ids: Vec<u64> = behind.iter().map(|b| b.0).collect();
            let task = cx.spawn(async move |this, cx| {
                cx.background_executor().timer(PUSH_DELAY).await;
                let _ = this.update(cx, |w, cx| {
                    ids.into_iter().for_each(|id| w.java_changed(id));
                    cx.notify();
                });
            });
            j.push = Some((behind, task));
        }
    }

    /// Tell the index the text of a document, if it is Java.
    pub(super) fn java_changed(&mut self, id: u64) {
        let Some(d) = self.state.index_of(id).map(|i| &self.state.docs[i].doc).filter(|d| indexed(d)) else { return };
        let Some(path) = &d.path else { return };
        self.ed.java.known.insert(id, d.model.version());
        // the service has the text as soon as the call is made; its answer says nothing
        drop(self.services.call("java.update", vec![json!(path.to_string_lossy()), json!(d.model.text())]));
    }

    pub(super) fn java_status(&self) -> Option<String> {
        let j = &self.ed.java;
        if j.indexing && (j.announce || j.files > 0) {
            return Some("Java: indexing…".into());
        }
        (j.files > 0).then(|| format!("Java: {} files", j.files))
    }

    // ---- where a name is declared

    /// `None` when this is not Java, or the setting is off.
    pub(super) fn java_definitions(&self) -> Option<Definitions> {
        let d = self.state.doc().map(|d| &d.doc).filter(|d| d.mode.id == "java" && self.ed.settings["java.navigation.enabled"] != false)?;
        let m = &d.model;
        let word = m.word_at(m.primary().head);
        if word.is_empty() {
            return Some(async { Some(Ok(vec![])) }.boxed_local());
        }
        let line = m.line_col(word.start).0;
        // a document that was never saved goes by its title
        let file = d.path.as_ref().map_or_else(|| d.title(), |p| p.to_string_lossy().into_owned());
        let query = json!({
            "file": file, "src": m.text(), "word": m.slice(word.clone()),
            "qualifier": qualifier(&m.slice(m.pos(line, 0)..word.start)), "offset": m.rope().char_to_utf16_cu(word.start),
        });
        let answer = self.services.call("java.resolve", vec![query]);
        Some(async move { Some(answer.await.map(|v| places(&v))) }.boxed_local())
    }

    pub fn go_to_java_class(&mut self, cx: &mut Context<Self>) {
        self.flow(cx, |f| async move {
            let name = f.input("Class name (simple or fully qualified)", "").await?;
            let (package, word) = name.rsplit_once('.').map_or((None, name.as_str()), |(p, w)| (Some(p), w));
            // a file that does not exist: the name is looked up in the index alone
            let found = match f.call("java.resolve", vec![json!({ "file": "/__none__.java", "src": "", "word": word, "qualifier": package, "offset": 0 })]).await {
                Ok(v) => v,
                Err(e) => return f.fail(e).into(),
            };
            let mut list = places(&found);
            if list.is_empty() {
                return f.fail(format!("No class “{name}” in the workspace index")).into();
            }
            let at = if list.len() == 1 {
                list.remove(0)
            } else {
                let text = |r: &Value, k: &str| r[k].as_str().unwrap_or_default().to_string();
                let items = found["results"].as_array().into_iter().flatten().take(MAX_PLACES).enumerate().map(|(i, r)| PickItem::new(text(r, "qualified"), format!("{} · {}", text(r, "package"), text(r, "file")), i)).collect();
                list.swap_remove(f.pick("Several matches", items).await?.value.as_u64()? as usize)
            };
            f.update(|w, cx| w.open_at(w.open_path_like(at.path), at.line, at.col16, 0, cx))
        });
    }
}

#[cfg(all(test, feature = "test-support"))]
#[path = "java_tests.rs"]
mod tests;
