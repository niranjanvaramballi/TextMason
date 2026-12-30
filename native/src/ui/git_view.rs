//! The Git commands of the Compare menu. Every one runs through tm-git's named operations (`git:op`); this file asks
//! the questions, reports the outcome and refreshes Source Control. What cannot be undone asks first.
use super::changes_pane::Entry;
use super::diff_pane::Side;
use super::flow::Flow;
use super::graph_pane::GraphPane;
use super::quick_pick::PickItem;
use super::rebase_pane::RebasePane;
use super::results_view::RowKind;
use super::workbench::Workbench;
use crate::form::Form;
use crate::scm::model::{Group, Status};
use crate::scm::refs::{blame, check_name, clean_error, commit_label, plan, plan_args, short, Blame, Step, EMPTY_TREE};
use crate::workspace;
use gpui::prelude::*;
use gpui::{div, AnyElement, AppContext, Context};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// The repository a flow works on, as it was when the flow started.
pub struct Repo {
    pub root: String,
    pub status: Status,
}

#[derive(Default)]
pub struct GitUi {
    /// Documents that show who changed each line.
    pub blames: HashMap<u64, Blame>,
}

fn text(v: &Value, k: &str) -> String {
    v[k].as_str().unwrap_or_default().to_string()
}

fn file_name(p: &str) -> &str {
    p.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or(p)
}

impl Flow {
    /// The repository of the open folder, or else of the active file. Says so when there is none.
    pub async fn repo(&self) -> Option<Repo> {
        let known = self.update(|w, cx| {
            let m = &w.scm.read(cx).model;
            m.root.clone().map(|root| Repo { root, status: m.status.clone() })
        })?;
        if known.is_some() {
            return known;
        }
        let folder = self.update(|w, _| {
            let file = w.state.doc().and_then(|d| d.doc.path.as_ref()).and_then(|p| p.parent()).map(|p| p.to_string_lossy().into_owned());
            w.state.explorer.root.clone().or(file)
        })?;
        if let Some(folder) = folder {
            self.update(|w, cx| w.scm.update(cx, |s, _| s.model.set_folder(Some(folder))));
            self.git_refresh().await;
        }
        let (repo, missing) = self.update(|w, cx| {
            let m = &w.scm.read(cx).model;
            let missing = if let crate::scm::model::Repo::NoGit(e) = m.repo() { Some(e) } else { None };
            (m.root.clone().map(|root| Repo { root, status: m.status.clone() }), missing)
        })?;
        if repo.is_none() {
            self.fail(missing.unwrap_or_else(|| "This folder is not inside a Git repository.".into()));
        }
        repo
    }

    /// Ask Git for the current state and wait for it.
    pub async fn git_refresh(&self) -> Option<Status> {
        let loading = self.update(|w, cx| w.scm.update(cx, |s, cx| s.load(cx)))??;
        loading.await;
        self.update(|w, cx| w.scm.read(cx).model.status.clone())
    }

    /// A named operation; its error is shown and `None` returned.
    pub async fn git_op(&self, name: &str, args: Vec<Value>) -> Option<Value> {
        let mut all = vec![json!(name)];
        all.extend(args);
        match self.call("git:op", all).await {
            Ok(v) => Some(v),
            Err(e) => {
                let e = clean_error(&e);
                self.update(|w, cx| w.scm.update(cx, |s, _| s.model.error = Some(e.clone())));
                self.fail(e);
                None
            }
        }
    }

    /// An operation that changes the repository, followed by a refresh. `done` is said when it went well.
    pub async fn git_act(&self, repo: &Repo, name: &str, args: Vec<Value>, done: impl Into<String>) -> Option<Value> {
        let mut all = vec![json!(repo.root)];
        all.extend(args);
        self.update(|w, cx| w.scm.update(cx, |s, _| (s.model.error, s.notice) = (None, None)));
        let r = self.git_op(name, all).await;
        let failed = match &r {
            Some(v) if v["conflict"] == true => Some("Conflicts: resolve each file in Source Control (double-click opens the merge view), then Continue.".to_string()),
            Some(v) if v["ok"] == false => Some(v["output"].as_str().filter(|o| !o.is_empty()).unwrap_or("Git reported a problem.").to_string()),
            _ => None,
        };
        self.git_refresh().await;
        let done = done.into();
        match failed {
            Some(e) => {
                self.update(|w, cx| w.scm.update(cx, |s, _| s.model.error = Some(e.clone())));
                self.fail(e);
            }
            None if r.is_some() && !done.is_empty() => {
                self.update(|w, cx| w.scm.update(cx, |s, _| s.notice = Some(done.clone())));
                self.note(done);
            }
            None => {}
        }
        r
    }

    async fn pick_ref(&self, repo: &Repo, placeholder: &str, remote: bool, tags: bool) -> Option<String> {
        let branches = self.call("git:branches", vec![json!(repo.root)]).await.unwrap_or(Value::Null);
        let mut items: Vec<PickItem> = branches
            .as_array()
            .into_iter()
            .flatten()
            .filter(|b| remote || b["remote"] != true)
            .map(|b| PickItem::new(text(b, "name"), if b["current"] == true { "current" } else if b["remote"] == true { "remote" } else { "" }, b["name"].clone()))
            .collect();
        if tags {
            let list = self.git_op("tags", vec![json!(repo.root)]).await.unwrap_or(Value::Null);
            items.extend(list.as_array().into_iter().flatten().map(|t| PickItem::new(text(t, "name"), "tag", t["name"].clone())));
        }
        Some(self.pick(placeholder, items).await?.text())
    }

