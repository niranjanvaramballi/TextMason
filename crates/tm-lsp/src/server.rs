//! One language server process for one (server config, workspace root): JSON-RPC over stdio, document sync, restart
//! on crash.
use crate::config::{client_capabilities, ServerConfig};
use crate::exec::{is_executable, path_key, spawn_spec, which, SpecIo};
use crate::framing::{encode_message, Frame, MessageReader};
use crate::pathx::{basename, dirname};
use crate::proc;
use crate::shared::Shared;
use crate::text::{apply_content_changes, workspace_edit_uris, Change};
use crate::uri::{path_to_uri, uri_to_path};
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::AbortHandle;

const MAX_RESTARTS: u32 = 3;
pub const CANCELLED: i64 = -32800;

/// An error from the server (with its JSON-RPC code) or from the client side (no code).
#[derive(Debug, Clone, PartialEq)]
pub struct RpcErr {
    pub code: Option<i64>,
    pub message: String,
}

impl RpcErr {
    pub fn new(message: impl Into<String>) -> Self {
        Self { code: None, message: message.into() }
    }
    fn coded(code: i64, message: impl Into<String>) -> Self {
        Self { code: Some(code), message: message.into() }
    }
}

/// JavaScript truthiness, which is how capabilities such as `diagnosticProvider` are read.
pub fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) | Some(Value::Bool(false)) => false,
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Number(n)) => n.as_f64() != Some(0.0),
        Some(_) => true,
    }
}

pub struct DocInit {
    pub key: String,
    pub path: String,
    pub uri: String,
    pub language_id: String,
    pub version: i64,
    pub text: String,
}

struct Doc {
    /// Tells a re-opened document apart from the one a pending diagnostics pull was started for.
    id: u64,
    path: String,
    uri: String,
    language_id: String,
    version: i64,
    text: String,
    result_id: Option<Value>,
    pull: Option<AbortHandle>,
}

type Pending = oneshot::Sender<Result<Value, RpcErr>>;
type Ready = Option<Result<(), String>>;

struct Inner {
    config: ServerConfig,
    state: &'static str,
    caps: Option<Value>,
    regs: Vec<(String, String)>,
    docs: HashMap<String, Doc>,
    doc_seq: u64,
    pending: HashMap<u64, Pending>,
    seq: u64,
    restarts: u32,
    /// Incremented per start; tasks of an older process compare their generation and stand down.
    gen: u64,
    child_gen: Option<u64>,
    pid: Option<u32>,
    tx: Option<mpsc::UnboundedSender<Vec<u8>>>,
    stopping: bool,
    restart_task: Option<AbortHandle>,
    idle: Option<AbortHandle>,
    ready: watch::Receiver<Ready>,
    exit_waiters: Vec<oneshot::Sender<()>>,
}

pub struct Server {
    pub key: String,
    pub root: String,
    sh: Arc<Shared>,
    inner: Mutex<Inner>,
}

fn exit_detail(code: Option<i32>, signal: Option<i32>) -> String {
    let code = code.map_or_else(|| "null".to_string(), |c| c.to_string());
    match signal {
        Some(s) => format!("code {code}, signal {s}"),
        None => format!("code {code}"),
    }
}

#[cfg(unix)]
fn exit_parts(st: &std::process::ExitStatus) -> (Option<i32>, Option<i32>) {
    use std::os::unix::process::ExitStatusExt;
    (st.code(), st.signal())
}
#[cfg(not(unix))]
fn exit_parts(st: &std::process::ExitStatus) -> (Option<i32>, Option<i32>) {
    (st.code(), None)
}

/// `section` of the settings object ("a.b.c"); no section means the whole object.
fn lookup(settings: Option<&Value>, section: Option<&str>) -> Value {
    let Some(mut cur) = settings else { return Value::Null };
    for k in section.filter(|s| !s.is_empty()).map(|s| s.split('.').collect::<Vec<_>>()).unwrap_or_default() {
        match cur.get(k) {
            Some(v) => cur = v,
            None => return Value::Null,
        }
    }
    cur.clone()
}

