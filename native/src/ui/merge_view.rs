//! The Merge commands: two or three files, conflict markers in a document, Git conflicts, and saving the result.
use super::diff_pane::Side;
use super::flow::Flow;
use super::merge_pane::{MergePane, Output};
use super::quick_pick::PickItem;
use super::workbench::Workbench;
use crate::compare::diff::Options;
use crate::compare::merge::{has_markers, strip_markers, Decision, Keep, Session};
use crate::form::Form;
use crate::syntax::Language;
use gpui::{AppContext, Context, Entity};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

fn name_of(p: &Path) -> String {
    p.file_name().map_or_else(|| p.to_string_lossy().into_owned(), |n| n.to_string_lossy().into_owned())
}

impl Workbench {
    /// Options and automatic merging from the `merge.*` settings.
    fn merge_settings(&self) -> (Options, bool) {
        let s = tm_files::settings(self.services.host());
        (Options { ignore_whitespace: s["merge.ignoreWhitespace"] == true, ..Options::default() }, s["merge.autoMergeNonConflicting"] != false)
    }

    pub fn open_merge(&mut self, title: String, session: Session, output: Output, cx: &mut Context<Self>) -> u64 {
        let file = output.path.as_ref().or(output.suggested.as_ref()).map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        let wb = cx.entity().downgrade();
        let pane = cx.new(|cx| MergePane::new(wb, title.clone(), session, Language::from_path(&file), output, cx));
        self.open_pane(title, pane, cx)
    }

    pub fn merge_files(&mut self, three: bool, cx: &mut Context<Self>) {
        self.flow(cx, move |f| async move {
            let base = if three { Some(f.pick_file("Base (common ancestor) file").await?) } else { None };
            let left = f.pick_file("Left file (yours)").await?;
            let right = f.pick_file("Right file (theirs)").await?;
            let base = match base {
                Some(b) => Some(f.text_of(&b).await?),
                None => None,
            };
            let (l, r) = (f.text_of(&left).await?, f.text_of(&right).await?);
            f.update(|w, cx| {
                let (options, auto) = w.merge_settings();
                let mut s = Session::from_texts(base.as_deref(), &l, &r, options, auto);
                s.labels = (name_of(&left), name_of(&right));
                // the place of the result is asked for: it never goes over one of the inputs unasked
                w.open_merge(format!("{} ⇄ {}", name_of(&left), name_of(&right)), s, Output { suggested: Some(left), ..Default::default() }, cx);
            })
        });
    }

    /// The conflict markers of the active document in the merge view; the result replaces its text.
    pub fn merge_resolve_markers(&mut self, cx: &mut Context<Self>) {
        let Some(d) = self.state.doc() else { return self.report("Open a document with conflict markers.", true, cx) };
        let text = super::compare_view::with_eol(d.doc.model.text(), d.doc.eol);
        if !has_markers(&text) {
            return self.report("No conflict markers found in this document.", false, cx);
        }
        let output = Output { path: d.doc.path.clone(), source: Some((d.id, d.doc.model.version())), ..Default::default() };
        let title = format!("Conflicts: {}", d.doc.title());
        match Session::from_markers(&text) {
            Ok(s) => {
                self.open_merge(title, s, output, cx);
            }
            Err(e) => self.report(e, true, cx),
        }
    }

    pub fn merge_strip_markers(&mut self, cx: &mut Context<Self>) {
        let Some((id, text)) = self.state.doc().map(|d| (d.id, d.doc.model.text())) else { return };
        if !has_markers(&text) {
            return self.report("No conflict markers found in this document.", false, cx);
        }
        self.flow(cx, move |f| async move {
            let sides = [("Keep ours (first side)", Keep::Left), ("Keep theirs (second side)", Keep::Right), ("Keep both", Keep::Both), ("Keep base (diff3 style only)", Keep::Base)];
            let items = sides.iter().enumerate().map(|(i, (l, _))| PickItem::new(*l, "", i)).collect();
            let i = f.pick("Remove all conflict markers, keeping…", items).await?.value.as_u64()? as usize;
            f.update(|w, _| {
                let Some(d) = w.state.index_of(id).map(|i| &mut w.state.docs[i].doc) else { return };
                match strip_markers(&d.model.text(), sides[i].1) {
                    Ok(t) => {
                        d.model.replace_all_text(&t);
                        w.state.document_edited();
                        w.state.set_status("Conflict markers removed. Undo restores them.", false);
                    }
                    Err(e) => w.state.set_status(e, true),
                }
            })
        });
    }