    async fn pick_commit(&self, repo: &Repo, placeholder: &str, all: bool) -> Option<String> {
        let list = self.git_op("graph", vec![json!(repo.root), json!({ "max": 300, "all": all })]).await?;
        self.pick_from_log(&list, placeholder).await
    }

    async fn pick_from_log(&self, list: &Value, placeholder: &str) -> Option<String> {
        let items = list
            .as_array()
            .into_iter()
            .flatten()
            .map(|c| {
                let (label, detail) = commit_label(c);
                PickItem::new(label, detail, c["hash"].clone())
            })
            .collect();
        Some(self.pick(placeholder, items).await?.text())
    }

    async fn pick_stash(&self, repo: &Repo, placeholder: &str) -> Option<u64> {
        let list = self.git_op("stashList", vec![json!(repo.root)]).await?;
        let items: Vec<PickItem> = list.as_array().into_iter().flatten().map(|s| PickItem::new(text(s, "message"), text(s, "ref"), s["index"].clone())).collect();
        if items.is_empty() {
            self.note("There are no stashes.");
            return None;
        }
        self.pick(placeholder, items).await?.value.as_u64()
    }

    async fn pick_tag(&self, repo: &Repo, placeholder: &str) -> Option<String> {
        let list = self.git_op("tags", vec![json!(repo.root)]).await?;
        let items: Vec<PickItem> = list.as_array().into_iter().flatten().map(|t| PickItem::new(text(t, "name"), if t["annotated"] == true { text(t, "subject") } else { "lightweight".into() }, t["name"].clone())).collect();
        if items.is_empty() {
            self.note("There are no tags.");
            return None;
        }
        Some(self.pick(placeholder, items).await?.text())
    }

    /// The only remote, or the one the user picks.
    async fn pick_remote(&self, repo: &Repo, placeholder: &str) -> Option<String> {
        let list = self.git_op("remotes", vec![json!(repo.root)]).await?;
        let mut items: Vec<PickItem> = list.as_array().into_iter().flatten().map(|r| PickItem::new(text(r, "name"), text(r, "fetchUrl"), r["name"].clone())).collect();
        match items.len() {
            0 => {
                self.note("This repository has no remotes.");
                None
            }
            1 => Some(items.remove(0).text()),
            _ => Some(self.pick(placeholder, items).await?.text()),
        }
    }

    /// A new branch or tag name.
    async fn new_name(&self, title: String, value: &str) -> Option<String> {
        let name = self.input(title, value).await?;
        match check_name(&name) {
            Ok(()) => Some(name),
            Err(e) => {
                self.fail(e);
                None
            }
        }
    }

    /// A file at a revision; `None` when it did not exist there, an error message otherwise.
    async fn at_revision(&self, repo: &Repo, rev: &str, file: &Path) -> Result<Option<String>, String> {
        let v = self.call("git:show", vec![json!(repo.root), json!(rev), json!(file.to_string_lossy())]).await.map_err(|e| clean_error(&e))?;
        Ok(v.as_str().map(String::from))
    }

    pub async fn compare_with_revision(&self, repo: &Repo, file: PathBuf, rev: &str, staged: bool) -> Option<()> {
        let rel = relative(&repo.root, &file);
        let old = match self.at_revision(repo, rev, &file).await {
            Ok(t) => t,
            Err(e) => {
                self.fail(e);
                return None;
            }
        };
        let left = Side::text(format!("{rel} @ {rev}{}", if old.is_none() { " (new file)" } else { "" }), old.unwrap_or_default());
        let right = if staged {
            let t = self.call("git:show", vec![json!(repo.root), Value::Null, json!(file.to_string_lossy()), json!(0)]).await.ok().and_then(|v| v.as_str().map(String::from)).unwrap_or_default();
            Side::text(format!("{rel} (staged)"), t)
        } else if file.exists() {
            let id = self.open_document(file.clone()).await?;
            self.update(|w, _| w.state.index_of(id).map(|i| w.doc_side(i, Some(format!("{rel} (working copy)")))))??
        } else {
            Side::text(format!("{rel} (deleted)"), "")
        };
        self.update(|w, cx| w.open_diff(format!("{} ({}) ↔ {}", file_name(&rel), short(rev), if staged { "staged" } else { "working" }), left, right, cx)).map(|_| ())
    }

