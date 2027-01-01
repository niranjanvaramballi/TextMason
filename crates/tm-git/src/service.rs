//! Git integration service. Runs the user's installed `git` with argument arrays (never a shell).
//! Without workspace trust only reads run, with every program a repository's config can name switched off
//! (hooks, fsmonitor, filters, textconv, external diff, submodules). Everything else (staging, blame, all
//! writes) first needs trust (a dialog shown by the host) and then runs with the user's normal config.
//! Pathspecs are literal, revisions and names are validated and file paths must resolve inside the repository.
use crate::askpass::{Askpass, EnvOptions, PromptReq};
use crate::graph::layout_graph;
use crate::locate::{git_install_hint, git_version, read_git_path_setting, GitHit, Locator};
use crate::parse::*;
use crate::paths::{from_git, relative_inside, resolve};
use crate::text::decode;
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tm_core::Host;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::{mpsc, Notify};

const MAX_SHOW: u64 = 32 * 1024 * 1024;
const MAX_OUTPUT: usize = 64 * 1024 * 1024;
const MESSAGES_FILE: &str = "textmason-rebase-messages.json";

macro_rules! sv {
    ($($x:expr),* $(,)?) => { vec![$(String::from($x)),*] };
}

/// A failed Git call. `message` is what the user sees; the flags let callers react.
#[derive(Debug, Clone, Default)]
pub struct GitError {
    pub message: String,
    /// Git could not be found or started.
    pub no_git: bool,
    pub cancelled: bool,
    pub conflict: bool,
    pub stdout: String,
    pub stderr: String,
}

impl GitError {
    fn msg(m: impl Into<String>) -> Self {
        Self { message: m.into(), ..Default::default() }
    }
}

impl From<String> for GitError {
    fn from(m: String) -> Self {
        Self::msg(m)
    }
}

impl From<&str> for GitError {
    fn from(m: &str) -> Self {
        Self::msg(m)
    }
}

pub type R<T = Value> = Result<T, GitError>;

/// git's own message: stderr (or stdout), without hint lines, at most 15 lines.
pub fn git_message(stderr: &str, stdout: &str, code: i32) -> String {
    let pick = if !stderr.trim().is_empty() { stderr.trim() } else if !stdout.trim().is_empty() { stdout.trim() } else { return format!("git exited with code {code}") };
    pick.split('\n').filter(|l| !l.starts_with("hint:")).take(15).collect::<Vec<_>>().join("\n").trim().to_string()
}

fn is_conflict(s: &str) -> bool {
    s.lines().any(|l| l.starts_with("CONFLICT "))
        || ["could not apply", "Resolve all conflicts", "after resolving the conflicts", "fix conflicts and then commit", "unmerged files", "unresolved conflict"].iter().any(|k| s.contains(k))
}

fn format_config() -> Vec<String> {
    sv!["-c", "core.quotepath=off", "-c", "color.ui=false", "-c", "core.pager=cat"]
}

/// A cloned repository's .git/config must not be able to run programs when TextMason only reads it.
fn safe_config() -> Vec<String> {
    let mut c = format_config();
    c.extend(sv![
        "-c",
        "core.fsmonitor=false",
        "-c",
        format!("core.hooksPath={}", if cfg!(windows) { "NUL" } else { "/dev/null" }),
        "-c",
        "protocol.ext.allow=never",
        "-c",
        "core.sshCommand=",
        "-c",
        "diff.external=",
        "-c",
        "log.showSignature=false",
        "-c",
        "gpg.program="
    ]);
    c
}

/// Messages are matched in English, so translations are switched off.
const BASE_ENV: [(&str, &str); 4] = [("GIT_TERMINAL_PROMPT", "0"), ("GIT_LITERAL_PATHSPECS", "1"), ("LC_ALL", "C"), ("LANGUAGE", "")];
const DRIVERS: &str = "^(filter|diff)\\..+\\.(clean|smudge|process|textconv|command)$";

fn display(v: &Value, n: usize) -> String {
    v.as_str().map_or_else(|| v.to_string(), String::from).chars().take(n).collect()
}

fn lower_has(s: &str, needles: &[&str]) -> bool {
    let l = s.to_lowercase();
    needles.iter().any(|n| l.contains(n))
}

#[derive(Default)]
pub enum Title {
    #[default]
    Default,
    Off,
    Text(String),
}

#[derive(Default)]
struct WriteOpts {
    title: Title,
    conflict_ok: bool,
    rebase_todo: Option<String>,
    messages_file: Option<PathBuf>,
    git_dir: Option<PathBuf>,
    input: Option<Vec<u8>>,
    allow_fail: bool,
    env: Vec<(String, String)>,
}

fn text(t: &str) -> Title {
    Title::Text(t.to_string())
}

struct ProcOut {
    code: i32,
    stdout: String,
    stderr: String,
}

#[derive(Default)]
struct ProcOpts {
    config: Vec<String>,
    env: Vec<(String, String)>,
    input: Option<Vec<u8>>,
    title: Option<String>,
    allow_fail: bool,
}

/// Runs blocking host calls (native dialogs) without stalling the async runtime's other tasks.
fn blocking<T>(f: impl FnOnce() -> T) -> T {
    match tokio::runtime::Handle::try_current().map(|h| h.runtime_flavor()) {
        Ok(tokio::runtime::RuntimeFlavor::MultiThread) => tokio::task::block_in_place(f),
        _ => f(),
    }
}

#[cfg(unix)]
fn kill_tree(pid: u32) {
    let group = -(pid as i32);
    // SAFETY: plain signal calls on a process group this service created (process_group(0) at spawn).
    unsafe {
        libc::kill(group, libc::SIGTERM);
    }
    // interactive programs may ignore SIGTERM: escalate if the group is still alive
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(1500)).await;
        // SAFETY: as above; signal 0 only probes.
        unsafe {
            if libc::kill(group, 0) == 0 {
                libc::kill(group, libc::SIGKILL);
            }
        }
    });
}

#[cfg(windows)]
fn kill_tree(pid: u32) {
    let mut c = std::process::Command::new("taskkill");
    std::os::windows::process::CommandExt::creation_flags(&mut c, 0x0800_0000);
    let _ = c.args(["/pid", &pid.to_string(), "/T", "/F"]).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
}

#[cfg(not(any(unix, windows)))]
fn kill_tree(_pid: u32) {}

fn real(p: &str) -> PathBuf {
    std::fs::canonicalize(p).map(|r| PathBuf::from(tm_trust::strip_verbatim(&r.to_string_lossy()))).unwrap_or_else(|_| resolve(Path::new(p)))
}

