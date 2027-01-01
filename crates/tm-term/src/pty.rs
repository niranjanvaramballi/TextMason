//! Integrated terminal (`pty:*`): a real pseudo-terminal per tab (ConPTY on Windows, openpty elsewhere), output batched
//! to the UI and flow-controlled by the UI's acknowledgements.
use crate::shells::{self, Env, Shell};
use crate::sys;
use portable_pty::{native_pty_system, ChildKiller, CommandBuilder, MasterPty, PtySize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::Duration;
use tm_core::{ok, Host, Res};
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver};
use tokio::time::Instant;

const MAX_WRITE: usize = 1 << 20;

/// Batching and flow-control thresholds (characters); injectable so tests can hit them with little data.
#[derive(Clone, Copy)]
pub struct Tuning {
    pub batch: Duration,
    pub max_batch: usize,
    pub high_water: u64,
    pub low_water: u64,
}

impl Default for Tuning {
    fn default() -> Self {
        Self { batch: Duration::from_millis(5), max_batch: 64 * 1024, high_water: 256 * 1024, low_water: 32 * 1024 }
    }
}

/// What the service needs to know about the machine; tests replace it.
#[derive(Clone)]
pub struct Ctx {
    pub platform: &'static str,
    pub env: Env,
    pub tuning: Tuning,
}

impl Ctx {
    pub fn system() -> Self {
        Self { platform: tm_core::platform(), env: std::env::vars().collect(), tuning: Tuning::default() }
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Default)]
struct FlowState {
    unacked: u64,
    paused: bool,
    released: bool,
    closed: bool,
}

/// Counts characters sent but not yet acknowledged; the reader thread stops reading while too many are in flight.
#[derive(Default)]
pub(crate) struct Flow {
    state: Mutex<FlowState>,
    resumed: Condvar,
}

impl Flow {
    pub(crate) fn sent(&self, chars: u64, high: u64) {
        let mut s = lock(&self.state);
        s.unacked += chars;
        if s.unacked > high && !s.released {
            s.paused = true;
        }
    }
    /// Blocks while paused; false once the terminal is closed.
    pub(crate) fn wait_resumed(&self) -> bool {
        let mut s = lock(&self.state);
        while s.paused && !s.closed {
            s = self.resumed.wait(s).unwrap_or_else(|e| e.into_inner());
        }
        !s.closed
    }
    pub(crate) fn ack(&self, chars: u64, low: u64) {
        let mut s = lock(&self.state);
        s.unacked = s.unacked.saturating_sub(chars);
        if s.paused && s.unacked < low {
            s.paused = false;
            self.resumed.notify_all();
        }
    }
    /// From now on nothing waits for the UI.
    pub(crate) fn release(&self) {
        let mut s = lock(&self.state);
        (s.released, s.paused) = (true, false);
        self.resumed.notify_all();
    }
    pub(crate) fn close(&self) {
        lock(&self.state).closed = true;
        self.resumed.notify_all();
    }
}

struct Term {
    pid: Option<u32>,
    start_cwd: String,
    master: Mutex<Box<dyn MasterPty + Send>>,
    writer: Arc<Mutex<Box<dyn Write + Send>>>,
    killer: Mutex<Box<dyn ChildKiller + Send + Sync>>,
    flow: Arc<Flow>,
    platform: &'static str,
    low_water: u64,
}

enum Msg {
    Data(String),
    Eof,
    Exit { code: i64, signal: i64 },
}

static TERMS: OnceLock<Mutex<HashMap<u64, Arc<Term>>>> = OnceLock::new();
static SEQ: AtomicU64 = AtomicU64::new(0);

fn terms() -> &'static Mutex<HashMap<u64, Arc<Term>>> {
    TERMS.get_or_init(Default::default)
}

fn get(id: &Value) -> Option<Arc<Term>> {
    lock(terms()).get(&id.as_u64()?).cloned()
}