    /// The files that differ between two revisions; choosing one compares it at both.
    pub async fn compare_revisions(&self, repo: Repo, a: String, b: String, heading: String, title: String) -> Option<()> {
        let list = match self.call("git:diffNames", vec![json!(repo.root), json!(a), json!(b)]).await {
            Ok(l) => l,
            Err(e) => {
                self.fail(clean_error(&e));
                return None;
            }
        };
        let repo = Rc::new(repo);
        let entries: Vec<Entry> = list
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|f| {
                let (path, status) = (f["path"].as_str()?.to_string(), text(f, "status"));
                let orig = f["orig"].as_str().map(String::from);
                let label = orig.as_ref().map_or_else(|| path.clone(), |o| format!("{o} → {path}"));
                let (repo, a, b, st) = (repo.clone(), a.clone(), b.clone(), status.clone());
                let open: super::changes_pane::Open = Rc::new(move |w, cx| {
                    let (repo, a, b, st, path, orig) = (repo.clone(), a.clone(), b.clone(), st.clone(), path.clone(), orig.clone());
                    w.flow(cx, move |f| async move {
                        let old = orig.unwrap_or_else(|| path.clone());
                        let x = if st == "A" { Ok(None) } else { f.at_revision(&repo, &a, &absolute(&repo.root, &old)).await };
                        let y = if st == "D" { Ok(None) } else { f.at_revision(&repo, &b, &absolute(&repo.root, &path)).await };
                        match (x, y) {
                            (Ok(x), Ok(y)) => {
                                let (l, r) = (Side::text(format!("{old} @ {}", short(&a)), x.unwrap_or_default()), Side::text(format!("{path} @ {}", short(&b)), y.unwrap_or_default()));
                                f.update(|w, cx| w.open_diff(format!("{} ({} ↔ {})", file_name(&path), short(&a), short(&b)), l, r, cx))?;
                            }
                            (Err(e), _) | (_, Err(e)) => f.fail(e),
                        }
                        Some(())
                    });
                });
                Some(Entry { label, status, detail: String::new(), open })
            })
            .collect();
        self.update(|w, cx| w.open_changes(title, &heading, format!("{} changed file(s)", entries.len()), entries, None, cx)).map(|_| ())
    }
}

/// The path inside the repository, with forward slashes.
fn relative(root: &str, file: &Path) -> String {
    let p = file.to_string_lossy();
    // Git answers with forward slashes on Windows too
    let (p, root) = (p.replace('\\', "/"), root.replace('\\', "/"));
    if workspace::is_inside(&p, &root) || p.starts_with(&format!("{root}/")) { p[root.len()..].trim_start_matches('/').to_string() } else { p }
}

fn absolute(root: &str, rel: &str) -> PathBuf {
    rel.split('/').fold(PathBuf::from(root), |p, part| p.join(part))
}

impl Workbench {
    fn active_file(&mut self) -> Option<PathBuf> {
        let path = self.state.doc().and_then(|d| d.doc.path.clone());
        if path.is_none() {
            self.state.set_status("Open a file that is in the repository.", true);
        }
        path
    }

    // ---- compare

    pub fn git_compare_head(&mut self, staged: bool, cx: &mut Context<Self>) {
        let Some(file) = self.active_file() else { return cx.notify() };
        self.flow(cx, move |f| async move { f.compare_with_revision(&f.repo().await?, file, "HEAD", staged).await });
    }

    /// A row of Source Control was opened: its comparison, or the file itself when it is new.
    pub fn git_open_change(&mut self, group: Group, rel: String, cx: &mut Context<Self>) {
        if group == Group::Conflicts {
            return self.git_resolve_conflict(Some(rel), cx);
        }
        self.flow(cx, move |f| async move {
            let repo = f.repo().await?;
            let file = absolute(&repo.root, &rel);
            if group == Group::Untracked {
                return f.open_document(file).await.map(|_| ());
            }
            f.compare_with_revision(&repo, file, "HEAD", group == Group::Staged).await
        });
    }

    pub fn git_file_history(&mut self, cx: &mut Context<Self>) {
        let Some(file) = self.active_file() else { return cx.notify() };
        self.flow(cx, move |f| async move {
            let repo = f.repo().await?;
            let list = match f.call("git:log", vec![json!(repo.root), json!(file.to_string_lossy()), json!(300)]).await {
                Ok(l) if l.as_array().is_some_and(|l| !l.is_empty()) => l,
                Ok(_) => {
                    f.note("This file has no commit history yet.");
                    return None;
                }
                Err(e) => {
                    f.fail(clean_error(&e));
                    return None;
                }
            };
            let title = format!("History of {} — pick a revision to compare with your working copy", file_name(&file.to_string_lossy()));
            let rev = f.pick_from_log(&list, &title).await?;
            f.compare_with_revision(&repo, file, &rev, false).await
        });
    }

    pub fn git_compare_commits(&mut self, cx: &mut Context<Self>) {
        self.flow(cx, |f| async move {
            let repo = f.repo().await?;
            let list = f.call("git:log", vec![json!(repo.root), Value::Null, json!(300)]).await.unwrap_or(Value::Null);
            let a = f.pick_from_log(&list, "First commit (older / base)").await?;
            let b = f.pick_from_log(&list, "Second commit (newer)").await?;
            let title = format!("{} ↔ {}", short(&a), short(&b));
            f.compare_revisions(repo, a, b, "Commit compare".into(), title).await
        });
    }

    pub fn git_compare_branches(&mut self, cx: &mut Context<Self>) {
        self.flow(cx, |f| async move {
            let repo = f.repo().await?;
            let a = f.pick_ref(&repo, "First branch (older / base)", true, false).await?;
            let b = f.pick_ref(&repo, "Second branch (newer)", true, false).await?;
            let title = format!("{a} ↔ {b}");
            f.compare_revisions(repo, a, b, "Branch compare".into(), title).await
        });
    }

    /// What a commit changed. `parent` is empty for the first commit.
    pub fn git_show_commit(&mut self, hash: String, parent: String, subject: String, cx: &mut Context<Self>) {
        self.flow(cx, move |f| async move {
            let base = if parent.is_empty() { EMPTY_TREE.to_string() } else { parent };
            let title = short(&hash).to_string();
            f.compare_revisions(f.repo().await?, base, hash, format!("{title} {subject}"), title).await
        });
    }