    /// Base, ours and theirs of a conflicted file, from Git's index.
    pub fn git_resolve_conflict(&mut self, rel: Option<String>, cx: &mut Context<Self>) {
        let active = self.state.doc().and_then(|d| d.doc.path.clone());
        self.flow(cx, move |f| async move {
            let repo = f.repo().await?;
            let file = match (&rel, active) {
                (Some(r), _) => r.split('/').fold(PathBuf::from(&repo.root), |p, x| p.join(x)),
                (None, Some(a)) => a,
                _ => {
                    f.fail("Open a file that is in the repository.");
                    return None;
                }
            };
            let mut stages = vec![];
            for n in 1..=3 {
                stages.push(f.call("git:show", vec![json!(repo.root), Value::Null, json!(file.to_string_lossy()), json!(n)]).await.ok().and_then(|v| v.as_str().map(String::from)));
            }
            if stages[1].is_none() && stages[2].is_none() {
                f.fail("Git has no conflict stages for this file.");
                return None;
            }
            let text = |i: usize| stages[i].clone().unwrap_or_default();
            f.update(|w, cx| {
                let (options, auto) = w.merge_settings();
                let mut s = Session::from_texts(Some(&text(0)), &text(1), &text(2), options, auto);
                s.labels = (format!("ours ({})", repo.status.branch), "theirs".into());
                let name = w.relative_name(&file);
                let source = w.state.find_open_path(&file).map(|i| (w.state.docs[i].id, w.state.docs[i].doc.model.version()));
                w.open_merge(format!("Conflict: {name}"), s, Output { path: Some(file), source, conflict: Some(name), suggested: None }, cx);
            })
        });
    }

    fn merge_front(&mut self, cx: &mut Context<Self>) -> Option<Entity<MergePane>> {
        let p = self.front::<MergePane>();
        if p.is_none() {
            self.report("Open a merge first.", true, cx);
        }
        p
    }

    pub fn merge_decide(&mut self, d: Decision, cx: &mut Context<Self>) {
        if let Some(p) = self.merge_front(cx) {
            // without a common ancestor there is only the left side to go back to
            p.update(cx, |p, cx| p.decide(if d == Decision::Base && !p.session.three_way { Decision::Left } else { d }, cx));
        }
    }

    pub fn merge_decide_all(&mut self, d: Decision, cx: &mut Context<Self>) {
        if let Some(p) = self.merge_front(cx) {
            p.update(cx, |p, cx| p.decide_all(if d == Decision::Base && !p.session.three_way { Decision::Left } else { d }, cx));
        }
    }

    pub fn merge_go(&mut self, forward: bool, conflicts: bool, cx: &mut Context<Self>) {
        if let Some(p) = self.merge_front(cx) {
            p.update(cx, |p, cx| p.go(forward, conflicts, cx));
        }
    }

    pub fn merge_undo(&mut self, cx: &mut Context<Self>) {
        if let Some(p) = self.merge_front(cx) {
            p.update(cx, |p, cx| p.undo(cx));
        }
    }

    pub fn merge_edit_block(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.merge_front(cx) else { return };
        let Some((at, text)) = p.read(cx).block() else { return self.report("Go to a change or conflict first (◀ ▶).", false, cx) };
        self.flow(cx, move |f| async move {
            let form = Form::new("Edit merged block", "Use this text").area("text", "Text for this block in the result", text);
            let text = f.form(form).await?.text("text").to_string();
            f.update(|w, cx| {
                p.update(cx, |p, cx| {
                    p.current = Some(at);
                    p.decide(Decision::Manual(if text.is_empty() { vec![] } else { text.split('\n').map(String::from).collect() }), cx);
                });
                if has_markers(&text) {
                    w.state.set_status("The block still contains conflict markers; it must be cleaned up before saving.", true);
                }
            })
        });
    }

    pub fn merge_summary(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.merge_front(cx) else { return };
        let form = p.read(cx).summary().into_iter().fold(Form::new("Merge summary", "Close"), Form::detail);
        drop(self.ask(form, cx));
    }

    /// The result compared with the left side.
    pub fn merge_preview(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.merge_front(cx) else { return };
        let (left, result) = p.read_with(cx, |p, _| (p.left_text(), p.session.result("\n")));
        self.open_diff("Merge preview: left ↔ result", Side::text("Left", left), Side::text("Merged result", result), cx);
    }

