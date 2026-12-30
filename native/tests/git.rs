//! The Git commands end to end on GPUI's headless test platform, with real temporary repositories. Git calls back into
//! this package's own program for the plan of an interactive rebase, as it does in the app.
#![cfg(feature = "test-support")]
use futures::FutureExt;
use gpui::{Entity, Focusable, TestAppContext, VisualTestContext};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use textmason_native::host::NativeHost;
use textmason_native::scm::refs::Action;
use textmason_native::services::Services;
use textmason_native::ui::changes_pane::ChangesPane;
use textmason_native::ui::diff_pane::DiffPane;
use textmason_native::ui::graph_pane::GraphPane;
use textmason_native::ui::merge_pane::MergePane;
use textmason_native::ui::rebase_pane::RebasePane;
use textmason_native::ui::{actions, workbench::Workbench};

const APP: &str = env!("CARGO_BIN_EXE_textmason-native");

/// No user or system configuration, a fixed identity.
fn environment() {
    static DONE: OnceLock<()> = OnceLock::new();
    DONE.get_or_init(|| {
        let home = tm_core::testing::temp_dir("native-git-home");
        std::fs::write(home.join(".gitconfig"), "[init]\n\tdefaultBranch = main\n[user]\n\tname = Tess\n\temail = t@t\n[commit]\n\tgpgsign = false\n[core]\n\tautocrlf = false\n[protocol \"file\"]\n\tallow = always\n").unwrap();
        for (k, v) in [("HOME", home.as_os_str()), ("XDG_CONFIG_HOME", home.as_os_str()), ("GIT_CONFIG_NOSYSTEM", "1".as_ref())] {
            std::env::set_var(k, v);
        }
        std::env::set_var("GIT_CONFIG_GLOBAL", home.join(".gitconfig"));
    });
}