    // ---- the active file

    pub fn git_stage_file(&mut self, on: bool, cx: &mut Context<Self>) {
        let Some(file) = self.active_file() else { return cx.notify() };
        self.flow(cx, move |f| async move {
            let repo = f.repo().await?;
            let rel = relative(&repo.root, &file);
            f.git_act(&repo, if on { "stage" } else { "unstage" }, vec![json!([rel])], format!("{} {rel}", if on { "Staged" } else { "Unstaged" })).await.map(|_| ())
        });
    }

    pub fn git_discard_file(&mut self, cx: &mut Context<Self>) {
        let Some(file) = self.active_file() else { return cx.notify() };
        self.flow(cx, move |f| async move {
            let repo = f.repo().await?;
            let rel = relative(&repo.root, &file);
            if !f.confirm(format!("Discard changes in {}?", file_name(&rel)), "Discard", "This cannot be undone. Untracked files are deleted.").await {
                return None;
            }
            let r = f.git_act(&repo, "discard", vec![json!([rel])], "").await?;
            let names = |k: &str| r[k].as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>();
            let (restored, removed) = (names("restored"), names("removed"));
            let parts = [(!restored.is_empty()).then(|| format!("Restored {} file(s)", restored.len())), (!removed.is_empty()).then(|| format!("deleted {}", removed.join(", ")))];
            let said = parts.into_iter().flatten().collect::<Vec<_>>().join("; ");
            f.note(if said.is_empty() { "Nothing to discard.".to_string() } else { said });
            Some(())
        });
    }

    // ---- exchange with remotes

    pub fn git_fetch(&mut self, all: bool, cx: &mut Context<Self>) {
        self.flow(cx, move |f| async move {
            let (args, done) = if all { (json!({ "all": true, "prune": true }), "Fetched all remotes.") } else { (json!({}), "Fetched.") };
            f.git_act(&f.repo().await?, "fetch", vec![args], done).await.map(|_| ())
        });
    }

    fn pull_rebases(&self) -> bool {
        tm_files::settings(self.services.host())["git.pullRebase"] == true
    }

    pub fn git_pull(&mut self, rebase: bool, cx: &mut Context<Self>) {
        let rebase = rebase || self.pull_rebases();
        self.flow(cx, move |f| async move { f.git_act(&f.repo().await?, "pull", vec![json!({ "rebase": rebase })], "Pulled.").await.map(|_| ()) });
    }

    pub fn git_push(&mut self, publish: bool, cx: &mut Context<Self>) {
        self.flow(cx, move |f| async move { f.git_act(&f.repo().await?, "push", vec![json!({ "force": false, "setUpstream": publish })], "Pushed.").await.map(|_| ()) });
    }

    pub fn git_force_push(&mut self, cx: &mut Context<Self>) {
        self.flow(cx, |f| async move {
            let repo = f.repo().await?;
            let detail = "Uses --force-with-lease: the push fails if the remote has commits you have not fetched. Commits on the remote that are not in your branch are replaced.";
            if !f.confirm(format!("Force-push \"{}\"?", repo.status.branch), "Force Push", detail).await {
                return None;
            }
            f.git_act(&repo, "push", vec![json!({ "force": true, "setUpstream": false })], "Pushed.").await.map(|_| ())
        });
    }

    /// Pull what is behind, then push what is ahead; a branch without an upstream is published.
    pub fn git_sync(&mut self, cx: &mut Context<Self>) {
        let rebase = self.pull_rebases();
        self.flow(cx, move |f| async move {
            let repo = f.repo().await?;
            if repo.status.upstream.is_none() {
                return f.git_act(&repo, "push", vec![json!({ "force": false, "setUpstream": true })], "Pushed.").await.map(|_| ());
            }
            if repo.status.behind > 0 {
                let r = f.git_act(&repo, "pull", vec![json!({ "rebase": rebase })], "Pulled.").await?;
                if r["conflict"] == true || r["ok"] == false {
                    return None;
                }
            }
            if f.git_refresh().await?.ahead > 0 {
                f.git_act(&repo, "push", vec![json!({ "force": false })], "Pushed.").await?;
            }
            Some(())
        });
    }

    // ---- branches

    pub fn git_checkout(&mut self, target: Option<String>, cx: &mut Context<Self>) {
        self.flow(cx, move |f| async move {
            let repo = f.repo().await?;
            let name = match target {
                Some(t) => t,
                None => f.pick_ref(&repo, "Switch to branch (remote branches create a local tracking branch)…", true, true).await?,
            };
            f.git_act(&repo, "checkout", vec![json!(name)], format!("Switched to {}.", short(&name))).await.map(|_| ())
        });
    }

    /// `from`: a revision; with `pick` it is asked for.
    pub fn git_new_branch(&mut self, from: Option<String>, pick: bool, cx: &mut Context<Self>) {
        self.flow(cx, move |f| async move {
            let repo = f.repo().await?;
            let from = if pick { Some(f.pick_ref(&repo, "Create the branch from…", true, true).await?) } else { from };
            let title = format!("New branch name{}", from.as_ref().map(|x| format!(" (from {})", short(x))).unwrap_or_default());
            let name = f.new_name(title, "").await?;
            f.git_act(&repo, "branchCreate", vec![json!(name), json!(from)], format!("Switched to new branch {name}.")).await.map(|_| ())
        });
    }