/// `p` (absolute or relative to `root`) as a repository-relative path with forward slashes; it must resolve
/// inside the repository (symlinks in the folder part are followed, the file itself is not).
pub fn rel(root: &str, p: &str) -> Result<String, String> {
    let abs = resolve(&Path::new(root).join(p));
    let outside = || "Path is outside the repository".to_string();
    let name = abs.file_name().ok_or_else(outside)?;
    let parent = abs.parent().ok_or_else(outside)?;
    let target = real(&parent.to_string_lossy()).join(name);
    let r = relative_inside(&real(root), &target, cfg!(windows)).ok_or_else(outside)?;
    Ok(r.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/"))
}

pub struct Git {
    pub locator: Locator,
    pub askpass: Askpass,
    /// Tests pin the executable; the app looks it up.
    bin: Option<Option<String>>,
    ops: Mutex<HashMap<u64, Arc<Notify>>>,
    op_seq: AtomicU64,
    locks: Mutex<HashMap<PathBuf, Arc<tokio::sync::Mutex<()>>>>,
    neutral: Mutex<HashMap<String, (Instant, Vec<String>)>>,
}

impl Git {
    pub fn new(launch: Vec<String>) -> Self {
        Self::build(Askpass::new(launch, Duration::from_millis(120_000)), None)
    }

    pub fn build(askpass: Askpass, bin: Option<Option<String>>) -> Self {
        Self { locator: Locator::default(), askpass, bin, ops: Default::default(), op_seq: AtomicU64::new(0), locks: Default::default(), neutral: Default::default() }
    }

    fn missing(&self) -> GitError {
        GitError { message: format!("Git was not found. {}", git_install_hint(tm_core::platform())), no_git: true, ..Default::default() }
    }

    pub fn info<H: Host>(&self, host: &H) -> Option<GitHit> {
        match &self.bin {
            Some(b) => b.clone().map(|path| GitHit { path, source: "setting" }),
            None => self.locator.info(|| read_git_path_setting(&host.user_data())),
        }
    }

    fn binary<H: Host>(&self, host: &H) -> R<String> {
        self.info(host).map(|h| h.path).ok_or_else(|| self.missing())
    }

    fn not_started<H: Host>(&self, _host: &H, e: &std::io::Error, cwd: &Path) -> GitError {
        // first: each system has its own error for a program started in a folder that is not there
        if !cwd.is_dir() {
            return GitError::msg(format!("The folder does not exist: {}", cwd.display()));
        }
        if e.kind() == std::io::ErrorKind::NotFound {
            self.locator.invalidate();
            return self.missing();
        }
        GitError::msg(e.to_string())
    }

    fn base_command(&self, bin: &str, cwd: &Path) -> tokio::process::Command {
        let mut c = tokio::process::Command::new(bin);
        c.current_dir(cwd).envs(BASE_ENV).kill_on_drop(true);
        #[cfg(windows)]
        c.creation_flags(0x0800_0000);
        c
    }

    /// Runs git and returns its stdout bytes; used for reads (always with the safe configuration).
    async fn run_bytes<H: Host>(&self, host: &H, cwd: &str, args: Vec<String>, config: &[String]) -> R<Vec<u8>> {
        let bin = self.binary(host)?;
        let mut full = safe_config();
        full.extend_from_slice(config);
        full.extend(args);
        let mut cmd = self.base_command(&bin, Path::new(cwd));
        cmd.env("GIT_OPTIONAL_LOCKS", "0").args(&full).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let out = output_retrying_busy(&mut cmd).await.map_err(|e| self.not_started(host, &e, Path::new(cwd)))?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            let first = err.trim().lines().next().unwrap_or("").to_string();
            return Err(GitError::msg(if first.is_empty() { "git failed".to_string() } else { first }));
        }
        if out.stdout.len() > MAX_OUTPUT {
            return Err("The Git output is too large".into());
        }
        Ok(out.stdout)
    }

    async fn run_cfg<H: Host>(&self, host: &H, cwd: &str, args: Vec<String>, config: &[String]) -> R<String> {
        Ok(String::from_utf8_lossy(&self.run_bytes(host, cwd, args, config).await?).into_owned())
    }

    async fn run<H: Host>(&self, host: &H, cwd: &str, args: Vec<String>) -> R<String> {
        self.run_cfg(host, cwd, args, &[]).await
    }

    /// Spawned git with stdin, progress events and cancellation. Fails unless `allow_fail`.
    async fn proc<H: Host>(&self, host: &H, cwd: &str, args: Vec<String>, o: ProcOpts, mut prompts: Option<&mut mpsc::UnboundedReceiver<PromptReq>>) -> R<ProcOut> {
        let bin = self.binary(host)?;
        let op = self.op_seq.fetch_add(1, Ordering::Relaxed) + 1;
        let cancel = Arc::new(Notify::new());
        let mut full = o.config.clone();
        full.extend(args);
        let mut cmd = self.base_command(&bin, Path::new(cwd));
        cmd.envs(o.env.iter().map(|(k, v)| (k, v))).args(&full).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        #[cfg(unix)]
        cmd.process_group(0);
        let mut child = spawn_retrying_busy(&mut cmd).map_err(|e| self.not_started(host, &e, Path::new(cwd)))?;
        self.ops.lock().unwrap_or_else(|e| e.into_inner()).insert(op, cancel.clone());
        let titled = o.title.is_some();
        if let Some(t) = &o.title {
            host.emit("git:progress", json!({ "op": op, "title": t, "state": "start" }));
        }
        let pid = child.id();
        #[cfg(windows)]
        let job = child.raw_handle().and_then(tm_core::processes::Job::with);
        if let Some(mut stdin) = child.stdin.take() {
            let input = o.input.clone().unwrap_or_default();
            tokio::spawn(async move {
                let _ = stdin.write_all(&input).await;
            });
        }
        let (mut so, mut se) = (child.stdout.take(), child.stderr.take());
        let (mut out_buf, mut err_buf) = (Vec::new(), Vec::new());
        let (mut so_done, mut se_done, mut cancelled) = (false, false, false);
        let (mut b1, mut b2) = ([0u8; 8192], [0u8; 8192]);
        let mut prompts_open = prompts.is_some();
        let status = loop {
            tokio::select! {
                _ = cancel.notified(), if !cancelled => {
                    cancelled = true;
                    // hooks run in Git's sh, whose programs taskkill does not find
                    #[cfg(windows)]
                    if job.as_ref().is_some_and(|j| j.end()) { continue; }
                    if let Some(p) = pid { kill_tree(p); }
                }
                req = async { match prompts.as_mut() { Some(r) => r.recv().await, None => std::future::pending().await } }, if prompts_open => {
                    match req {
                        Some(r) => host.emit("git:askpass", r.payload()),
                        None => prompts_open = false,
                    }
                }
                n = async { match so.as_mut() { Some(s) => s.read(&mut b1).await, None => std::future::pending().await } }, if !so_done => {
                    match n { Ok(n) if n > 0 => out_buf.extend_from_slice(&b1[..n]), _ => so_done = true }
                }
                n = async { match se.as_mut() { Some(s) => s.read(&mut b2).await, None => std::future::pending().await } }, if !se_done => {
                    match n {
                        Ok(n) if n > 0 => {
                            err_buf.extend_from_slice(&b2[..n]);
                            if titled {
                                let chunk = String::from_utf8_lossy(&b2[..n]);
                                if let Some(line) = chunk.split(['\r', '\n']).filter(|l| !l.trim().is_empty()).last() {
                                    host.emit("git:progress", json!({ "op": op, "state": "progress", "text": line.trim() }));
                                }
                            }
                        }
                        _ => se_done = true,
                    }
                }
                st = child.wait(), if so_done && se_done => break st,
            }
        };
        self.ops.lock().unwrap_or_else(|e| e.into_inner()).remove(&op);
        if titled {
            host.emit("git:progress", json!({ "op": op, "state": "end" }));
        }
        if cancelled {
            return Err(GitError { message: "Cancelled".into(), cancelled: true, ..Default::default() });
        }
        let code = status.map_err(|e| GitError::msg(e.to_string()))?.code().unwrap_or(-1);
        let (stdout, stderr) = (String::from_utf8_lossy(&out_buf).into_owned(), String::from_utf8_lossy(&err_buf).into_owned());
        if code == 0 || o.allow_fail {
            return Ok(ProcOut { code, stdout, stderr });
        }
        Err(GitError { message: git_message(&stderr, &stdout, code), conflict: is_conflict(&format!("{stdout}\n{stderr}")), stdout, stderr, ..Default::default() })
    }

    pub fn cancel(&self, op: u64) -> bool {
        let k = self.ops.lock().unwrap_or_else(|e| e.into_inner()).get(&op).cloned();
        k.map(|n| n.notify_one()).is_some()
    }

    // ---- workspace trust
    fn trusted<H: Host>(&self, host: &H, root: &str) -> bool {
        tm_trust::is_trusted(host, Path::new(root))
    }

    fn gate<H: Host>(&self, host: &H, root: &str, reason: &str) -> R<()> {
        if blocking(|| tm_trust::request(host, Path::new(root), reason)) {
            Ok(())
        } else {
            Err(format!("[untrusted] This needs you to trust the repository first: {root}").into())
        }
    }

    /// Untrusted reads: `-c <driver>=` for every filter/diff program the repository's own config names (an empty value turns it off).
    async fn neutral_config<H: Host>(&self, host: &H, root: &str) -> R<Vec<String>> {
        if self.trusted(host, root) {
            return Ok(vec![]);
        }
        if let Some((at, args)) = self.neutral.lock().unwrap_or_else(|e| e.into_inner()).get(root) {
            if at.elapsed() < Duration::from_secs(3) {
                return Ok(args.clone());
            }
        }
        let out = self.run(host, root, sv!["config", "--local", "--includes", "--get-regexp", DRIVERS]).await.unwrap_or_default();
        let keys: Vec<&str> = out.split('\n').filter(|l| !l.is_empty()).map(|l| l.split(' ').next().unwrap_or("")).collect();
        if keys.iter().any(|k| k.contains('=')) {
            return Err("[untrusted] This repository's configuration can only be read after you trust it.".into());
        }
        let args: Vec<String> = keys.iter().flat_map(|k| sv!["-c", format!("{k}=")]).collect();
        self.neutral.lock().unwrap_or_else(|e| e.into_inner()).insert(root.to_string(), (Instant::now(), args.clone()));
        Ok(args)
    }

    /// Write operations on one repository run one at a time.
    async fn locked<T>(&self, root: &str, f: impl std::future::Future<Output = T>) -> T {
        let key = real(root);
        let m = self.locks.lock().unwrap_or_else(|e| e.into_inner()).entry(key.clone()).or_default().clone();
        let guard = m.lock().await;
        let r = f.await;
        drop(guard);
        drop(m);
        let mut l = self.locks.lock().unwrap_or_else(|e| e.into_inner());
        if l.get(&key).is_some_and(|e| Arc::strong_count(e) == 1) {
            l.remove(&key);
        }
        r
    }

    /// A repository-changing operation: needs trust; runs with the user's config, askpass and progress.
    async fn write<H: Host>(&self, host: &H, root: &str, args: Vec<String>, o: WriteOpts) -> R<Value> {
        self.gate(host, root, &format!("TextMason is about to run \"git {}\" here.", args.first().map_or("", String::as_str)))?;
        let title = match &o.title {
            Title::Default => Some(format!("git {}", args.first().map_or("", String::as_str))),
            Title::Off => None,
            Title::Text(t) => Some(t.clone()),
        };
        self.locked(root, async {
            let mut pass = self.askpass.env(EnvOptions { rebase_todo: o.rebase_todo.as_deref(), messages_file: o.messages_file.as_deref(), git_dir: o.git_dir.as_deref() }).await?;
            let mut env = vec![("GIT_EDITOR".to_string(), ":".to_string())];
            env.extend(o.env.clone());
            env.extend(pass.env.clone());
            let r = self.proc(host, root, args.clone(), ProcOpts { config: format_config(), env, input: o.input.clone(), title, allow_fail: o.allow_fail }, Some(&mut pass.prompts)).await;
            drop(pass);
            match r {
                Ok(p) => Ok(json!({ "ok": p.code == 0, "conflict": false, "code": p.code, "output": format!("{}{}", p.stdout, p.stderr).trim(), "stdout": p.stdout, "stderr": p.stderr })),
                Err(e) if o.conflict_ok && e.conflict => Ok(json!({ "ok": false, "conflict": true, "output": format!("{}{}", e.stdout, e.stderr).trim() })),
                Err(e) => Err(e),
            }
        })
        .await
    }

    async fn w<H: Host>(&self, host: &H, root: &str, args: Vec<String>, title: Title) -> R<Value> {
        self.write(host, root, args, WriteOpts { title, ..Default::default() }).await
    }

    async fn w_conflict<H: Host>(&self, host: &H, root: &str, args: Vec<String>, title: &str) -> R<Value> {
        self.write(host, root, args, WriteOpts { title: text(title), conflict_ok: true, ..Default::default() }).await
    }

    // ---- validation
    async fn git_dir<H: Host>(&self, host: &H, root: &str) -> R<PathBuf> {
        let out = self.run(host, root, sv!["rev-parse", "--absolute-git-dir"]).await?;
        Ok(resolve(&Path::new(root).join(out.trim())))
    }

    async fn current_branch<H: Host>(&self, host: &H, root: &str) -> Option<String> {
        self.run(host, root, sv!["symbolic-ref", "--short", "-q", "HEAD"]).await.ok().map(|b| b.trim().to_string())
    }

    async fn tracking_of<H: Host>(&self, host: &H, root: &str, branch: Option<&str>) -> R<Tracking> {
        match branch {
            Some(b) => Ok(parse_tracking(&self.run(host, root, sv!["for-each-ref", format!("--format={TRACK_FORMAT}"), format!("refs/heads/{b}")]).await?)),
            None => Ok(Tracking { upstream: None, ahead: 0, behind: 0, gone: false }),
        }
    }

    async fn ref_exists<H: Host>(&self, host: &H, root: &str, r: &str) -> bool {
        self.run(host, root, sv!["show-ref", "--verify", "-q", r]).await.is_ok()
    }

    async fn remotes_of<H: Host>(&self, host: &H, root: &str) -> R<Vec<Remote>> {
        Ok(parse_remotes(&self.run(host, root, sv!["remote", "-v"]).await?))
    }

    fn in_progress(dir: &Path) -> Option<&'static str> {
        let has = |f: &str| dir.join(f).exists();
        if has("rebase-merge") || has("rebase-apply") {
            Some("rebase")
        } else if has("MERGE_HEAD") {
            Some("merge")
        } else if has("CHERRY_PICK_HEAD") {
            Some("cherry-pick")
        } else if has("REVERT_HEAD") {
            Some("revert")
        } else {
            None
        }
    }

    // ---- reads
    /// Repository top-level for a folder or file, or None when it is not in a repository.
    pub async fn root<H: Host>(&self, host: &H, p: &str) -> R<Value> {
        let path = Path::new(p);
        let dir = match std::fs::metadata(path) {
            Ok(m) if m.is_dir() => path.to_path_buf(),
            Ok(_) => path.parent().map(Path::to_path_buf).unwrap_or_default(),
            Err(_) => return Ok(Value::Null),
        };
        match self.run(host, &dir.to_string_lossy(), sv!["rev-parse", "--show-toplevel"]).await {
            Ok(out) => Ok(json!(from_git(out.trim()).to_string_lossy())),
            Err(e) if e.no_git => Err(e),
            Err(_) => Ok(Value::Null),
        }
    }

    pub async fn status<H: Host>(&self, host: &H, root: &str) -> R<Value> {
        let config = self.neutral_config(host, root).await?;
        let subs = if !config.is_empty() || !self.trusted(host, root) { sv!["--ignore-submodules=all"] } else { vec![] };
        let mut args = sv!["status", "--porcelain=v1", "-z", "-unormal"];
        args.extend(subs);
        let branch_of = async {
            if let Ok(b) = self.run(host, root, sv!["symbolic-ref", "--short", "-q", "HEAD"]).await {
                return b;
            }
            match self.run(host, root, sv!["rev-parse", "--short", "HEAD"]).await {
                Ok(h) => format!("(detached {})", h.trim()),
                Err(_) => "(no branch)".into(),
            }
        };
        let (out, branch, dir, head) = tokio::join!(self.run_cfg(host, root, args, &config), branch_of, self.git_dir(host, root), self.current_branch(host, root));
        let out = out?;
        let track = match self.tracking_of(host, root, head.as_deref()).await {
            Ok(t) => t,
            Err(_) => self.tracking_of(host, root, None).await?,
        };
        Ok(json!({
            "branch": branch.trim(), "files": parse_status_z(&out),
            "upstream": track.upstream, "ahead": track.ahead, "behind": track.behind, "gone": track.gone,
            "detached": head.is_none(), "state": dir.ok().and_then(|d| Self::in_progress(&d)),
        }))
    }

    /// File text at a revision ('HEAD', a hash, a branch) or merge stage (1 base, 2 ours, 3 theirs); null when absent.
    pub async fn show<H: Host>(&self, host: &H, root: &str, revision: &Value, file: &str, stage: &Value) -> R<Value> {
        let spec = if stage.is_null() { format!("{}:{}", rev(revision)?, rel(root, file)?) } else { format!(":{}:{}", stage_no(stage)?, rel(root, file)?) };
        let attempt = async {
            let size: u64 = self.run(host, root, sv!["cat-file", "-s", &spec]).await?.trim().parse().unwrap_or(0);
            if size > MAX_SHOW {
                return Err(GitError::msg(format!("File is too large to compare from Git ({} MB)", (size as f64 / 1_048_576.0).round())));
            }
            let buf = self.run_bytes(host, root, sv!["cat-file", "blob", &spec], &[]).await?;
            if buf.iter().take(8000).any(|b| *b == 0) {
                return Err("Binary file: Git revisions of binary files cannot be compared as text".into());
            }
            Ok(json!(decode(&buf)))
        };
        match attempt.await {
            Err(e) if lower_has(&e.message, &["exists on disk, but not in", "does not exist", "bad revision", "invalid object", "not a valid object name"]) || (e.message.to_lowercase().contains("path ") && e.message.to_lowercase().contains("is in the index, but not at stage")) => Ok(Value::Null),
            other => other,
        }
    }

    pub async fn log<H: Host>(&self, host: &H, root: &str, file: Option<&str>, max: &Value) -> R<Value> {
        let n = max.as_f64().filter(|n| *n != 0.0 && !n.is_nan()).unwrap_or(200.0).clamp(1.0, 5000.0) as u64;
        let mut args = sv!["log", "-z", format!("--max-count={n}"), format!("--format={LOG_FORMAT}")];
        if let Some(f) = file {
            args.extend(sv!["--follow", "--", rel(root, f)?]);
        }
        match self.run(host, root, args).await {
            Ok(o) => Ok(json!(parse_log(&o))),
            Err(e) if lower_has(&e.message, &["does not have any commits"]) => Ok(json!([])),
            Err(e) => Err(e),
        }
    }

    pub async fn branches<H: Host>(&self, host: &H, root: &str) -> R<Value> {
        Ok(json!(parse_branches(&self.run(host, root, sv!["branch", "-a", format!("--format={BRANCH_FORMAT}")]).await?)))
    }

    pub async fn diff_names<H: Host>(&self, host: &H, root: &str, a: &Value, b: &Value) -> R<Value> {
        let args = sv!["diff", "--name-status", "-z", "-M", "--no-textconv", "--no-ext-diff", "--ignore-submodules=all", rev(a)?, rev(b)?, "--"];
        Ok(json!(parse_name_status_z(&self.run(host, root, args).await?)))
    }

    /// Staging runs the repository's clean filters, so it needs trust.
    pub async fn stage<H: Host>(&self, host: &H, root: &str, files: &[String]) -> R<Value> {
        let list = files.iter().map(|f| rel(root, f)).collect::<Result<Vec<_>, _>>()?;
        if !list.is_empty() {
            let mut a = sv!["add", "--"];
            a.extend(list);
            self.w(host, root, a, Title::Off).await?;
        }
        Ok(json!(true))
    }

    pub async fn unstage<H: Host>(&self, host: &H, root: &str, files: &[String]) -> R<Value> {
        let list = files.iter().map(|f| rel(root, f)).collect::<Result<Vec<_>, _>>()?;
        if list.is_empty() {
            return Ok(json!(true));
        }
        let has_head = self.run(host, root, sv!["rev-parse", "--verify", "-q", "HEAD"]).await.is_ok();
        // no commits yet: nothing to restore from
        let mut a = if has_head { sv!["restore", "--staged", "--"] } else { sv!["rm", "--cached", "-q", "--"] };
        a.extend(list);
        self.w(host, root, a, Title::Off).await?;
        Ok(json!(true))
    }

    // ---- commit and sync
    pub async fn commit<H: Host>(&self, host: &H, root: &str, o: &Value) -> R<Value> {
        let msg = sval(o.get("message"));
        let (amend, signoff, all) = (flag(o, "amend"), flag(o, "signoff"), flag(o, "all"));
        if msg.trim().is_empty() && !amend {
            return Err("Type a commit message first.".into());
        }
        if all {
            self.w(host, root, sv!["add", "-A"], Title::Off).await?;
        }
        let mut args = sv!["commit", "--cleanup=strip"];
        if amend {
            args.push("--amend".into());
        }
        if signoff {
            args.push("--signoff".into());
        }
        args.push(if msg.trim().is_empty() { "--no-edit" } else { "--file=-" }.into());
        let input = (!msg.trim().is_empty()).then(|| msg.clone().into_bytes());
        self.write(host, root, args, WriteOpts { title: text(if amend { "Amending commit" } else { "Committing" }), input, ..Default::default() }).await
    }

    pub async fn fetch<H: Host>(&self, host: &H, root: &str, o: &Value) -> R<Value> {
        let mut args = sv!["fetch", "--progress"];
        if flag(o, "prune") {
            args.push("--prune".into());
        }
        if flag(o, "all") {
            args.push("--all".into());
        } else if let Some(r) = opt(o.get("remote")) {
            args.push(remote_name(&r)?);
        }
        self.w(host, root, args, text("Fetching")).await
    }

    pub async fn pull<H: Host>(&self, host: &H, root: &str, o: &Value) -> R<Value> {
        self.w_conflict(host, root, sv!["pull", "--progress", if flag(o, "rebase") { "--rebase" } else { "--no-rebase" }], "Pulling").await
    }

    pub async fn push<H: Host>(&self, host: &H, root: &str, o: &Value) -> R<Value> {
        let Some(branch) = self.current_branch(host, root).await else { return Err("HEAD is detached: check out a branch to push it.".into()) };
        let t = self.tracking_of(host, root, Some(&branch)).await?;
        let mut args = sv!["push", "--progress"];
        if flag(o, "force") {
            args.push("--force-with-lease".into());
        }
        if flag(o, "tags") {
            args.push("--follow-tags".into());
        }
        let set_upstream = flag(o, "setUpstream");
        if t.upstream.is_none() || set_upstream || t.gone {
            let rs = self.remotes_of(host, root).await?;
            let name = match opt(o.get("remote")) {
                Some(r) => Some(remote_name(&r)?),
                None => rs.iter().find(|r| r.name == "origin").or(rs.first()).map(|r| r.name.clone()),
            };
            let Some(name) = name else { return Err("This repository has no remote. Add one with \"Git: Add Remote…\".".into()) };
            args.extend(sv!["--set-upstream", name, format!("refs/heads/{branch}:refs/heads/{branch}")]);
        }
        let title = if t.upstream.is_some() && !set_upstream { "Pushing".to_string() } else { format!("Publishing {branch}") };
        self.w(host, root, args, Title::Text(title)).await
    }

    pub async fn tracking<H: Host>(&self, host: &H, root: &str) -> R<Value> {
        let b = self.current_branch(host, root).await;
        Ok(json!(self.tracking_of(host, root, b.as_deref()).await?))
    }

    pub async fn remotes<H: Host>(&self, host: &H, root: &str) -> R<Value> {
        Ok(json!(self.remotes_of(host, root).await?))
    }

    // ---- branches
    pub async fn branch_create<H: Host>(&self, host: &H, root: &str, name: &Value, from: &Value, o: &Value) -> R<Value> {
        let checkout = o.get("checkout").map_or(true, truthy);
        let mut args = if checkout { sv!["switch", "-c", ref_name(name)?] } else { sv!["branch", ref_name(name)?] };
        if let Some(f) = opt(Some(from)) {
            args.push(rev_str(&f)?);
        }
        self.w(host, root, args, Title::Text(format!("Creating {}", sval(Some(name))))).await
    }

    pub async fn checkout<H: Host>(&self, host: &H, root: &str, r: &Value) -> R<Value> {
        let reference = rev(r)?;
        let t = |n: &str| Title::Text(format!("Switching to {n}"));
        if self.ref_exists(host, root, &format!("refs/heads/{reference}")).await {
            return self.w(host, root, sv!["switch", &reference], t(&reference)).await;
        }
        if self.ref_exists(host, root, &format!("refs/remotes/{reference}")).await {
            let local = reference.split_once('/').map_or(reference.as_str(), |(_, l)| l).to_string();
            if self.ref_exists(host, root, &format!("refs/heads/{local}")).await {
                return self.w(host, root, sv!["switch", &local], t(&local)).await;
            }
            return self.w(host, root, sv!["switch", "-c", ref_name(&json!(local))?, "--track", &reference], t(&local)).await;
        }
        self.w(host, root, sv!["switch", "--detach", &reference], Title::Text(format!("Checking out {reference}"))).await
    }

    pub async fn branch_rename<H: Host>(&self, host: &H, root: &str, from: &Value, to: &Value) -> R<Value> {
        self.w(host, root, sv!["branch", "-m", ref_name(from)?, ref_name(to)?], text("Renaming branch")).await
    }

    pub async fn branch_delete<H: Host>(&self, host: &H, root: &str, name: &Value, force: bool) -> R<Value> {
        self.w(host, root, sv!["branch", if force { "-D" } else { "-d" }, ref_name(name)?], Title::Text(format!("Deleting {}", sval(Some(name))))).await
    }

    // ---- merge, rebase, cherry-pick, revert
    pub async fn merge<H: Host>(&self, host: &H, root: &str, r: &Value, o: &Value) -> R<Value> {
        let mut args = sv!["merge", "--no-edit"];
        if flag(o, "noFf") {
            args.push("--no-ff".into());
        }
        args.push(rev(r)?);
        self.w_conflict(host, root, args, &format!("Merging {}", sval(Some(r)))).await
    }

    pub async fn rebase<H: Host>(&self, host: &H, root: &str, onto: &Value) -> R<Value> {
        self.w_conflict(host, root, sv!["rebase", rev(onto)?], &format!("Rebasing onto {}", sval(Some(onto)))).await
    }

    /// Commits that an interactive rebase onto `base` would replay, oldest first.
    pub async fn rebase_plan<H: Host>(&self, host: &H, root: &str, base: &Value) -> R<Value> {
        let args = sv!["log", "-z", "--reverse", "--no-merges", format!("--format={LOG_FORMAT}"), format!("{}..HEAD", rev(base)?)];
        Ok(json!(parse_log(&self.run(host, root, args).await?)))
    }

    /// Interactive rebase: items `[{action, hash, subject}]` in the new order; messages `{hash: text}` for reword.
    pub async fn rebase_interactive<H: Host>(&self, host: &H, root: &str, base: &Value, items: &Value, messages: &Value) -> R<Value> {
        let todo = build_todo(items)?;
        let dir = self.git_dir(host, root).await?;
        let file = dir.join(MESSAGES_FILE);
        let keep: Map<String, Value> = messages
            .as_object()
            .map(|m| m.iter().filter(|(h, v)| (7..=64).contains(&h.len()) && h.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) && v.as_str().is_some_and(|s| !s.trim().is_empty())).map(|(h, v)| (h.clone(), v.clone())).collect())
            .unwrap_or_default();
        std::fs::write(&file, Value::Object(keep).to_string()).map_err(|e| format!("Cannot write the reword messages: {e}"))?;
        let result = async {
            let args = sv!["rebase", "-i", rev(base)?];
            self.write(host, root, args, WriteOpts { title: text("Interactive rebase"), conflict_ok: true, rebase_todo: Some(todo), messages_file: Some(file.clone()), git_dir: Some(dir.clone()), ..Default::default() }).await
        }
        .await;
        if Self::in_progress(&dir).is_none() {
            let _ = std::fs::remove_file(&file);
        }
        result
    }

    /// continue / skip / abort the merge, rebase, cherry-pick or revert in progress.
    pub async fn sequencer<H: Host>(&self, host: &H, root: &str, kind: &Value, action: &Value) -> R<Value> {
        let kind = one_of(kind, &["merge", "rebase", "cherry-pick", "revert"], "operation")?;
        let action = one_of(action, if kind == "merge" { &["continue", "abort"][..] } else { &["continue", "skip", "abort"][..] }, "action")?;
        let dir = self.git_dir(host, root).await?;
        let file = dir.join(MESSAGES_FILE);
        let reword = kind == "rebase" && file.exists();
        let result = self
            .write(host, root, sv![&kind, format!("--{action}")], WriteOpts { title: Title::Text(format!("{kind} --{action}")), conflict_ok: action != "abort", messages_file: reword.then(|| file.clone()), git_dir: Some(dir.clone()), ..Default::default() })
            .await;
        if reword && Self::in_progress(&dir).is_none() {
            let _ = std::fs::remove_file(&file);
        }
        result
    }

    pub async fn cherry_pick<H: Host>(&self, host: &H, root: &str, hash: &Value) -> R<Value> {
        self.w_conflict(host, root, sv!["cherry-pick", rev(hash)?], "Cherry-picking").await
    }

    pub async fn revert<H: Host>(&self, host: &H, root: &str, hash: &Value) -> R<Value> {
        self.w_conflict(host, root, sv!["revert", "--no-edit", rev(hash)?], "Reverting").await
    }

    pub async fn reset<H: Host>(&self, host: &H, root: &str, mode: &Value, r: &Value) -> R<Value> {
        let mode = one_of(mode, &["soft", "mixed", "hard"], "reset mode")?;
        let target = if r.is_null() { "HEAD".to_string() } else { rev(r)? };
        self.w(host, root, sv!["reset", format!("--{mode}"), target], Title::Text(format!("Reset --{mode}"))).await
    }

    // ---- stash
    pub async fn stash_push<H: Host>(&self, host: &H, root: &str, o: &Value) -> R<Value> {
        let mut args = sv!["stash", "push"];
        if flag(o, "includeUntracked") {
            args.push("--include-untracked".into());
        }
        let m = sval(o.get("message"));
        if !m.trim().is_empty() {
            args.extend(sv!["-m", m.trim()]);
        }
        // stash -u uses pathspec magic internally
        self.write(host, root, args, WriteOpts { title: text("Stashing"), env: vec![("GIT_LITERAL_PATHSPECS".into(), "0".into())], ..Default::default() }).await
    }

    pub async fn stash_list<H: Host>(&self, host: &H, root: &str) -> R<Value> {
        Ok(json!(parse_stash_list(&self.run(host, root, sv!["stash", "list", "-z", format!("--format={STASH_FORMAT}")]).await?)))
    }

    pub async fn stash_apply<H: Host>(&self, host: &H, root: &str, index: &Value, o: &Value) -> R<Value> {
        let pop = flag(o, "pop");
        self.w_conflict(host, root, sv!["stash", if pop { "pop" } else { "apply" }, stash_ref(index)?], if pop { "Popping stash" } else { "Applying stash" }).await
    }

    pub async fn stash_drop<H: Host>(&self, host: &H, root: &str, index: &Value) -> R<Value> {
        self.w(host, root, sv!["stash", "drop", stash_ref(index)?], text("Dropping stash")).await
    }

    // ---- tags and remotes
    pub async fn tags<H: Host>(&self, host: &H, root: &str) -> R<Value> {
        Ok(json!(parse_tags(&self.run(host, root, sv!["for-each-ref", "--sort=-creatordate", format!("--format={TAG_FORMAT}"), "refs/tags"]).await?)))
    }

    pub async fn tag_create<H: Host>(&self, host: &H, root: &str, name: &Value, r: &Value, message: &Value) -> R<Value> {
        let m = sval(Some(message));
        let target = if r.is_null() { "HEAD".to_string() } else { rev(r)? };
        let args = if m.trim().is_empty() { sv!["tag", ref_name(name)?, target] } else { sv!["tag", "-a", ref_name(name)?, "-m", m.trim(), target] };
        self.w(host, root, args, Title::Text(format!("Tagging {}", sval(Some(name))))).await
    }

    pub async fn tag_delete<H: Host>(&self, host: &H, root: &str, name: &Value) -> R<Value> {
        self.w(host, root, sv!["tag", "-d", ref_name(name)?], Title::Text(format!("Deleting tag {}", sval(Some(name))))).await
    }

    pub async fn tag_push<H: Host>(&self, host: &H, root: &str, name: &Value, remote: &Value) -> R<Value> {
        let remote = if remote.is_null() { "origin".to_string() } else { remote_name(&sval(Some(remote)))? };
        self.w(host, root, sv!["push", "--progress", remote, format!("refs/tags/{}", ref_name(name)?)], Title::Text(format!("Pushing tag {}", sval(Some(name))))).await
    }

    pub async fn remote_add<H: Host>(&self, host: &H, root: &str, name: &Value, u: &Value) -> R<Value> {
        self.w(host, root, sv!["remote", "add", "--", remote_name(&sval(Some(name)))?, url(u)?], Title::Off).await
    }

    pub async fn remote_remove<H: Host>(&self, host: &H, root: &str, name: &Value) -> R<Value> {
        self.w(host, root, sv!["remote", "remove", remote_name(&sval(Some(name)))?], Title::Off).await
    }

    pub async fn remote_rename<H: Host>(&self, host: &H, root: &str, from: &Value, to: &Value) -> R<Value> {
        self.w(host, root, sv!["remote", "rename", remote_name(&sval(Some(from)))?, remote_name(&sval(Some(to)))?], Title::Off).await
    }

    // ---- working tree
    pub async fn clean_preview<H: Host>(&self, host: &H, root: &str) -> R<Value> {
        Ok(json!(parse_clean_preview(&self.run(host, root, sv!["clean", "-n", "-d"]).await?)))
    }

    /// Remove the given untracked paths; resolves with the paths that are really gone.
    pub async fn clean<H: Host>(&self, host: &H, root: &str, paths: &[String]) -> R<Value> {
        let list = paths.iter().map(|p| Ok(rel(root, p)? + if p.ends_with(['/', '\\']) { "/" } else { "" })).collect::<Result<Vec<String>, String>>()?;
        if list.is_empty() {
            return Ok(json!({ "ok": true, "removed": [] }));
        }
        let mut args = sv!["clean", "-f", "-d", "--"];
        args.extend(list.clone());
        self.w(host, root, args, text("Removing untracked files")).await?;
        let left: HashSet<String> = parse_clean_preview(&self.run(host, root, sv!["clean", "-n", "-d"]).await?).into_iter().collect();
        Ok(json!({ "ok": true, "removed": list.into_iter().filter(|p| !left.contains(p)).collect::<Vec<_>>() }))
    }

    /// Discard working-tree changes: tracked files go back to the index version; untracked files and folders are deleted.
    pub async fn discard<H: Host>(&self, host: &H, root: &str, files: &[String]) -> R<Value> {
        let list = files.iter().map(|f| rel(root, f)).collect::<Result<Vec<_>, _>>()?;
        if list.is_empty() {
            return Ok(json!({ "ok": true, "restored": [], "removed": [] }));
        }
        self.gate(host, root, "TextMason is about to discard changes here.")?;
        let mut args = sv!["status", "--porcelain=v1", "-z", "-unormal", "--"];
        args.extend(list.clone());
        let st = parse_status_z(&self.run(host, root, args).await?);
        let untracked: Vec<String> = st.iter().filter(|f| f.untracked).map(|f| f.path.trim_end_matches('/').to_string()).collect();
        let tracked: Vec<String> = list.iter().filter(|f| !untracked.contains(f) && st.iter().any(|s| !s.untracked && (s.path == **f || s.path.starts_with(&format!("{f}/"))))).cloned().collect();
        if !tracked.is_empty() {
            let mut a = sv!["restore", "--worktree", "--"];
            a.extend(tracked.clone());
            self.w(host, root, a, text("Discarding changes")).await?;
        }
        if !untracked.is_empty() {
            let mut a = sv!["clean", "-f", "-d", "-q", "--"];
            a.extend(untracked.clone());
            self.w(host, root, a, text("Discarding changes")).await?;
        }
        let removed: Vec<&String> = untracked.iter().filter(|p| !Path::new(root).join(p).exists()).collect();
        Ok(json!({ "ok": true, "restored": tracked, "removed": removed }))
    }

    /// Clone `u` into parent/name. Returns its path; the new repository is not trusted until the user says so.
    pub async fn clone_repo<H: Host>(&self, host: &H, u: &Value, parent: &str, name: &Value) -> R<Value> {
        let u = url(u)?;
        let leaf = match opt(Some(name)).filter(|n| !n.is_empty()) {
            Some(n) => n.rsplit(['/', '\\']).next().unwrap_or("").to_string(),
            None => {
                let trimmed = u.trim_end_matches(['/', '\\']);
                let base = trimmed.rsplit(if cfg!(windows) { &['/', '\\'][..] } else { &['/'][..] }).next().unwrap_or("");
                let base = base.strip_suffix(".git").unwrap_or(base);
                if base.is_empty() { "repo".to_string() } else { base.to_string() }
            }
        };
        let target = resolve(&Path::new(parent).join(&leaf));
        if std::fs::read_dir(&target).is_ok_and(|mut d| d.next().is_some()) {
            return Err(format!("The folder already exists and is not empty: {}", target.display()).into());
        }
        let dir = target.parent().map(Path::to_path_buf).unwrap_or_default();
        std::fs::create_dir_all(&dir).map_err(|e| format!("Cannot create {}: {e}", dir.display()))?;
        let mut pass = self.askpass.env(EnvOptions::default()).await?;
        let mut env = vec![("GIT_EDITOR".to_string(), ":".to_string())];
        env.extend(pass.env.clone());
        let r = self.proc(host, &dir.to_string_lossy(), sv!["clone", "--progress", "--", &u, target.to_string_lossy()], ProcOpts { config: format_config(), env, title: Some("Cloning".into()), ..Default::default() }, Some(&mut pass.prompts)).await;
        drop(pass);
        r?;
        Ok(json!(target.to_string_lossy()))
    }

    pub async fn init<H: Host>(&self, host: &H, dir: &str) -> R<Value> {
        std::fs::create_dir_all(dir).map_err(|e| format!("Cannot create {dir}: {e}"))?;
        self.proc(host, dir, sv!["init"], ProcOpts { config: format_config(), ..Default::default() }, None).await?;
        self.root(host, dir).await
    }

    // ---- history views
    /// Blame of the file (or of `contents`, the editor's current text) with full commit messages for hovers.
    /// Needs trust: blame runs filters and textconv.
    pub async fn blame<H: Host>(&self, host: &H, root: &str, file: &str, contents: Option<&str>) -> R<Value> {
        let r = rel(root, file)?;
        self.gate(host, root, "TextMason is about to run \"git blame\" here.")?;
        let mut args = sv!["blame", "--porcelain"];
        if contents.is_some() {
            args.extend(sv!["--contents", "-"]);
        }
        args.extend(sv!["--", r]);
        let out = self.proc(host, root, args, ProcOpts { config: format_config(), input: contents.map(|t| t.as_bytes().to_vec()), ..Default::default() }, None).await?.stdout;
        let lines = parse_blame(&out);
        let mut hashes: Vec<String> = Vec::new();
        for l in &lines {
            if !hashes.contains(&l.hash) && !l.hash.bytes().all(|b| b == b'0') {
                hashes.push(l.hash.clone());
            }
        }
        let messages = if hashes.is_empty() {
            Default::default()
        } else {
            let mut a = sv!["show", "-s", "-z", "--format=%H%x00%B"];
            a.extend(hashes);
            parse_messages(&self.proc(host, root, a, ProcOpts { config: format_config(), ..Default::default() }, None).await?.stdout)
        };
        Ok(json!({ "lines": lines, "messages": messages }))
    }

    /// Commit graph: newest first, with lane layout.
    pub async fn graph<H: Host>(&self, host: &H, root: &str, o: &Value) -> R<Value> {
        let n = o.get("max").and_then(Value::as_f64).filter(|n| *n != 0.0).unwrap_or(400.0).clamp(1.0, 5000.0) as u64;
        let all = o.get("all").map_or(true, truthy);
        let mut args = sv!["log", "-z", "--topo-order", format!("--max-count={n}"), format!("--format={GRAPH_FORMAT}")];
        if all {
            args.push("--all".into());
        }
        let commits = match self.run(host, root, args).await {
            Ok(out) => parse_graph_log(&out),
            Err(e) if lower_has(&e.message, &["does not have any commits"]) => return Ok(json!([])),
            Err(e) => return Err(e),
        };
        let rows = layout_graph(commits.iter().map(|c| (c.hash.as_str(), c.parents.as_slice())));
        let merged: Vec<Value> = commits
            .iter()
            .zip(rows)
            .map(|(c, r)| {
                let mut v = json!(c);
                if let (Some(m), Value::Object(extra)) = (v.as_object_mut(), json!(r)) {
                    m.extend(extra);
                }
                v
            })
            .collect();
        Ok(json!(merged))
    }

    /// "Run Git Command…": an argument array (no shell) in a trusted repository; never fails for a git failure.
    pub async fn raw<H: Host>(&self, host: &H, root: &str, args: &Value) -> R<Value> {
        let list: Option<Vec<String>> = args.as_array().filter(|a| !a.is_empty()).and_then(|a| a.iter().map(|x| x.as_str().filter(|s| !s.contains('\0')).map(String::from)).collect());
        let Some(list) = list else { return Err("Invalid Git command".into()) };
        if let Some(why) = tty_only_reason(&list) {
            return Err(format!("[tty] {why} Run it in the terminal instead.").into());
        }
        if let Some(refused) = raw_refusal(&list) {
            return Err(format!("[refused] {refused}").into());
        }
        let sub = list.iter().find(|a| !a.starts_with('-')).cloned().unwrap_or_default();
        if self.run(host, root, sv!["config", "--get", format!("alias.{sub}")]).await.is_ok() {
            return Err(format!("[refused] \"{sub}\" is a Git alias; aliases cannot be run from TextMason.").into());
        }
        self.write(host, root, list, WriteOpts { title: Title::Text(format!("git {sub}")), allow_fail: true, ..Default::default() }).await
    }

    /// IPC entry point for `git:op`: only named operations.
    pub async fn op<H: Host>(&self, host: &H, name: &str, args: &[Value]) -> R<Value> {
        let a = |i: usize| args.get(i).unwrap_or(&Value::Null);
        let s = |i: usize| -> R<String> { a(i).as_str().map(String::from).ok_or_else(|| GitError::msg(format!("Argument {} must be a string", i + 1))) };
        let list = |i: usize| -> Vec<String> { a(i).as_array().map(|l| l.iter().map(|x| sval(Some(x))).collect()).unwrap_or_default() };
        if !OPS.contains(&name) {
            return Err(format!("Unknown Git operation: {}", name.chars().take(40).collect::<String>()).into());
        }
        let root = if name == "clone" || name == "init" || name == "cancel" { String::new() } else { s(0)? };
        let root = root.as_str();
        match name {
            "cancel" => Ok(json!(self.cancel(a(0).as_u64().unwrap_or(0)))),
            "root" => Box::pin(self.root(host, root)).await,
            "status" => Box::pin(self.status(host, root)).await,
            "show" => Box::pin(self.show(host, root, a(1), &s(2)?, a(3))).await,
            "log" => Box::pin(self.log(host, root, a(1).as_str(), a(2))).await,
            "branches" => Box::pin(self.branches(host, root)).await,
            "diffNames" => Box::pin(self.diff_names(host, root, a(1), a(2))).await,
            "stage" => Box::pin(self.stage(host, root, &list(1))).await,
            "unstage" => Box::pin(self.unstage(host, root, &list(1))).await,
            "commit" => Box::pin(self.commit(host, root, a(1))).await,
            "fetch" => Box::pin(self.fetch(host, root, a(1))).await,
            "pull" => Box::pin(self.pull(host, root, a(1))).await,
            "push" => Box::pin(self.push(host, root, a(1))).await,
            "tracking" => Box::pin(self.tracking(host, root)).await,
            "remotes" => Box::pin(self.remotes(host, root)).await,
            "branchCreate" => Box::pin(self.branch_create(host, root, a(1), a(2), a(3))).await,
            "checkout" => Box::pin(self.checkout(host, root, a(1))).await,
            "branchRename" => Box::pin(self.branch_rename(host, root, a(1), a(2))).await,
            "branchDelete" => Box::pin(self.branch_delete(host, root, a(1), truthy(a(2)))).await,
            "merge" => Box::pin(self.merge(host, root, a(1), a(2))).await,
            "rebase" => Box::pin(self.rebase(host, root, a(1))).await,
            "rebasePlan" => Box::pin(self.rebase_plan(host, root, a(1))).await,
            "rebaseInteractive" => Box::pin(self.rebase_interactive(host, root, a(1), a(2), a(3))).await,
            "sequencer" => Box::pin(self.sequencer(host, root, a(1), a(2))).await,
            "cherryPick" => Box::pin(self.cherry_pick(host, root, a(1))).await,
            "revert" => Box::pin(self.revert(host, root, a(1))).await,
            "reset" => Box::pin(self.reset(host, root, a(1), a(2))).await,
            "stashPush" => Box::pin(self.stash_push(host, root, a(1))).await,
            "stashList" => Box::pin(self.stash_list(host, root)).await,
            "stashApply" => Box::pin(self.stash_apply(host, root, a(1), a(2))).await,
            "stashDrop" => Box::pin(self.stash_drop(host, root, a(1))).await,
            "tags" => Box::pin(self.tags(host, root)).await,
            "tagCreate" => Box::pin(self.tag_create(host, root, a(1), a(2), a(3))).await,
            "tagDelete" => Box::pin(self.tag_delete(host, root, a(1))).await,
            "tagPush" => Box::pin(self.tag_push(host, root, a(1), a(2))).await,
            "remoteAdd" => Box::pin(self.remote_add(host, root, a(1), a(2))).await,
            "remoteRemove" => Box::pin(self.remote_remove(host, root, a(1))).await,
            "remoteRename" => Box::pin(self.remote_rename(host, root, a(1), a(2))).await,
            "cleanPreview" => Box::pin(self.clean_preview(host, root)).await,
            "clean" => Box::pin(self.clean(host, root, &list(1))).await,
            "discard" => Box::pin(self.discard(host, root, &list(1))).await,
            "clone" => Box::pin(self.clone_repo(host, a(0), &s(1)?, a(2))).await,
            "init" => Box::pin(self.init(host, &s(0)?)).await,
            "blame" => Box::pin(self.blame(host, root, &s(1)?, a(2).as_str())).await,
            "graph" => Box::pin(self.graph(host, root, a(1))).await,
            "raw" => Box::pin(self.raw(host, root, a(1))).await,
            _ => Err(format!("Unknown Git operation: {name}").into()),
        }
    }

    /// `git:info`: which Git is used: `{path, source, version}` or `{error, hint}`. Looks again each time.
    pub async fn info_value<H: Host>(&self, host: &H) -> Value {
        self.locator.invalidate();
        let hint = git_install_hint(tm_core::platform());
        let Some(hit) = self.info(host) else { return json!({ "error": "Git was not found.", "hint": hint }) };
        match git_version(&hit.path).await {
            Ok(v) => json!({ "path": hit.path, "source": hit.source, "version": v }),
            Err(e) => json!({ "path": hit.path, "source": hit.source, "error": e, "hint": hint }),
        }
    }
}

