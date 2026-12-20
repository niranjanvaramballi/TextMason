use super::*;
use serde_json::json;

fn status_json() -> Value {
    json!({
        "branch": "main", "upstream": "origin/main", "ahead": 2, "behind": 1, "detached": false, "state": null,
        "files": [
            {"path": "src/a.rs", "x": "M", "y": "M", "staged": true, "unstaged": true, "conflict": false, "untracked": false, "label": "modified"},
            {"path": "new.txt", "x": "A", "y": " ", "staged": true, "unstaged": false, "conflict": false, "untracked": false, "label": "added"},
            {"path": "gone.md", "x": " ", "y": "D", "staged": false, "unstaged": true, "conflict": false, "untracked": false, "label": "deleted"},
            {"path": "both.c", "x": "U", "y": "U", "staged": false, "unstaged": false, "conflict": true, "untracked": false, "label": "conflict"},
            {"path": "tmp/", "x": "?", "y": "?", "staged": false, "unstaged": true, "conflict": false, "untracked": true, "label": "untracked"},
            {"path": "b.rs", "orig": "a.rs", "x": "R", "y": " ", "staged": true, "unstaged": false, "conflict": false, "untracked": false, "label": "renamed"},
            {"x": "M"}
        ]
    })
}

#[test]
fn status_is_grouped_like_the_web_ui() {
    let s = parse_status(&status_json());
    assert_eq!((s.branch.as_str(), s.upstream.as_deref(), s.ahead, s.behind, s.detached), ("main", Some("origin/main"), 2, 1, false));
    let names = |g| s.files(g).iter().map(|f| (f.path.as_str(), f.code)).collect::<Vec<_>>();
    assert_eq!(names(Group::Staged), [("src/a.rs", 'M'), ("new.txt", 'A'), ("b.rs", 'R')]);
    assert_eq!(names(Group::Changes), [("src/a.rs", 'M'), ("gone.md", 'D')]);
    assert_eq!(names(Group::Conflicts), [("both.c", '!')]);
    assert_eq!(names(Group::Untracked), [("tmp/", 'U')]);
    assert_eq!(s.files(Group::Staged)[2].orig.as_deref(), Some("a.rs"));
    assert_eq!(s.sync_label(), "↓1 ↑2");
    assert!(!s.is_clean());
    let f = &s.files(Group::Staged)[0];
    assert_eq!((f.name(), f.dir()), ("a.rs", "src"));
    let u = &s.files(Group::Untracked)[0];
    assert_eq!((u.name(), u.dir()), ("tmp", ""));
    let empty = parse_status(&json!({}));
    assert!(empty.is_clean());
    assert_eq!(empty.sync_label(), "Publish");
    assert_eq!(Group::ALL.map(Group::title), ["Merge Conflicts", "Staged Changes", "Changes", "Untracked"]);
    assert_eq!(letter(" "), 'M');
}

#[test]
fn repository_states_from_root_and_status_answers() {
    let mut m = ScmModel::default();
    assert_eq!(m.repo(), Repo::NoFolder);
    assert!(m.set_folder(Some("/w".into())));
    assert!(!m.set_folder(Some("/w".into())));
    assert_eq!(m.repo(), Repo::Loading);
    m.apply_root(&Err("Git was not found. Install it".into()));
    assert_eq!(m.repo(), Repo::NoGit("Git was not found. Install it".into()));
    m.apply_root(&Ok(Value::Null));
    assert_eq!(m.repo(), Repo::NotRepo);
    m.apply_root(&Err("fatal: odd".into()));
    assert_eq!((m.repo(), m.error.as_deref()), (Repo::NotRepo, Some("fatal: odd")));
    m.apply_root(&Ok(json!("/w")));
    assert_eq!((m.repo(), m.root.as_deref()), (Repo::Loading, Some("/w")));
    m.selected = Some((Group::Changes, "gone.md".into()));
    m.apply_status(&Ok(status_json()));
    assert_eq!(m.repo(), Repo::Ready);
    assert!(m.selected.is_some(), "a file still listed stays selected");
    m.apply_root(&Ok(json!("/w")));
    assert_eq!(m.repo(), Repo::Ready, "a refresh keeps the list while it reloads");
    m.selected = Some((Group::Changes, "missing".into()));
    m.apply_status(&Ok(status_json()));
    assert_eq!(m.selected, None);
    m.apply_status(&Err("index.lock exists".into()));
    assert_eq!(m.error.as_deref(), Some("index.lock exists"));
    m.apply_status(&Err("Git was not found.".into()));
    assert!(matches!(m.repo(), Repo::NoGit(_)));
    assert_eq!(m.abs("src/a.rs").as_deref(), Some("/w/src/a.rs"));
    m.apply_root(&Ok(json!("C:\\r\\")));
    assert_eq!(m.abs("src/a.rs").as_deref(), Some("C:\\r/src/a.rs"));
    assert!(m.set_folder(None));
    assert_eq!((m.repo(), m.root.clone()), (Repo::NoFolder, None));
}

#[test]
fn progress_events_track_running_operations() {
    let mut m = ScmModel::default();
    assert_eq!(m.progress_label(), None);
    m.apply_progress(&json!({"op": 3, "state": "start", "title": "Pushing"}));
    assert_eq!(m.progress_label().as_deref(), Some("Pushing…"));
    m.apply_progress(&json!({"op": 3, "state": "progress", "text": "Writing objects: 50%"}));
    assert_eq!(m.progress_label().as_deref(), Some("Pushing… Writing objects: 50%"));
    m.apply_progress(&json!({"op": 9, "state": "progress", "text": "ignored"}));
    m.apply_progress(&json!({"op": 4, "state": "start"}));
    assert_eq!(m.progress_label().as_deref(), Some("Git…"));
    m.apply_progress(&json!({"op": 4, "state": "end"}));
    m.apply_progress(&json!({"op": 3, "state": "weird"}));
    m.apply_progress(&json!({"state": "start"}));
    assert_eq!(m.progress.len(), 1);
    m.apply_progress(&json!({"op": 3, "state": "end"}));
    assert_eq!(m.progress_label(), None);
}