    pub fn git_rename_branch(&mut self, cx: &mut Context<Self>) {
        self.flow(cx, |f| async move {
            let repo = f.repo().await?;
            let from = f.pick_ref(&repo, "Branch to rename", false, false).await?;
            let to = f.new_name(format!("New name for {from}"), &from).await.filter(|t| *t != from)?;
            f.git_act(&repo, "branchRename", vec![json!(from), json!(to)], format!("Renamed {from} to {to}.")).await.map(|_| ())
        });
    }

    pub fn git_delete_branch(&mut self, cx: &mut Context<Self>) {
        self.flow(cx, |f| async move {
            let repo = f.repo().await?;
            let name = f.pick_ref(&repo, "Branch to delete", false, false).await?;
            if name == repo.status.branch {
                f.fail("You cannot delete the branch you are on. Switch to another branch first.");
                return None;
            }
            let first = f.call("git:op", vec![json!("branchDelete"), json!(repo.root), json!(name), json!(false)]).await;
            match first {
                Ok(_) => f.note(format!("Branch {name} deleted.")),
                Err(e) if e.contains("not fully merged") => {
                    if !f.confirm(format!("\"{name}\" is not fully merged. Delete it anyway?"), "Force Delete", "Its commits are lost unless another branch or tag points to them.").await {
                        return None;
                    }
                    f.git_op("branchDelete", vec![json!(repo.root), json!(name), json!(true)]).await?;
                    f.note(format!("Branch {name} deleted."));
                }
                Err(e) => f.fail(clean_error(&e)),
            }
            f.git_refresh().await.map(|_| ())
        });
    }

    pub fn git_merge(&mut self, cx: &mut Context<Self>) {
        self.flow(cx, |f| async move {
            let repo = f.repo().await?;
            let name = f.pick_ref(&repo, &format!("Merge into {}…", repo.status.branch), true, false).await?;
            f.git_act(&repo, "merge", vec![json!(name)], format!("Merged {name} into {}.", repo.status.branch)).await.map(|_| ())
        });
    }

    pub fn git_rebase(&mut self, cx: &mut Context<Self>) {
        self.flow(cx, |f| async move {
            let repo = f.repo().await?;
            let name = f.pick_ref(&repo, &format!("Rebase {} onto…", repo.status.branch), true, false).await?;
            f.git_act(&repo, "rebase", vec![json!(name)], format!("Rebased onto {name}.")).await.map(|_| ())
        });
    }

    /// Continue, skip or abort the merge, rebase, cherry-pick or revert in progress.
    pub fn git_sequencer(&mut self, action: &'static str, cx: &mut Context<Self>) {
        self.flow(cx, move |f| async move {
            let repo = f.repo().await?;
            let Some(kind) = f.git_refresh().await?.state else {
                f.note("No merge, rebase, cherry-pick or revert is in progress.");
                return None;
            };
            if action == "skip" && kind == "merge" {
                f.note("A merge has nothing to skip. Resolve it, or abort it.");
                return None;
            }
            let done = if action == "abort" { format!("{kind} aborted.") } else { String::new() };
            f.git_act(&repo, "sequencer", vec![json!(kind), json!(action)], done).await.map(|_| ())
        });
    }

    pub fn git_cherry_pick(&mut self, hash: Option<String>, cx: &mut Context<Self>) {
        self.flow(cx, move |f| async move {
            let repo = f.repo().await?;
            let hash = match hash {
                Some(h) => h,
                None => f.pick_commit(&repo, "Cherry-pick commit (all branches)…", true).await?,
            };
            f.git_act(&repo, "cherryPick", vec![json!(hash)], "Cherry-picked.").await.map(|_| ())
        });
    }

    pub fn git_revert(&mut self, hash: Option<String>, cx: &mut Context<Self>) {
        self.flow(cx, move |f| async move {
            let repo = f.repo().await?;
            let hash = match hash {
                Some(h) => h,
                None => f.pick_commit(&repo, "Revert commit…", false).await?,
            };
            f.git_act(&repo, "revert", vec![json!(hash)], "Reverted.").await.map(|_| ())
        });
    }

    pub fn git_reset(&mut self, hash: Option<String>, cx: &mut Context<Self>) {
        self.flow(cx, move |f| async move {
            let repo = f.repo().await?;
            let branch = &repo.status.branch;
            let hash = match hash {
                Some(h) => h,
                None => f.pick_commit(&repo, &format!("Reset {branch} to…"), false).await?,
            };
            let modes = [("Soft", "keep changes staged", "soft"), ("Mixed", "keep changes in the working tree", "mixed"), ("Hard", "discard all changes", "hard")];
            let mode = f.pick(format!("Reset to {}", short(&hash)), modes.map(|(l, d, v)| PickItem::new(l, d, v)).to_vec()).await?.text();
            if mode == "hard" && !f.confirm(format!("Hard reset \"{branch}\" to {}?", short(&hash)), "Reset --hard", "All uncommitted changes to tracked files are lost.").await {
                return None;
            }
            f.git_act(&repo, "reset", vec![json!(mode), json!(hash)], format!("Reset ({mode}) to {}.", short(&hash))).await.map(|_| ())
        });
    }

