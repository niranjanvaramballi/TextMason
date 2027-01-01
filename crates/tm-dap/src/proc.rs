//! Starting and killing the programs a debug session owns, and reaching adapters over TCP.
use serde_json::Value;
use std::io;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::net::TcpStream;
use tokio::process::{ChildStderr, ChildStdin, ChildStdout, Command};

use crate::config::{as_text, Spec};

/// A started program; `exited` flips once it has been reaped.
#[derive(Clone)]
pub struct Proc {
    pub pid: u32,
    exited: Arc<AtomicBool>,
    #[cfg(windows)]
    job: Option<Arc<tm_core::processes::Job>>,
}

impl Proc {
    pub fn is_alive(&self) -> bool {
        !self.exited.load(Ordering::SeqCst)
    }
}

pub struct Spawned {
    pub proc: Proc,
    pub stdin: Option<ChildStdin>,
    pub stdout: Option<ChildStdout>,
    pub stderr: Option<ChildStderr>,
}

#[derive(Default)]
pub struct SpawnOpts<'a> {
    pub cwd: Option<&'a str>,
    /// Added to the environment of this process; a null value removes the variable.
    pub env: &'a [(String, Value)],
    pub piped_stdin: bool,
    pub piped_output: bool,
    /// Windows: give the program its own console window.
    pub new_console: bool,
}

pub fn spawn_process(command: &str, args: &[String], o: &SpawnOpts) -> io::Result<Spawned> {
    let mut cmd = Command::new(command);
    cmd.args(args);
    if let Some(dir) = o.cwd.filter(|d| std::path::Path::new(d).exists()) {
        cmd.current_dir(dir);
    }
    for (k, v) in o.env {
        if v.is_null() {
            cmd.env_remove(k);
        } else {
            cmd.env(k, as_text(v));
        }
    }
    cmd.stdin(if o.piped_stdin { Stdio::piped() } else { Stdio::null() });
    let out = || if o.piped_output { Stdio::piped() } else { Stdio::null() };
    cmd.stdout(out()).stderr(out());
    // own process group (POSIX) so the whole tree can be signalled; no console flash for adapters (Windows)
    #[cfg(unix)]
    cmd.process_group(0);
    #[cfg(windows)]
    cmd.creation_flags(if o.new_console { 0x0000_0010 } else { 0x0800_0000 });
    #[cfg(not(windows))]
    let _ = o.new_console;
    let mut child = cmd.spawn()?;
    let exited = Arc::new(AtomicBool::new(false));
    let proc = Proc {
        pid: child.id().unwrap_or(0),
        exited: exited.clone(),
        #[cfg(windows)]
        job: child.raw_handle().and_then(tm_core::processes::Job::with).map(Arc::new),
    };
    let (stdin, stdout, stderr) = (child.stdin.take(), child.stdout.take(), child.stderr.take());
    tokio::spawn(async move {
        let _ = child.wait().await;
        exited.store(true, Ordering::SeqCst);
    });
    Ok(Spawned { proc, stdin, stdout, stderr })
}

pub fn not_found_text(e: &io::Error) -> String {
    if e.kind() == io::ErrorKind::NotFound {
        "program not found (is it installed and on PATH?)".into()
    } else {
        e.to_string()
    }
}

/// Starts the adapter, trying the fallback commands (lldb-dap, then lldb-vscode) when a program is missing.
pub fn spawn_adapter(spec: &Spec, args: &[String]) -> Result<Spawned, String> {
    let opts = SpawnOpts { cwd: spec.cwd.as_deref(), env: &spec.env, piped_stdin: true, piped_output: true, new_console: false };
    let mut last = String::new();
    for command in spec.command.iter().chain(&spec.fallbacks) {
        match spawn_process(command, args, &opts) {
            Ok(s) => return Ok(s),
            Err(e) => last = format!("Cannot start debug adapter \"{command}\": {}", not_found_text(&e)),
        }
    }
    Err(last)
}

pub fn free_port() -> Result<u16, String> {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).map_err(|e| format!("Cannot find a free port: {e}"))?;
    listener.local_addr().map(|a| a.port()).map_err(|e| format!("Cannot find a free port: {e}"))
}

/// Connects, retrying while an adapter server we just started is still coming up.
pub async fn connect_tcp(host: &str, port: u16, timeout: Duration, alive: impl Fn() -> bool) -> Result<TcpStream, String> {
    let t0 = Instant::now();
    loop {
        match TcpStream::connect((host, port)).await {
            Ok(sock) => return Ok(sock),
            Err(_) if alive() && t0.elapsed() < timeout => tokio::time::sleep(Duration::from_millis(100)).await,
            Err(e) => return Err(format!("Cannot connect to the debug adapter at {host}:{port}: {e}")),
        }
    }
}

