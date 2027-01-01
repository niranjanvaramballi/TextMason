//! Unit tests: parsers, validators, graph layout, Git lookup and the helper programs.
use crate::askpass::{editor_command, wrapper_script};
use crate::*;
use serde_json::json;
use std::collections::HashMap;

fn sv(s: &[&str]) -> Vec<String> {
    s.iter().map(|x| x.to_string()).collect()
}
fn args(line: &str) -> Vec<String> {
    split_args(line).unwrap()
}
fn z(f: &[&str]) -> String {
    f.join("\0") + "\0"
}

#[test]
fn ref_remote_name_and_url_validation() {
    for ok in ["main", "feature/x", "v1.0", "fix-1_2", "fonctionnalité"] {
        assert!(is_safe_ref_name(ok), "{ok}");
    }
    let long = "x".repeat(201);
    for bad in ["", "-x", ".x", "x.", "a..b", "a//b", "a/.b", "x.lock", "a.lock/b", "HEAD", "a b", "a~1", "a^", "a:b", "/a", "a/", long.as_str()] {
        assert!(!is_safe_ref_name(bad), "{bad}");
    }
    assert!(is_safe_remote_name("origin") && is_safe_remote_name("up_stream.2"));
    for bad in ["", "-o", "a b", "x.lock", ".x"] {
        assert!(!is_safe_remote_name(bad), "{bad}");
    }
    for ok in ["https://h/r.git", "git@h:r.git", "/srv/r.git", "C:\\repos\\r", "https://user@h/r.git", "https://h/a:b@x"] {
        assert!(is_safe_remote_url(ok), "{ok}");
    }
    for bad in [
        "", "-u", "--upload-pack=x", "ext::sh -c x", "EXT::x", "fd::3", "persistent-https::h/r", "a\nb", "https://u:pw@h/r", "http://:pw@h", "https://h/a\"b", "https://h/%41", "h:r&calc", "h|x", "h<x", "h>x", "h^x", "h`x",
        "h\x7f",
    ] {
        assert!(!is_safe_remote_url(bad), "{bad:?}");
    }
    for ok in ["HEAD", "main~2", "v1.0^{commit}", "origin/main", "abc123", "HEAD@{1}"] {
        assert!(is_safe_rev(ok), "{ok}");
    }
    for bad in ["", "-x", "--output=/x", "^a", "/a", "a..b", "@{-1}", "a b", "a;b", "a$b", "a:b"] {
        assert!(!is_safe_rev(bad), "{bad}");
    }
}

#[test]
fn tracking_stash_tags_remotes_clean_preview_parsing() {
    let t = |u: Option<&str>, a, b, g| Tracking { upstream: u.map(String::from), ahead: a, behind: b, gone: g };
    assert_eq!(parse_tracking("origin/main\x1fahead 2, behind 3\n"), t(Some("origin/main"), 2, 3, false));
    assert_eq!(parse_tracking("origin/main\x1f\n"), t(Some("origin/main"), 0, 0, false));
    assert_eq!(parse_tracking("origin/x\x1fgone"), t(Some("origin/x"), 0, 0, true));
    assert_eq!(parse_tracking(""), t(None, 0, 0, false));
    let h = |c: &str| c.repeat(40);
    let stash = parse_stash_list(&z(&[&h("0"), "stash@{0}", "On main: wip", "2024-01-01T00:00:00Z", &h("1"), "stash@{1}", "WIP on main: abc x", "2024-01-02T00:00:00Z", &h("2"), "not-a-stash", "x", "d"]));
    assert_eq!(stash.len(), 2);
    assert_eq!((stash[1].index, stash[1].ref_name.as_str(), stash[0].message.as_str()), (1, "stash@{1}", "On main: wip"));
    assert_eq!(serde_json::to_value(&stash[0]).unwrap()["ref"], "stash@{0}");
    assert_eq!(
        parse_tags("v1\0commit\0subject of commit\nv2\0tag\0Release 2\n"),
        vec![Tag { name: "v1".into(), annotated: false, subject: String::new() }, Tag { name: "v2".into(), annotated: true, subject: "Release 2".into() }]
    );
    let rs = parse_remotes("origin\thttps://u:tok@a/r (fetch)\norigin\tssh://b (push)\nup\t/p (fetch)\nnoise\n");
    assert_eq!(serde_json::to_value(&rs).unwrap(), json!([{ "name": "origin", "fetchUrl": "https://u:***@a/r", "pushUrl": "ssh://b" }, { "name": "up", "fetchUrl": "/p", "pushUrl": "" }]));
    assert_eq!(mask_url("https://tok@h/r"), "https://tok@h/r");
    assert_eq!(mask_url("git@h:r"), "git@h:r");
    assert_eq!(parse_clean_preview("Would remove a.txt\nWould remove dir/\nWould remove \"we\\\"ird\\tn\\303\\251.txt\"\nother\n"), vec!["a.txt", "dir/", "we\"ird\tné.txt"]);
    assert_eq!(unquote_path("\"\\a\\b\\n\\\\ 😀\""), "\x07\x08\n\\ 😀");
    assert_eq!(unquote_path("\""), "\"");
    assert_eq!(unquote_path("plain"), "plain");
    assert_eq!(unquote_path("\"x\\\""), "x");
}