const OPS: [&str; 46] = [
    "cancel", "root", "status", "show", "log", "branches", "diffNames", "stage", "unstage", "commit", "fetch", "pull", "push", "tracking", "remotes", "branchCreate", "checkout", "branchRename", "branchDelete", "merge",
    "rebase", "rebasePlan", "rebaseInteractive", "sequencer", "cherryPick", "revert", "reset", "stashPush", "stashList", "stashApply", "stashDrop", "tags", "tagCreate", "tagDelete", "tagPush", "remoteAdd",
    "remoteRemove", "remoteRename", "cleanPreview", "clean", "discard", "clone", "init", "blame", "graph", "raw",
];

// ---- argument checks (messages match the Electron build)
fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|x| x != 0.0),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}

fn flag(o: &Value, k: &str) -> bool {
    o.get(k).is_some_and(truthy)
}

/// JavaScript's `String(v)` for the values the UI sends.
fn sval(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(other) => other.to_string(),
    }
}

fn opt(v: Option<&Value>) -> Option<String> {
    match v {
        None | Some(Value::Null) => None,
        Some(x) => Some(sval(Some(x))),
    }
}

fn rev_str(r: &str) -> R<String> {
    if is_safe_rev(r) { Ok(r.to_string()) } else { Err(format!("Invalid revision: {}", r.chars().take(40).collect::<String>()).into()) }
}