impl Server {
    pub fn new(config: ServerConfig, root: String, sh: Arc<Shared>) -> Arc<Self> {
        let key = format!("{}\u{0}{root}", config.id);
        let (_, ready) = watch::channel(None);
        let inner = Inner {
            config,
            state: "stopped",
            caps: None,
            regs: vec![],
            docs: HashMap::new(),
            doc_seq: 0,
            pending: HashMap::new(),
            seq: 0,
            restarts: 0,
            gen: 0,
            child_gen: None,
            pid: None,
            tx: None,
            stopping: false,
            restart_task: None,
            idle: None,
            ready,
            exit_waiters: vec![],
        };
        Arc::new(Self { key, root, sh, inner: Mutex::new(inner) })
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn name(&self) -> String {
        self.lock().config.id.clone()
    }
    pub fn config(&self) -> ServerConfig {
        self.lock().config.clone()
    }
    pub fn set_config(&self, c: ServerConfig) {
        self.lock().config = c;
    }
    pub fn state(&self) -> &'static str {
        self.lock().state
    }
    pub fn running(&self) -> bool {
        self.lock().child_gen.is_some()
    }
    pub fn doc_count(&self) -> usize {
        self.lock().docs.len()
    }
    pub fn has_doc(&self, key: &str) -> bool {
        self.lock().docs.contains_key(key)
    }
    pub fn doc_uri(&self, key: &str) -> Option<String> {
        self.lock().docs.get(key).map(|d| d.uri.clone())
    }
    pub fn capability(&self, name: &str) -> bool {
        truthy(self.lock().caps.as_ref().and_then(|c| c.get(name)))
    }
    pub fn reset_restarts(&self) {
        self.lock().restarts = 0;
    }
    /// Forget the idle timer without cancelling it (the timer itself is stopping the server).
    pub fn take_idle(&self) {
        self.lock().idle = None;
    }
    pub fn set_idle(&self, h: Option<AbortHandle>) {
        if let Some(old) = std::mem::replace(&mut self.lock().idle, h) {
            old.abort();
        }
    }

    fn info_of(&self, g: &Inner) -> Value {
        let mut regs: Vec<&str> = vec![];
        for (_, m) in &g.regs {
            if !regs.contains(&m.as_str()) {
                regs.push(m);
            }
        }
        json!({
            "key": self.key, "name": g.config.id, "root": self.root, "state": g.state, "languages": g.config.languages,
            "capabilities": g.caps.clone().unwrap_or(Value::Null), "registrations": regs, "restarts": g.restarts,
        })
    }

    pub fn info(&self) -> Value {
        let g = self.lock();
        self.info_of(&g)
    }

    fn emit_state(&self, detail: Option<String>) {
        let mut v = self.info();
        if let (Some(d), Some(m)) = (detail, v.as_object_mut()) {
            m.insert("detail".into(), Value::String(d));
        }
        if let Some(m) = v.as_object_mut() {
            m.insert("type".into(), json!("state"));
        }
        self.sh.emit(v);
    }

    fn set_state(&self, state: &'static str, detail: Option<String>) {
        self.lock().state = state;
        self.emit_state(detail);
    }

    fn log(&self, level: &str, text: &str) {
        let name = self.name();
        self.sh.log(&name, level, text);
    }

