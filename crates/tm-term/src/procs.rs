//! User tools (`tool:*`) and the Basic terminal (`term:*`): plain child processes with piped output.
//! Tools run a user-written command line, so those go through the system shell on purpose (as the JS did); the
//! Basic terminal and "external terminal" are argv based.
use crate::pty::{read_settings, Ctx};
use crate::shells;
use crate::sys;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;
use tm_core::{ok, Host, Res};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, ChildStdin, Command};

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

struct Proc {
    tree: Tree,
    stdin: Option<Arc<tokio::sync::Mutex<ChildStdin>>>,
}

/// A started program and what it starts.
#[derive(Clone)]
struct Tree {
    pid: Option<u32>,
    #[cfg(windows)]
    job: Option<Arc<tm_core::processes::Job>>,
}

impl Tree {
    fn of(child: &Child) -> Self {
        Self {
            pid: child.id(),
            #[cfg(windows)]
            job: child.raw_handle().and_then(tm_core::processes::Job::with).map(Arc::new),
        }
    }
}

static TOOLS: OnceLock<Mutex<HashMap<u64, Proc>>> = OnceLock::new();
static TERMS: OnceLock<Mutex<HashMap<u64, Proc>>> = OnceLock::new();
static SEQ: AtomicU64 = AtomicU64::new(0);

fn tools() -> &'static Mutex<HashMap<u64, Proc>> {
    TOOLS.get_or_init(Default::default)
}
fn terms() -> &'static Mutex<HashMap<u64, Proc>> {
    TERMS.get_or_init(Default::default)
}

/// Working folder for a child process: the given one when it exists, else home.
fn work_dir(cwd: Option<&str>) -> PathBuf {
    cwd.filter(|c| !c.is_empty() && std::path::Path::new(c).exists()).map(PathBuf::from).unwrap_or_else(shells::home_dir)
}

/// Own process group on POSIX, so the whole group can be signalled; no console window on Windows.
fn detach(cmd: &mut Command) {
    #[cfg(unix)]
    cmd.process_group(0);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000);
    let _ = cmd;
}

/// A command line run by the system shell: `sh -c` on POSIX, `cmd /d /s /c` on Windows.
fn shell_command(platform: &str, line: &str) -> Command {
    if platform == "win32" {
        let mut c = Command::new(std::env::var("ComSpec").unwrap_or_else(|_| "cmd.exe".into()));
        #[cfg(windows)]
        c.raw_arg(format!("/d /s /c \"{line}\""));
        #[cfg(not(windows))]
        c.args(["/d", "/s", "/c", line]);
        c
    } else {
        let mut c = Command::new("/bin/sh");
        c.args(["-c", line]);
        c
    }
}

/// `-errno` like Node reports for a process that could not start.
fn spawn_error_code(e: &std::io::Error) -> i64 {
    -(e.raw_os_error().unwrap_or(1) as i64)
}

/// Group-wide kill: SIGTERM to the group, SIGKILL if anything is still alive after the grace period; on Windows the job
/// ends, or `taskkill /T /F` without one.
fn kill_tree(tree: &Tree, platform: &str) {
    #[cfg(windows)]
    if tree.job.as_ref().is_some_and(|j| j.end()) {
        return;
    }
    let Some(pid) = tree.pid else { return };
    if platform == "win32" {
        sys::kill_process_tree("win32", pid, true);
        return;
    }
    #[cfg(unix)]
    {
        let group = -(pid as i32);
        if !sys::send_signal(group, libc::SIGTERM) {
            sys::send_signal(pid as i32, libc::SIGTERM);
        }
        std::thread::spawn(move || {
            std::thread::sleep(sys::GRACE);
            if sys::send_signal(group, 0) {
                sys::send_signal(group, sys::SIGKILL);
            }
        });
    }
}

async fn read_all<R: tokio::io::AsyncRead + Unpin>(s: Option<R>) -> String {
    let mut v = vec![];
    if let Some(mut s) = s {
        let _ = s.read_to_end(&mut v).await;
    }
    String::from_utf8_lossy(&v).into_owned()
}

async fn pump_output<R: tokio::io::AsyncRead + Unpin, F: Fn(String)>(mut r: R, emit: F) {
    let (mut buf, mut carry) = (vec![0u8; 16 * 1024], vec![]);
    loop {
        match r.read(&mut buf).await {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                let s = sys::decode_chunk(&mut carry, &buf[..n]);
                if !s.is_empty() {
                    emit(s);
                }
            }
        }
    }
}