fn rev(v: &Value) -> R<String> {
    match v.as_str() {
        Some(s) if is_safe_rev(s) => Ok(s.to_string()),
        _ => Err(format!("Invalid revision: {}", display(v, 40)).into()),
    }
}

fn ref_name(v: &Value) -> R<String> {
    match v.as_str() {
        Some(s) if is_safe_ref_name(s) => Ok(s.to_string()),
        _ => Err(format!("Invalid name: {}", display(v, 60)).into()),
    }
}

fn remote_name(n: &str) -> R<String> {
    if is_safe_remote_name(n) { Ok(n.to_string()) } else { Err(format!("Invalid remote name: {}", n.chars().take(60).collect::<String>()).into()) }
}

fn url(v: &Value) -> R<String> {
    match v.as_str() {
        Some(s) if is_safe_remote_url(s) => Ok(s.to_string()),
        _ => Err("Invalid remote URL".into()),
    }
}

fn one_of(v: &Value, list: &[&str], what: &str) -> R<String> {
    match v.as_str() {
        Some(s) if list.contains(&s) => Ok(s.to_string()),
        _ => Err(format!("Invalid {what}: {}", display(v, 30)).into()),
    }
}

fn stash_ref(v: &Value) -> R<String> {
    match v.as_f64() {
        Some(n) if n >= 0.0 && n.fract() == 0.0 => Ok(format!("stash@{{{}}}", n as u64)),
        _ => Err(format!("Invalid stash index: {}", sval(Some(v))).into()),
    }
}