    // ---- process lifecycle
    pub fn start(self: &Arc<Self>) {
        let (cfg, gen, ready_tx) = {
            let mut g = self.lock();
            g.stopping = false;
            g.caps = None;
            g.regs.clear();
            g.gen += 1;
            let (tx, rx) = watch::channel(None);
            g.ready = rx;
            (g.config.clone(), g.gen, tx)
        };
        let sh = &self.sh;
        let (platform, win) = (sh.opts.platform.as_str(), sh.win());
        let resolved = cfg.resolved.clone().unwrap_or_default();
        let exists = |p: &str| is_executable(p, platform);
        let read = |f: &str| std::fs::read_to_string(f).ok();
        let node = || which("node", platform, &sh.opts.env, &exists);
        let spec = match spawn_spec(&resolved, &cfg.args, platform, &SpecIo { read: &read, exists: &exists, node: &node }) {
            Ok(s) => s,
            Err(e) => {
                self.log("error", &format!("Cannot start: {e}"));
                self.lock().stopping = true;
                self.set_state("error", Some(e.clone()));
                let _ = ready_tx.send(Some(Err(e)));
                return;
            }
        };
        let mut env = sh.opts.env.clone();
        let pk = path_key(&env);
        let old = env.get(&pk).cloned().unwrap_or_default();
        env.insert(pk, format!("{}{}{old}", dirname(&resolved, win), if win { ';' } else { ':' }));
        self.log("info", &format!("Starting {resolved} {} in {}", cfg.args.join(" "), self.root));
        self.set_state("starting", None);
        let mut child = match proc::build_command(&spec, &self.root, &env).spawn() {
            Ok(c) => c,
            Err(e) => {
                let msg = format!("Cannot start: {e}");
                self.log("error", &msg);
                self.lock().child_gen = Some(gen);
                let _ = ready_tx.send(Some(Err(msg)));
                self.on_exit(gen, None, None);
                return;
            }
        };
        let (wtx, mut wrx) = mpsc::unbounded_channel::<Vec<u8>>();
        let pid = child.id();
        {
            let mut g = self.lock();
            g.child_gen = Some(gen);
            g.pid = pid;
            g.tx = Some(wtx);
        }
        if let Some(p) = pid {
            proc::track(p);
        }
        if let Some(mut stdin) = child.stdin.take() {
            tokio::spawn(async move {
                while let Some(buf) = wrx.recv().await {
                    if stdin.write_all(&buf).await.is_err() || stdin.flush().await.is_err() {
                        break; // the server died while we were writing: the exit handler takes over
                    }
                }
            });
        }
        if let Some(mut out) = child.stdout.take() {
            let me = self.clone();
            tokio::spawn(async move {
                let mut reader = MessageReader::default();
                let mut buf = vec![0u8; 64 * 1024];
                while let Ok(n) = out.read(&mut buf).await {
                    if n == 0 {
                        break;
                    }
                    for f in reader.feed(&buf[..n]) {
                        match f {
                            Frame::Message(m) => me.on_message(gen, m),
                            Frame::Error { message, fatal } => me.on_bad_frame(gen, &message, fatal),
                        }
                    }
                }
            });
        }
        if let Some(err) = child.stderr.take() {
            let me = self.clone();
            tokio::spawn(async move {
                let mut lines = tokio::io::BufReader::new(err);
                let mut line = Vec::new();
                while lines.read_until(b'\n', &mut line).await.is_ok_and(|n| n > 0) {
                    let text = String::from_utf8_lossy(&line);
                    me.log("info", &format!("[stderr] {}", text.trim_end()));
                    line.clear();
                }
            });
        }
        let me = self.clone();
        tokio::spawn(async move {
            let (code, signal) = child.wait().await.map(|s| exit_parts(&s)).unwrap_or((None, None));
            me.on_exit(gen, code, signal);
        });
        let me = self.clone();
        tokio::spawn(async move { me.initialize(gen, cfg, ready_tx).await });
    }