#[test]
fn status_name_status_branches_and_log_parsing() {
    let f = parse_status_z("## main\0 M a.txt\0R  new.txt\0old.txt\0?? u.txt\0UU c.txt\0!! i.txt\0A  s.txt\0xx\0");
    let by = |p: &str| f.iter().find(|x| x.path == p).unwrap();
    assert_eq!((by("a.txt").staged, by("a.txt").unstaged, by("a.txt").label.as_str()), (false, true, "modified"));
    assert_eq!((by("new.txt").orig.as_deref(), by("new.txt").label.as_str(), by("new.txt").staged), (Some("old.txt"), "renamed", true));
    assert!(by("u.txt").untracked && by("u.txt").unstaged && !by("u.txt").staged);
    assert!(by("c.txt").conflict && !by("c.txt").staged && by("c.txt").label == "conflict");
    assert!(!by("i.txt").staged && !by("i.txt").unstaged && by("i.txt").label == "ignored");
    assert_eq!(by("s.txt").label, "added");
    assert_eq!(f.len(), 6);
    let ns = parse_name_status_z("M\0a.txt\0R100\0o.txt\0n.txt\0A\0b.txt\0");
    assert_eq!(ns.iter().map(|n| format!("{}:{}:{:?}", n.status, n.path.clone().unwrap(), n.orig)).collect::<Vec<_>>(), vec!["M:a.txt:None", "R:n.txt:Some(\"o.txt\")", "A:b.txt:None"]);
    let br = parse_branches("refs/heads/main\x1f*\nrefs/heads/f/x\x1f \nrefs/remotes/origin/HEAD\x1f \nrefs/remotes/origin/main\x1f \nnoise\n");
    assert_eq!(br.iter().map(|b| format!("{}{}{}", b.name, if b.current { "*" } else { "" }, if b.remote { "R" } else { "" })).collect::<Vec<_>>(), vec!["main*", "f/x", "origin/mainR"]);
}

#[test]
fn graph_log_and_blame_porcelain_parsing() {
    let (a, b, c) = ("a".repeat(40), "b".repeat(40), "c".repeat(40));
    let g = parse_graph_log(&z(&[&a, &format!("{b} {c}"), "HEAD -> main, tag: v1, origin/main", "Ann", "a@x", "2024-01-01T00:00:00Z", "Merge", &b, "", "", "Bob", "b@x", "2024", ""]));
    assert_eq!(g[0].parents, vec![b.clone(), c.clone()]);
    assert_eq!(g[0].refs, vec!["HEAD -> main", "tag:v1", "origin/main"]);
    assert_eq!((g[0].short.as_str(), g[0].author.as_str(), g[0].email.as_str(), g[0].subject.as_str()), ("aaaaaaa", "Ann", "a@x", "Merge"));
    assert!(g[1].parents.is_empty() && g[1].refs.is_empty() && g[1].subject.is_empty());
    // a commit message cannot forge records: separators inside it are text, hashes are validated and unique
    let evil = format!("x\x1e{b}\x1fs\x1fEve");
    let forged = parse_log(&z(&[&a, "aaaaaaa", "Eve", "2024", &evil, "not-a-hash", "s", "n", "d", "x", &a, "dup", "n", "d", "x"]));
    assert_eq!(forged.iter().map(|c| (c.hash.clone(), c.subject.clone())).collect::<Vec<_>>(), vec![(a.clone(), evil)]);
    let m = parse_messages(&z(&[&a, "body\x1e\x1fmore\n", &b, "  b  "]));
    assert_eq!((m[&a].as_str(), m[&b].as_str()), ("body\x1e\x1fmore", "b"));
    let (h1, h2) = ("1".repeat(40), "2".repeat(40));
    let out = [
        format!("{h1} 1 1 2"), "author Ann".into(), "author-mail <a@x>".into(), "author-time 1700000000".into(), "author-tz +0000".into(), "summary first".into(), "filename f".into(), "\tone".into(),
        format!("{h1} 2 2"), "\ttwo".into(), format!("{h2} 3 3 1"), "author Not Committed Yet".into(), "author-mail <not.committed.yet>".into(), "author-time 1700000001".into(),
        "summary Version of f from f".into(), "previous x f".into(), "filename f".into(), "\tthree".into(), String::new(),
    ]
    .join("\n");
    let bl = parse_blame(&out);
    assert_eq!(bl.iter().map(|l| (l.line, l.hash == h1, l.author.as_str(), l.summary.as_str())).collect::<Vec<_>>(), vec![(1, true, "Ann", "first"), (2, true, "Ann", "first"), (3, false, "Not Committed Yet", "Version of f from f")]);
    assert_eq!((bl[0].email.as_str(), bl[0].time), ("a@x", 1_700_000_000));
    assert!(parse_blame("stray line\n").is_empty());
    let h256 = "e".repeat(64);
    assert_eq!(parse_blame(&format!("{h256} 1 1 1\nauthor X\nsummary s\n\tline\n"))[0].hash, h256);
}

