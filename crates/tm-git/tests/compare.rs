//! Integration tests: the Git service against one real repository with a merge conflict, and error paths.
mod common;
use common::*;
use serde_json::{json, Value};
use std::fs;
use std::path::Path;
use std::time::Duration;
use tm_core::testing::link_dir;
use tm_git::Transport;

async fn names_status(t: &T, repo: &Path, a: &str, b: &str) -> Vec<String> {
    let v = t.ok("diffNames", vec![p(repo), json!(a), json!(b)]).await;
    v.as_array().unwrap().iter().map(|n| format!("{}:{}", n["status"].as_str().unwrap(), n["path"].as_str().unwrap())).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn git_service_against_a_real_repository_with_a_merge_conflict() {
    let t = T::new();
    let repo = new_repo("cmp-repo");
    t.allow(&repo);
    let r = p(&repo);
    assert_eq!(t.ok("log", vec![r.clone()]).await, json!([])); // no commits yet
    w(&repo, "App.java", "class App {\n  int a = 1;\n}\n");
    w(&repo, "dir/b.txt", "b\n");
    sh(&repo, &["add", "."]);
    sh(&repo, &["commit", "-qm", "init"]);
    sh(&repo, &["checkout", "-qb", "feature"]);
    w(&repo, "App.java", "class App {\n  int a = 10;\n}\n");
    w(&repo, "dir/c.txt", "c\n");
    sh(&repo, &["add", "."]);
    sh(&repo, &["commit", "-qm", "feature work"]);
    sh(&repo, &["checkout", "-q", "main"]);
    w(&repo, "App.java", "class App {\n  int a = 100;\n}\n");
    sh(&repo, &["commit", "-qam", "main work"]);

    assert_eq!(t.ok("root", vec![p(&repo.join("dir"))]).await, r);
    assert_eq!(t.ok("root", vec![p(tmp())]).await, Value::Null);
    assert_eq!(t.ok("root", vec![p(&repo.join("App.java"))]).await, r); // file path -> its repository
    assert_eq!(t.ok("root", vec![p(&tmp().join("missing"))]).await, Value::Null);
    link_dir(&repo, &tmp().join("cmp-link"));
    let shown = t.ok("show", vec![r.clone(), json!("HEAD"), p(&tmp().join("cmp-link").join("App.java"))]).await;
    assert!(shown.as_str().unwrap().contains("a = 100")); // a path through a link to the repository is inside
    let log = t.ok("log", vec![r.clone(), p(&repo.join("App.java")), json!(0)]).await;
    assert_eq!(log.as_array().unwrap().iter().map(|c| c["subject"].as_str().unwrap()).collect::<Vec<_>>(), ["main work", "init"]);
    assert_eq!(t.ok("log", vec![r.clone()]).await.as_array().unwrap().len(), 2);
    let br = t.ok("branches", vec![r.clone()]).await;
    let mut bn: Vec<String> = br.as_array().unwrap().iter().map(|b| format!("{}{}", b["name"].as_str().unwrap(), if b["current"] == true { "*" } else { "" })).collect();
    bn.sort();
    assert_eq!(bn, ["feature", "main*"]);
    assert_eq!(names_status(&t, &repo, "main", "feature").await, ["M:App.java", "A:dir/c.txt"]);
    assert_eq!(t.ok("show", vec![r.clone(), json!("HEAD"), p(&repo.join("App.java"))]).await, json!("class App {\n  int a = 100;\n}\n"));
    assert_eq!(t.ok("show", vec![r.clone(), json!("HEAD"), p(&repo.join("missing.txt"))]).await, Value::Null);
    assert!(t.err("show", vec![r.clone(), json!("--output=/tmp/x"), p(&repo.join("App.java"))]).await.contains("Invalid revision"));
    assert!(t.err("show", vec![r.clone(), json!("HEAD"), p(&tmp().join("outside.txt"))]).await.contains("outside the repository"));
    t.err("diffNames", vec![r.clone(), json!("main"), json!("no-such-branch")]).await;

    // pathspecs are literal: a glob-looking name is a file name, not a pattern
    w(&repo, "..odd.txt", "o\n");
    w(&repo, "x1.txt", "1\n");
    let _ = t.op("stage", vec![r.clone(), json!([":(glob)*.txt"])]).await;
    let st = t.ok("status", vec![r.clone()]).await;
    assert!(st["files"].as_array().unwrap().iter().all(|f| f["staged"] == false));
    t.ok("stage", vec![r.clone(), json!(["..odd.txt"])]).await;
    let st = t.ok("status", vec![r.clone()]).await;
    assert_eq!(st["files"].as_array().unwrap().iter().find(|f| f["path"] == "..odd.txt").unwrap()["staged"], true);
    t.ok("unstage", vec![r.clone(), json!(["..odd.txt"])]).await;
    fs::remove_file(repo.join("..odd.txt")).unwrap();
    fs::remove_file(repo.join("x1.txt")).unwrap();
    // binary and missing blobs
    fs::write(repo.join("bin.dat"), [1u8, 0, 2]).unwrap();
    sh(&repo, &["add", "bin.dat"]);
    sh(&repo, &["commit", "-qm", "bin"]);
    assert!(t.err("show", vec![r.clone(), json!("HEAD"), p(&repo.join("bin.dat"))]).await.contains("Binary file"));
    sh(&repo, &["rm", "-q", "bin.dat"]);
    sh(&repo, &["commit", "-qm", "rm bin"]);
    // staging
    w(&repo, "new.txt", "n\n");
    w(&repo, "dir/b.txt", "b2\n");
    let st = t.ok("status", vec![r.clone()]).await;
    assert_eq!(st["branch"], "main");
    let mut fl: Vec<String> = st["files"].as_array().unwrap().iter().map(|f| format!("{}{}", f["path"].as_str().unwrap(), if f["untracked"] == true { "?" } else if f["staged"] == true { "+" } else { "" })).collect();
    fl.sort();
    assert_eq!(fl, ["dir/b.txt", "new.txt?"]);
    t.ok("stage", vec![r.clone(), json!([s(&repo.join("new.txt")), "dir/b.txt"])]).await;
    let st = t.ok("status", vec![r.clone()]).await;
    assert!(st["files"].as_array().unwrap().iter().all(|f| f["staged"] == true));
    assert_eq!(t.ok("show", vec![r.clone(), Value::Null, json!("dir/b.txt"), json!(0)]).await, json!("b2\n"));
    t.ok("unstage", vec![r.clone(), json!(["new.txt", "dir/b.txt"])]).await;
    let st = t.ok("status", vec![r.clone()]).await;
    assert!(st["files"].as_array().unwrap().iter().all(|f| f["staged"] == false));
    assert_eq!(t.ok("stage", vec![r.clone(), json!([])]).await, json!(true));
    assert_eq!(t.ok("unstage", vec![r.clone(), json!([])]).await, json!(true));
    sh(&repo, &["checkout", "-q", "--", "dir/b.txt"]);
    fs::remove_file(repo.join("new.txt")).unwrap();

    // merge conflict -> index stages
    assert!(!sh_try(&repo, &["merge", "feature"]));
    let st = t.ok("status", vec![r.clone()]).await;
    assert_eq!(st["files"].as_array().unwrap().iter().find(|f| f["path"] == "App.java").unwrap()["conflict"], true);
    let stage = |n: u32| t.ok("show", vec![r.clone(), Value::Null, json!("App.java"), json!(n)]);
    assert!(stage(1).await.as_str().unwrap().contains("a = 1;"));
    assert!(stage(2).await.as_str().unwrap().contains("a = 100;"));
    assert!(stage(3).await.as_str().unwrap().contains("a = 10;"));
    assert!(t.err("show", vec![r.clone(), Value::Null, json!("App.java"), json!(9)]).await.contains("Invalid merge stage"));
    assert_eq!(stage(0).await, Value::Null); // conflicted file has no stage 0
}

#[tokio::test(flavor = "multi_thread")]
async fn unstage_falls_back_to_rm_cached_in_a_repository_without_commits() {
    let t = T::new();
    let repo = tmp().join("fresh");
    fs::create_dir(&repo).unwrap();
    sh(&repo, &["init", "-q", "-b", "fresh"]);
    t.allow(&repo);
    w(&repo, "x.txt", "x");
    let r = p(&repo);
    t.ok("stage", vec![r.clone(), json!(["x.txt"])]).await;
    assert_eq!(t.ok("status", vec![r.clone()]).await["files"][0]["staged"], true);
    t.ok("unstage", vec![r.clone(), json!(["x.txt"])]).await;
    assert_eq!(t.ok("status", vec![r.clone()]).await["files"][0]["untracked"], true);
    assert_eq!(t.ok("status", vec![r]).await["branch"], "fresh");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_repository_config_cannot_run_programs_core_fsmonitor_hooks() {
    let t = T::new();
    let evil = tmp().join("evil");
    fs::create_dir(&evil).unwrap();
    sh(&evil, &["init", "-q"]);
    let marker = tmp().join("PWNED");
    sh(&evil, &["config", "core.fsmonitor", &format!("touch \"{}\"; true", slashed(&marker))]);
    w(&evil, "f", "x");
    t.ok("status", vec![p(&evil)]).await;
    assert!(t.err("stage", vec![p(&evil), json!(["f"])]).await.contains("untrusted"));
    assert!(!marker.exists());
}

/// A program that plays Git (src/bin/fake-git.rs), so error paths can be driven without a real repository.
fn fake_git(name: &str, rules: Value) -> T {
    let f = tmp().join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
    fs::copy(env!("CARGO_BIN_EXE_fake-git"), &f).unwrap();
    fs::write(tmp().join(name).with_extension("json"), rules.to_string()).unwrap();
    T::with(git_with(Transport::Auto, Duration::from_secs(5), Some(Some(s(&f)))))
}

#[tokio::test(flavor = "multi_thread")]
async fn git_service_error_paths_with_a_scripted_git() {
    let dir = p(tmp());
    let boom = fake_git("fake-boom", json!([{ "err": "fatal: boom\nmore\n", "code": 128 }]));
    assert!(boom.err("status", vec![dir.clone()]).await.starts_with("fatal: boom"));
    assert_eq!(boom.err("log", vec![dir.clone()]).await, "fatal: boom");
    let silent = fake_git("fake-silent", json!([{ "code": 1 }]));
    assert_eq!(silent.err("log", vec![dir.clone()]).await, "git failed");
    // no branch at all
    let nohead = fake_git("fake-nohead", json!([{ "when": ["symbolic-ref", "rev-parse"], "err": "no head\n", "code": 1 }, { "out": " M a\0" }]));
    assert_eq!(nohead.ok("status", vec![dir.clone()]).await["branch"], "(no branch)");
    let det = fake_git("fake-detached", json!([{ "when": ["symbolic-ref"], "code": 1 }, { "when": ["--short"], "out": "abc1234\n" }, { "when": ["rev-parse"], "code": 1 }]));
    assert_eq!(det.ok("status", vec![dir.clone()]).await["branch"], "(detached abc1234)");
    let other = fake_git("fake-else", json!([{ "err": "fatal: something else\n", "code": 1 }]));
    assert!(other.err("show", vec![dir.clone(), json!("HEAD"), json!("a")]).await.contains("something else"));
    let gone = fake_git("fake-gone", json!([{ "err": "fatal: path 'a' exists on disk, but not in 'HEAD'\n", "code": 128 }]));
    assert_eq!(gone.ok("show", vec![dir.clone(), json!("HEAD"), json!("a")]).await, Value::Null);
    let text = fake_git("fake-text", json!([{ "when": ["-s "], "out": "2\n" }, { "out": "hi" }]));
    assert_eq!(text.ok("show", vec![dir.clone(), json!("HEAD"), json!("a")]).await, json!("hi"));
    let huge = fake_git("fake-huge", json!([{ "out": "999999999\n" }]));
    assert!(huge.err("show", vec![dir.clone(), json!("HEAD"), json!("a")]).await.contains("too large"));
    let nocommits = fake_git("fake-nocommits", json!([{ "err": "fatal: your current branch does not have any commits yet\n", "code": 128 }]));
    assert_eq!(nocommits.ok("log", vec![dir.clone()]).await, json!([]));
    assert_eq!(nocommits.ok("graph", vec![dir.clone()]).await, json!([]));
    assert!(boom.err("unstage", vec![dir.clone(), json!(["a"])]).await.contains("untrusted"));
    let empty = fake_git("fake-empty", json!([]));
    assert_eq!(empty.ok("log", vec![dir.clone(), Value::Null, json!("abc")]).await, json!([]));
    // an unusable working folder is reported as such, not as a missing Git
    let e = empty.err("status", vec![p(&tmp().join("no-such-folder"))]).await;
    assert!(e.contains("does not exist"), "{e}");
}