    async fn initialize(self: Arc<Self>, gen: u64, cfg: ServerConfig, ready_tx: watch::Sender<Ready>) {
        let name = basename(&self.root, self.sh.win());
        let folder = json!({ "uri": path_to_uri(&self.root), "name": if name.is_empty() { self.root.clone() } else { name } });
        let mut params = json!({
            "processId": std::process::id(), "clientInfo": { "name": "TextMason" }, "locale": "en", "rootUri": folder["uri"],
            "rootPath": self.root, "workspaceFolders": [folder], "capabilities": client_capabilities(), "trace": "off",
        });
        if let Some(o) = &cfg.initialization_options {
            params["initializationOptions"] = o.clone();
        }
        match self.request("initialize", Some(params), Some(self.sh.opts.start_timeout), None).await {
            Ok(res) => {
                let caps = res.get("capabilities").filter(|c| truthy(Some(c))).cloned().unwrap_or_else(|| json!({}));
                {
                    let mut g = self.lock();
                    if g.child_gen != Some(gen) {
                        drop(g);
                        let _ = ready_tx.send(Some(Err("Language server exited".into())));
                        return;
                    }
                    g.caps = Some(caps);
                    self.send_in(&g, json!({ "method": "initialized", "params": {} }));
                    if let Some(s) = &cfg.settings {
                        self.send_in(&g, json!({ "method": "workspace/didChangeConfiguration", "params": { "settings": s } }));
                    }
                    g.state = "ready";
                    // documents opened while the server was starting (or before a restart) are synced now
                    let keys: Vec<String> = g.docs.keys().cloned().collect();
                    for k in keys {
                        if let Some(d) = g.docs.get(&k) {
                            let msg = did_open(d);
                            self.send_in(&g, msg);
                        }
                        self.pull_in(&mut g, &k);
                    }
                }
                self.emit_state(None);
                let _ = ready_tx.send(Some(Ok(())));
            }
            Err(e) => {
                let current = self.lock().child_gen == Some(gen);
                if current {
                    // a server that refuses to initialize will not get better by restarting
                    self.log("error", &format!("Initialize failed: {}", e.message));
                    self.lock().stopping = true;
                    self.set_state("error", Some(e.message.clone()));
                    self.kill();
                }
                let _ = ready_tx.send(Some(Err(e.message)));
            }
        }
    }

    fn on_bad_frame(&self, gen: u64, message: &str, fatal: bool) {
        self.log("error", &format!("Bad message: {message}"));
        if fatal && self.lock().child_gen == Some(gen) {
            self.lock().stopping = true;
            self.set_state("error", Some(message.to_string()));
            self.kill();
        }
    }

    fn on_exit(self: &Arc<Self>, gen: u64, code: Option<i32>, signal: Option<i32>) {
        let (pending, waiters, stopping, state, restarts) = {
            let mut g = self.lock();
            if g.child_gen != Some(gen) {
                return;
            }
            g.child_gen = None;
            g.tx = None;
            if let Some(p) = g.pid.take() {
                proc::untrack(p);
            }
            (std::mem::take(&mut g.pending), std::mem::take(&mut g.exit_waiters), g.stopping, g.state, g.restarts)
        };
        for (_, tx) in pending {
            let _ = tx.send(Err(RpcErr::new("Language server exited")));
        }
        for w in waiters {
            let _ = w.send(());
        }
        if stopping {
            if state != "error" {
                self.set_state("stopped", None);
            }
            return;
        }
        self.log("error", &format!("Exited unexpectedly ({})", exit_detail(code, signal)));
        if restarts >= MAX_RESTARTS {
            self.set_state("error", Some(format!("stopped after {MAX_RESTARTS} restarts")));
            return;
        }
        let delay = self.sh.opts.backoff * 2u32.pow(restarts);
        self.lock().restarts += 1;
        self.set_state("error", Some(format!("restarting in {} ms", delay.as_millis())));
        let me = self.clone();
        let h = tokio::spawn(async move {
            tokio::time::sleep(delay).await;
            me.start();
        });
        self.lock().restart_task = Some(h.abort_handle());
    }

    pub fn kill(&self) {
        if let Some(pid) = self.lock().pid {
            proc::kill_tree(pid);
        }
    }

