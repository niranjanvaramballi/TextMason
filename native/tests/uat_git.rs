//! Acceptance steps for Git, with real temporary repositories (FR-GIT, the Git operations and finding Git). The ids are
//! those of docs/native/UAT-MAP.md.
#![cfg(feature = "test-support")]
#[path = "support/uat.rs"]
mod uat;
use gpui::TestAppContext;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::process::Command;
use textmason_native::scm::model::{Group, Repo};
use textmason_native::ui::changes_pane::ChangesPane;
use textmason_native::ui::graph_pane::GraphPane;
use textmason_native::ui::merge_pane::MergePane;
use uat::*;

fn commit(repo: &Path, file: &str, text: &str, message: &str) {
    write(&repo.join(file), text);
    git(repo, &["add", file]);
    git(repo, &["commit", "-qm", message]);
}

fn repository(dir: &Path, file: &str, text: &str) -> PathBuf {
    let repo = dir.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    commit(&repo, file, text, "init");
    repo
}

fn files(a: &mut App, g: Group) -> Vec<String> {
    a.read(|w, cx| w.scm.read(cx).model.paths(g))
}

fn branch(a: &mut App) -> String {
    a.read(|w, cx| w.scm.read(cx).model.status.branch.clone())
}

fn sync(a: &mut App) -> String {
    a.read(|w, cx| w.scm.read(cx).model.status.sync_label())
}

fn log(repo: &Path) -> Vec<String> {
    git(repo, &["log", "--format=%s"]).lines().map(String::from).collect()
}

/// FR-GIT-001 to FR-GIT-008
#[gpui::test]
fn fr_git_001_to_008_a_conflict_from_status_to_staged(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-fr-git");
    if !git_installed() {
        return;
    }
    let repo = repository(&a.dir, "A.java", "class A {\n  int a = 1;\n}\n");
    git(&repo, &["checkout", "-qb", "feat"]);
    commit(&repo, "A.java", "class A {\n  int a = 2;\n}\n", "feat");
    git(&repo, &["checkout", "-q", "main"]);
    commit(&repo, "A.java", "class A {\n  int a = 3;\n}\n", "main");
    // stops at the conflict
    assert!(!Command::new("git").args(["merge", "feat"]).current_dir(&repo).output().unwrap().status.success());
    write(&repo.join("new.txt"), "n\n");

    a.open_folder(&repo);
    a.keys("ctrl-shift-g");
    a.until("status", |a| branch(a) == "main" && files(a, Group::Conflicts) == ["A.java"] && files(a, Group::Untracked) == ["new.txt"]);
    a.palette("Git: Compare Branches…");
    a.choose("main");
    a.choose("feat");
    let c = a.pane::<ChangesPane>("branch comparison");
    assert_eq!(c.read_with(a.cx, |c, _| c.entries.len()), 1);
    a.keys("ctrl-w");

    a.open_text(&repo.join("A.java"));
    a.palette("Git: Resolve Conflict in Merge View");
    let m = a.pane::<MergePane>("merge");
    assert_eq!(m.read_with(a.cx, |m, _| m.session.unresolved()), 1);
    a.click("merge-right");
    a.click("merge-save");
    a.dialog("Mark A.java as resolved (git add)?", &[], true);
    a.said("Staged A.java");
    assert!(read(&repo.join("A.java")).contains("a = 2"));
    a.keys("ctrl-shift-g");
    a.click("scm-stage-untracked");
    a.until("both staged", |a| files(a, Group::Staged) == ["A.java", "new.txt"] && files(a, Group::Conflicts).is_empty());
}

/// UAT-G1
#[gpui::test]
fn git_ops_commit_from_the_box_with_ctrl_enter(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-git-commit");
    if !git_installed() {
        return;
    }
    let repo = repository(&a.dir, "A.txt", "line one\nline two\n");
    write(&repo.join("A.txt"), "line one\nline two changed\n");
    a.open_folder(&repo);
    a.keys("ctrl-shift-g");
    a.until("change listed", |a| files(a, Group::Changes) == ["A.txt"]);
    a.click("scm-stage-all");
    a.until("staged", |a| files(a, Group::Staged) == ["A.txt"] && files(a, Group::Changes).is_empty());
    a.click("scm-message");
    a.cx.simulate_input("Change line two");
    a.keys("ctrl-enter");
    a.wait("committed", |w, cx| w.scm.read(cx).model.status.is_clean() && w.scm.read(cx).model.message.text().is_empty());
    assert_eq!(log(&repo), ["Change line two", "init"]);
}