#[test]
fn commit_checks_and_discard_wording() {
    let mut m = ScmModel::default();
    assert_eq!(m.commit_plan(false), Err("Type a commit message first.".into()));
    m.message = EditorModel::new("  ");
    assert_eq!(m.commit_plan(false), Err("Type a commit message first.".into()));
    m.message = EditorModel::new("Fix it");
    assert_eq!(m.commit_plan(false), Err("There are no changes to commit.".into()));
    m.status = parse_status(&json!({"files": [{"path": "a", "x": " ", "y": "M", "unstaged": true}]}));
    assert_eq!(m.commit_plan(true), Ok(CommitPlan { message: "Fix it".into(), all: true, push: true }));
    m.status = parse_status(&status_json());
    assert_eq!(m.commit_plan(false).map(|p| p.all), Ok(false));
    assert_eq!(m.paths(Group::Changes), ["src/a.rs", "gone.md"]);
    assert_eq!(ScmModel::discard_question(&["src/x/y.rs".into()]).0, "Discard changes in y.rs?");
    let (q, detail) = ScmModel::discard_question(&["a".into(), "b".into()]);
    assert_eq!(q, "Discard changes in 2 files?");
    assert!(detail.contains("cannot be undone"));
}

#[test]
fn askpass_prompts_queue_mask_and_answer() {
    let mut m = ScmModel::default();
    m.on_askpass(&json!({"id": 1, "prompt": "Password for 'https://x@host': ", "secret": true}));
    m.on_askpass(&json!({"id": 2, "prompt": "Username for 'https://host': ", "secret": false}));
    m.on_askpass(&json!({"prompt": "no id"}));
    let p = m.prompt.as_mut().unwrap();
    assert_eq!(p.title, "Password for 'https://x@host':");
    p.input.type_text("s3cret");
    assert!(p.is_secret());
    assert_eq!(p.display_text(), "••••••");
    assert_eq!(p.accept(), Some(Answer::Askpass { id: 1, answer: Some("s3cret".into()) }));
    assert_eq!(p.cancel(), Some(Answer::Askpass { id: 1, answer: None }));
    m.close_prompt();
    let p = m.prompt.as_mut().unwrap();
    assert_eq!(p.kind, PromptKind::Askpass { id: 2, secret: false });
    p.input.type_text("me");
    assert_eq!(p.display_text(), "me");
    m.close_prompt();
    assert!(m.prompt.is_none(), "an event without an id opens nothing");
    assert!(Prompt::askpass(&json!({"id": 5})).is_some_and(|p| p.is_secret() && p.title == "Git needs a password"));
}

#[test]
fn branch_prompts_filter_and_accept() {
    let branches = json!([
        {"name": "main", "current": true, "remote": false},
        {"name": "origin/feature", "current": false, "remote": true},
        {"name": "feature-x", "current": false, "remote": false},
        {"name": "dev", "current": false, "remote": false},
        {"current": false}
    ]);
    let mut p = Prompt::switch_branch(&branches);
    assert_eq!(p.items, ["feature-x", "dev", "origin/feature"]);
    assert_eq!(p.accept(), Some(Answer::Checkout("feature-x".into())));
    p.move_selection(false);
    assert_eq!(p.accept(), Some(Answer::Checkout("origin/feature".into())));
    p.move_selection(true);
    assert_eq!(p.selected, 0);
    p.input.type_text("dev");
    p.refilter();
    assert_eq!(p.accept(), Some(Answer::Checkout("dev".into())));
    p.input = EditorModel::new("zzzz");
    p.refilter();
    assert_eq!(p.accept(), None);
    assert_eq!(p.cancel(), None);
    let mut c = Prompt::create_branch();
    assert_eq!(c.accept(), None);
    c.input.type_text(" topic ");
    assert_eq!(c.accept(), Some(Answer::Create("topic".into())));
    assert!(!c.is_secret());
    assert!(Prompt::switch_branch(&json!(null)).items.is_empty());
}

#[test]
fn text_editing_in_the_commit_box_and_fields() {
    let mut m = EditorModel::default();
    for c in ["a", "b"] {
        m.type_text(c);
    }
    edit_text(&mut m, EditCmd::Enter, true);
    m.type_text("c");
    edit_text(&mut m, EditCmd::Tab, true);
    assert_eq!(m.text(), "ab\nc    ");
    edit_text(&mut m, EditCmd::Move(Motion::Up, false), true);
    edit_text(&mut m, EditCmd::Move(Motion::PageDown(0), false), true);
    edit_text(&mut m, EditCmd::Move(Motion::PageUp(0), false), true);
    edit_text(&mut m, EditCmd::Move(Motion::DocEnd, false), true);
    edit_text(&mut m, EditCmd::Backspace, true);
    assert_eq!(m.text(), "ab\nc   ");
    let mut f = EditorModel::new("one");
    edit_text(&mut f, EditCmd::Enter, false);
    edit_text(&mut f, EditCmd::Tab, false);
    assert_eq!(f.text(), "one");
    edit_text(&mut f, EditCmd::SelectAll, false);
    edit_text(&mut f, EditCmd::Delete, false);
    assert_eq!(f.text(), "");
}