/// Settings are read from the settings store on each call, so a changed shell applies to the next terminal.
pub fn read_settings(dir: &std::path::Path) -> serde_json::Map<String, Value> {
    std::fs::read_to_string(dir.join("User").join("settings.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| if let Value::Object(m) = v { Some(m) } else { None })
        .unwrap_or_default()
}

fn shell_list(ctx: &Ctx, settings: &serde_json::Map<String, Value>) -> Vec<Shell> {
    let detected = shells::detect_shells(ctx.platform, &ctx.env, &|p| std::path::Path::new(p).exists(), &|| std::fs::read_to_string("/etc/shells").ok());
    shells::shells_with_settings(detected, settings)
}

pub fn info(ctx: &Ctx, settings: &serde_json::Map<String, Value>) -> Value {
    let list: Vec<Value> = shell_list(ctx, settings).iter().map(|s| json!({"id": s.id, "name": s.name, "path": s.path})).collect();
    json!({"available": true, "error": null, "shells": list})
}

/// An integer option within `min..=max`, with the JS service's wording for the error.
fn int(v: &Value, name: &str, min: u64, max: u64) -> Result<u64, String> {
    v.as_u64().filter(|n| (min..=max).contains(n)).ok_or_else(|| format!("{name} must be an integer in {min}..{max}"))
}

fn opt_str<'a>(v: &'a Value, name: &str) -> Result<Option<&'a str>, String> {
    match v {
        Value::Null => Ok(None),
        Value::String(s) => Ok(Some(s.as_str()).filter(|s| !s.is_empty())),
        _ => Err(format!("{name} must be a string")),
    }
}

pub fn signal_number(name: &str) -> i64 {
    const TABLE: [(&str, i64); 15] = [
        ("Hangup", 1), ("Interrupt", 2), ("Quit", 3), ("Illegal instruction", 4), ("Trace/breakpoint trap", 5), ("Aborted", 6), ("Bus error", 7),
        ("Floating point exception", 8), ("Killed", 9), ("User defined signal 1", 10), ("Segmentation fault", 11), ("User defined signal 2", 12),
        ("Broken pipe", 13), ("Alarm clock", 14), ("Terminated", 15),
    ];
    // macOS names read "Killed: 9"; others "Signal 9" when the C library has no name
    let tail = name.rsplit([' ', ':']).next().and_then(|t| t.trim().parse::<i64>().ok());
    TABLE.iter().find(|(n, _)| *n == name).map(|(_, n)| *n).or(tail).unwrap_or(1)
}