/// UAT-G2, UAT-G3
#[gpui::test]
fn git_ops_branches_and_a_merge_with_a_conflict(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-git-merge");
    if !git_installed() {
        return;
    }
    let repo = repository(&a.dir, "A.txt", "line one\nline two\n");
    a.open_folder(&repo);
    a.keys("ctrl-shift-g");
    a.until("status", |a| branch(a) == "main");
    a.palette("Git: Create Branch…");
    a.dialog("New branch name", &[("value", "feature/one")], true);
    a.until("on the new branch", |a| branch(a) == "feature/one");
    for name in ["main", "feature/one"] {
        a.palette("Git: Switch Branch / Checkout…");
        a.choose(name);
        a.until(name, |a| branch(a) == name);
    }

    commit(&repo, "A.txt", "line one\nfeature side\n", "feature edit");
    git(&repo, &["checkout", "-q", "main"]);
    commit(&repo, "A.txt", "line one\nmain side\n", "main edit");
    a.palette("Git: Refresh Status");
    a.until("back on main", |a| branch(a) == "main");
    a.palette("Git: Merge Branch into Current…");
    a.choose("feature/one");
    a.said("Conflicts: resolve each file");
    a.wait("merge in progress", |w, cx| w.scm.read(cx).model.status.state.as_deref() == Some("merge"));
    assert_eq!(files(&mut a, Group::Conflicts), ["A.txt"]);
    a.open_text(&repo.join("A.txt"));
    a.palette("Git: Resolve Conflict in Merge View");
    let m = a.pane::<MergePane>("merge");
    assert_eq!(m.read_with(a.cx, |m, _| m.session.unresolved()), 1);
    a.palette("Merge: Accept Right");
    a.palette("Merge: Save Result");
    a.dialog("Mark A.txt as resolved", &[], true);
    a.said("Staged A.txt");
    a.click("scm-continue");
    a.wait("merged", |w, cx| w.scm.read(cx).model.status.state.is_none() && w.scm.read(cx).model.status.is_clean());
    assert!(read(&repo.join("A.txt")).contains("feature side"));
    assert!(log(&repo)[0].contains("Merge branch 'feature/one'"), "{:?}", log(&repo));
}

/// UAT-G4, UAT-G5
#[gpui::test]
fn git_ops_push_ahead_and_behind_and_a_stash(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-git-push");
    if !git_installed() {
        return;
    }
    let repo = repository(&a.dir, "A.txt", "one\n");
    let bare = a.dir.join("remote.git");
    git(&a.dir, &["init", "-q", "--bare", "-b", "main", "remote.git"]);
    a.open_folder(&repo);
    a.keys("ctrl-shift-g");
    a.until("status", |a| branch(a) == "main");
    a.palette("Git: Add Remote…");
    a.dialog("Add Remote", &[("name", "origin"), ("url", &bare.to_string_lossy())], true);
    a.said("Remote origin added.");
    a.palette("Git: Push");
    a.until("tracking", |a| sync(a) == "↓0 ↑0");
    assert_eq!(a.read(|w, cx| w.scm.read(cx).model.status.upstream.clone()).as_deref(), Some("origin/main"));

    write(&repo.join("B.txt"), "b\n");
    a.palette("Git: Refresh Status");
    a.until("new file", |a| files(a, Group::Untracked) == ["B.txt"]);
    a.click("scm-message");
    a.cx.simulate_input("add B");
    a.palette("Git: Commit All");
    a.until("one ahead", |a| sync(a) == "↓0 ↑1");
    a.palette("Git: Push");
    a.until("in step", |a| sync(a) == "↓0 ↑0");
    assert_eq!(log(&bare), ["add B", "init"]);

    write(&repo.join("B.txt"), "work in progress\n");
    a.palette("Git: Refresh Status");
    a.until("change", |a| files(a, Group::Changes) == ["B.txt"]);
    a.palette("Git: Stash…");
    a.dialog("Stash Changes", &[("message", "wip B")], true);
    a.wait("stashed", |w, cx| {
        let m = &w.scm.read(cx).model;
        m.stashes.len() == 1 && m.stashes[0].message.contains("wip B") && m.status.is_clean()
    });
    a.palette("Git: Pop Stash…");
    a.choose("wip B");
    a.wait("popped", |w, cx| w.scm.read(cx).model.stashes.is_empty() && !w.scm.read(cx).model.status.is_clean());
    assert_eq!(read(&repo.join("B.txt")), "work in progress\n");
}