fn stage_no(v: &Value) -> R<u64> {
    let n = match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) if !s.is_empty() => s.trim().parse::<f64>().ok(),
        _ => None,
    };
    match n {
        Some(k) if [0.0, 1.0, 2.0, 3.0].contains(&k) => Ok(k as u64),
        _ => Err(format!("Invalid merge stage: {}", sval(Some(v))).into()),
    }
}

/// Starts the command, retrying briefly on ETXTBSY: an executable that was just written (a freshly installed or
/// generated git wrapper) can still be held open for writing by a child forked at that moment in another thread.
fn spawn_retrying_busy(cmd: &mut tokio::process::Command) -> std::io::Result<tokio::process::Child> {
    let mut attempt = 0;
    loop {
        match cmd.spawn() {
            Err(e) if is_busy(&e) && attempt < 10 => {
                attempt += 1;
                std::thread::sleep(std::time::Duration::from_millis(20 * attempt));
            }
            r => return r,
        }
    }
}

pub(crate) async fn output_retrying_busy(cmd: &mut tokio::process::Command) -> std::io::Result<std::process::Output> {
    let mut attempt = 0;
    loop {
        match cmd.output().await {
            Err(e) if is_busy(&e) && attempt < 10 => {
                attempt += 1;
                tokio::time::sleep(std::time::Duration::from_millis(20 * attempt)).await;
            }
            r => return r,
        }
    }
}

fn is_busy(e: &std::io::Error) -> bool {
    const ETXTBSY: i32 = 26;
    cfg!(unix) && e.raw_os_error() == Some(ETXTBSY)
}