    /// Polite shutdown (`shutdown` + `exit`) for a ready server, then the process tree is killed if it lingers.
    pub async fn stop(self: &Arc<Self>) {
        let (exited, was_ready) = {
            let mut g = self.lock();
            g.stopping = true;
            if let Some(t) = g.restart_task.take() {
                t.abort();
            }
            if g.child_gen.is_none() {
                let stopped = g.state == "stopped";
                drop(g);
                if !stopped {
                    self.set_state("stopped", None);
                }
                return;
            }
            let (tx, rx) = oneshot::channel();
            g.exit_waiters.push(tx);
            (rx, g.state == "ready")
        };
        if was_ready {
            let _ = self.request("shutdown", Some(Value::Null), Some(Duration::from_secs(2)), None).await;
            self.notify("exit", None);
        }
        let me = self.clone();
        let grace = Duration::from_millis(if was_ready { 1000 } else { 0 });
        let killer = tokio::spawn(async move {
            tokio::time::sleep(grace).await;
            me.kill();
        });
        let _ = exited.await;
        killer.abort();
    }

    /// The outcome of the latest start: Ok once initialized, the error when it failed.
    pub async fn wait_ready(&self) -> Result<(), String> {
        let mut rx = self.lock().ready.clone();
        loop {
            if let Some(r) = rx.borrow().clone() {
                return r;
            }
            if rx.changed().await.is_err() {
                return Err("Language server is not running".into());
            }
        }
    }

    // ---- JSON-RPC
    /// Queue a message while holding the state lock, so messages about one document keep their order.
    fn send_in(&self, g: &Inner, msg: Value) -> bool {
        let Some(tx) = &g.tx else { return false };
        let mut full = Map::new();
        full.insert("jsonrpc".into(), json!("2.0"));
        if let Value::Object(m) = msg {
            full.extend(m);
        }
        let full = Value::Object(full);
        self.sh.trace(&g.config.id, "→", &full);
        tx.send(encode_message(&full)).is_ok()
    }

    fn send(&self, msg: Value) -> bool {
        let g = self.lock();
        self.send_in(&g, msg)
    }

    pub fn notify(&self, method: &str, params: Option<Value>) {
        let mut m = json!({ "method": method });
        if let Some(p) = params {
            m["params"] = p;
        }
        self.send(m);
    }

    /// Send a request and wait for its answer. `on_id` learns the id first (for cancellation by the UI's token).
    pub async fn request(self: &Arc<Self>, method: &str, params: Option<Value>, timeout: Option<Duration>, on_id: Option<&(dyn Fn(u64) + Send + Sync)>) -> Result<Value, RpcErr> {
        let id = {
            let mut g = self.lock();
            g.seq += 1;
            g.seq
        };
        if let Some(f) = on_id {
            f(id);
        }
        let rx = {
            let mut g = self.lock();
            if g.tx.is_none() {
                return Err(RpcErr::new("Language server is not running"));
            }
            let (tx, rx) = oneshot::channel();
            g.pending.insert(id, tx);
            let mut m = json!({ "id": id, "method": method });
            if let Some(p) = params {
                m["params"] = p;
            }
            self.send_in(&g, m);
            rx
        };
        let answer = match timeout {
            Some(t) => match tokio::time::timeout(t, rx).await {
                Ok(r) => r,
                Err(_) => {
                    if self.lock().pending.remove(&id).is_some() {
                        self.notify("$/cancelRequest", Some(json!({ "id": id })));
                    }
                    return Err(RpcErr::new(format!("{method} timed out after {} ms", t.as_millis())));
                }
            },
            None => rx.await,
        };
        answer.unwrap_or_else(|_| Err(RpcErr::new("Language server exited")))
    }

    pub fn cancel(&self, id: u64) -> bool {
        let Some(tx) = self.lock().pending.remove(&id) else { return false };
        self.notify("$/cancelRequest", Some(json!({ "id": id })));
        let _ = tx.send(Err(RpcErr::coded(CANCELLED, "Request cancelled")));
        true
    }