/// UAT-G6, UAT-G7, UAT-G8
#[gpui::test]
fn git_ops_blame_history_and_commands(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-git-history");
    if !git_installed() {
        return;
    }
    let repo = repository(&a.dir, "A.txt", "line one\nline two\n");
    commit(&repo, "A.txt", "line one\nmain side\n", "main edit");
    commit(&repo, "B.txt", "b\n", "add B");
    a.open_folder(&repo);
    a.keys("ctrl-shift-g");
    a.until("status", |a| branch(a) == "main");
    a.open_text(&repo.join("A.txt"));
    a.palette("Git: Toggle Blame Annotations");
    a.wait("blame", |w, _| w.tools.git.blames.values().any(|b| b.lines.len() >= 2));
    // (the note at the end of a line, what the pointer shows)
    let lines = a.read(|w, _| w.tools.git.blames.values().next().unwrap().lines.clone());
    let notes: Vec<_> = lines.iter().filter_map(|l| l.0.clone()).collect();
    assert!(notes.iter().all(|n| n.starts_with("Tess, ")) && notes.iter().any(|n| n.ends_with("main edit")), "{notes:?}");
    assert!(lines.iter().any(|l| l.1.contains("Tess") && l.1.contains("main edit")), "{lines:?}");
    a.palette("Git: Toggle Blame Annotations");
    assert!(a.read(|w, _| w.tools.git.blames.is_empty()));

    a.palette("Git: Show History (Graph)");
    let g = a.pane::<GraphPane>("graph");
    a.until("commits", |a| g.read_with(a.cx, |g, _| g.commits.len() == 3));
    g.read_with(a.cx, |g, _| assert!(g.commits[0].subject == "add B" && g.commits[0].refs.iter().any(|r| r.contains("main")), "{:?}", g.commits[0].refs));
    a.click("commit-0");
    let c = a.pane::<ChangesPane>("files of the commit");
    assert_eq!(c.read_with(a.cx, |c, _| c.entries.iter().map(|e| e.label.clone()).collect::<Vec<_>>()), ["B.txt"]);

    a.palette("Git: Run Git Command…");
    a.dialog("Run Git Command", &[("value", "git log --oneline -2")], true);
    a.wait("output", |w, _| {
        let t = w.tools.results.text();
        t.contains("── git log --oneline -2") && t.contains("add B") && t.contains("[exit code 0]")
    });
    a.palette("Git: Run Git Command…");
    a.dialog("Run Git Command", &[("value", "rebase -i HEAD~2")], true);
    a.said("Run it in the terminal instead.");
    assert_eq!(log(&repo).len(), 3);
}

/// UAT-G9, UAT-G10
#[gpui::test]
fn git_version_and_a_path_that_does_not_exist(cx: &mut TestAppContext) {
    let missing = temp("uat-git-missing").join("missing").join("git");
    let mut a = start_with(cx, "uat-git-version", json!({ "git.path": missing.to_string_lossy() }));
    if !git_installed() {
        return;
    }
    a.palette("Git: Show Git Version");
    a.said("git version ");
    let said = a.status();
    let info = a.services.call_blocking("git:info", vec![]).unwrap();
    assert!(said.contains(info["version"].as_str().unwrap()) && said.contains(info["path"].as_str().unwrap()), "{said}");
    assert!(!said.contains("setting") && info["source"] != "setting", "{said}");
}

/// UAT-G11. What the view shows without Git; that a computer without Git ends up here is tested in tm-git.
#[gpui::test]
fn git_missing_offers_help(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-git-none");
    a.keys("ctrl-shift-g");
    a.wb.update(a.cx, |w, cx| {
        w.scm.update(cx, |s, cx| {
            s.model.folder = Some("x".into());
            s.model.repo = Some(Repo::NoGit("Git was not found. Install Git.".into()));
            cx.notify();
        });
        cx.notify();
    });
    for button in ["scm-locate", "scm-check", "scm-download"] {
        a.spot(button);
    }
    a.click("scm-download");
    assert!(a.cx.opened_url().is_some_and(|u| u.starts_with("https://git-scm.com/")), "{:?}", a.cx.opened_url());
}