pub fn create<H: Host + Clone>(host: &H, ctx: &Ctx, opts: &Value) -> Res {
    let Value::Object(o) = opts else { return Err("options must be an object".into()) };
    let null = Value::Null;
    let field = |k: &str| o.get(k).unwrap_or(&null);
    let shell_id = opt_str(field("shellId"), "shellId")?;
    let settings = read_settings(&host.user_data());
    let list = shell_list(ctx, &settings);
    let sh = match shell_id {
        Some(id) => list.iter().find(|s| s.id == id).ok_or_else(|| format!("unknown shell {id}"))?,
        None => list.first().ok_or_else(|| "unknown shell undefined".to_string())?,
    };
    let dim = |k: &str, d: u64| if field(k).is_null() { Ok(d) } else { int(field(k), k, 1, 1000) };
    let (cols, rows) = (dim("cols", 80)?, dim("rows", 24)?);
    let (cwd_arg, folder) = (opt_str(field("cwd"), "cwd")?, opt_str(field("folder"), "folder")?);
    let setting = settings.get("terminal.cwd").and_then(Value::as_str).unwrap_or("");
    let cwd = shells::resolve_cwd(cwd_arg, folder, setting, &shells::home_dir());

    let mut cmd = CommandBuilder::new(&sh.path);
    cmd.args(&sh.args);
    cmd.cwd(&cwd);
    cmd.env_clear();
    for (k, v) in shells::build_env(&ctx.env, settings.get("terminal.env").unwrap_or(&null), ctx.platform) {
        cmd.env(k, v);
    }
    let pair = native_pty_system().openpty(PtySize { rows: rows as u16, cols: cols as u16, pixel_width: 0, pixel_height: 0 }).map_err(|e| format!("Cannot open a terminal: {e}"))?;
    let mut child = pair.slave.spawn_command(cmd).map_err(|e| format!("Cannot start {}: {e}", sh.path))?;
    // The slave end must be closed here, or the reader never sees the shell's end of output.
    drop(pair.slave);
    let reader = pair.master.try_clone_reader().map_err(|e| format!("Cannot open a terminal: {e}"))?;
    let writer = pair.master.take_writer().map_err(|e| format!("Cannot open a terminal: {e}"))?;
    let pid = child.process_id();
    let flow = Arc::new(Flow::default());
    let id = SEQ.fetch_add(1, Ordering::Relaxed) + 1;
    let term = Arc::new(Term {
        pid,
        start_cwd: cwd.to_string_lossy().into_owned(),
        master: Mutex::new(pair.master),
        writer: Arc::new(Mutex::new(writer)),
        killer: Mutex::new(child.clone_killer()),
        flow: flow.clone(),
        platform: ctx.platform,
        low_water: ctx.tuning.low_water,
    });
    lock(terms()).insert(id, term.clone());

    let (tx, rx) = unbounded_channel();
    let (tx_exit, high) = (tx.clone(), ctx.tuning.high_water);
    std::thread::spawn(move || read_loop(reader, tx, flow, high));
    std::thread::spawn(move || {
        let msg = match child.wait() {
            Ok(st) => Msg::Exit { code: st.exit_code() as i64, signal: st.signal().map_or(0, signal_number) },
            Err(_) => Msg::Exit { code: 1, signal: 0 },
        };
        let _ = tx_exit.send(msg);
    });
    tokio::spawn(pump(host.clone(), id, rx, ctx.tuning));
    Ok(json!({"id": id, "pid": pid, "shell": sh.name, "shellId": sh.id, "cwd": term.start_cwd}))
}

/// Reads the pty until it closes. Stops reading while the UI is behind (flow control), so a flood such as `yes` cannot
/// pile up in memory: the kernel buffer fills and the program blocks, exactly as in a native terminal.
fn read_loop(mut reader: Box<dyn Read + Send>, tx: tokio::sync::mpsc::UnboundedSender<Msg>, flow: Arc<Flow>, high_water: u64) {
    let (mut buf, mut carry) = (vec![0u8; 16 * 1024], vec![]);
    while flow.wait_resumed() {
        let n = match reader.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        let text = sys::decode_chunk(&mut carry, &buf[..n]);
        if text.is_empty() {
            continue;
        }
        flow.sent(text.encode_utf16().count() as u64, high_water);
        if tx.send(Msg::Data(text)).is_err() {
            return;
        }
    }
    let _ = tx.send(Msg::Eof);
}

/// Batches output into `pty:data` events (at most one per `batch` interval or `max_batch` characters), and emits
/// `pty:exit` after the output that preceded it. A background program that keeps the pty open cannot hold the exit back.
async fn pump<H: Host>(host: H, id: u64, mut rx: UnboundedReceiver<Msg>, t: Tuning) {
    const DRAIN: Duration = Duration::from_millis(300);
    let mut buf = String::new();
    let (mut flush_at, mut exit, mut drain_until, mut eof): (Option<Instant>, Option<(i64, i64)>, Option<Instant>, bool) = (None, None, None, false);
    let flush = |buf: &mut String| {
        if !buf.is_empty() {
            host.emit("pty:data", json!({"id": id, "data": std::mem::take(buf)}));
        }
    };
    loop {
        if exit.is_some() && (eof || drain_until.is_some_and(|d| Instant::now() >= d)) {
            break;
        }
        let wake = [flush_at, drain_until].into_iter().flatten().min();
        let msg = match wake {
            Some(at) => tokio::select! { m = rx.recv() => Some(m), _ = tokio::time::sleep_until(at) => None },
            None => Some(rx.recv().await),
        };
        match msg {
            None => {
                if flush_at.is_some_and(|f| Instant::now() >= f) {
                    flush(&mut buf);
                    flush_at = None;
                }
            }
            Some(Some(Msg::Data(d))) => {
                buf.push_str(&d);
                if buf.len() >= t.max_batch {
                    flush(&mut buf);
                    flush_at = None;
                } else if flush_at.is_none() {
                    flush_at = Some(Instant::now() + t.batch);
                }
            }
            Some(Some(Msg::Eof)) | Some(None) => eof = true,
            Some(Some(Msg::Exit { code, signal })) => {
                exit = Some((code, signal));
                drain_until = Some(Instant::now() + DRAIN);
            }
        }
    }
    flush(&mut buf);
    let term = lock(terms()).remove(&id);
    if let Some(term) = term {
        term.flow.close();
    }
    let (code, signal) = exit.unwrap_or((1, 0));
    host.emit("pty:exit", json!({"id": id, "code": code, "signal": signal}));
}