    pub fn git_rebase_interactive(&mut self, base: Option<String>, cx: &mut Context<Self>) {
        self.flow(cx, move |f| async move {
            let repo = f.repo().await?;
            let base = match base {
                Some(b) => b,
                None => f.pick_commit(&repo, "Rebase commits after… (pick the commit to rebase onto)", false).await?,
            };
            let steps = plan(&f.git_op("rebasePlan", vec![json!(repo.root), json!(base)]).await?);
            if steps.is_empty() {
                f.note("There are no commits after that one on this branch.");
                return None;
            }
            f.update(|w, cx| {
                let wb = cx.entity().downgrade();
                let pane = cx.new(|cx| RebasePane::new(wb, base, steps, cx));
                w.open_pane(format!("Rebase {}", repo.status.branch), pane, cx);
            })
        });
    }

    /// Run the plan of the rebase pane `id`; the pane closes when Git took it over.
    pub fn git_start_rebase(&mut self, id: u64, base: String, steps: Vec<Step>, cx: &mut Context<Self>) {
        self.flow(cx, move |f| async move {
            let (items, messages) = plan_args(&steps);
            let r = f.git_act(&f.repo().await?, "rebaseInteractive", vec![json!(base), items, messages], "Rebase finished.").await?;
            f.update(|w, cx| w.drop_pane(id, cx));
            if r["ok"] == true && f.git_refresh().await?.state.as_deref() == Some("rebase") {
                f.note("The rebase stopped so you can edit a commit. Amend it, then choose Continue in Source Control.");
            }
            Some(())
        });
    }

    // ---- stashes

    pub fn git_stash(&mut self, cx: &mut Context<Self>) {
        self.flow(cx, |f| async move {
            let repo = f.repo().await?;
            let a = f.form(Form::new("Stash Changes", "Stash").text("message", "Message (optional)", "").check("includeUntracked", "Include untracked files", false)).await?;
            f.git_act(&repo, "stashPush", vec![json!({ "message": a.trimmed("message"), "includeUntracked": a.checked("includeUntracked") })], "Changes stashed.").await.map(|_| ())
        });
    }

    pub fn git_stash_apply(&mut self, index: Option<u64>, pop: bool, cx: &mut Context<Self>) {
        self.flow(cx, move |f| async move {
            let repo = f.repo().await?;
            let index = match index {
                Some(i) => i,
                None => f.pick_stash(&repo, if pop { "Pop stash" } else { "Apply stash" }).await?,
            };
            f.git_act(&repo, "stashApply", vec![json!(index), json!({ "pop": pop })], if pop { "Stash popped." } else { "Stash applied." }).await.map(|_| ())
        });
    }

    pub fn git_stash_drop(&mut self, index: Option<u64>, cx: &mut Context<Self>) {
        self.flow(cx, move |f| async move {
            let repo = f.repo().await?;
            let index = match index {
                Some(i) => i,
                None => f.pick_stash(&repo, "Drop stash").await?,
            };
            if !f.confirm(format!("Drop stash@{{{index}}}?"), "Drop", "").await {
                return None;
            }
            f.git_act(&repo, "stashDrop", vec![json!(index)], "Stash dropped.").await.map(|_| ())
        });
    }

    pub fn git_stash_show(&mut self, index: Option<u64>, cx: &mut Context<Self>) {
        self.flow(cx, move |f| async move {
            let repo = f.repo().await?;
            let index = match index {
                Some(i) => i,
                None => f.pick_stash(&repo, "Show stash").await?,
            };
            let name = format!("stash@{{{index}}}");
            f.compare_revisions(repo, format!("{name}^1"), name.clone(), "Stash".into(), name).await
        });
    }

    // ---- tags and remotes

    pub fn git_create_tag(&mut self, at: Option<String>, cx: &mut Context<Self>) {
        self.flow(cx, move |f| async move {
            let repo = f.repo().await?;
            let at = at.unwrap_or_else(|| "HEAD".into());
            let a = f.form(Form::new("Create Tag", "Create").detail(format!("At {}", short(&at))).text("name", "Tag name", "").text("message", "Message (makes an annotated tag)", "")).await?;
            let name = a.trimmed("name");
            if let Err(e) = check_name(&name) {
                f.fail(e);
                return None;
            }
            f.git_act(&repo, "tagCreate", vec![json!(name), json!(at), json!(a.trimmed("message"))], format!("Tag {name} created.")).await.map(|_| ())
        });
    }

    pub fn git_delete_tag(&mut self, cx: &mut Context<Self>) {
        self.flow(cx, |f| async move {
            let repo = f.repo().await?;
            let name = f.pick_tag(&repo, "Delete tag").await?;
            f.git_act(&repo, "tagDelete", vec![json!(name)], format!("Tag {name} deleted.")).await.map(|_| ())
        });
    }

    pub fn git_push_tag(&mut self, cx: &mut Context<Self>) {
        self.flow(cx, |f| async move {
            let repo = f.repo().await?;
            let name = f.pick_tag(&repo, "Push tag").await?;
            let remote = f.pick_remote(&repo, "Push the tag to").await?;
            f.git_act(&repo, "tagPush", vec![json!(name), json!(remote)], format!("Tag {name} pushed.")).await.map(|_| ())
        });
    }