fn env_map(extra: &Value) -> Vec<(String, String)> {
    let Value::Object(m) = extra else { return vec![] };
    m.iter()
        .filter_map(|(k, v)| match v {
            Value::String(s) => Some((k.clone(), s.clone())),
            Value::Number(n) => Some((k.clone(), n.to_string())),
            Value::Bool(b) => Some((k.clone(), b.to_string())),
            _ => None,
        })
        .collect()
}

pub fn tool_run<H: Host + Clone>(host: &H, ctx: &Ctx, spec: &Value) -> Res {
    let command = spec.get("command").and_then(Value::as_str).ok_or("command must be a string")?;
    let cwd = work_dir(spec.get("cwd").and_then(Value::as_str));
    let id = SEQ.fetch_add(1, Ordering::Relaxed) + 1;
    let mut cmd = shell_command(ctx.platform, command);
    cmd.current_dir(cwd).envs(env_map(spec.get("env").unwrap_or(&Value::Null))).env("FORCE_COLOR", "0").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    detach(&mut cmd);
    let host = host.clone();
    match cmd.spawn() {
        Ok(mut child) => {
            lock(tools()).insert(id, Proc { tree: Tree::of(&child), stdin: None });
            let stdin = child.stdin.take();
            tokio::spawn(run_child(host, id, child, stdin, "tool:output", "tool:exit", tools(), true));
        }
        Err(e) => {
            tokio::spawn(async move {
                host.emit("tool:output", json!({"id": id, "stream": "stderr", "data": format!("{e}\n")}));
                host.emit("tool:exit", json!({"id": id, "code": spawn_error_code(&e)}));
            });
        }
    }
    ok(id)
}

/// Streams a child's output as events and reports its exit once both pipes are closed (like Node's `close`).
async fn run_child<H: Host, K: Send>(host: H, id: u64, mut child: Child, hold: K, data_ev: &'static str, exit_ev: &'static str, registry: &'static Mutex<HashMap<u64, Proc>>, tagged: bool) {
    let (out, err) = (child.stdout.take(), child.stderr.take());
    let emit = |stream: &'static str| {
        let host = &host;
        move |data: String| {
            if tagged {
                host.emit(data_ev, json!({"id": id, "stream": stream, "data": data}));
            } else {
                host.emit(data_ev, json!({"id": id, "data": data}));
            }
        }
    };
    let o = async {
        if let Some(o) = out {
            pump_output(o, emit("stdout")).await;
        }
    };
    let e = async {
        if let Some(e) = err {
            pump_output(e, emit("stderr")).await;
        }
    };
    let status = async {
        let _hold = hold; // stdin stays open until the process ends, as in Node
        child.wait().await
    };
    let (_, _, status) = tokio::join!(o, e, status);
    lock(registry).remove(&id);
    host.emit(exit_ev, json!({"id": id, "code": status.ok().and_then(|s| s.code())}));
}

pub fn tool_kill(ctx: &Ctx, id: &Value) -> Res {
    let found = id.as_u64().and_then(|i| lock(tools()).get(&i).map(|p| p.tree.clone()));
    if let Some(tree) = &found {
        kill_tree(tree, ctx.platform);
    }
    ok(found.is_some())
}

/// Runs a command as a text filter: `input` on stdin, resolves with `{code, stdout, stderr}`.
pub async fn tool_filter(ctx: &Ctx, spec: &Value) -> Res {
    let command = spec.get("command").and_then(Value::as_str).ok_or("command must be a string")?;
    let cwd = work_dir(spec.get("cwd").and_then(Value::as_str));
    let timeout = Duration::from_millis(spec.get("timeoutMs").and_then(Value::as_u64).unwrap_or(60_000));
    let input = spec.get("input").and_then(Value::as_str).unwrap_or("").to_string();
    let mut cmd = shell_command(ctx.platform, command);
    cmd.current_dir(cwd).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    detach(&mut cmd);
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return ok(json!({"code": spawn_error_code(&e), "stdout": "", "stderr": e.to_string()})),
    };
    let tree = Tree::of(&child);
    let platform = ctx.platform;
    let watchdog = tokio::spawn(async move {
        tokio::time::sleep(timeout).await;
        kill_tree(&tree, platform);
    });
    let stdin = child.stdin.take();
    let feed = async move {
        if let Some(mut s) = stdin {
            // The program may exit without reading its input; that is not an error.
            let _ = s.write_all(input.as_bytes()).await;
        }
    };
    let (out, err) = (child.stdout.take(), child.stderr.take());
    let (_, stdout, stderr, status) = tokio::join!(feed, read_all(out), read_all(err), child.wait());
    watchdog.abort();
    ok(json!({"code": status.ok().and_then(|s| s.code()), "stdout": stdout, "stderr": stderr}))
}

