//! Shared helpers for the integration tests: a host that answers the trust dialog per folder, real temporary
//! repositories and a Git service whose helper executable is the `tm-git-helper` test binary.
#![allow(dead_code)]
use serde_json::{json, Value};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;
use tm_core::testing::{make_executable, real_path, temp_dir, MockHost};
use tm_core::Host;
use tm_git::{Askpass, Git, Transport};

pub struct TestHost {
    pub inner: MockHost,
    pub allowed: Mutex<HashSet<String>>,
    pub asked: Mutex<Vec<String>>,
}

impl Host for TestHost {
    fn emit(&self, channel: &str, payload: Value) {
        self.inner.emit(channel, payload)
    }
    fn user_data(&self) -> PathBuf {
        self.inner.user_data()
    }
    fn ask(&self, title: &str, detail: &str, buttons: &[&str]) -> usize {
        self.asked.lock().unwrap().push(detail.to_string());
        assert_eq!(buttons, ["Trust Folder", "Cancel"], "{title}");
        let ok = self.allowed.lock().unwrap().iter().any(|p| detail.ends_with(&format!("Folder: {p}")));
        if ok { 0 } else { 1 }
    }
}

pub fn tmp() -> &'static Path {
    static TMP: OnceLock<PathBuf> = OnceLock::new();
    TMP.get_or_init(|| {
        let d = real_path(&temp_dir("gitint"));
        // no user or system configuration, a fixed identity, Git in English
        for (k, v) in [("GIT_AUTHOR_NAME", "T"), ("GIT_AUTHOR_EMAIL", "t@t"), ("GIT_COMMITTER_NAME", "T"), ("GIT_COMMITTER_EMAIL", "t@t"), ("GIT_CONFIG_NOSYSTEM", "1")] {
            std::env::set_var(k, v);
        }
        std::env::set_var("HOME", &d);
        std::env::set_var("XDG_CONFIG_HOME", &d);
        std::fs::write(d.join(".gitconfig"), "[init]\n\tdefaultBranch = main\n[user]\n\tname = T\n\temail = t@t\n").unwrap();
        d
    })
}

pub fn sh(cwd: &Path, args: &[&str]) -> String {
    tmp();
    let o = Command::new("git").args(args).current_dir(cwd).output().unwrap();
    assert!(o.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).into_owned()
}

pub fn sh_try(cwd: &Path, args: &[&str]) -> bool {
    Command::new("git").args(args).current_dir(cwd).output().unwrap().status.success()
}

pub fn w(repo: &Path, f: &str, text: &str) {
    let p = repo.join(f);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

/// A pre-commit hook; Git for Windows runs hooks with its own `sh`.
pub fn pre_commit(repo: &Path, script: &str) {
    w(repo, ".git/hooks/pre-commit", &format!("#!/bin/sh\n{script}\n"));
    make_executable(&repo.join(".git/hooks/pre-commit"));
}

/// A path for a shell script, where `\` would be an escape.
pub fn slashed(p: &Path) -> String {
    s(p).replace('\\', "/")
}

pub fn r(repo: &Path, f: &str) -> String {
    std::fs::read_to_string(repo.join(f)).unwrap()
}

pub fn new_repo(name: &str) -> PathBuf {
    let d = tmp().join(name);
    std::fs::create_dir(&d).unwrap();
    sh(&d, &["init", "-q", "-b", "main"]);
    d
}

pub fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

pub struct T {
    pub git: Git,
    pub host: TestHost,
}

pub fn git_with(transport: Transport, timeout: Duration, bin: Option<Option<String>>) -> Git {
    let launch = vec![env!("CARGO_BIN_EXE_tm-git-helper").to_string()];
    Git::build(Askpass::with(launch, timeout, tm_core::platform(), transport, tmp().to_path_buf()), bin)
}

impl T {
    pub fn new() -> Self {
        Self::with(git_with(Transport::Auto, Duration::from_secs(120), None))
    }

    pub fn with(git: Git) -> Self {
        let dir = temp_dir("gitint-host");
        T { git, host: TestHost { inner: MockHost::new(dir), allowed: Default::default(), asked: Default::default() } }
    }

    /// A second service sharing nothing but the settings folder and the answers (like a new session).
    pub fn sibling(&self, git: Git) -> T {
        T { git, host: TestHost { inner: MockHost::new(self.host.inner.dir.clone()), allowed: Mutex::new(self.host.allowed.lock().unwrap().clone()), asked: Default::default() } }
    }

    pub fn allow(&self, d: &Path) {
        let real = s(&real_path(d));
        self.host.allowed.lock().unwrap().insert(real);
        assert!(tm_trust::request(&self.host, d, "test"), "trust was not granted");
    }

    pub fn untrust(&self, d: &Path) {
        assert!(tm_trust::revoke(&self.host, d).unwrap());
        self.host.allowed.lock().unwrap().remove(&s(&real_path(d)));
    }

    pub async fn op(&self, name: &str, args: Vec<Value>) -> Result<Value, String> {
        self.git.op(&self.host, name, &args).await.map_err(|e| e.message)
    }

    pub async fn ok(&self, name: &str, args: Vec<Value>) -> Value {
        match self.op(name, args).await {
            Ok(v) => v,
            Err(e) => panic!("{name} failed: {e}"),
        }
    }

    pub async fn err(&self, name: &str, args: Vec<Value>) -> String {
        match self.op(name, args).await {
            Ok(v) => panic!("{name} should have failed, got {v}"),
            Err(e) => e,
        }
    }

    pub fn events(&self, ch: &str) -> Vec<Value> {
        self.host.inner.events_named(ch)
    }
}

pub fn p(path: &Path) -> Value {
    json!(s(path))
}
