//! Integration tests: Git operations against real repositories and a local bare remote.
mod common;
use common::*;
use serde_json::{json, Value};
use std::fs;
use std::path::Path;
use std::time::Duration;
use tm_git::Transport;

fn names(v: &Value) -> Vec<String> {
    v.as_array().unwrap().iter().map(|x| x["name"].as_str().unwrap().to_string()).collect()
}
fn subjects(repo: &Path) -> Vec<String> {
    sh(repo, &["log", "--format=%s"]).lines().map(String::from).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn trust_gating_write_operations_staging_and_blame_need_trust_reads_do_not() {
    let t = T::new();
    let repo = new_repo("trust");
    w(&repo, "a.txt", "a\n");
    sh(&repo, &["add", "."]);
    sh(&repo, &["commit", "-qm", "init"]);
    let marker = tmp().join("HOOK_RAN");
    w(&repo, ".git/hooks/pre-commit", &format!("#!/bin/sh\ntouch \"{}\"\n", marker.display()));
    #[cfg(unix)]
    std::os::unix::fs::PermissionsExt::set_mode(&mut fs::metadata(repo.join(".git/hooks/pre-commit")).unwrap().permissions(), 0o755);
    #[cfg(unix)]
    fs::set_permissions(repo.join(".git/hooks/pre-commit"), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    w(&repo, "a.txt", "b\n");
    let r = p(&repo);
    assert!(t.err("commit", vec![r.clone(), json!({ "message": "x", "all": true })]).await.contains("[untrusted]"));
    assert!(t.err("stage", vec![r.clone(), json!(["a.txt"])]).await.contains("[untrusted]"));
    assert!(t.err("blame", vec![r.clone(), json!("a.txt")]).await.contains("[untrusted]"));
    assert!(t.err("discard", vec![r.clone(), json!(["a.txt"])]).await.contains("[untrusted]"));
    assert!(t.host.asked.lock().unwrap().last().unwrap().contains("discard"));
    assert_eq!(t.ok("status", vec![r.clone()]).await["files"].as_array().unwrap().len(), 1); // reads work untrusted
    t.allow(&repo);
    t.ok("commit", vec![r.clone(), json!({ "message": "trusted commit", "all": true })]).await;
    assert!(marker.exists(), "hooks run in a trusted repository");
    // another session that never trusted the folder
    let other = T::new();
    assert!(other.err("commit", vec![r, json!({ "message": "x", "all": true })]).await.contains("[untrusted]"));
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn untrusted_repository_filters_textconv_fsmonitor_and_submodules_never_run_on_reads() {
    let t = T::new();
    let repo = new_repo("evil-filters");
    let mark = |n: &str| tmp().join(format!("EVIL_{n}"));
    w(&repo, ".gitattributes", "* filter=ev diff=ev\n");
    w(&repo, "f.txt", "a\n");
    sh(&repo, &["add", "."]);
    sh(&repo, &["commit", "-qm", "init"]);
    for (k, n) in [("filter.ev.clean", "CLEAN"), ("filter.ev.smudge", "SMUDGE"), ("filter.ev.process", "PROC"), ("diff.ev.textconv", "TEXTCONV"), ("diff.ev.command", "DIFFCMD"), ("core.fsmonitor", "FSMON")] {
        sh(&repo, &["config", k, &format!("touch \"{}\"; false", mark(n).display())]);
    }
    w(&repo, ".git/info/attributes", "* filter=ev\n");
    w(&repo, "f.txt", "b\n");
    w(&repo, "new.txt", "n\n");
    let r = p(&repo);
    let st = t.ok("status", vec![r.clone()]).await;
    let mut files: Vec<&str> = st["files"].as_array().unwrap().iter().map(|f| f["path"].as_str().unwrap()).collect();
    files.sort();
    assert_eq!(files, ["f.txt", "new.txt"]);
    t.ok("diffNames", vec![r.clone(), json!("HEAD"), json!("HEAD")]).await;
    t.ok("log", vec![r.clone(), p(&repo.join("f.txt"))]).await;
    t.ok("show", vec![r.clone(), json!("HEAD"), json!("f.txt")]).await;
    for op in ["graph", "cleanPreview", "stashList", "branches", "tags"] {
        t.ok(op, vec![r.clone()]).await;
    }
    assert!(t.err("blame", vec![r.clone(), json!("f.txt"), json!("x\n")]).await.contains("untrusted"));
    assert!(t.err("stage", vec![r.clone(), json!(["f.txt"])]).await.contains("untrusted"));
    for n in ["CLEAN", "SMUDGE", "PROC", "TEXTCONV", "DIFFCMD", "FSMON"] {
        assert!(!mark(n).exists(), "{n}");
    }
    // a config key that cannot be overridden on the command line refuses the read instead
    sh(&repo, &["config", "filter.a=b.clean", "x"]);
    let fresh = T::new();
    assert!(fresh.err("status", vec![r]).await.contains("can only be read after you trust it"));
}

#[tokio::test(flavor = "multi_thread")]
async fn commit_message_guard_staged_vs_all_amend_sign_off() {
    let t = T::new();
    let repo = new_repo("commit");
    t.allow(&repo);
    let r = p(&repo);
    w(&repo, "a.txt", "a\n");
    t.ok("stage", vec![r.clone(), json!(["a.txt"])]).await;
    assert!(t.err("commit", vec![r.clone(), json!({ "message": "  " })]).await.contains("commit message"));
    let c1 = t.ok("commit", vec![r.clone(), json!({ "message": "first\n\nbody" })]).await;
    assert_eq!(c1["ok"], true);
    assert_eq!(sh(&repo, &["log", "-1", "--format=%B"]).trim(), "first\n\nbody");
    w(&repo, "a.txt", "a2\n");
    w(&repo, "new.txt", "n\n");
    t.ok("commit", vec![r.clone(), json!({ "message": "all", "all": true, "signoff": true })]).await;
    assert!(sh(&repo, &["log", "-1", "--format=%B"]).contains("Signed-off-by: T <t@t>"));
    assert_eq!(sh(&repo, &["status", "--porcelain"]), "");
    t.ok("commit", vec![r.clone(), json!({ "message": "", "amend": true })]).await;
    assert_eq!(sh(&repo, &["log", "-1", "--format=%s"]).trim(), "all");
    t.ok("commit", vec![r.clone(), json!({ "message": "reworded", "amend": true })]).await;
    assert_eq!(sh(&repo, &["log", "--format=%s"]).trim(), "reworded\nfirst");
    let e = t.err("commit", vec![r.clone(), json!({ "message": "nothing" })]).await;
    assert!(e.contains("nothing to commit") || e.contains("nothing added"), "{e}");
    // writes to one repository are serialised: parallel commits do not collide on .git/index.lock
    w(&repo, "p1.txt", "1");
    w(&repo, "p2.txt", "2");
    let first = async {
        t.ok("stage", vec![r.clone(), json!(["p1.txt"])]).await;
        t.ok("commit", vec![r.clone(), json!({ "message": "p1" })]).await
    };
    let (a, _, _, _) = tokio::join!(first, t.ok("stage", vec![r.clone(), json!(["p2.txt"])]), t.ok("tagCreate", vec![r.clone(), json!("par1")]), t.ok("tagCreate", vec![r.clone(), json!("par2")]));
    assert_eq!(a["ok"], true);
    assert_eq!(t.ok("tags", vec![r.clone()]).await.as_array().unwrap().len(), 2);
    let ev = t.events("git:progress");
    assert!(ev.iter().any(|e| e["state"] == "start" && e["title"] == "Committing") && ev.iter().any(|e| e["state"] == "end"));
}

#[tokio::test(flavor = "multi_thread")]
async fn remote_sync_clone_publish_ahead_behind_fetch_pull_push_force_with_lease_tags() {
    let t = T::new();
    let bare = tmp().join("remote.git");
    fs::create_dir(&bare).unwrap();
    sh(&bare, &["init", "-q", "--bare", "-b", "main"]);
    let a = new_repo("a");
    t.allow(&a);
    let (ra, bs) = (p(&a), s(&bare));
    assert!(t.err("push", vec![ra.clone()]).await.contains("no remote"));
    t.ok("remoteAdd", vec![ra.clone(), json!("origin"), json!(bs)]).await;
    let rem = t.ok("remotes", vec![ra.clone()]).await;
    assert_eq!(rem, json!([{ "name": "origin", "fetchUrl": bs, "pushUrl": bs }]));
    w(&a, "f.txt", "1\n");
    t.ok("commit", vec![ra.clone(), json!({ "message": "c1", "all": true })]).await;
    let mut st = t.ok("status", vec![ra.clone()]).await;
    assert_eq!((st["upstream"].clone(), st["ahead"].clone(), st["behind"].clone()), (Value::Null, json!(0), json!(0)));
    t.ok("push", vec![ra.clone()]).await; // no upstream yet: publishes with -u
    st = t.ok("status", vec![ra.clone()]).await;
    assert_eq!((st["upstream"].clone(), st["ahead"].clone(), st["behind"].clone(), st["state"].clone()), (json!("origin/main"), json!(0), json!(0), Value::Null));

    let b = t.ok("clone", vec![json!(bs), p(tmp()), json!("b")]).await;
    assert_eq!(b, json!(s(&tmp().join("b"))));
    let b = tmp().join("b");
    t.allow(&b);
    let rb = p(&b);
    assert!(t.err("clone", vec![json!(bs), p(tmp()), json!("b")]).await.contains("not empty"));
    assert_eq!(r(&b, "f.txt"), "1\n");
    w(&b, "g.txt", "g\n");
    t.ok("commit", vec![rb.clone(), json!({ "message": "from b", "all": true })]).await;
    assert_eq!(t.ok("tracking", vec![rb.clone()]).await["ahead"], 1);
    t.ok("push", vec![rb.clone()]).await;
    assert_eq!(t.ok("tracking", vec![rb.clone()]).await["ahead"], 0);

    t.ok("fetch", vec![ra.clone(), json!({ "all": true, "prune": true })]).await;
    st = t.ok("status", vec![ra.clone()]).await;
    assert_eq!((st["ahead"].clone(), st["behind"].clone()), (json!(0), json!(1)));
    w(&a, "h.txt", "h\n");
    t.ok("commit", vec![ra.clone(), json!({ "message": "local a", "all": true })]).await;
    st = t.ok("status", vec![ra.clone()]).await;
    assert_eq!((st["ahead"].clone(), st["behind"].clone()), (json!(1), json!(1)));
    let pr = t.ok("pull", vec![ra.clone(), json!({ "rebase": true })]).await;
    assert_eq!(pr["ok"], true);
    assert_eq!(sh(&a, &["log", "--format=%s"]).trim(), "local a\nfrom b\nc1"); // rebased: linear
    t.ok("push", vec![ra.clone()]).await;
    st = t.ok("status", vec![ra.clone()]).await;
    assert_eq!((st["ahead"].clone(), st["behind"].clone()), (json!(0), json!(0)));
    t.ok("fetch", vec![rb.clone(), json!({ "remote": "origin" })]).await;
    t.ok("pull", vec![rb.clone(), json!({ "rebase": false })]).await;
    assert_eq!(r(&b, "h.txt"), "h\n");

    // diverged: plain push is rejected, force-with-lease succeeds
    t.ok("commit", vec![rb.clone(), json!({ "message": "amended on b", "amend": true })]).await;
    let e = t.err("push", vec![rb.clone()]).await.to_lowercase();
    assert!(e.contains("rejected") || e.contains("non-fast-forward") || e.contains("fetch first"), "{e}");
    t.ok("push", vec![rb.clone(), json!({ "force": true })]).await;
    assert_eq!(sh(&bare, &["log", "-1", "--format=%s", "main"]).trim(), "amended on b");

    // new branch publish
    t.ok("branchCreate", vec![rb.clone(), json!("feature/x")]).await;
    w(&b, "x.txt", "x\n");
    t.ok("commit", vec![rb.clone(), json!({ "message": "x", "all": true })]).await;
    assert_eq!(t.ok("tracking", vec![rb.clone()]).await["upstream"], Value::Null);
    t.ok("push", vec![rb.clone(), json!({ "setUpstream": true, "remote": "origin" })]).await;
    assert_eq!(t.ok("tracking", vec![rb.clone()]).await["upstream"], "origin/feature/x");

    // tags: lightweight, annotated, push, delete
    t.ok("tagCreate", vec![rb.clone(), json!("v1")]).await;
    t.ok("tagCreate", vec![rb.clone(), json!("v2"), json!("HEAD~1"), json!("release two")]).await;
    let mut tags: Vec<String> = t.ok("tags", vec![rb.clone()]).await.as_array().unwrap().iter().map(|x| format!("{}:{}:{}", x["name"], x["annotated"], x["subject"])).collect();
    tags.sort();
    assert_eq!(tags, ["\"v1\":false:\"\"", "\"v2\":true:\"release two\""]);
    t.ok("tagPush", vec![rb.clone(), json!("v2")]).await;
    assert!(sh(&bare, &["tag"]).contains("v2"));
    t.ok("tagDelete", vec![rb.clone(), json!("v1")]).await;
    assert_eq!(names(&t.ok("tags", vec![rb.clone()]).await), ["v2"]);

    // checkout a remote-tracking branch creates a local tracking branch
    t.ok("fetch", vec![ra.clone()]).await;
    t.ok("checkout", vec![ra.clone(), json!("origin/feature/x")]).await;
    assert_eq!(t.ok("status", vec![ra.clone()]).await["branch"], "feature/x");
    assert_eq!(t.ok("tracking", vec![ra.clone()]).await["upstream"], "origin/feature/x");
    t.ok("checkout", vec![ra.clone(), json!("main")]).await;
    t.ok("checkout", vec![ra.clone(), json!("origin/feature/x")]).await;
    assert_eq!(t.ok("status", vec![ra.clone()]).await["branch"], "feature/x");
    t.ok("checkout", vec![ra.clone(), json!("HEAD~1")]).await;
    assert_eq!(t.ok("status", vec![ra.clone()]).await["detached"], true);
    assert!(t.err("push", vec![ra.clone()]).await.contains("detached"));
    t.ok("checkout", vec![ra.clone(), json!("main")]).await;

    // remotes: rename and remove
    t.ok("remoteRename", vec![ra.clone(), json!("origin"), json!("up")]).await;
    assert_eq!(names(&t.ok("remotes", vec![ra.clone()]).await), ["up"]);
    assert!(t.err("remoteAdd", vec![ra.clone(), json!("bad"), json!("ext::sh -c touch% /tmp/x")]).await.contains("Invalid remote URL"));
    assert!(t.err("remoteAdd", vec![ra.clone(), json!("-x"), json!(bs)]).await.contains("Invalid remote name"));
    t.ok("remoteRemove", vec![ra.clone(), json!("up")]).await;
    assert_eq!(t.ok("remotes", vec![ra.clone()]).await, json!([]));
}

#[tokio::test(flavor = "multi_thread")]
async fn branches_create_from_ref_rename_delete_force_merge_with_conflict_then_abort_or_continue() {
    let t = T::new();
    let repo = new_repo("merge");
    t.allow(&repo);
    let r = p(&repo);
    let commit = |m: &'static str| t.ok("commit", vec![r.clone(), json!({ "message": m, "all": true })]);
    w(&repo, "A.java", "class A {\n  int a = 1;\n}\n");
    commit("init").await;
    t.ok("branchCreate", vec![r.clone(), json!("feat")]).await;
    w(&repo, "A.java", "class A {\n  int a = 2;\n}\n");
    commit("feat").await;
    t.ok("checkout", vec![r.clone(), json!("main")]).await;
    w(&repo, "A.java", "class A {\n  int a = 3;\n}\n");
    commit("main").await;
    t.ok("branchCreate", vec![r.clone(), json!("fromfeat"), json!("feat"), json!({ "checkout": false })]).await;
    assert_eq!(sh(&repo, &["rev-parse", "fromfeat"]), sh(&repo, &["rev-parse", "feat"]));
    t.ok("branchRename", vec![r.clone(), json!("fromfeat"), json!("renamed")]).await;
    assert!(sh(&repo, &["branch"]).contains("renamed"));
    assert!(t.err("branchRename", vec![r.clone(), json!("renamed"), json!("-bad")]).await.contains("Invalid name"));
    assert!(t.err("branchCreate", vec![r.clone(), json!("a..b")]).await.contains("Invalid name"));

    let m = t.ok("merge", vec![r.clone(), json!("feat")]).await;
    assert_eq!(m["conflict"], true);
    let st = t.ok("status", vec![r.clone()]).await;
    assert_eq!(st["state"], "merge");
    assert_eq!(st["files"][0]["conflict"], true);
    t.ok("sequencer", vec![r.clone(), json!("merge"), json!("abort")]).await;
    let st = t.ok("status", vec![r.clone()]).await;
    assert_eq!((st["state"].clone(), st["files"].as_array().unwrap().len()), (Value::Null, 0));
    assert_eq!(t.ok("merge", vec![r.clone(), json!("feat")]).await["conflict"], true);
    assert!(t.err("sequencer", vec![r.clone(), json!("merge"), json!("skip")]).await.contains("Invalid action"));
    assert!(t.err("sequencer", vec![r.clone(), json!("bisect"), json!("continue")]).await.contains("Invalid operation"));
    assert_eq!(t.ok("sequencer", vec![r.clone(), json!("merge"), json!("continue")]).await["ok"], false); // still unmerged
    w(&repo, "A.java", "class A {\n  int a = 2;\n}\n");
    t.ok("stage", vec![r.clone(), json!(["A.java"])]).await;
    t.ok("sequencer", vec![r.clone(), json!("merge"), json!("continue")]).await;
    assert_eq!(t.ok("status", vec![r.clone()]).await["state"], Value::Null);
    assert!(sh(&repo, &["log", "-1", "--format=%s"]).contains("Merge branch 'feat'"));

    t.ok("branchDelete", vec![r.clone(), json!("renamed")]).await;
    assert!(!sh(&repo, &["branch"]).contains("renamed"));
    t.ok("branchCreate", vec![r.clone(), json!("unmerged")]).await;
    w(&repo, "z.txt", "z");
    commit("unmerged").await;
    t.ok("checkout", vec![r.clone(), json!("main")]).await;
    assert!(t.err("branchDelete", vec![r.clone(), json!("unmerged")]).await.contains("not fully merged"));
    t.ok("branchDelete", vec![r.clone(), json!("unmerged"), json!(true)]).await;
    assert!(!sh(&repo, &["branch"]).contains("unmerged"));
    assert_eq!(t.ok("merge", vec![r.clone(), json!("feat"), json!({ "noFf": true })]).await["ok"], true); // already up to date
}

#[tokio::test(flavor = "multi_thread")]
async fn rebase_conflict_then_abort_conflict_then_continue_skip() {
    let t = T::new();
    let repo = new_repo("rebase");
    t.allow(&repo);
    let r = p(&repo);
    let commit = |m: &'static str| t.ok("commit", vec![r.clone(), json!({ "message": m, "all": true })]);
    w(&repo, "f.txt", "base\n");
    commit("base").await;
    t.ok("branchCreate", vec![r.clone(), json!("topic")]).await;
    w(&repo, "f.txt", "topic\n");
    commit("topic change").await;
    w(&repo, "t2.txt", "t2\n");
    commit("topic two").await;
    t.ok("checkout", vec![r.clone(), json!("main")]).await;
    w(&repo, "f.txt", "main\n");
    commit("main change").await;
    t.ok("checkout", vec![r.clone(), json!("topic")]).await;
    let res = t.ok("rebase", vec![r.clone(), json!("main")]).await;
    assert_eq!(res["conflict"], true);
    assert_eq!(t.ok("status", vec![r.clone()]).await["state"], "rebase");
    t.ok("sequencer", vec![r.clone(), json!("rebase"), json!("abort")]).await;
    assert_eq!(t.ok("status", vec![r.clone()]).await["state"], Value::Null);
    assert_eq!(self::r(&repo, "f.txt"), "topic\n");
    assert_eq!(t.ok("rebase", vec![r.clone(), json!("main")]).await["conflict"], true);
    w(&repo, "f.txt", "resolved\n");
    t.ok("stage", vec![r.clone(), json!(["f.txt"])]).await;
    let res = t.ok("sequencer", vec![r.clone(), json!("rebase"), json!("continue")]).await;
    assert_eq!(res["ok"], true);
    assert_eq!(subjects(&repo), ["topic two", "topic change", "main change", "base"]);
    // skip drops the conflicting commit
    t.ok("branchCreate", vec![r.clone(), json!("topic2"), json!("main~1")]).await;
    w(&repo, "f.txt", "other\n");
    commit("other").await;
    assert_eq!(t.ok("rebase", vec![r.clone(), json!("main")]).await["conflict"], true);
    let res = t.ok("sequencer", vec![r.clone(), json!("rebase"), json!("skip")]).await;
    assert_eq!(res["ok"], true);
    assert_eq!(sh(&repo, &["log", "-1", "--format=%s"]).trim(), "main change");
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn interactive_rebase_via_the_helper_programs_reorder_squash_reword_fixup_drop() {
    let t = T::new();
    let repo = new_repo("irebase");
    t.allow(&repo);
    let r = p(&repo);
    let commit = |m: &str| t.ok("commit", vec![r.clone(), json!({ "message": m, "all": true })]);
    w(&repo, "base.txt", "b\n");
    commit("base").await;
    for n in ["one", "two", "three", "four", "five"] {
        w(&repo, &format!("{n}.txt"), n);
        commit(n).await;
    }
    let plan = t.ok("rebasePlan", vec![r.clone(), json!("HEAD~5")]).await;
    let subj: Vec<&str> = plan.as_array().unwrap().iter().map(|c| c["subject"].as_str().unwrap()).collect();
    assert_eq!(subj, ["one", "two", "three", "four", "five"]);
    let by = |s: &str| plan.as_array().unwrap().iter().find(|c| c["subject"] == s).unwrap().clone();
    let item = |a: &str, s: &str| json!({ "action": a, "hash": by(s)["hash"], "subject": s });
    let items = json!([item("pick", "three"), item("squash", "one"), item("reword", "two"), item("fixup", "four"), item("drop", "five")]);
    let two_short = by("two")["short"].as_str().unwrap().to_string();
    let res = t.ok("rebaseInteractive", vec![r.clone(), json!("HEAD~5"), items, json!({ two_short: "two (reworded)\n\nwith body", "bad": "x" })]).await;
    assert_eq!(res["ok"], true, "{}", res["output"]);
    assert_eq!(subjects(&repo), ["two (reworded)", "three", "base"]);
    let msg = sh(&repo, &["log", "-1", "--skip=1", "--format=%B"]);
    assert!(msg.contains("three") && msg.contains("one")); // squash keeps both messages
    assert!(repo.join("four.txt").exists() && !repo.join("five.txt").exists());
    assert!(!repo.join(".git/textmason-rebase-messages.json").exists());
    let e = t.err("rebaseInteractive", vec![r.clone(), json!("HEAD~1"), json!([{ "action": "squash", "hash": "abcdef1" }])]).await;
    assert!(e.contains("cannot be squashed"));

    // 'edit' stops; continue later still applies a pending reword
    w(&repo, "six.txt", "6");
    commit("six").await;
    w(&repo, "seven.txt", "7");
    commit("seven").await;
    let p2 = t.ok("rebasePlan", vec![r.clone(), json!("HEAD~2")]).await;
    let (h0, h1) = (p2[0]["hash"].clone(), p2[1]["hash"].as_str().unwrap().to_string());
    let stop = t.ok("rebaseInteractive", vec![r.clone(), json!("HEAD~2"), json!([{ "action": "edit", "hash": h0 }, { "action": "reword", "hash": h1 }]), json!({ h1.clone(): "seven, reworded" })]).await;
    assert_eq!(stop["ok"], true);
    assert_eq!(t.ok("status", vec![r.clone()]).await["state"], "rebase");
    assert!(repo.join(".git/textmason-rebase-messages.json").exists());
    t.ok("sequencer", vec![r.clone(), json!("rebase"), json!("continue")]).await;
    assert_eq!(sh(&repo, &["log", "-1", "--format=%s"]).trim(), "seven, reworded");
    assert_eq!(t.ok("status", vec![r.clone()]).await["state"], Value::Null);
    assert!(!repo.join(".git/textmason-rebase-messages.json").exists());
    // clone through the askpass-backed service, folder name from the URL; push follows tags
    let bare = tmp().join("irebase-remote.git");
    sh(tmp(), &["clone", "-q", "--bare", &s(&repo), &s(&bare)]);
    let c = t.ok("clone", vec![json!(s(&bare)), p(&tmp().join("clones"))]).await;
    assert_eq!(c, json!(s(&tmp().join("clones/irebase-remote"))));
    let c = tmp().join("clones/irebase-remote");
    t.allow(&c);
    t.ok("tagCreate", vec![p(&c), json!("v9"), json!("HEAD"), json!("nine")]).await;
    t.ok("push", vec![p(&c), json!({ "tags": true })]).await;
    assert!(sh(&bare, &["tag"]).contains("v9"));
    assert!(t.err("graph", vec![p(tmp())]).await.to_lowercase().contains("not a git repository"));
    assert_eq!(t.ok("stage", vec![p(&c), Value::Null]).await, json!(true));
    assert_eq!(t.ok("unstage", vec![p(&c), Value::Null]).await, json!(true));
    t.git.askpass.dispose().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn stash_cherry_pick_revert_reset_modes_clean_discard() {
    let t = T::new();
    let repo = new_repo("misc");
    t.allow(&repo);
    let r = p(&repo);
    let commit = |m: &str| t.ok("commit", vec![r.clone(), json!({ "message": m, "all": true })]);
    let stash_msgs = || async { t.ok("stashList", vec![r.clone()]).await };
    w(&repo, "a.txt", "a\n");
    commit("init").await;
    // stash
    w(&repo, "a.txt", "changed\n");
    w(&repo, "u.txt", "untracked\n");
    t.ok("stashPush", vec![r.clone(), json!({ "message": "wip one", "includeUntracked": true })]).await;
    assert_eq!(self::r(&repo, "a.txt"), "a\n");
    assert!(!repo.join("u.txt").exists());
    w(&repo, "a.txt", "second\n");
    t.ok("stashPush", vec![r.clone()]).await;
    let list = stash_msgs().await;
    assert_eq!(list.as_array().unwrap().iter().map(|s| (s["index"].clone(), s["ref"].clone())).collect::<Vec<_>>(), vec![(json!(0), json!("stash@{0}")), (json!(1), json!("stash@{1}"))]);
    assert!(list[1]["message"].as_str().unwrap().contains("wip one"));
    t.ok("stashApply", vec![r.clone(), json!(1)]).await;
    assert_eq!(self::r(&repo, "a.txt"), "changed\n");
    assert_eq!(stash_msgs().await.as_array().unwrap().len(), 2);
    sh(&repo, &["checkout", "--", "a.txt"]);
    fs::remove_file(repo.join("u.txt")).unwrap();
    t.ok("stashApply", vec![r.clone(), json!(1), json!({ "pop": true })]).await;
    assert_eq!(stash_msgs().await.as_array().unwrap().len(), 1);
    assert!(repo.join("u.txt").exists());
    let e = t.err("stashApply", vec![r.clone(), json!(0)]).await;
    assert!(e.contains("would be overwritten"), "{e}");
    sh(&repo, &["checkout", "--", "a.txt"]);
    t.ok("stashDrop", vec![r.clone(), json!(0)]).await;
    assert_eq!(stash_msgs().await, json!([]));
    assert!(t.err("stashDrop", vec![r.clone(), json!(-1)]).await.contains("Invalid stash index"));
    fs::remove_file(repo.join("u.txt")).unwrap();

    // cherry-pick and revert (with conflict + abort)
    t.ok("branchCreate", vec![r.clone(), json!("side")]).await;
    w(&repo, "side.txt", "s\n");
    commit("side").await;
    w(&repo, "a.txt", "side a\n");
    commit("side a").await;
    let side_hash = sh(&repo, &["rev-parse", "HEAD~1"]).trim().to_string();
    let side_a = sh(&repo, &["rev-parse", "HEAD"]).trim().to_string();
    t.ok("checkout", vec![r.clone(), json!("main")]).await;
    t.ok("cherryPick", vec![r.clone(), json!(side_hash)]).await;
    assert_eq!(self::r(&repo, "side.txt"), "s\n");
    w(&repo, "a.txt", "main a\n");
    commit("main a").await;
    let res = t.ok("cherryPick", vec![r.clone(), json!(side_a)]).await;
    assert_eq!(res["conflict"], true);
    assert_eq!(t.ok("status", vec![r.clone()]).await["state"], "cherry-pick");
    t.ok("sequencer", vec![r.clone(), json!("cherry-pick"), json!("abort")]).await;
    assert_eq!(t.ok("status", vec![r.clone()]).await["state"], Value::Null);
    let res = t.ok("revert", vec![r.clone(), json!("HEAD~1")]).await;
    assert_eq!(res["ok"], true);
    assert!(!repo.join("side.txt").exists());
    assert!(sh(&repo, &["log", "-1", "--format=%s"]).contains("Revert \"side\""));
    w(&repo, "a.txt", "again\n");
    commit("again").await;
    let res = t.ok("revert", vec![r.clone(), json!("HEAD~2")]).await;
    assert_eq!(res["conflict"], true);
    assert_eq!(t.ok("status", vec![r.clone()]).await["state"], "revert");
    w(&repo, "a.txt", "fixed\n");
    t.ok("stage", vec![r.clone(), json!(["a.txt"])]).await;
    assert_eq!(t.ok("sequencer", vec![r.clone(), json!("revert"), json!("continue")]).await["ok"], true);

    // reset modes
    let head = sh(&repo, &["rev-parse", "HEAD"]).trim().to_string();
    t.ok("reset", vec![r.clone(), json!("soft"), json!("HEAD~1")]).await;
    assert!(t.ok("status", vec![r.clone()]).await["files"].as_array().unwrap().iter().any(|f| f["staged"] == true));
    t.ok("reset", vec![r.clone(), json!("mixed")]).await;
    assert!(t.ok("status", vec![r.clone()]).await["files"].as_array().unwrap().iter().all(|f| f["staged"] == false));
    t.ok("reset", vec![r.clone(), json!("hard"), json!(head)]).await;
    assert_eq!(t.ok("status", vec![r.clone()]).await["files"].as_array().unwrap().len(), 0);
    assert!(t.err("reset", vec![r.clone(), json!("keep")]).await.contains("Invalid reset mode"));

    // clean with preview, discard tracked + untracked
    w(&repo, "junk.txt", "j");
    w(&repo, "junkdir/x.txt", "x");
    w(&repo, "keep.txt", "k");
    let mut prev: Vec<String> = t.ok("cleanPreview", vec![r.clone()]).await.as_array().unwrap().iter().map(|x| x.as_str().unwrap().to_string()).collect();
    prev.sort();
    assert_eq!(prev, ["junk.txt", "junkdir/", "keep.txt"]);
    #[cfg(unix)]
    {
        w(&repo, "we\"ird\tname.txt", "w");
        assert!(t.ok("cleanPreview", vec![r.clone()]).await.as_array().unwrap().contains(&json!("we\"ird\tname.txt"))); // quoted by git, unquoted here
        let res = t.ok("clean", vec![r.clone(), json!(["junk.txt", "junkdir/", "we\"ird\tname.txt"])]).await;
        assert_eq!(res["removed"], json!(["junk.txt", "junkdir/", "we\"ird\tname.txt"]));
    }
    #[cfg(not(unix))]
    t.ok("clean", vec![r.clone(), json!(["junk.txt", "junkdir/"])]).await;
    assert_eq!(t.ok("cleanPreview", vec![r.clone()]).await, json!(["keep.txt"]));
    assert_eq!(t.ok("clean", vec![r.clone(), json!([])]).await, json!({ "ok": true, "removed": [] }));
    w(&repo, "a.txt", "dirty\n");
    w(&repo, "newdir/x.txt", "x");
    w(&repo, "newdir/y.txt", "y");
    let d = t.ok("discard", vec![r.clone(), json!(["a.txt", s(&repo.join("keep.txt")), "newdir/"])]).await;
    let mut removed: Vec<String> = d["removed"].as_array().unwrap().iter().map(|x| x.as_str().unwrap().to_string()).collect();
    removed.sort();
    assert_eq!((d["restored"].clone(), removed), (json!(["a.txt"]), vec!["keep.txt".to_string(), "newdir".to_string()]));
    assert_eq!(t.ok("status", vec![r.clone()]).await["files"].as_array().unwrap().len(), 0);
    assert_eq!(t.ok("discard", vec![r.clone(), json!([])]).await, json!({ "ok": true, "restored": [], "removed": [] }));
    assert!(t.err("discard", vec![r.clone(), json!(["../x"])]).await.contains("outside the repository"));
}

#[tokio::test(flavor = "multi_thread")]
async fn blame_and_graph() {
    let t = T::new();
    let repo = new_repo("hist");
    t.allow(&repo);
    let r = p(&repo);
    let commit = |m: &str| t.ok("commit", vec![r.clone(), json!({ "message": m, "all": true })]);
    w(&repo, "f.txt", "one\ntwo\n");
    commit("first\n\nfull body").await;
    t.ok("branchCreate", vec![r.clone(), json!("b")]).await;
    w(&repo, "f.txt", "one\nTWO\n");
    commit("second").await;
    t.ok("checkout", vec![r.clone(), json!("main")]).await;
    w(&repo, "g.txt", "g");
    commit("on main").await;
    t.ok("merge", vec![r.clone(), json!("b"), json!({ "noFf": true })]).await;
    let bl = t.ok("blame", vec![r.clone(), p(&repo.join("f.txt"))]).await;
    let lines = bl["lines"].as_array().unwrap();
    assert_eq!(lines.iter().map(|l| (l["line"].clone(), l["summary"].clone())).collect::<Vec<_>>(), vec![(json!(1), json!("first")), (json!(2), json!("second"))]);
    assert_eq!(bl["messages"][lines[0]["hash"].as_str().unwrap()], "first\n\nfull body");
    let live = t.ok("blame", vec![r.clone(), json!("f.txt"), json!("one\nedited\nTWO\n")]).await;
    let zeros: Vec<bool> = live["lines"].as_array().unwrap().iter().map(|l| l["hash"].as_str().unwrap().bytes().all(|b| b == b'0')).collect();
    assert_eq!(zeros, [false, true, false]);
    assert_eq!(t.ok("blame", vec![r.clone(), json!("g.txt"), json!("")]).await["lines"], json!([]));

    let g = t.ok("graph", vec![r.clone()]).await;
    let g = g.as_array().unwrap();
    assert_eq!(g[0]["parents"].as_array().unwrap().len(), 2);
    assert!(g[0]["refs"].as_array().unwrap().iter().any(|x| x.as_str().unwrap().contains("main")));
    assert!(g.iter().all(|c| c["lane"].is_u64() && c["segments"].is_array()));
    assert!(g.iter().any(|c| c["lane"] == 1));
    assert_eq!(t.ok("graph", vec![r.clone(), json!({ "max": 1, "all": false })]).await.as_array().unwrap().len(), 1);
    assert_eq!(t.ok("graph", vec![p(&new_repo("emptyhist"))]).await, json!([]));
    assert_eq!(g[g.len() - 1]["parents"], json!([]));
}

#[tokio::test(flavor = "multi_thread")]
async fn init_raw_command_runner_op_dispatch_tty_guard() {
    let t = T::new();
    let dir = tmp().join("fresh-init");
    let d = p(&dir);
    assert_eq!(t.ok("init", vec![d.clone()]).await, d);
    t.allow(&dir);
    let out = t.ok("raw", vec![d.clone(), json!(["status", "--short", "--branch"])]).await;
    assert_eq!(out["ok"], true);
    // the first branch name depends on the machine's init.defaultBranch (main or master)
    assert!(out["stdout"].as_str().unwrap().contains("## No commits yet on "));
    let bad = t.ok("raw", vec![d.clone(), json!(["log"])]).await;
    assert_eq!(bad["ok"], false);
    assert!(bad["stderr"].as_str().unwrap().contains("does not have any commits"));
    let e = t.err("raw", vec![d.clone(), json!(["add", "-p"])]).await;
    assert!(e.contains("[tty]") && e.contains("terminal"));
    assert!(t.err("raw", vec![d.clone(), json!([])]).await.contains("Invalid Git command"));
    let refused: Vec<Vec<&str>> = vec![
        vec!["-c", "core.pager=sh", "log"], vec!["-C", "/", "status"], vec!["--git-dir=/x", "log"], vec!["--work-tree", "/", "status"], vec!["--exec-path=/x", "log"], vec!["config", "core.editor", "x"],
        vec!["fetch", "--upload-pack=touch /tmp/x"], vec!["fetch", "-u", "x"], vec!["push", "--receive-pack=x"], vec!["push", "--exec=x"], vec!["log", "--ext-diff"], vec!["difftool"], vec!["mergetool"],
        vec!["filter-branch"], vec!["submodule", "foreach", "touch x"], vec!["rebase", "-x", "touch x", "HEAD~1"], vec!["grep", "-Ocat", "x"], vec!["log", "--output=/tmp/x"], vec!["credential-store", "get"],
        vec!["clone", "x"], vec!["archive", "--remote=x"],
    ];
    for args in refused {
        let e = t.err("raw", vec![d.clone(), json!(args)]).await;
        assert!(e.contains("[refused]") || e.contains("[tty]"), "{args:?}: {e}");
    }
    let marker = tmp().join("tm-alias-ran");
    sh(&dir, &["config", "alias.boom", &format!("!touch {}", marker.display())]);
    assert!(t.err("raw", vec![d.clone(), json!(["boom"])]).await.contains("alias"));
    sh(&dir, &["config", "alias.st", "status"]);
    assert!(t.err("raw", vec![d.clone(), json!(["st"])]).await.contains("alias"));
    assert_eq!(t.ok("raw", vec![d.clone(), json!(["--no-pager", "status", "--short"])]).await["ok"], true);
    assert!(!marker.exists());
    t.untrust(&dir);
    assert!(t.err("raw", vec![d.clone(), json!(["status"])]).await.contains("untrusted"));
    t.allow(&dir);
    assert!(t.err("raw", vec![d.clone(), json!([1])]).await.contains("Invalid Git command"));
    let via_channel = tm_git::handle_with(&t.git, &t.host, "git:op", &[json!("raw"), d.clone(), json!(["version"])]).await.unwrap().unwrap();
    assert_eq!(via_channel["ok"], true);
    assert!(t.err("run", vec![d.clone(), json!(["status"])]).await.contains("Unknown Git operation"));
    assert!(t.err("nope", vec![]).await.contains("Unknown Git operation"));
    assert_eq!(t.ok("cancel", vec![json!(12345)]).await, json!(false));
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn long_operations_can_be_cancelled_spawn_failure_and_messages() {
    let t = T::new();
    let repo = new_repo("cancel");
    t.allow(&repo);
    let r = p(&repo);
    w(&repo, ".git/hooks/pre-commit", "#!/bin/sh\nsleep 5\n");
    fs::set_permissions(repo.join(".git/hooks/pre-commit"), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    w(&repo, "s.txt", "s");
    let started = std::time::Instant::now();
    let slow = t.op("commit", vec![r.clone(), json!({ "message": "slow", "all": true })]);
    let cancel = async {
        // the progress event carries the operation id
        for _ in 0..200 {
            if let Some(e) = t.events("git:progress").iter().find(|e| e["state"] == "start") {
                let id = e["op"].clone();
                tokio::time::sleep(Duration::from_millis(50)).await;
                return t.ok("cancel", vec![id]).await;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("no progress event");
    };
    let (res, cancelled) = tokio::join!(slow, cancel);
    assert_eq!(res.unwrap_err(), "Cancelled");
    assert_eq!(cancelled, json!(true));
    assert!(started.elapsed() < Duration::from_secs(4), "the hook was killed");
    assert!(t.events("git:progress").iter().any(|e| e["state"] == "end"));

    let gone = tmp().join("git-does-not-exist-tm");
    let missing = T::with(git_with(Transport::Auto, Duration::from_secs(5), Some(Some(s(&gone)))));
    missing.allow(&repo);
    assert!(missing.err("blame", vec![r.clone(), json!("x")]).await.contains("Git was not found"));
    let none = T::with(git_with(Transport::Auto, Duration::from_secs(5), Some(None)));
    let e = none.err("root", vec![p(tmp())]).await;
    assert!(e.starts_with("Git was not found. "), "{e}");
    assert!(none.err("init", vec![p(&tmp().join("never-created"))]).await.contains("Git was not found"));
    assert!(none.err("clone", vec![json!("https://example.invalid/r.git"), p(tmp()), json!("tm-clone-x")]).await.contains("Git was not found"));
}

#[tokio::test(flavor = "multi_thread")]
async fn askpass_prompts_during_a_git_operation_are_emitted_by_that_operation() {
    // the prompt arrives while a (fake) credential-asking Git runs; the reply goes back through the channel
    let t = T::with(git_with(Transport::Tcp, Duration::from_secs(10), None));
    let repo = new_repo("askpass-op");
    t.allow(&repo);
    let r = p(&repo);
    w(&repo, "a.txt", "a");
    // a pre-commit hook asks for a password the way ssh or a credential helper would
    #[cfg(unix)]
    {
        w(&repo, ".git/hooks/pre-commit", "#!/bin/sh\npw=$(\"$GIT_ASKPASS\" \"Password for 'https://h': \")\nprintf '%s' \"$pw\" > \"$(git rev-parse --git-dir)/got-pw\"\n");
        fs::set_permissions(repo.join(".git/hooks/pre-commit"), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        let op = t.op("commit", vec![r.clone(), json!({ "message": "m", "all": true })]);
        let answer = async {
            for _ in 0..300 {
                if let Some(e) = t.events("git:askpass").first() {
                    assert_eq!(e["secret"], true);
                    assert!(e["prompt"].as_str().unwrap().starts_with("Password for"));
                    let reply = tm_git::handle_with(&t.git, &t.host, "git:askpassReply", &[e["id"].clone(), json!("s3cret")]).await.unwrap().unwrap();
                    return reply == json!(true);
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            panic!("no askpass event");
        };
        let (res, replied) = tokio::join!(op, answer);
        assert_eq!(res.unwrap()["ok"], true);
        assert!(replied);
        assert_eq!(fs::read_to_string(repo.join(".git/got-pw")).unwrap(), "s3cret");
    }
    #[cfg(not(unix))]
    let _ = r;
}