pub fn term_create<H: Host + Clone>(host: &H, ctx: &Ctx, opts: &Value) -> Res {
    let settings = read_settings(&host.user_data());
    let shell = opts.get("shell").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string).unwrap_or_else(|| shells::basic_default_shell(ctx.platform, &ctx.env, &settings));
    let id = SEQ.fetch_add(1, Ordering::Relaxed) + 1;
    let mut cmd = Command::new(&shell);
    cmd.args(shells::basic_shell_args(&shell))
        .current_dir(work_dir(opts.get("cwd").and_then(Value::as_str)))
        .env("TERM", "dumb")
        .env("FORCE_COLOR", "0")
        .env("PS1", "\\w$ ")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    detach(&mut cmd);
    let host = host.clone();
    match cmd.spawn() {
        Ok(mut child) => {
            let stdin = child.stdin.take().map(|s| Arc::new(tokio::sync::Mutex::new(s)));
            lock(terms()).insert(id, Proc { tree: Tree::of(&child), stdin: stdin.clone() });
            tokio::spawn(run_child(host, id, child, stdin, "term:data", "term:exit", terms(), false));
        }
        Err(e) => {
            tokio::spawn(async move {
                host.emit("term:data", json!({"id": id, "data": format!("\n[{e}]\n")}));
                host.emit("term:exit", json!({"id": id, "code": spawn_error_code(&e)}));
            });
        }
    }
    ok(json!({"id": id, "shell": shell}))
}

pub async fn term_write(id: &Value, data: &Value) -> Res {
    let text = match data {
        Value::String(s) => s.clone(),
        Value::Null => "null".into(),
        other => other.to_string(),
    };
    let stdin = id.as_u64().and_then(|i| lock(terms()).get(&i).map(|p| p.stdin.clone()));
    let Some(stdin) = stdin else { return ok(false) };
    if let Some(s) = stdin {
        let mut s = s.lock().await;
        let _ = s.write_all(text.as_bytes()).await;
        let _ = s.flush().await;
    }
    ok(true)
}

pub fn term_kill(ctx: &Ctx, id: &Value) -> Res {
    let found = id.as_u64().and_then(|i| lock(terms()).get(&i).map(|p| p.tree.clone()));
    if let Some(tree) = &found {
        kill_tree(tree, ctx.platform);
    }
    ok(found.is_some())
}

pub fn kill_all_terms(platform: &str) {
    let trees: Vec<Tree> = lock(terms()).values().map(|p| p.tree.clone()).collect();
    for tree in trees {
        kill_tree(&tree, platform);
    }
}

/// Terminal programs to try, in order, for "Open in External Terminal".
pub fn external_candidates(platform: &str, cwd: &str) -> Vec<(String, Vec<String>)> {
    let c = |p: &str, a: &[&str]| (p.to_string(), a.iter().map(|s| s.to_string()).collect::<Vec<_>>());
    match platform {
        "win32" => vec![c("wt.exe", &["-d", cwd]), c("cmd.exe", &["/c", "start", "cmd.exe", "/K", &format!("cd /d \"{cwd}\"")])],
        "darwin" => vec![c("open", &["-a", "Terminal", cwd])],
        _ => ["x-terminal-emulator", "gnome-terminal", "konsole", "xterm"].iter().map(|p| c(p, &[])).collect(),
    }
}

/// Opens a terminal window in `dir`; the first program that starts wins. Always answers true at once: a missing
/// terminal program must never be an error for the UI (the JS only ever reported success).
pub fn term_external(ctx: &Ctx, dir: &Value) -> Res {
    let cwd = work_dir(dir.as_str());
    let list = external_candidates(ctx.platform, &cwd.to_string_lossy());
    tokio::spawn(async move {
        for (program, args) in list {
            let mut cmd = Command::new(&program);
            cmd.args(args).current_dir(&cwd).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
            detach(&mut cmd);
            if let Ok(mut child) = cmd.spawn() {
                let _ = child.wait().await;
                return;
            }
        }
    });
    ok(true)
}