    fn on_message(self: &Arc<Self>, gen: u64, msg: Value) {
        if self.lock().child_gen != Some(gen) {
            return;
        }
        self.sh.trace(&self.name(), "←", &msg);
        let params = msg.get("params").filter(|p| !p.is_null()).cloned().unwrap_or_else(|| json!({}));
        match (msg.get("method"), msg.get("id")) {
            (None, id) => {
                let Some(id) = id.and_then(Value::as_u64) else { return };
                let Some(tx) = self.lock().pending.remove(&id) else { return };
                let r = match msg.get("error") {
                    Some(e) => Err(RpcErr { code: e.get("code").and_then(Value::as_i64), message: e.get("message").and_then(Value::as_str).unwrap_or("Language server error").to_string() }),
                    None => Ok(msg.get("result").cloned().unwrap_or(Value::Null)),
                };
                let _ = tx.send(r);
            }
            (Some(method), Some(id)) => {
                let (me, id, method) = (self.clone(), id.clone(), method.as_str().unwrap_or("").to_string());
                tokio::spawn(async move {
                    let reply = match me.server_request(&method, params).await {
                        Ok(result) => json!({ "id": id, "result": result }),
                        Err(e) => json!({ "id": id, "error": { "code": e.code.unwrap_or(-32603), "message": e.message } }),
                    };
                    me.send(reply);
                });
            }
            (Some(method), None) => self.on_notification(method.as_str().unwrap_or(""), &params),
        }
    }

    async fn server_request(self: &Arc<Self>, method: &str, params: Value) -> Result<Value, RpcErr> {
        match method {
            "workspace/configuration" => {
                let items = params.get("items").and_then(Value::as_array).ok_or_else(|| RpcErr::coded(-32602, "items must be an array"))?;
                let settings = self.lock().config.settings.clone();
                Ok(Value::Array(items.iter().map(|it| lookup(settings.as_ref(), it.get("section").and_then(Value::as_str))).collect()))
            }
            "workspace/workspaceFolders" => Ok(json!([{ "uri": path_to_uri(&self.root), "name": basename(&self.root, self.sh.win()) }])),
            "window/workDoneProgress/create" => Ok(Value::Null),
            "workspace/diagnostic/refresh" => {
                let mut g = self.lock();
                let keys: Vec<String> = g.docs.keys().cloned().collect();
                for k in keys {
                    self.pull_in(&mut g, &k);
                }
                Ok(Value::Null)
            }
            "client/registerCapability" | "client/unregisterCapability" => {
                {
                    let mut g = self.lock();
                    if method == "client/registerCapability" {
                        for r in params.get("registrations").and_then(Value::as_array).into_iter().flatten() {
                            let id = r.get("id").and_then(Value::as_str).unwrap_or("").to_string();
                            let m = r.get("method").and_then(Value::as_str).unwrap_or("").to_string();
                            match g.regs.iter_mut().find(|(i, _)| *i == id) {
                                Some(e) => e.1 = m,
                                None => g.regs.push((id, m)),
                            }
                        }
                    } else {
                        // the spec spells the field "unregisterations"; accept the corrected spelling too
                        let list = params.get("unregisterations").or_else(|| params.get("unregistrations")).and_then(Value::as_array).cloned().unwrap_or_default();
                        for r in list {
                            let id = r.get("id").and_then(Value::as_str).unwrap_or("");
                            g.regs.retain(|(i, _)| i != id);
                        }
                    }
                }
                self.emit_state(None);
                Ok(Value::Null)
            }
            "workspace/applyEdit" => {
                // a server may only edit files in its workspace or documents open in TextMason
                let paths: Vec<String> = workspace_edit_uris(params.get("edit").unwrap_or(&Value::Null)).into_iter().map(|u| uri_to_path(&u, &self.sh.opts.platform).unwrap_or(u)).collect();
                let outside = self.sh.outside(&paths, std::slice::from_ref(&self.root));
                if outside.is_empty() {
                    return Ok(self.sh.ask_renderer(&self.name(), method, params).await);
                }
                self.log("error", &format!("Refused workspace/applyEdit outside the workspace: {}", outside.join(", ")));
                Ok(json!({ "applied": false, "failureReason": "Edits outside the workspace are not allowed" }))
            }
            "window/showMessageRequest" => Ok(self.sh.ask_renderer(&self.name(), method, params).await),
            _ => Err(RpcErr::coded(-32601, format!("Unhandled method {method}"))),
        }
    }