// ---- killing

pub fn taskkill_args(pid: u32) -> Vec<String> {
    vec!["/pid".into(), pid.to_string(), "/T".into(), "/F".into()]
}

#[cfg(unix)]
fn signal(pid: u32, group: bool, sig: i32) -> bool {
    let Ok(p) = i32::try_from(pid) else { return false };
    // SAFETY: kill(2) takes plain integers; a negative pid addresses the process group.
    unsafe { libc::kill(if group { -p } else { p }, sig) == 0 }
}

/// What a running program started outside its own process group, each with its group. debugpy, for one, puts the
/// debuggee into a group of its own.
#[cfg(unix)]
fn outside_group(proc: &Proc) -> Vec<(u32, i32)> {
    if !proc.is_alive() {
        return vec![];
    }
    let found = tm_core::processes::table().map(|t| tm_core::processes::descendants(proc.pid, &t)).unwrap_or_default();
    found.into_iter().map(|p| (p, group_of(p))).filter(|(_, g)| *g > 0 && *g as u32 != proc.pid).collect()
}

#[cfg(unix)]
fn group_of(pid: u32) -> i32 {
    // SAFETY: getpgid(2) takes a plain integer.
    i32::try_from(pid).map_or(-1, |p| unsafe { libc::getpgid(p) })
}

/// Takes down a program and everything it started and returns at once. Windows: its job, or `taskkill /T` without one.
/// POSIX: its process group and its descendants in other groups; SIGTERM, then SIGKILL after a grace period because
/// interactive programs may ignore SIGTERM.
pub fn kill_tree(proc: &Proc) {
    #[cfg(unix)]
    {
        let pid = proc.pid;
        let others = outside_group(proc);
        // a group can outlive its leader (a debuggee whose launcher exited), so the group is signalled even after the leader is gone
        if !signal(pid, true, libc::SIGTERM) && proc.is_alive() {
            signal(pid, false, libc::SIGTERM);
        }
        for (p, _) in &others {
            signal(*p, false, libc::SIGTERM);
        }
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(1500));
            if signal(pid, true, 0) {
                signal(pid, true, libc::SIGKILL);
            }
            for (p, group) in others {
                // the same group: still the same process, not a new one with its number
                if group_of(p) == group {
                    signal(p, false, libc::SIGKILL);
                }
            }
        });
    }
    #[cfg(windows)]
    if !proc.job.as_ref().is_some_and(|j| j.end()) && proc.is_alive() {
        use std::os::windows::process::CommandExt;
        // not waited for: it also does its work when the app quits right after
        let _ = std::process::Command::new("taskkill").args(taskkill_args(proc.pid)).creation_flags(0x0800_0000).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
    }
    #[cfg(not(any(unix, windows)))]
    let _ = proc;
}

// ---- runInTerminal with kind "external"

fn sh_quote(a: &str) -> String {
    format!("'{}'", a.replace('\'', "'\\''"))
}

fn apple_string(t: &str) -> String {
    format!("\"{}\"", t.replace('\\', "\\\\").replace('"', "\\\""))
}

#[derive(Debug, PartialEq)]
pub struct Candidate {
    pub program: String,
    pub args: Vec<String>,
    pub new_console: bool,
}

/// How to open a new OS terminal window running the debuggee, in the order to try them.
/// Windows: the program itself is started with its own console, so no cmd.exe parses the command line and quotes, `%VAR%`
/// and `^` in arguments stay literal. POSIX: every argument is single-quoted for `sh`.
pub fn external_terminal_candidates(args: &[String], cwd: Option<&str>, env: &[(String, Value)], platform: &str) -> Vec<Candidate> {
    let Some(program) = args.first() else { return vec![] };
    if platform == "win32" {
        return vec![Candidate { program: program.clone(), args: args[1..].to_vec(), new_console: true }];
    }
    let envs: Vec<String> = env.iter().map(|(k, v)| if v.is_null() { format!("-u {}", sh_quote(k)) } else { sh_quote(&format!("{k}={}", as_text(v))) }).collect();
    let line = format!("{}{}", if envs.is_empty() { String::new() } else { format!("env {} ", envs.join(" ")) }, args.iter().map(|a| sh_quote(a)).collect::<Vec<_>>().join(" "));
    let script = format!("cd {} && {line}; echo; echo '[process exited — press Enter]'; read -r _", sh_quote(cwd.filter(|c| !c.is_empty()).unwrap_or(".")));
    let cand = |program: &str, args: Vec<String>| Candidate { program: program.into(), args, new_console: false };
    let sh = |lead: &[&str]| lead.iter().map(|s| s.to_string()).chain(["sh".to_string(), "-c".into(), script.clone()]).collect::<Vec<_>>();
    if platform == "darwin" {
        return vec![cand("osascript", vec!["-e".into(), format!("tell application \"Terminal\" to do script {}", apple_string(&script)), "-e".into(), "tell application \"Terminal\" to activate".into()])];
    }
    vec![cand("x-terminal-emulator", sh(&["-e"])), cand("gnome-terminal", sh(&["--"])), cand("konsole", sh(&["-e"])), cand("xterm", sh(&["-e"]))]
}