    pub fn git_add_remote(&mut self, cx: &mut Context<Self>) {
        self.flow(cx, |f| async move {
            let repo = f.repo().await?;
            let name = if repo.status.upstream.is_some() { "" } else { "origin" };
            let a = f.form(Form::new("Add Remote", "Add").text("name", "Name", name).text("url", "URL or path", "")).await?;
            let (name, url) = (a.trimmed("name"), a.trimmed("url"));
            if name.is_empty() || url.is_empty() {
                f.note("A remote needs a name and an address.");
                return None;
            }
            f.git_act(&repo, "remoteAdd", vec![json!(name), json!(url)], format!("Remote {name} added.")).await.map(|_| ())
        });
    }

    pub fn git_remove_remote(&mut self, cx: &mut Context<Self>) {
        self.flow(cx, |f| async move {
            let repo = f.repo().await?;
            let name = f.pick_remote(&repo, "Remove remote").await?;
            f.git_act(&repo, "remoteRemove", vec![json!(name)], format!("Remote {name} removed.")).await.map(|_| ())
        });
    }

    pub fn git_rename_remote(&mut self, cx: &mut Context<Self>) {
        self.flow(cx, |f| async move {
            let repo = f.repo().await?;
            let from = f.pick_remote(&repo, "Rename remote").await?;
            let to = f.input(format!("New name for {from}"), from.clone()).await.filter(|t| *t != from)?;
            f.git_act(&repo, "remoteRename", vec![json!(from), json!(to)], format!("Remote {from} is now {to}.")).await.map(|_| ())
        });
    }

    // ---- clean, clone, init, any command

    pub fn git_clean(&mut self, cx: &mut Context<Self>) {
        self.flow(cx, |f| async move {
            let repo = f.repo().await?;
            let list = f.git_op("cleanPreview", vec![json!(repo.root)]).await?;
            let names: Vec<&str> = list.as_array().into_iter().flatten().filter_map(Value::as_str).collect();
            let n = names.len();
            if n == 0 {
                f.note("There are no untracked files to remove.");
                return None;
            }
            let more = if n > 30 { format!("\n… and {} more", n - 30) } else { String::new() };
            if !f.confirm(format!("Delete {n} untracked file(s) and folder(s)?"), "Delete", names[..n.min(30)].join("\n") + &more).await {
                return None;
            }
            let r = f.git_act(&repo, "clean", vec![list.clone()], "").await?;
            let removed = r["removed"].as_array().map_or(0, Vec::len);
            if removed == n { f.note(format!("Removed {n} untracked item(s).")) } else { f.fail(format!("Removed {removed} of {n} untracked item(s).")) }
            Some(())
        });
    }

    pub fn git_clone(&mut self, cx: &mut Context<Self>) {
        self.flow(cx, |f| async move {
            let parent = f.update(|w, _| w.state.explorer.root.as_deref().and_then(workspace::parent_of).map(String::from))?;
            let parent = parent.or_else(|| std::env::var(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).ok()).unwrap_or_default();
            let form = Form::new("Clone Repository", "Clone").text("url", "Repository URL or path to clone", "").text("parent", "Folder to clone into (the repository gets its own subfolder)", parent);
            let a = f.form(form).await?;
            let (url, parent) = (a.trimmed("url"), a.trimmed("parent"));
            if url.is_empty() || parent.is_empty() {
                f.note("Cloning needs an address and a folder.");
                return None;
            }
            let target = f.git_op("clone", vec![json!(url), json!(parent), Value::Null]).await?;
            let target = target.as_str()?;
            f.note(format!("Cloned into {target}"));
            f.update(|w, cx| w.open_folder(PathBuf::from(target), cx))
        });
    }

    pub fn git_init(&mut self, cx: &mut Context<Self>) {
        let folder = self.state.explorer.root.clone().unwrap_or_default();
        self.flow(cx, move |f| async move {
            let dir = f.input("Folder to initialize as a Git repository", folder).await?;
            let root = f.git_op("init", vec![json!(dir)]).await?;
            f.git_refresh().await;
            f.note(format!("Initialized a Git repository in {}", root.as_str().unwrap_or(&dir)));
            Some(())
        });
    }

    pub fn git_run_command(&mut self, cx: &mut Context<Self>) {
        self.flow(cx, |f| async move {
            let repo = f.repo().await?;
            let form = Form::new("Run Git Command", "Run").detail("Runs git with these arguments in the repository, without a shell").text("value", "git …", "").placeholder("log --oneline -10");
            let line = f.form(form).await?.trimmed("value");
            let line = line.strip_prefix("git ").unwrap_or(&line).trim();
            if line.is_empty() {
                return None;
            }
            let args = match tm_git::split_args(line) {
                Ok(a) => a,
                Err(e) => {
                    f.fail(e);
                    return None;
                }
            };
            if let Some(why) = tm_git::tty_only_reason(&args) {
                f.fail(format!("{why} Run it in the terminal instead."));
                return None;
            }
            let r = f.git_op("raw", vec![json!(repo.root), json!(args)]).await?;
            f.update(|w, _| {
                let out = &mut w.tools.results;
                out.start("Git");
                out.print(&format!("── git {}", args.join(" ")), RowKind::Meta);
                out.print(&text(&r, "stdout"), RowKind::Line);
                out.print(&text(&r, "stderr"), if r["ok"] == true { RowKind::Line } else { RowKind::Error });
                out.print(&format!("[exit code {}]", r["code"]), RowKind::Meta);
            });
            f.git_refresh().await.map(|_| ())
        });
    }