    fn on_notification(&self, method: &str, params: &Value) {
        match method {
            "textDocument/publishDiagnostics" => self.on_diagnostics(params),
            "window/showMessage" => self.sh.emit(json!({ "type": "message", "name": self.name(), "level": params.get("type"), "text": params.get("message") })),
            "window/logMessage" => {
                let level = if params.get("type").and_then(Value::as_i64) == Some(1) { "error" } else { "info" };
                self.log(level, params.get("message").and_then(Value::as_str).unwrap_or(""));
            }
            "$/progress" => self.sh.emit(json!({ "type": "progress", "key": self.key, "name": self.name(), "token": params.get("token"), "value": params.get("value") })),
            _ => {}
        }
    }

    fn on_diagnostics(&self, params: &Value) {
        let Some(p) = params.get("uri").and_then(Value::as_str).and_then(|u| uri_to_path(u, &self.sh.opts.platform)) else { return };
        let diagnostics = params.get("diagnostics").filter(|d| d.is_array()).cloned().unwrap_or_else(|| json!([]));
        let mut ev = json!({ "type": "diagnostics", "key": self.key, "path": p, "diagnostics": diagnostics });
        if let Some(v) = params.get("version") {
            ev["version"] = v.clone();
        }
        self.sh.emit(ev);
    }

    // ---- document sync (the server's copy of each document is kept so a restarted server can be re-synced)
    fn sync_kind(g: &Inner) -> i64 {
        match g.caps.as_ref().and_then(|c| c.get("textDocumentSync")) {
            Some(Value::Number(n)) => n.as_i64().unwrap_or(1),
            Some(s) => s.get("change").and_then(Value::as_i64).unwrap_or(1),
            None => 1,
        }
    }

    pub fn open_doc(self: &Arc<Self>, d: DocInit) {
        let mut g = self.lock();
        if let Some(old) = g.docs.remove(&d.key).and_then(|o| o.pull) {
            old.abort();
        }
        g.doc_seq += 1;
        let doc = Doc { id: g.doc_seq, path: d.path, uri: d.uri, language_id: d.language_id, version: d.version, text: d.text, result_id: None, pull: None };
        let msg = did_open(&doc);
        g.docs.insert(d.key.clone(), doc);
        if g.state != "ready" {
            return;
        }
        self.send_in(&g, msg);
        self.pull_in(&mut g, &d.key);
    }

    /// Ok(false) when the document is not open here.
    pub fn change_doc(self: &Arc<Self>, key: &str, version: i64, changes: &[Change]) -> Result<bool, String> {
        let mut g = self.lock();
        let Some(doc) = g.docs.get_mut(key) else { return Ok(false) };
        doc.text = apply_content_changes(&doc.text, changes)?;
        doc.version = version;
        let (uri, text) = (doc.uri.clone(), doc.text.clone());
        let kind = Self::sync_kind(&g);
        if g.state != "ready" || kind == 0 {
            return Ok(true);
        }
        let content: Vec<Value> = if kind == 2 {
            changes.iter().map(|c| match &c.range { Some(r) => json!({ "range": r, "text": c.text }), None => json!({ "text": c.text }) }).collect()
        } else {
            vec![json!({ "text": text })]
        };
        self.send_in(&g, json!({ "method": "textDocument/didChange", "params": { "textDocument": { "uri": uri, "version": version }, "contentChanges": content } }));
        self.pull_in(&mut g, key);
        Ok(true)
    }

    pub fn save_doc(&self, key: &str) {
        let g = self.lock();
        let Some(doc) = g.docs.get(key) else { return };
        if g.state != "ready" {
            return;
        }
        let save = g.caps.as_ref().and_then(|c| c.get("textDocumentSync")).and_then(|s| s.get("save")).filter(|s| truthy(Some(s)));
        if let Some(save) = save {
            let mut params = json!({ "textDocument": { "uri": doc.uri } });
            if truthy(save.get("includeText")) {
                params["text"] = json!(doc.text);
            }
            self.send_in(&g, json!({ "method": "textDocument/didSave", "params": params }));
        }
    }