#[test]
fn split_args_quotes_escapes_windows_paths_errors() {
    assert_eq!(args("log --oneline  -5"), ["log", "--oneline", "-5"]);
    assert_eq!(args(r#"commit -m "fix: a \"b\" c" --author='A B <a@b>'"#), ["commit", "-m", "fix: a \"b\" c", "--author=A B <a@b>"]);
    assert_eq!(args(r#"show "C:\dir\x" "" ''"#), ["show", "C:\\dir\\x", "", ""]);
    assert_eq!(args(r#"a "b\\c""#), ["a", "b\\c"]);
    assert!(args("   ").is_empty());
    assert_eq!(args("echo $HOME;rm `x` | y"), ["echo", "$HOME;rm", "`x`", "|", "y"]); // no shell: metacharacters are plain text
    assert_eq!(split_args("a \"b").unwrap_err(), "Unterminated \" quote");
    assert_eq!(split_args("a 'b").unwrap_err(), "Unterminated ' quote");
}

#[test]
fn tty_only_reason_flags_commands_that_need_a_terminal() {
    let t = |s: &str| tty_only_reason(&args(s));
    for ok in ["log -p", "status", "commit -m x", "commit -am x", "commit --amend --no-edit", "commit -F f", "grep -e x", "tag v1", "tag -a v1 -m msg", "-C dir log", "diff --stat", "stash list", "rebase main", "merge feat", "commit --message=x", "commit --fixup=abc", "commit -C HEAD"] {
        assert_eq!(t(ok), None, "{ok}");
    }
    for bad in [
        "", "--version-only-flags", "add -p", "add --interactive", "rebase -i HEAD~2", "commit", "commit --amend", "tag -a v1", "difftool", "mergetool", "gui", "help log", "clean -i", "merge -e x", "checkout -p", "shell", "commit -a",
    ] {
        assert!(t(bad).is_some(), "{bad}");
    }
}

#[test]
fn raw_refusal_options_and_commands_that_run_programs_change_config_or_leave_the_repository() {
    let r = |s: &str| raw_refusal(&args(s));
    for ok in ["log --oneline -5", "--no-pager log", "-P status", "push -u origin main", "add -u", "log -c", "grep -e x", "fetch --prune", "rebase main", "branch --remotes", "format-patch --stdout -1"] {
        assert_eq!(r(ok), None, "{ok}");
    }
    for bad in [
        "-c a=b log", "-C / status", "--git-dir=/x log", "--work-tree=/ status", "--exec-path=/x log", "--namespace=x log", "config --list", "clone x", "init", "filter-branch", "submodule foreach x", "send-email x",
        "credential-cache exit", "maintenance start", "worktree add /x", "fetch --upload-pack=x", "fetch -u x", "pull -vu x", "ls-remote -u x h", "push --receive-pack=x", "push --exec=x", "log --ext-diff", "diff --output=/x",
        "rebase -x \"touch x\" main", "rebase --exec=x main", "archive -o /x HEAD", "archive --remote=x", "format-patch -o /x -1", "grep -Ocat x", "grep --open-files-in-pager=x y", "clone --template=/x", "commit --config x",
        "log --output /x", "bundle create x",
    ] {
        assert!(r(bad).is_some(), "{bad}");
    }
    assert_eq!(raw_refusal(&sv(&["--no-pager"])), None); // no subcommand: the tty guard explains
}

#[test]
fn build_todo_validates_actions_hashes_and_the_first_kept_commit() {
    assert_eq!(build_todo(&json!([{ "action": "pick", "hash": "abc1234", "subject": "a\nb" }, { "action": "fixup", "hash": "def5678" }])).unwrap(), "pick abc1234 a b\nfixup def5678 \n");
    assert_eq!(build_todo(&json!([{ "action": "drop", "hash": "abc1234" }, { "action": "pick", "hash": "def5678", "subject": "s" }])).unwrap(), "drop abc1234 \npick def5678 s\n");
    assert_eq!(build_todo(&json!([{ "action": "pick", "hash": "f".repeat(64) }])).unwrap(), format!("pick {} \n", "f".repeat(64)));
    assert_eq!(build_todo(&json!([{ "action": "pick", "hash": "abc1234", "subject": "x\r\n\r\ny\n" }])).unwrap(), "pick abc1234 x y \n");
    assert!(build_todo(&json!([])).unwrap_err().contains("empty"));
    assert!(build_todo(&json!(null)).unwrap_err().contains("empty"));
    assert!(build_todo(&json!([{ "action": "exec", "hash": "abc1234" }])).unwrap_err().contains("Unknown rebase action"));
    assert!(build_todo(&json!([{ "hash": "abc1234" }])).unwrap_err().contains("Unknown rebase action"));
    assert!(build_todo(&json!([{ "action": "pick", "hash": "zz; rm -rf" }])).unwrap_err().contains("Invalid commit"));
    assert!(build_todo(&json!([{ "action": "pick" }])).unwrap_err().contains("Invalid commit"));
    assert!(build_todo(&json!([{ "action": "drop", "hash": "abc1234" }, { "action": "squash", "hash": "def5678" }])).unwrap_err().contains("cannot be squashed"));
    assert_eq!(REBASE_ACTIONS, ["pick", "reword", "edit", "squash", "fixup", "drop"]);
}

fn rows(c: &[(&str, &[&str])]) -> Vec<Row> {
    let owned: Vec<(String, Vec<String>)> = c.iter().map(|(h, p)| (h.to_string(), p.iter().map(|x| x.to_string()).collect())).collect();
    layout_graph(owned.iter().map(|(h, p)| (h.as_str(), p.as_slice())))
}

#[test]
fn graph_lanes_linear_history_stays_in_lane_zero() {
    let r = rows(&[("c", &["b"]), ("b", &["a"]), ("a", &[])]);
    assert_eq!(r.iter().map(|x| (x.lane, x.width)).collect::<Vec<_>>(), vec![(0, 1), (0, 1), (0, 1)]);
    assert_eq!(r[0].segments, vec![(0, 0.5, 0, 1.0, 0)]);
    assert_eq!(r[1].segments, vec![(0, 0.0, 0, 0.5, 0), (0, 0.5, 0, 1.0, 0)]);
    assert_eq!(r[2].segments, vec![(0, 0.0, 0, 0.5, 0)]);
}

#[test]
fn graph_lanes_merge_opens_a_second_lane_that_closes_at_the_fork_point() {
    let r = rows(&[("m", &["a", "f"]), ("f", &["b"]), ("a", &["b"]), ("b", &[])]);
    assert_eq!(r.iter().map(|x| x.lane).collect::<Vec<_>>(), vec![0, 1, 0, 0]);
    assert_eq!(r[0].segments, vec![(0, 0.5, 1, 1.0, 1), (0, 0.5, 0, 1.0, 0)]);
    assert_eq!(r[1].segments, vec![(1, 0.0, 1, 0.5, 1), (1, 0.5, 1, 1.0, 1), (0, 0.0, 0, 1.0, 0)]); // lane 0 passes straight through
    assert_eq!(r[3].segments, vec![(0, 0.0, 0, 0.5, 0), (1, 0.0, 0, 0.5, 1)]); // lane 1 converges on b
    assert_eq!(r[3].width, 2);
    assert_ne!(r[1].colour, r[0].colour);
}

#[test]
fn graph_lanes_separate_tips_freed_lanes_are_reused_merge_parent_already_in_a_lane() {
    let r = rows(&[("t1", &["x"]), ("t2", &["x"]), ("x", &["y"]), ("n", &["y", "z"]), ("y", &["z"]), ("z", &[])]);
    assert_eq!(r.iter().map(|x| x.lane).collect::<Vec<_>>(), vec![0, 1, 0, 1, 0, 0]);
    let has = |row: usize, s: [f64; 4]| r[row].segments.iter().any(|g| [g.0 as f64, g.1, g.2 as f64, g.3] == s);
    assert!(has(3, [1.0, 0.5, 1.0, 1.0]) && has(3, [1.0, 0.5, 2.0, 1.0]) && has(3, [0.0, 0.0, 0.0, 1.0]));
    assert!(has(4, [1.0, 0.0, 0.0, 0.5])); // both lanes waiting for y converge on it
    assert_eq!(r[5].width, 3);
    assert!(rows(&[]).is_empty());
    let r2 = rows(&[("a", &["r"]), ("b", &["q"]), ("c", &["r"]), ("q", &[]), ("d", &["r", "s"]), ("r", &[]), ("s", &[])]);
    assert_eq!(r2.iter().map(|x| x.lane).collect::<Vec<_>>(), vec![0, 1, 2, 1, 1, 0, 3]);
    assert_eq!(serde_json::to_value(&r2[0]).unwrap()["segments"][0], json!([0, 0.5, 0, 1.0, 0]));
}

// ---- locating Git
fn env(pairs: &[(&str, &str)]) -> HashMap<String, String> {
    pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}
fn has<'a>(files: &'a [&'a str]) -> impl Fn(&str) -> bool + 'a {
    move |p| files.contains(&p)
}
fn nodir(_: &str) -> Vec<String> {
    vec![]
}
fn hit(p: &str, s: &'static str) -> Option<GitHit> {
    Some(GitHit { path: p.into(), source: s })
}

#[test]
fn windows_git_outside_path_is_found_in_program_files_the_setting_wins_relative_path_entries_are_ignored() {
    let e = env(&[("Path", "C:\\Windows\\System32;bin"), ("ProgramFiles", "C:\\Program Files"), ("LOCALAPPDATA", "C:\\Users\\n\\AppData\\Local")]);
    let cmd = "C:\\Program Files\\Git\\cmd\\git.exe";
    assert_eq!(locate_git("win32", &e, "", &has(&[cmd]), "", &nodir), hit(cmd, "install"));
    assert_eq!(locate_git("win32", &e, "\"D:\\Tools\\git.exe\"", &has(&[cmd, "D:\\Tools\\git.exe"]), "", &nodir), hit("D:\\Tools\\git.exe", "setting"));
    assert_eq!(locate_git("win32", &e, "D:\\gone\\git.exe", &has(&[cmd]), "", &nodir).unwrap().source, "install"); // a setting that does not exist falls back to the search
    assert_eq!(locate_git("win32", &e, "", &has(&["bin\\git.exe"]), "", &nodir), None);
    assert_eq!(locate_git("win32", &env(&[("Path", "C:\\Git\\cmd")]), "", &has(&["C:\\Git\\cmd\\git.exe"]), "", &nodir), hit("C:\\Git\\cmd\\git.exe", "path"));
    assert_eq!(locate_git("win32", &e, "relative\\git.exe", &has(&["relative\\git.exe"]), "", &nodir), None);
}

#[test]
fn windows_candidates_include_user_installs_scoop_and_the_newest_github_desktop() {
    let e = env(&[("ProgramFiles", "C:\\Program Files"), ("LOCALAPPDATA", "L:"), ("USERPROFILE", "U:")]);
    let dirs = |_: &str| sv(&["app-3.4.10", "app-3.4.9", "other"]);
    let list = git_candidates("win32", &e, "", &dirs);
    assert!(list.contains(&"L:\\Programs\\Git\\cmd\\git.exe".to_string()));
    assert!(list.contains(&"U:\\scoop\\apps\\git\\current\\cmd\\git.exe".to_string()));
    let desk: Vec<&str> = list.iter().filter(|p| p.contains("GitHubDesktop")).map(|p| p.split('\\').nth(2).unwrap()).collect();
    assert_eq!(desk, ["app-3.4.10", "app-3.4.9"]);
    assert!(git_candidates("win32", &HashMap::new(), "C:\\Users\\n", &nodir).contains(&"C:\\Users\\n\\AppData\\Local\\Programs\\Git\\cmd\\git.exe".to_string()));
}

#[test]
fn macos_homebrew_and_command_line_tools_come_before_the_usr_bin_stub_the_stub_is_the_last_resort() {
    let e = env(&[("PATH", "/usr/bin:/bin")]);
    assert_eq!(locate_git("darwin", &e, "", &has(&["/usr/bin/git", "/opt/homebrew/bin/git"]), "", &nodir).unwrap().path, "/opt/homebrew/bin/git");
    assert_eq!(locate_git("darwin", &e, "", &has(&["/usr/bin/git", "/Library/Developer/CommandLineTools/usr/bin/git"]), "", &nodir).unwrap().path, "/Library/Developer/CommandLineTools/usr/bin/git");
    assert_eq!(locate_git("darwin", &e, "", &has(&["/usr/bin/git"]), "", &nodir), hit("/usr/bin/git", "path"));
    assert_eq!(locate_git("darwin", &HashMap::new(), "", &|_| false, "", &nodir), None);
    assert_eq!(locate_git("linux", &HashMap::new(), "", &has(&["/usr/bin/git"]), "", &nodir).unwrap().source, "install");
    assert_eq!(locate_git("linux", &env(&[("PATH", "/opt/x:/usr/bin")]), "", &has(&["/usr/bin/git"]), "", &nodir).unwrap().source, "path");
}

#[test]
fn install_hints_name_the_right_installer_for_each_platform() {
    assert!(git_install_hint("win32").contains("git-scm.com") && git_install_hint("win32").contains("winget"));
    assert!(git_install_hint("darwin").contains("xcode-select --install") && git_install_hint("darwin").contains("brew install git"));
    assert!(git_install_hint("linux").contains("apt install git"));
    assert!(git_install_hint("anything").contains("Locate Git Executable"));
}

#[test]
fn version_failures_are_explained() {
    assert!(version_failure("/usr/bin/git", "xcrun: error: invalid active developer path").contains("xcode-select --install"));
    assert_eq!(version_failure("x", "spawn x ENOENT\nmore"), "Cannot run x: spawn x ENOENT");
}

#[tokio::test]
async fn git_version_reports_the_version_and_failures() {
    assert!(git_version("git").await.unwrap().starts_with("git version "));
    let missing = std::env::temp_dir().join(format!("no-such-git-{}", std::process::id()));
    assert!(git_version(&missing.to_string_lossy()).await.unwrap_err().starts_with("Cannot run"));
    // a program that is not Git: it prints something else, or fails
    let (prints, fails) = if cfg!(windows) { ("cmd", "ping") } else { ("echo", "false") };
    assert!(git_version(prints).await.unwrap_err().contains(&format!("Cannot run {prints}")));
    assert!(git_version(fails).await.unwrap_err().contains("exit code"));
}

#[test]
fn the_locator_caches_adds_a_git_found_outside_path_to_path_once_and_looks_again_after_invalidate() {
    use std::cell::Cell;
    let calls = Cell::new(0);
    let answer = std::cell::RefCell::new(hit("C:\\Program Files\\Git\\cmd\\git.exe", "install"));
    let mut e = env(&[("Path", "C:\\Windows")]);
    let loc = Locator::default();
    let look = |pl: &str, env: &mut HashMap<String, String>, loc: &Locator| loc.info_with(pl, env, String::new, |_, _, _| {
        calls.set(calls.get() + 1);
        answer.borrow().clone()
    });
    let (h, added) = look("win32", &mut e, &loc);
    assert_eq!(h.unwrap().path, "C:\\Program Files\\Git\\cmd\\git.exe");
    assert!(added.is_some());
    look("win32", &mut e, &loc);
    assert_eq!(calls.get(), 1);
    assert_eq!(e["Path"], "C:\\Windows;C:\\Program Files\\Git\\cmd");
    loc.invalidate();
    let (_, added) = look("win32", &mut e, &loc);
    assert_eq!((calls.get(), added), (2, None));
    assert_eq!(e["Path"], "C:\\Windows;C:\\Program Files\\Git\\cmd"); // not added twice
    *answer.borrow_mut() = None;
    loc.invalidate();
    assert_eq!(look("win32", &mut e, &loc).0, None);
    let mut e2 = HashMap::new();
    Locator::default().info_with("linux", &mut e2, String::new, |_, _, _| hit("/opt/git/bin/git", "setting"));
    assert_eq!(e2["PATH"], "/opt/git/bin");
    let mut e3 = env(&[("PATH", "/usr/bin")]);
    Locator::default().info_with("linux", &mut e3, String::new, |_, _, _| hit("/usr/bin/git", "path"));
    assert_eq!(e3["PATH"], "/usr/bin");
    assert_eq!(path_key(&env(&[("Path", "x")])), "Path");
    assert_eq!(path_key(&HashMap::new()), "PATH");
    assert_eq!(path_with_dir("win32", "C:\\A", "c:\\a"), None);
    assert_eq!(path_with_dir("linux", "", "/x"), Some("/x".into()));
}

#[test]
fn the_real_machine_resolves_git_with_the_default_helpers() {
    let loc = Locator::default();
    let p = loc.resolve(String::new).expect("git is installed on the test machine");
    assert!(std::path::Path::new(&p).is_file(), "{p}");
    assert!(!git_candidates("linux", &HashMap::new(), "", &nodir).is_empty());
}

#[test]
fn the_git_path_setting_is_read_from_the_settings_file_with_comments_and_trailing_commas() {
    let dir = tm_core::testing::temp_dir("git-settings");
    std::fs::create_dir_all(dir.join("User")).unwrap();
    // a settings.json in the wrong (top-level) place must be ignored
    std::fs::write(dir.join("settings.json"), "{\"git.path\": \"/wrong\"}").unwrap();
    assert_eq!(read_git_path_setting(&dir), "");
    std::fs::write(dir.join("User").join("settings.json"), "{\n // pick git\n \"git.path\": \"/opt/g//it\", /* x */\n \"a\": [1,],\n}").unwrap();
    assert_eq!(read_git_path_setting(&dir), "/opt/g//it");
    std::fs::write(dir.join("User").join("settings.json"), "{ not json").unwrap();
    assert_eq!(read_git_path_setting(&dir), "");
    assert_eq!(strip_json_comments("{\"a\":\"x,}\"}"), "{\"a\":\"x,}\"}");
    assert_eq!(strip_json_comments("1 // c"), "1 \n");
}

// ---- helper programs
fn run(argv: &[&str], e: &HashMap<String, String>) -> (Option<i32>, String) {
    let argv = sv(argv);
    match helper_request(&argv, e) {
        None => (None, String::new()),
        Some(r) => {
            let mut out = Vec::new();
            let code = run_request(&r, e, &mut out);
            (Some(code), String::from_utf8(out).unwrap())
        }
    }
}

#[test]
fn helper_requests_are_recognised_from_switches_or_the_windows_environment_flag() {
    let none = HashMap::new();
    assert_eq!(helper_request(&sv(&["app", "file.txt"]), &none), None);
    assert_eq!(helper_request(&sv(&["app", "--textmason-seq-editor", "f"]), &none), Some(HelperRequest { mode: "--textmason-seq-editor".into(), args: sv(&["f"]) }));
    let direct = env(&[("TEXTMASON_GIT_HELPER", "askpass")]);
    assert_eq!(helper_request(&sv(&["app", "Password: "]), &direct).unwrap().args, ["Password: "]);
    assert_eq!(helper_request(&sv(&["app", "a", "b"]), &direct), None);
    assert_eq!(run_helper(&sv(&["app", "x"]), &none), None);
    assert_eq!(run(&["app", "--textmason-askpass", "p"], &none), (Some(1), String::new())); // no socket configured
}

#[test]
fn askpass_helper_rejects_missing_or_malformed_configuration() {
    let good = "a".repeat(48);
    for e in [
        env(&[("TEXTMASON_ASKPASS_PIPE", "tcp:127.0.0.1:1")]),
        env(&[("TEXTMASON_ASKPASS_PIPE", "tcp:127.0.0.1:1"), ("TEXTMASON_ASKPASS_TOKEN", "")]),
        env(&[("TEXTMASON_ASKPASS_PIPE", "tcp:127.0.0.1:1"), ("TEXTMASON_ASKPASS_TOKEN", "XYZ")]),
        env(&[("TEXTMASON_ASKPASS_PIPE", "tcp:127.0.0.1:1"), ("TEXTMASON_ASKPASS_TOKEN", &good.to_uppercase())]),
        env(&[("TEXTMASON_ASKPASS_PIPE", ""), ("TEXTMASON_ASKPASS_TOKEN", &good)]),
        env(&[("TEXTMASON_ASKPASS_PIPE", "tcp:127.0.0.1:1"), ("TEXTMASON_ASKPASS_TOKEN", &good)]), // nothing listens
    ] {
        assert_eq!(run(&["app", "--textmason-askpass", "p"], &e), (Some(1), String::new()));
    }
    assert_eq!(run(&["app", "--unknown"], &HashMap::new()).0, None);
}

fn gitdir_env(dir: &std::path::Path) -> (std::path::PathBuf, HashMap<String, String>) {
    let g = dir.join("repo/.git");
    std::fs::create_dir_all(g.join("rebase-merge")).unwrap();
    (g.clone(), env(&[("TEXTMASON_GIT_DIR", &g.to_string_lossy())]))
}

#[test]
fn the_sequence_editor_only_writes_the_rebase_todo_inside_the_git_directory() {
    let tmp = tm_core::testing::temp_dir("git-seq");
    let (g, mut e) = gitdir_env(&tmp);
    let plan = tmp.join("plan.txt");
    std::fs::write(&plan, "pick abc\n").unwrap();
    e.insert("TEXTMASON_REBASE_TODO".into(), plan.to_string_lossy().into_owned());
    let todo = g.join("rebase-merge/git-rebase-todo");
    std::fs::write(&todo, "old").unwrap();
    assert_eq!(run(&["app", "--textmason-seq-editor", &todo.to_string_lossy()], &e).0, Some(0));
    assert_eq!(std::fs::read_to_string(&todo).unwrap(), "pick abc\n");
    let other = g.join("config");
    assert_eq!(run(&["app", "--textmason-seq-editor", &other.to_string_lossy()], &e).0, Some(1)); // wrong file name
    let outside = tmp.join("git-rebase-todo");
    assert_eq!(run(&["app", "--textmason-seq-editor", &outside.to_string_lossy()], &e).0, Some(1));
    assert!(!outside.exists());
    let dotted = format!("{}/../../git-rebase-todo", g.join("rebase-merge").display());
    assert_eq!(run(&["app", "--textmason-seq-editor", &dotted], &e).0, Some(1)); // `..` cannot escape
    assert_eq!(run(&["app", "--textmason-seq-editor"], &e).0, Some(1));
    assert_eq!(run(&["app", "--textmason-seq-editor", &todo.to_string_lossy()], &HashMap::new()).0, Some(1));
    e.insert("TEXTMASON_REBASE_TODO".into(), tmp.join("missing").to_string_lossy().into_owned());
    assert_eq!(run(&["app", "--textmason-seq-editor", &todo.to_string_lossy()], &e).0, Some(1));
    e.remove("TEXTMASON_REBASE_TODO");
    assert_eq!(run(&["app", "--textmason-seq-editor", &todo.to_string_lossy()], &e).0, Some(1));
    assert!(inside_git_dir("/a/.git/x", "/a/.git", false) && !inside_git_dir("/a/.git", "/a/.git", false) && !inside_git_dir("/a/.gitx/f", "/a/.git", false));
    assert!(inside_git_dir("C:\\A\\.GIT\\f", "c:\\a\\.git", true) || cfg!(unix));
}

#[test]
fn the_message_editor_applies_the_reworded_message_of_the_current_step() {
    let tmp = tm_core::testing::temp_dir("git-msg");
    let (g, mut e) = gitdir_env(&tmp);
    let msgs = tmp.join("m.json");
    std::fs::write(&msgs, r#"{"abcdef1234567":"new subject\n\nbody","1111111":"other"}"#).unwrap();
    e.insert("TEXTMASON_REBASE_MESSAGES".into(), msgs.to_string_lossy().into_owned());
    let file = g.join("COMMIT_EDITMSG");
    std::fs::write(&file, "orig").unwrap();
    let f = file.to_string_lossy().into_owned();
    // no `done` list yet: leave the message alone
    assert_eq!(run(&["app", "--textmason-msg-editor", &f], &e).0, Some(0));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "orig");
    std::fs::write(g.join("rebase-merge/done"), "pick 1111111 x\nreword abcdef1 subject\n").unwrap();
    assert_eq!(run(&["app", "--textmason-msg-editor", &f], &e).0, Some(0));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "new subject\n\nbody\n");
    std::fs::write(&file, "orig").unwrap();
    std::fs::write(g.join("rebase-merge/done"), "pick abcdef1 x\n").unwrap(); // not a reword step
    assert_eq!(run(&["app", "--textmason-msg-editor", &f], &e).0, Some(0));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "orig");
    std::fs::write(g.join("rebase-merge/done"), "r 9999999 x\n").unwrap(); // no message for it
    assert_eq!(run(&["app", "--textmason-msg-editor", &f], &e).0, Some(0));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "orig");
    assert_eq!(run(&["app", "--textmason-msg-editor", &tmp.join("outside").to_string_lossy()], &e).0, Some(1));
    std::fs::write(&msgs, "{ bad").unwrap();
    assert_eq!(run(&["app", "--textmason-msg-editor", &f], &e).0, Some(1));
    assert_eq!(last_reword("pick a1b2c3d x\nreword a1b2c3d4e5 s\n"), Some("a1b2c3d4e5"));
    assert_eq!(last_reword("r a1b2c3d\n"), Some("a1b2c3d"));
    assert_eq!(last_reword(&format!("reword {} s", "f".repeat(64))), Some(&"f".repeat(40)[..]));
    assert_eq!(last_reword("reword abc s"), None);
    assert_eq!(last_reword(""), None);
}

#[test]
fn helper_commands_and_wrappers_are_quoted_for_the_shell() {
    let launch = sv(&["/opt/Text Mason/it's", "--flag"]);
    assert_eq!(wrapper_script(&launch, "linux"), "#!/bin/sh\nexec '/opt/Text Mason/it'\\''s' '--flag' --textmason-askpass \"$@\"\n");
    assert_eq!(wrapper_script(&sv(&["C:\\TM\\a.exe"]), "win32"), "@echo off\r\n\"C:\\TM\\a.exe\" --textmason-askpass %1\r\n");
    assert_eq!(editor_command(&sv(&["C:\\Program Files\\TM\\a.exe"]), "win32", "--textmason-seq-editor"), "\"C:/Program Files/TM/a.exe\" --textmason-seq-editor");
    assert_eq!(editor_command(&sv(&["/a b/$x`y\"z"]), "linux", "--s"), "\"/a b/\\$x\\`y\\\"z\" --s");
    assert!(is_secret_prompt("Password for 'https://x': ") && is_secret_prompt("Enter passphrase for key") && is_secret_prompt(""));
    for u in ["Username for 'https://x': ", "  user name:", "Login", "login: "] {
        assert!(!is_secret_prompt(u), "{u}");
    }
    assert!(is_secret_prompt("Usernames are") && is_secret_prompt("loginx"));
}

#[test]
fn git_message_strips_hints_and_limits_lines() {
    assert_eq!(git_message("", "", 3), "git exited with code 3");
    assert_eq!(git_message("hint: x\nfatal: y\n", "", 1), "fatal: y");
    assert_eq!(git_message("", "out\n", 1), "out");
    assert_eq!(git_message(&(0..30).map(|i| format!("l{i}\n")).collect::<String>(), "", 1).lines().count(), 15);
}

#[test]
fn text_decoding_follows_bom_utf16_heuristic_utf8_then_windows_1252() {
    assert_eq!(decode(b"plain"), "plain");
    assert_eq!(decode(&[0xEF, 0xBB, 0xBF, b'a']), "a");
    assert_eq!(decode(&[0xFF, 0xFE, b'h', 0, b'i', 0]), "hi");
    assert_eq!(decode(&[0xFE, 0xFF, 0, b'h', 0, b'i']), "hi");
    assert_eq!(decode(&[b'h', 0, b'i', 0, b'!', 0]), "hi!"); // UTF-16 LE without BOM
    assert_eq!(decode(&[0, b'h', 0, b'i', 0, b'!']), "hi!");
    assert_eq!(decode("héllo".as_bytes()), "héllo");
    assert_eq!(decode(&[b'a', 0xE9, b'z', 0x80, 0x81]), "aéz€\u{81}"); // not UTF-8: Windows-1252
}

#[test]
fn rel_resolves_inside_the_repository_only() {
    use tm_core::testing::link_dir;
    let tmp = tm_core::testing::temp_dir("git-rel");
    let root = tmp.join("repo");
    std::fs::create_dir_all(root.join("dir")).unwrap();
    let r = root.to_string_lossy().into_owned();
    assert_eq!(rel(&r, "dir/a.txt").unwrap(), "dir/a.txt");
    assert_eq!(rel(&r, &root.join("dir/../b.txt").to_string_lossy()).unwrap(), "b.txt");
    assert_eq!(rel(&r, "..odd.txt").unwrap(), "..odd.txt");
    for bad in ["../x", ".", "", "/etc/passwd", "dir/../../x"] {
        assert!(rel(&r, bad).is_err(), "{bad}");
    }
    link_dir(&root, &tmp.join("link"));
    assert_eq!(rel(&r, &tmp.join("link/dir/a.txt").to_string_lossy()).unwrap(), "dir/a.txt");
    link_dir(&tmp, &root.join("escape"));
    assert!(rel(&r, "escape/x").is_err()); // a linked folder that leaves the repository
    assert_eq!(rel(&r, "escape").unwrap(), "escape"); // the link itself is a file name inside it
}