    pub fn git_version(&mut self, cx: &mut Context<Self>) {
        self.flow(cx, |f| async move {
            let i = f.call("git:info", vec![]).await.ok()?;
            if i["error"].is_string() {
                f.fail(format!("{} {}", text(&i, "error"), text(&i, "hint")));
                return None;
            }
            let source = match i["source"].as_str() {
                Some("setting") => "from the git.path setting",
                Some("path") => "found on PATH",
                Some("install") => "found in its install folder",
                _ => "",
            };
            f.note(format!("{} — {} ({source})", text(&i, "version"), text(&i, "path")));
            Some(())
        });
    }

    /// The branch against its remote (a click synchronizes) and the running operation (a click cancels it).
    pub(super) fn git_status_items(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let m = &self.scm.read(cx).model;
        let mut out = vec![];
        if m.root.is_some() && !m.status.detached && !m.status.branch.is_empty() {
            let text = format!("⎇ {} {}", m.status.branch, m.status.sync_label());
            out.push(div().id("status-git").cursor_pointer().child(text).on_click(cx.listener(|w, _, _, cx| w.git_sync(cx))).into_any_element());
        }
        if let (Some(text), Some(op)) = (m.progress_label(), m.progress.keys().next_back().copied()) {
            let cancel = cx.listener(move |w: &mut Self, _, _, _| drop(w.services.call("git:cancel", vec![json!(op)])));
            out.push(div().id("status-git-progress").cursor_pointer().child(format!("⟳ {text}  ✕")).on_click(cancel).into_any_element());
        }
        out
    }

    /// All Git commands in one list.
    pub fn git_more(&mut self, cx: &mut Context<Self>) {
        let commands: Vec<_> = super::actions::palette(cfg!(target_os = "macos")).into_iter().filter(|(title, ..)| title.starts_with("Git: ")).collect();
        self.flow(cx, move |f| async move {
            let items = commands.iter().enumerate().map(|(i, (title, keys, _))| PickItem::new(&title["Git: ".len()..], keys.clone(), i)).collect();
            let i = f.pick("Git command", items).await?.value.as_u64()? as usize;
            let make = commands.get(i)?.2;
            f.update(|w, cx| w.in_window(cx, move |_, window, cx| window.dispatch_action(make(), cx)))
        });
    }

    // ---- history

    pub fn git_show_graph(&mut self, cx: &mut Context<Self>) {
        self.flow(cx, |f| async move {
            let repo = f.repo().await?;
            f.update(|w, cx| {
                if let Some((id, pane)) = w.panes_of::<GraphPane>().into_iter().find(|(_, p)| p.read(cx).root == repo.root) {
                    pane.update(cx, |p, cx| p.reload(cx));
                    return w.show_pane(id, cx);
                }
                let (wb, svc, title) = (cx.entity().downgrade(), w.services.clone(), format!("History: {}", file_name(&repo.root)));
                let pane = cx.new(|cx| GraphPane::new(wb, svc, repo.root, cx));
                w.open_pane(title, pane, cx);
            })
        });
    }

    // ---- blame

    pub fn git_toggle_blame(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.state.doc().map(|d| d.id) else { return self.report("Open a file from the repository to show blame.", true, cx) };
        if self.tools.git.blames.remove(&id).is_some() {
            return cx.notify();
        }
        self.git_load_blame(id, cx);
    }

    /// Blame of the text as it is now, saved or not.
    pub(super) fn git_load_blame(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(d) = self.state.index_of(id).map(|i| &self.state.docs[i].doc) else { return };
        let Some(path) = d.path.clone() else { return self.report("Open a file from the repository to show blame.", true, cx) };
        let (contents, version) = (super::compare_view::with_eol(d.model.text(), d.eol), d.model.version());
        self.flow(cx, move |f| async move {
            let repo = f.repo().await?;
            let r = f.git_op("blame", vec![json!(repo.root), json!(path.to_string_lossy()), json!(contents)]).await?;
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
            f.update(|w, _| w.tools.git.blames.insert(id, blame(&r, version, now))).map(|_| ())
        });
    }

    /// The blame of a document, as long as it fits the text.
    pub(super) fn blame_of(&self, id: u64) -> Option<&Blame> {
        let version = self.state.index_of(id).map(|i| self.state.docs[i].doc.model.version())?;
        self.tools.git.blames.get(&id).filter(|b| b.version == version)
    }

    /// Per frame: blame follows the text a moment after the typing stops, and goes with its document.
    pub(super) fn blame_sync(&mut self, cx: &mut Context<Self>) {
        let docs = &self.state.docs;
        self.tools.git.blames.retain(|id, _| docs.iter().any(|d| d.id == *id));
        let Some((id, version)) = self.state.doc().map(|d| (d.id, d.doc.model.version())) else { return };
        if self.tools.git.blames.get(&id).is_none_or(|b| b.version == version) || self.tools.blame_wait == Some((id, version)) {
            return;
        }
        self.tools.blame_wait = Some((id, version));
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(std::time::Duration::from_millis(600)).await;
            let _ = this.update(cx, |w, cx| {
                let current = w.state.index_of(id).map(|i| w.state.docs[i].doc.model.version());
                if current == Some(version) && w.tools.git.blames.contains_key(&id) {
                    w.git_load_blame(id, cx);
                }
            });
        })
        .detach();
    }
}