fn git(dir: &Path, args: &[&str]) -> String {
    let o = Command::new("git").args(args).current_dir(dir).output().unwrap();
    assert!(o.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

struct Fixture<'a> {
    wb: Entity<Workbench>,
    cx: &'a mut VisualTestContext,
    dir: PathBuf,
    repo: PathBuf,
    services: Services,
}

/// A repository on `main` with a.txt in one commit, opened in the workbench. `None` when Git is not installed.
fn start<'a>(cx: &'a mut TestAppContext, name: &str) -> Option<Fixture<'a>> {
    if Command::new("git").arg("--version").output().is_err() {
        eprintln!("git is not installed; skipping");
        return None;
    }
    environment();
    cx.executor().allow_parking();
    let dir = std::fs::canonicalize(tm_core::testing::temp_dir(name)).unwrap();
    let dir = PathBuf::from(dir.to_string_lossy().trim_start_matches(r"\\?\"));
    let user = dir.join("ud").join("User");
    std::fs::create_dir_all(&user).unwrap();
    std::fs::write(user.join("settings.json"), r#"{"lsp.enabled": false}"#).unwrap();
    let repo = dir.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    let (host, events) = NativeHost::with_user_data(dir.join("ud"));
    let service = Arc::new(tm_git::Git::new(vec![APP.to_string()]));
    let services = Services::new(host).unwrap().with_interceptor(Arc::new(move |host, channel, args| {
        let service = service.clone();
        async move { tm_git::handle_with(&service, &host, &channel, &args).await }.boxed()
    }));
    assert!(tm_trust::for_host(services.host()).request(&repo, "test", |_, _| true));
    cx.update(|cx| {
        let keys = actions::key_bindings(false, cx);
        cx.bind_keys(keys);
    });
    let svc = services.clone();
    let (wb, cx) = cx.add_window_view(|_, cx| Workbench::new(svc, events, cx));
    cx.update(|window, cx| window.focus(&wb.focus_handle(cx), cx));
    let mut f = Fixture { wb, cx, dir, repo, services };
    f.commit("a.txt", "one\ntwo\nthree\n", "first");
    let root = f.repo.clone();
    f.wb.update(f.cx, |w, cx| w.open_folder(root, cx));
    f.until("repository", |f| f.branch() == "main");
    Some(f)
}

impl Fixture<'_> {
    #[track_caller]
    fn until(&mut self, what: &str, mut ok: impl FnMut(&mut Self) -> bool) {
        for _ in 0..1500 {
            self.cx.run_until_parked();
            if ok(self) {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
            self.cx.executor().advance_clock(Duration::from_millis(50));
        }
        let (status, error, form) = self.wb.read_with(self.cx, |w, cx| (w.state.status.clone(), w.scm.read(cx).model.error.clone(), w.features.dialog.read(cx).form().map(|f| f.title.clone())));
        panic!("{what}: not reached (status {status:?}, error {error:?}, dialog {form:?})");
    }

    fn write(&self, file: &str, text: &str) {
        std::fs::write(self.repo.join(file), text).unwrap();
    }

    fn commit(&self, file: &str, text: &str, message: &str) -> String {
        self.write(file, text);
        git(&self.repo, &["add", file]);
        git(&self.repo, &["commit", "-q", "-m", message]);
        git(&self.repo, &["rev-parse", "HEAD"])
    }

    fn log(&self) -> Vec<String> {
        git(&self.repo, &["log", "--format=%s"]).lines().map(String::from).collect()
    }

    fn branch(&mut self) -> String {
        self.wb.read_with(self.cx, |w, cx| w.scm.read(cx).model.status.branch.clone())
    }

    /// Run a command by its palette title.
    #[track_caller]
    fn run(&mut self, title: &str) {
        let make = actions::palette(false).into_iter().find(|c| c.0 == title).unwrap_or_else(|| panic!("no command {title}")).2;
        self.cx.update(|window, cx| window.dispatch_action(make(), cx));
        self.cx.run_until_parked();
    }

    #[track_caller]
    fn choose(&mut self, label: &str) {
        self.until(label, |f| f.wb.read_with(f.cx, |w, cx| w.tools.pick.read(cx).labels().iter().any(|l| l.contains(label))));
        let pick = self.wb.read_with(self.cx, |w, _| w.tools.pick.clone());
        pick.update(self.cx, |p, cx| {
            p.set_text(label, cx);
            p.finish(true, cx);
        });
        self.cx.run_until_parked();
    }

    #[track_caller]
    fn answer(&mut self, title: &str, fields: &[(&str, &str)], yes: bool) {
        self.until(title, |f| f.wb.read_with(f.cx, |w, cx| w.features.dialog.read(cx).form().is_some_and(|x| x.title.contains(title))));
        let dialog = self.wb.read_with(self.cx, |w, _| w.features.dialog.clone());
        dialog.update(self.cx, |d, cx| {
            fields.iter().for_each(|(id, v)| d.set(id, v, cx));
            d.finish(yes, cx);
        });
        self.cx.run_until_parked();
    }

    #[track_caller]
    fn said(&mut self, text: &str) {
        self.until(text, |f| f.wb.read_with(f.cx, |w, _| w.state.status.as_ref().is_some_and(|s| s.0.contains(text))));
    }

    fn front<V: gpui::Render>(&mut self) -> Option<Entity<V>> {
        self.wb.read_with(self.cx, |w, _| w.front::<V>())
    }

    #[track_caller]
    fn pane<V: gpui::Render>(&mut self, what: &str) -> Entity<V> {
        self.until(what, |f| f.front::<V>().is_some());
        self.front::<V>().unwrap()
    }

    fn open(&mut self, file: &str) {
        let path = self.repo.join(file);
        self.wb.update(self.cx, |w, cx| w.open_path(path.clone(), cx));
        self.until("open", |f| f.wb.read_with(f.cx, |w, _| w.state.doc().is_some_and(|d| d.doc.path.as_ref() == Some(&path))));
    }
}

#[gpui::test]
fn branches_merges_and_resets(cx: &mut TestAppContext) {
    let Some(mut f) = start(cx, "native-git-branches") else { return };
    f.run("Git: Create Branch From…");
    f.choose("main");
    f.answer("New branch name (from main)", &[("value", "bad name")], true);
    f.said("not a valid name");
    f.run("Git: Create Branch…");
    f.answer("New branch name", &[("value", "topic")], true);
    f.said("Switched to new branch topic.");
    f.commit("b.txt", "b\n", "on topic");
    f.run("Git: Switch Branch / Checkout…");
    f.choose("main");
    f.until("main", |f| f.branch() == "main");
    f.run("Git: Merge Branch into Current…");
    f.choose("topic");
    f.said("Merged topic into main.");
    assert_eq!(f.log(), ["on topic", "first"]);

    f.run("Git: Rename Branch…");
    f.choose("topic");
    f.answer("New name for topic", &[("value", "old")], true);
    f.said("Renamed topic to old.");
    git(&f.repo, &["checkout", "-q", "old"]);
    f.commit("c.txt", "c\n", "only on old");
    git(&f.repo, &["checkout", "-q", "main"]);
    // without this, a cherry-pick within the same second makes the very same commit, and "old" counts as merged
    f.commit("d.txt", "d\n", "on main");
    f.run("Git: Delete Branch…");
    f.choose("main");
    f.said("You cannot delete the branch you are on");
    f.run("Git: Delete Branch…");
    f.choose("old");
    f.answer("\"old\" is not fully merged. Delete it anyway?", &[], false);
    assert!(git(&f.repo, &["branch"]).contains("old"));
    f.run("Git: Cherry-Pick…");
    f.choose("only on old");
    f.said("Cherry-picked.");
    f.run("Git: Delete Branch…");
    f.choose("old");
    f.answer("not fully merged", &[], true);
    f.said("Branch old deleted.");
    assert!(!git(&f.repo, &["branch"]).contains("old"));

    f.run("Git: Revert Commit…");
    f.choose("only on old");
    f.said("Reverted.");
    assert!(!f.repo.join("c.txt").exists());
    f.write("a.txt", "changed\n");
    f.run("Git: Reset Current Branch…");
    f.choose("first");
    f.choose("Hard");
    f.answer("Hard reset \"main\"", &[], false);
    assert_eq!(f.log().len(), 5);
    f.run("Git: Reset Current Branch…");
    f.choose("first");
    f.choose("Hard");
    f.answer("Hard reset \"main\"", &[], true);
    f.said("Reset (hard) to");
    assert_eq!((f.log(), std::fs::read_to_string(f.repo.join("a.txt")).unwrap().as_str()), (vec!["first".to_string()], "one\ntwo\nthree\n"));
}

#[gpui::test]
fn a_conflict_from_merge_to_commit(cx: &mut TestAppContext) {
    let Some(mut f) = start(cx, "native-git-conflict") else { return };
    git(&f.repo, &["checkout", "-q", "-b", "topic"]);
    f.commit("a.txt", "one\nTOPIC\nthree\n", "topic change");
    git(&f.repo, &["checkout", "-q", "main"]);
    f.commit("a.txt", "one\nMAIN\nthree\n", "main change");
    for _ in 0..2 {
        f.run("Git: Merge Branch into Current…");
        f.choose("topic");
        f.said("Conflicts: resolve each file");
        f.until("in progress", |f| f.wb.read_with(f.cx, |w, cx| w.scm.read(cx).model.status.state.as_deref() == Some("merge")));
        if f.repo.join("aborted").exists() {
            break;
        }
        f.run("Git: Skip");
        f.said("A merge has nothing to skip");
        f.run("Git: Abort");
        f.said("merge aborted.");
        std::fs::write(f.repo.join("aborted"), "").unwrap();
    }
    std::fs::remove_file(f.repo.join("aborted")).unwrap();
    f.open("a.txt");
    f.run("Git: Resolve Conflict in Merge View");
    let m = f.pane::<MergePane>("merge view");
    m.read_with(f.cx, |m, _| assert_eq!((m.session.labels.0.as_str(), m.session.conflicts().len()), ("ours (main)", 1)));
    f.run("Merge: Accept Right");
    f.run("Merge: Save Result");
    f.answer("Mark a.txt as resolved (git add)?", &[], true);
    f.said("Staged a.txt");
    assert_eq!(std::fs::read_to_string(f.repo.join("a.txt")).unwrap(), "one\nTOPIC\nthree\n");
    f.run("Git: Continue");
    f.until("merged", |f| f.wb.read_with(f.cx, |w, cx| w.scm.read(cx).model.status.state.is_none()));
    assert_eq!(git(&f.repo, &["log", "-1", "--format=%P"]).split(' ').count(), 2);
}

#[gpui::test]
fn an_interactive_rebase(cx: &mut TestAppContext) {
    let Some(mut f) = start(cx, "native-git-rebase") else { return };
    for n in ["b", "c", "d", "e"] {
        f.commit(&format!("{n}.txt"), n, &format!("add {n}"));
    }
    f.run("Git: Interactive Rebase…");
    f.choose("first");
    let p = f.pane::<RebasePane>("plan");
    f.cx.run_until_parked();
    p.read_with(f.cx, |p, _| assert_eq!(p.steps.iter().map(|s| s.subject.as_str()).collect::<Vec<_>>(), ["add b", "add c", "add d", "add e"]));
    // the keyboard: reword b, squash into it nothing, drop c, move e before d
    f.cx.simulate_keystrokes("r");
    f.answer("New message for", &[("value", "add b, reworded")], true);
    f.cx.run_until_parked();
    f.cx.simulate_keystrokes("down d end alt-up");
    p.read_with(f.cx, |p, _| assert_eq!(p.steps.iter().map(|s| (s.action, s.subject.as_str())).collect::<Vec<_>>(), [(Action::Reword, "add b"), (Action::Drop, "add c"), (Action::Pick, "add e"), (Action::Pick, "add d")]));
    p.update(f.cx, |p, cx| p.start(cx));
    f.said("Rebase finished.");
    assert_eq!(f.log(), ["add d", "add e", "add b, reworded", "first"]);
    f.until("closed", |f| f.wb.read_with(f.cx, |w, _| w.panes_of::<RebasePane>().is_empty()));
}

#[gpui::test]
fn stashes_tags_and_cleaning(cx: &mut TestAppContext) {
    let Some(mut f) = start(cx, "native-git-stash") else { return };
    f.run("Git: Pop Stash…");
    f.said("There are no stashes.");
    f.write("a.txt", "one\nTWO\nthree\n");
    f.write("new.txt", "n\n");
    f.run("Git: Stash…");
    f.answer("Stash Changes", &[("message", "work"), ("includeUntracked", "true")], true);
    f.said("Changes stashed.");
    assert!(!f.repo.join("new.txt").exists());
    f.until("listed", |f| f.wb.read_with(f.cx, |w, cx| w.scm.read(cx).model.stashes.len() == 1));
    f.run("Git: Show Stash…");
    f.choose("work");
    let c = f.pane::<ChangesPane>("stash contents");
    c.update(f.cx, |c, cx| {
        assert_eq!(c.entries.iter().map(|e| (e.label.as_str(), e.status.as_str())).collect::<Vec<_>>(), [("a.txt", "M")]);
        c.open(0, cx);
    });
    let d = f.pane::<DiffPane>("stashed file");
    d.read_with(f.cx, |d, _| assert_eq!(d.stats.modified, 1));
    f.run("Git: Apply Stash…");
    f.choose("work");
    f.said("Stash applied.");
    f.run("Git: Drop Stash…");
    f.choose("work");
    f.answer("Drop stash@{0}?", &[], true);
    f.said("Stash dropped.");
    assert_eq!(git(&f.repo, &["stash", "list"]), "");

    f.run("Git: Create Tag…");
    f.answer("Create Tag", &[("name", "v1"), ("message", "Version 1")], true);
    f.said("Tag v1 created.");
    assert_eq!(git(&f.repo, &["cat-file", "-t", "v1"]), "tag");
    f.run("Git: Delete Tag…");
    f.choose("v1");
    f.said("Tag v1 deleted.");

    f.run("Git: Delete Untracked Files…");
    f.answer("Delete 1 untracked file(s)", &[], false);
    assert!(f.repo.join("new.txt").exists());
    f.run("Git: Delete Untracked Files…");
    f.answer("Delete 1 untracked file(s)", &[], true);
    f.said("Removed 1 untracked item(s).");
    f.open("a.txt");
    f.run("Git: Discard Changes in Current File…");
    f.answer("Discard changes in a.txt?", &[], true);
    f.said("Restored 1 file(s)");
    assert_eq!(std::fs::read_to_string(f.repo.join("a.txt")).unwrap(), "one\ntwo\nthree\n");
}

#[gpui::test]
fn publishing_syncing_and_cloning(cx: &mut TestAppContext) {
    let Some(mut f) = start(cx, "native-git-remote") else { return };
    let bare = f.dir.join("bare.git");
    git(&f.dir, &["init", "-q", "--bare", "-b", "main", "bare.git"]);
    f.run("Git: Push Tag…");
    f.said("There are no tags.");
    f.run("Git: Add Remote…");
    f.answer("Add Remote", &[("url", &bare.to_string_lossy())], true);
    f.said("Remote origin added.");
    f.run("Git: Sync (Pull then Push)");
    f.said("Pushed.");
    f.until("tracking", |f| f.wb.read_with(f.cx, |w, cx| w.scm.read(cx).model.status.upstream.as_deref() == Some("origin/main")));

    // someone else pushes
    f.run("Git: Clone…");
    let parent = f.dir.join("others");
    std::fs::create_dir_all(&parent).unwrap();
    assert!(tm_trust::for_host(f.services.host()).request(&parent, "test", |_, _| true));
    f.answer("Clone Repository", &[("url", &bare.to_string_lossy()), ("parent", &parent.to_string_lossy())], true);
    f.said("Cloned into");
    let other = parent.join("bare");
    f.until("the clone is open", |f| f.wb.read_with(f.cx, |w, _| w.state.explorer.root_name().as_deref() == Some("bare")));
    std::fs::write(other.join("theirs.txt"), "x").unwrap();
    git(&other, &["add", "."]);
    git(&other, &["commit", "-q", "-m", "theirs"]);
    git(&other, &["push", "-q"]);

    let root = f.repo.clone();
    f.wb.update(f.cx, |w, cx| w.open_folder(root.clone(), cx));
    f.until("back", |f| f.wb.read_with(f.cx, |w, cx| w.scm.read(cx).model.root.as_deref().is_some_and(|r| r.ends_with("repo"))));
    f.commit("mine.txt", "y", "mine");
    f.run("Git: Fetch All (Prune)");
    f.said("Fetched all remotes.");
    f.until("ahead and behind", |f| f.wb.read_with(f.cx, |w, cx| (w.scm.read(cx).model.status.ahead, w.scm.read(cx).model.status.behind) == (1, 1)));
    f.run("Git: Pull (Rebase)");
    f.said("Pulled.");
    assert_eq!(f.log(), ["mine", "theirs", "first"]);
    f.run("Git: Sync (Pull then Push)");
    f.until("in step", |f| f.wb.read_with(f.cx, |w, cx| (w.scm.read(cx).model.status.ahead, w.scm.read(cx).model.status.behind) == (0, 0)));
    assert_eq!(git(&bare, &["log", "-1", "--format=%s"]), "mine");

    git(&f.repo, &["commit", "-q", "--amend", "-m", "mine, better"]);
    f.run("Git: Push (Force with Lease)…");
    f.answer("Force-push \"main\"?", &[], true);
    f.until("replaced", |f| git(&f.repo.parent().unwrap().join("bare.git"), &["log", "-1", "--format=%s"]) == "mine, better");
    f.run("Git: Rename Remote…");
    f.answer("New name for origin", &[("value", "upstream")], true);
    f.said("Remote origin is now upstream.");
    f.run("Git: Remove Remote…");
    f.said("Remote upstream removed.");
}

#[gpui::test]
fn history_comparisons_and_blame(cx: &mut TestAppContext) {
    let Some(mut f) = start(cx, "native-git-history") else { return };
    f.commit("a.txt", "one\n2\nthree\n", "second");
    git(&f.repo, &["checkout", "-q", "-b", "topic", "HEAD~1"]);
    f.commit("b.txt", "b\n", "side");
    git(&f.repo, &["checkout", "-q", "main"]);
    f.open("a.txt");

    f.run("Git: File History…");
    f.choose("first");
    let d = f.pane::<DiffPane>("old version");
    d.read_with(f.cx, |d, _| assert_eq!((d.stats.modified, d.right.name.as_str()), (1, "a.txt (working copy)")));
    f.run("Git: Compare Branches…");
    f.choose("main");
    f.choose("topic");
    let c = f.pane::<ChangesPane>("branches");
    c.read_with(f.cx, |c, _| assert_eq!((c.subtitle.as_str(), c.heading.as_str()), ("2 changed file(s)", "Branch compare")));
    f.run("Git: Compare Commits…");
    f.choose("first");
    f.choose("second");
    f.until("commits", |f| f.front::<ChangesPane>().is_some_and(|c| c.read_with(f.cx, |c, _| c.heading == "Commit compare" && c.entries.len() == 1)));

    f.run("Git: Show History (Graph)");
    let g = f.pane::<GraphPane>("graph");
    f.until("commits", |f| g.read_with(f.cx, |g, _| g.commits.len() == 3));
    g.read_with(f.cx, |g, _| assert!(g.commits.iter().any(|c| c.refs.iter().any(|r| r.contains("topic")))));
    f.cx.run_until_parked();
    f.cx.simulate_keystrokes("end enter");
    f.until("the first commit", |f| f.front::<ChangesPane>().is_some_and(|c| c.read_with(f.cx, |c, _| c.entries.iter().any(|e| e.label == "a.txt" && e.status == "A"))));
    f.run("Git: Show History (Graph)");
    f.until("the same graph again", |f| f.front::<GraphPane>().is_some_and(|x| x == g));
    let second = g.read_with(f.cx, |g, _| g.commits.iter().position(|c| c.subject == "second").unwrap());
    g.update(f.cx, |g, cx| g.menu(second, cx));
    f.choose("Create Tag Here…");
    f.answer("Create Tag", &[("name", "here")], true);
    f.said("Tag here created.");
    assert_eq!(git(&f.repo, &["log", "-1", "--format=%s", "here"]), "second");

    // blame follows unsaved text
    f.open("a.txt");
    f.run("Git: Toggle Blame Annotations");
    let notes = |f: &mut Fixture| f.wb.read_with(f.cx, |w, _| w.tools.git.blames.values().next().map(|b| b.lines.iter().map(|l| l.0.clone().unwrap_or_default()).collect::<Vec<_>>())).unwrap_or_default();
    f.until("blame", |f| notes(f).len() == 3);
    let n = notes(&mut f);
    assert!(n[0].starts_with("Tess, ") && n[0].ends_with("first") && n[1].ends_with("second") && n[2].ends_with("first"), "{n:?}");
    f.cx.simulate_keystrokes("ctrl-home");
    f.cx.simulate_input("new\n");
    f.until("follows the text", |f| notes(f).first().is_some_and(|n| n == "You · uncommitted"));
    f.run("Git: Toggle Blame Annotations");
    assert!(notes(&mut f).is_empty());
}

#[gpui::test]
fn committing_and_running_commands(cx: &mut TestAppContext) {
    let Some(mut f) = start(cx, "native-git-commit") else { return };
    f.write("a.txt", "one\nstaged\nthree\n");
    f.open("a.txt");
    f.run("Git: Stage Current File");
    f.said("Staged a.txt");
    f.write("a.txt", "one\nstaged\nTHREE\n");
    f.run("Git: Compare Staged with HEAD");
    let d = f.pane::<DiffPane>("staged");
    d.read_with(f.cx, |d, _| assert!(d.right.text.contains("staged\nthree") && d.right.name == "a.txt (staged)"));
    f.run("Git: Unstage Current File");
    f.said("Unstaged a.txt");
    let message = |f: &mut Fixture, m: &str| f.wb.update(f.cx, |w, cx| w.scm.update(cx, |s, _| s.model.message = textmason_native::editor::EditorModel::new(m)));
    message(&mut f, "all of it");
    f.wb.update(f.cx, |w, cx| w.scm.update(cx, |s, _| s.model.signoff = true));
    f.run("Git: Commit All");
    f.until("committed", |f| f.log().len() == 2);
    assert!(git(&f.repo, &["log", "-1", "--format=%B"]).contains("Signed-off-by: Tess"));
    f.until("clean", |f| f.wb.read_with(f.cx, |w, cx| w.scm.read(cx).model.status.is_clean()));
    message(&mut f, "better words");
    f.run("Git: Commit (Amend)");
    f.until("amended", |f| f.log() == ["better words", "first"]);

    f.run("Git: Run Git Command…");
    f.answer("Run Git Command", &[("value", "git log --oneline -1")], true);
    f.until("output", |f| f.wb.read_with(f.cx, |w, _| w.tools.results.text().contains("better words") && w.tools.results.text().contains("[exit code 0]")));
    f.run("Git: Run Git Command…");
    f.answer("Run Git Command", &[("value", "commit --patch")], true);
    f.said("Run it in the terminal instead.");
    f.run("Git: Show Git Version");
    f.said("found on PATH");

    let plain = f.dir.join("plain");
    std::fs::create_dir_all(&plain).unwrap();
    assert!(tm_trust::for_host(f.services.host()).request(&plain, "test", |_, _| true));
    f.run("Git: Initialize Repository…");
    f.answer("Folder to initialize", &[("value", &plain.to_string_lossy())], true);
    f.said("Initialized a Git repository in");
    assert!(plain.join(".git").is_dir());
}