    /// Write the result. Never while a conflict is open or a marker is left.
    pub fn merge_save(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.merge_front(cx) else { return };
        let (blocked, output, result, native) = p.read_with(cx, |p, _| (p.session.cannot_save(), p.output.clone(), p.session.result("\n"), p.session.result(p.session.eol)));
        self.flow(cx, move |f| async move {
            if let Some(why) = blocked {
                f.fail(format!("The merge cannot be saved yet: {why}. Resolve every conflict (Accept, Reject or Edit) before saving."));
                return None;
            }
            let path = match output.path.clone() {
                Some(p) => p,
                None => f.choose_new(&output.suggested.clone().unwrap_or_else(|| "merged.txt".into())).await?,
            };
            let open = f.update(|w, _| {
                let d = w.state.find_open_path(&path).map(|i| &w.state.docs[i])?;
                let edited = match output.source.filter(|s| s.0 == d.id) {
                    Some((_, version)) => d.doc.model.version() != version,
                    None => d.doc.is_dirty(),
                };
                Some((d.id, edited))
            })?;
            let saved = match open {
                Some((id, edited)) => {
                    if edited && !f.confirm(format!("{} has unsaved changes made after the merge started. Replace them with the merge result?", name_of(&path)), "Replace", "").await {
                        return None;
                    }
                    let args = f.update(|w, _| {
                        let i = w.state.index_of(id)?;
                        let d = &mut w.state.docs[i].doc;
                        d.model.replace_all_text(&result);
                        d.sync_syntax();
                        Some((d.model.version(), d.write_args(&path, Default::default())))
                    })?;
                    let (version, args) = args?;
                    let r = f.call("fs:write", args).await;
                    if let Ok(v) = r.clone() {
                        if v["ok"] == true {
                            f.update(|w, _| {
                                if let Some(i) = w.state.index_of(id) {
                                    w.state.docs[i].doc.saved_as(path.clone(), &v, version);
                                }
                            });
                        }
                    }
                    r
                }
                None => {
                    // an existing file keeps its encoding and byte order mark
                    let old = f.call("fs:read", vec![json!(path.to_string_lossy()), json!({})]).await.unwrap_or(Value::Null);
                    let encoding = old["encoding"].as_str().unwrap_or("utf8");
                    f.call("fs:write", vec![json!(path.to_string_lossy()), json!(native), json!({ "encoding": encoding, "bom": old["bom"] == true })]).await
                }
            };
            match saved {
                Ok(v) if v["ok"] == true => {}
                Ok(v) => {
                    f.fail(format!("Save failed: {}", v["message"].as_str().or(v["error"].as_str()).unwrap_or("unknown reason")));
                    return None;
                }
                Err(e) => {
                    f.fail(format!("Save failed: {e}"));
                    return None;
                }
            }
            f.update(|_, cx| {
                p.update(cx, |p, _| {
                    p.output.path = Some(path.clone());
                    p.session.dirty = false;
                })
            });
            f.note(format!("Merged result saved to {}.", name_of(&path)));
            if let Some(rel) = output.conflict {
                let repo = f.repo().await?;
                if f.confirm(format!("Mark {} as resolved (git add)?", name_of(&path)), "Stage", "").await {
                    f.git_act(&repo, "stage", vec![json!([path.to_string_lossy()])], format!("Staged {rel}")).await?;
                } else {
                    f.git_refresh().await;
                }
            }
            Some(())
        });
    }
}

impl Flow {
    async fn pick_file(&self, placeholder: &str) -> Option<PathBuf> {
        let mut items = self.update(|w, _| w.state.docs.iter().filter_map(|d| Some((d.doc.title(), d.doc.path.as_ref()?.to_string_lossy().into_owned()))).map(|(t, p)| PickItem::new(t, p.clone(), p)).collect::<Vec<_>>())?;
        items.push(PickItem::new("Browse for a file…", "", Value::Null));
        match self.pick(placeholder, items).await?.value.as_str() {
            Some(p) => Some(PathBuf::from(p)),
            None => self.choose_file().await,
        }
    }

    /// The text of a file, from its tab when it is open.
    async fn text_of(&self, path: &Path) -> Option<String> {
        if let Some(t) = self.update(|w, _| w.state.find_open_path(path).map(|i| w.doc_side(i, None).text))? {
            return Some(t);
        }
        let read = match self.call("fs:read", vec![json!(path.to_string_lossy()), json!({ "force": true })]).await {
            Ok(v) => self.whole_text(v).await,
            Err(e) => Err(e),
        };
        read.map_err(|e| self.fail(format!("Cannot read {}: {e}", path.display()))).ok()
    }
}

#[cfg(all(test, feature = "test-support"))]
#[path = "merge_tests.rs"]
mod tests;