/// Writes can block while the shell is not reading, so they run off the async threads. Unknown ids answer false: the UI
/// may still write or resize while an exit event is in flight.
pub async fn write(id: &Value, data: &Value) -> Res {
    let data = data.as_str().filter(|d| d.encode_utf16().count() <= MAX_WRITE).ok_or("data must be a string up to 1 MB")?.to_string();
    let Some(t) = get(id) else { return ok(false) };
    let w = t.writer.clone();
    let done = tokio::task::spawn_blocking(move || {
        let mut w = lock(&w);
        w.write_all(data.as_bytes()).and_then(|_| w.flush())
    })
    .await;
    ok(matches!(done, Ok(Ok(()))))
}

pub fn resize(id: &Value, cols: &Value, rows: &Value) -> Res {
    let (c, r) = (int(cols, "cols", 1, 1000)?, int(rows, "rows", 1, 1000)?);
    let Some(t) = get(id) else { return ok(false) };
    let done = lock(&t.master).resize(PtySize { rows: r as u16, cols: c as u16, pixel_width: 0, pixel_height: 0 });
    ok(done.is_ok())
}

/// The UI reports how many characters xterm has processed; output stays paused while too much is unacknowledged.
pub fn ack(id: &Value, chars: &Value) -> Res {
    let Some(t) = get(id) else { return ok(false) };
    t.flow.ack(int(chars, "chars", 0, 9_007_199_254_740_991)?, t.low_water);
    ok(true)
}

/// The shell's working folder now (it may have run `cd`); the start folder when the OS cannot tell.
pub async fn cwd(id: &Value) -> Res {
    let Some(t) = get(id) else { return Ok(Value::Null) };
    let now = match t.pid {
        Some(pid) => sys::process_cwd(t.platform, pid).await,
        None => None,
    };
    ok(now.unwrap_or_else(|| t.start_cwd.clone()))
}

fn kill_term(t: &Term, force: bool) {
    // macOS lets a program end only when its last output has been read, and the UI may be gone (or have dropped the tab)
    t.flow.release();
    let started = t.pid.is_some_and(|pid| sys::kill_process_tree(t.platform, pid, force));
    // Windows: taskkill finds the programs of the shell only while the shell is there, so the shell is not terminated
    // here unless taskkill is missing. POSIX: after SIGKILL the pid may already be reaped, and signalling it again could
    // hit an unrelated process.
    let directly = if cfg!(windows) { !started } else { !force };
    if directly {
        let _ = lock(&t.killer).kill();
    }
}

pub fn kill(id: &Value) -> Res {
    let Some(t) = get(id) else { return ok(false) };
    kill_term(&t, false);
    ok(true)
}

/// Kill every pty at once (window closed, page reloaded or app quitting); the shell calls this.
pub fn kill_all() {
    let all: Vec<Arc<Term>> = lock(terms()).values().cloned().collect();
    for t in all {
        kill_term(&t, true);
    }
}