    pub fn close_doc(&self, key: &str) {
        let mut g = self.lock();
        let Some(doc) = g.docs.remove(key) else { return };
        if let Some(p) = doc.pull {
            p.abort();
        }
        if g.state == "ready" {
            self.send_in(&g, json!({ "method": "textDocument/didClose", "params": { "textDocument": { "uri": doc.uri } } }));
        }
    }

    /// Pull diagnostics (LSP 3.17) for servers that do not publish them, debounced per document.
    fn pull_in(self: &Arc<Self>, g: &mut Inner, key: &str) {
        if !truthy(g.caps.as_ref().and_then(|c| c.get("diagnosticProvider"))) {
            return;
        }
        let delay = self.sh.opts.pull_delay;
        let Some(doc) = g.docs.get_mut(key) else { return };
        if let Some(old) = doc.pull.take() {
            old.abort();
        }
        let (me, key, id) = (self.clone(), key.to_string(), doc.id);
        let h = tokio::spawn(async move {
            tokio::time::sleep(delay).await;
            me.run_pull(&key, id).await;
        });
        doc.pull = Some(h.abort_handle());
    }

    async fn run_pull(self: &Arc<Self>, key: &str, id: u64) {
        let (uri, path, version, prev) = {
            let g = self.lock();
            let Some(d) = g.docs.get(key).filter(|d| d.id == id) else { return };
            (d.uri.clone(), d.path.clone(), d.version, d.result_id.clone())
        };
        let mut params = json!({ "textDocument": { "uri": uri } });
        if let Some(p) = prev {
            params["previousResultId"] = p;
        }
        match self.request("textDocument/diagnostic", Some(params), Some(self.sh.opts.timeout), None).await {
            Ok(r) => {
                if r.get("kind").and_then(Value::as_str) != Some("full") {
                    return;
                }
                {
                    let mut g = self.lock();
                    let Some(d) = g.docs.get_mut(key).filter(|d| d.id == id) else { return };
                    d.result_id = r.get("resultId").filter(|v| !v.is_null()).cloned();
                }
                self.on_diagnostics(&json!({ "uri": uri, "version": version, "diagnostics": r.get("items").cloned().unwrap_or(Value::Null) }));
            }
            Err(e) => self.log("info", &format!("Diagnostics for {path}: {}", e.message)),
        }
    }
}

fn did_open(d: &Doc) -> Value {
    json!({ "method": "textDocument/didOpen", "params": { "textDocument": { "uri": d.uri, "languageId": d.language_id, "version": d.version, "text": d.text } } })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truthiness_follows_javascript() {
        assert!(!truthy(None) && !truthy(Some(&Value::Null)) && !truthy(Some(&json!(false))) && !truthy(Some(&json!(0))) && !truthy(Some(&json!(""))));
        assert!(truthy(Some(&json!(true))) && truthy(Some(&json!({}))) && truthy(Some(&json!(1))) && truthy(Some(&json!("x"))) && truthy(Some(&json!([]))));
    }

    #[test]
    fn settings_lookup_by_section() {
        let s = json!({ "fake": { "level": 2 } });
        assert_eq!(lookup(Some(&s), Some("fake.level")), json!(2));
        assert_eq!(lookup(Some(&s), Some("missing.key")), Value::Null);
        assert_eq!(lookup(Some(&s), None), s);
        assert_eq!(lookup(Some(&s), Some("")), s);
        assert_eq!(lookup(None, Some("x")), Value::Null);
    }

    #[test]
    fn exit_details() {
        assert_eq!(exit_detail(Some(3), None), "code 3");
        assert_eq!(exit_detail(None, Some(9)), "code null, signal 9");
    }
}