/// Opens the first terminal program that exists; None when none could be started.
pub fn open_external(args: &[String], cwd: Option<&str>, env: &[(String, Value)], platform: &str) -> Option<Proc> {
    for c in external_terminal_candidates(args, cwd, env, platform) {
        let opts = SpawnOpts { cwd, env, new_console: c.new_console, ..SpawnOpts::default() };
        if let Ok(s) = spawn_process(&c.program, &c.args, &opts) {
            return Some(s.proc);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn strings(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn windows_starts_the_program_itself_and_posix_single_quotes_everything() {
        let args = strings(&["python", "my file.py", "it's", "%PATH%", "a^b!", "\"q\"", "~", "[x]"]);
        let env = vec![("A".to_string(), json!("x y")), ("B".to_string(), Value::Null)];
        let win = external_terminal_candidates(&args, Some("/w d"), &env, "win32");
        assert_eq!(win, [Candidate { program: "python".into(), args: strings(&["my file.py", "it's", "%PATH%", "a^b!", "\"q\"", "~", "[x]"]), new_console: true }]);
        let mac = external_terminal_candidates(&args, Some("/w d"), &env, "darwin");
        assert_eq!(mac[0].program, "osascript");
        assert_eq!(mac[0].args[1], "tell application \"Terminal\" to do script \"cd '/w d' && env 'A=x y' -u 'B' 'python' 'my file.py' 'it'\\\\''s' '%PATH%' 'a^b!' '\\\"q\\\"' '~' '[x]'; echo; echo '[process exited — press Enter]'; read -r _\"");
        let linux = external_terminal_candidates(&strings(&["a"]), None, &[], "linux");
        assert_eq!(linux.iter().map(|c| c.program.as_str()).collect::<Vec<_>>(), ["x-terminal-emulator", "gnome-terminal", "konsole", "xterm"]);
        assert!(linux[0].args[3].starts_with("cd '.' && 'a'; echo"));
        assert_eq!(linux[1].args[0], "--");
        assert!(external_terminal_candidates(&strings(&[""]), Some(""), &[], "linux")[0].args[3].contains("&& ''"));
        assert!(external_terminal_candidates(&[], None, &[], "linux").is_empty());
    }

    #[test]
    fn taskkill_takes_the_tree() {
        assert_eq!(taskkill_args(42), ["/pid", "42", "/T", "/F"]);
    }

    #[tokio::test]
    async fn spawn_reports_missing_programs_and_tries_fallbacks() {
        let spec = Spec { command: Some("textmason-missing-1".into()), fallbacks: vec!["textmason-missing-2".into()], ..Spec::default() };
        let e = spawn_adapter(&spec, &[]).err().unwrap();
        assert!(e.contains("\"textmason-missing-2\"") && e.contains("program not found"), "{e}");
        let (shell, run) = if cfg!(windows) { ("cmd", "/c") } else { ("sh", "-c") };
        let spec = Spec { fallbacks: vec![shell.into()], ..spec };
        let mut ok = spawn_adapter(&spec, &strings(&[run, "exit 0"])).ok().unwrap();
        assert!(ok.stdin.is_some() && ok.stdout.is_some() && ok.stderr.is_some());
        for _ in 0..100 {
            if !ok.proc.is_alive() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(!ok.proc.is_alive());
        assert!(not_found_text(&io::Error::from(io::ErrorKind::PermissionDenied)).contains("permission"));
        let _ = ok.stdin.take();
    }

    #[tokio::test]
    async fn connect_retries_while_the_adapter_lives_and_gives_up_otherwise() {
        let port = free_port().unwrap();
        let e = connect_tcp("127.0.0.1", port, Duration::from_millis(200), || false).await.err().unwrap();
        assert!(e.starts_with(&format!("Cannot connect to the debug adapter at 127.0.0.1:{port}")), "{e}");
        let t0 = Instant::now();
        assert!(connect_tcp("127.0.0.1", port, Duration::from_millis(250), || true).await.is_err());
        assert!(t0.elapsed() >= Duration::from_millis(250));
        let listener = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(150)).await;
            tokio::net::TcpListener::bind(("127.0.0.1", port)).await.unwrap().accept().await.unwrap()
        });
        assert!(connect_tcp("127.0.0.1", port, Duration::from_secs(3), || true).await.is_ok());
        listener.abort();
    }
}
