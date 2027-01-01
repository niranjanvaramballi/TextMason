//! Debug sessions: starting adapters, the initialize → launch/attach → breakpoints → configurationDone handshake,
//! answering the adapter's own requests and forwarding events to the UI on `debug:event`.
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::AsyncReadExt;
use tokio::runtime::Handle;
use tokio::sync::Notify;

use crate::client::{lock, BoxFuture, Client, Handler};
use crate::config::{self, adapter_for, launch_arguments, launch_templates, parse_launch_json, substitute_variables, truthy, Spec, VarContext};
use crate::proc::{self, connect_tcp, free_port, kill_tree, spawn_adapter, spawn_process, Proc, SpawnOpts};

/// What the service needs from the application around it.
pub trait Env: Send + Sync + 'static {
    fn emit(&self, channel: &str, payload: Value);
    /// The settings object (`debug.*` keys name adapter programs).
    fn settings(&self) -> Value;
    /// Asks the user to trust a folder (blocking, may show a dialog); true when it is trusted.
    fn request_trust(&self, folder: &str, reason: &str) -> bool;
    fn platform(&self) -> &'static str;
}

#[derive(Clone, Copy)]
pub struct Options {
    pub timeout_ms: u64,
    pub launch_timeout_ms: u64,
}

impl Default for Options {
    fn default() -> Self {
        Options { timeout_ms: 10_000, launch_timeout_ms: 60_000 }
    }
}

// Requests the UI may send through debug:request. Lifecycle requests have their own channels.
const PASS_THROUGH: &[&str] = &["threads", "stackTrace", "scopes", "variables", "evaluate", "setVariable", "setExpression", "continue", "next", "stepIn", "stepOut", "stepBack", "reverseContinue", "pause", "source", "loadedSources", "exceptionInfo", "completions", "restartFrame", "goto", "modules"];
const RESUMES: &[&str] = &["continue", "next", "stepIn", "stepOut", "stepBack", "reverseContinue", "restartFrame", "goto"];
const FORWARDED: &[&str] = &["stopped", "continued", "output", "breakpoint", "thread", "terminated", "exited"];
const OUTPUT_FLUSH: Duration = Duration::from_millis(16);
const OUTPUT_MAX: usize = 64 * 1024;

struct OutBuf {
    category: String,
    text: String,
    generation: u64,
}

struct Session {
    id: u64,
    name: String,
    ty: String,
    cfg: Value,
    folder: String,
    file: String,
    parent: Option<Arc<Session>>,
    state: Mutex<&'static str>,
    capabilities: Mutex<Value>,
    client: Mutex<Option<Arc<Client>>>,
    child_spec: Mutex<Option<Spec>>,
    procs: Mutex<Vec<Proc>>,
    /// stdin of an adapter we talk to over TCP: closing it could make the adapter exit
    keep_open: Mutex<Vec<tokio::process::ChildStdin>>,
    children: Mutex<Vec<u64>>,
    configured: AtomicBool,
    stopping: AtomicBool,
    initialized: Notify,
    out: Mutex<Option<OutBuf>>,
}

impl Session {
    fn client(&self) -> Option<Arc<Client>> {
        lock(&self.client).clone()
    }
    fn state(&self) -> &'static str {
        *lock(&self.state)
    }
}

pub struct StartOpts {
    pub config: Value,
    pub folder: String,
    pub file: String,
    pub breakpoints: Option<Vec<(String, Vec<Value>)>>,
    pub function_breakpoints: Option<Vec<Value>>,
    pub exception_filters: Option<Vec<String>>,
}

impl StartOpts {
    pub fn new(config: Value, folder: &str, file: &str) -> Self {
        StartOpts { config, folder: folder.into(), file: file.into(), breakpoints: None, function_breakpoints: None, exception_filters: None }
    }
}

struct Inner {
    env: Arc<dyn Env>,
    opts: Options,
    sessions: Mutex<BTreeMap<u64, Arc<Session>>>,
    seq: AtomicU64,
    out_generation: AtomicU64,
    breakpoints: Mutex<Vec<(String, Vec<Value>)>>,
    function_breakpoints: Mutex<Vec<Value>>,
    exception_filters: Mutex<Vec<String>>,
}

/// All debug sessions of the application.
#[derive(Clone)]
pub struct Service(Arc<Inner>);

/// Keeps the listed non-empty values (the adapter rejects `null` and `""` fields).
fn pick(src: &Value, keys: &[&str]) -> Value {
    Value::Object(keys.iter().filter_map(|k| src.get(*k).filter(|v| !v.is_null() && v.as_str() != Some("")).map(|v| (k.to_string(), v.clone()))).collect())
}

fn base_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

fn process_env() -> Vec<(String, String)> {
    std::env::vars_os().filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?))).collect()
}

fn describe_adapter(spec: &Spec) -> String {
    match &spec.command {
        Some(c) => format!("\"{}\"", std::iter::once(c.as_str()).chain(spec.args.iter().map(String::as_str)).collect::<Vec<_>>().join(" ")),
        None => format!("at {}:{}", spec.host.as_deref().unwrap_or("127.0.0.1"), spec.port.unwrap_or(0)),
    }
}

impl Service {
    pub fn new(env: Arc<dyn Env>, opts: Options) -> Service {
        Service(Arc::new(Inner { env, opts, sessions: Mutex::new(BTreeMap::new()), seq: AtomicU64::new(0), out_generation: AtomicU64::new(0), breakpoints: Mutex::new(vec![]), function_breakpoints: Mutex::new(vec![]), exception_filters: Mutex::new(vec![]) }))
    }

    pub async fn start(&self, o: StartOpts) -> Result<Value, String> {
        self.0.start(o, None).await
    }
    /// Starts `<folder>/.textmason/launch.json`'s configuration `name`. A workspace file can name any program, so the folder must be trusted.
    pub async fn start_from_launch_json(&self, name: &str, o: StartOpts) -> Result<Value, String> {
        self.0.start_from_launch_json(name, o).await
    }
    /// Debugs the open file with a built-in preset (no launch.json).
    pub async fn start_preset(&self, preset: &str, o: StartOpts) -> Result<Value, String> {
        self.0.start_preset(preset, o).await
    }
    pub fn list(&self) -> Value {
        Value::Array(lock(&self.0.sessions).values().map(|s| self.0.info(s)).collect())
    }
    pub async fn request(&self, id: u64, command: &str, args: Value) -> Result<Value, String> {
        self.0.request(id, command, args).await
    }
    pub async fn restart(&self, id: u64) -> Result<Value, String> {
        self.0.restart(id).await
    }
    pub async fn stop(&self, id: u64) -> bool {
        self.0.stop(id).await
    }
    pub async fn set_breakpoints(&self, path: &str, list: Vec<Value>) -> Vec<String> {
        {
            let mut all = lock(&self.0.breakpoints);
            match (all.iter().position(|(p, _)| p == path), list.is_empty()) {
                (Some(i), true) => {
                    all.remove(i);
                }
                (Some(i), false) => all[i].1 = list.clone(),
                (None, false) => all.push((path.to_string(), list.clone())),
                (None, true) => {}
            }
        }
        let path = path.to_string();
        self.0.each_session(move |inner, s| {
            let (path, list) = (path.clone(), list.clone());
            Box::pin(async move { inner.send_breakpoints(&s, &path, &list).await })
        }).await
    }
    pub async fn set_function_breakpoints(&self, list: Vec<Value>) -> Vec<String> {
        *lock(&self.0.function_breakpoints) = list;
        self.0.each_session(|inner, s| Box::pin(async move { inner.send_function_breakpoints(&s).await })).await
    }
    pub async fn set_exception_filters(&self, list: Vec<String>) -> Vec<String> {
        *lock(&self.0.exception_filters) = list;
        self.0.each_session(|inner, s| Box::pin(async move { inner.send_exception_filters(&s).await })).await
    }
    /// App quit or renderer reload: kills every adapter and debuggee tree right away.
    pub fn dispose(&self) {
        let all: Vec<Arc<Session>> = lock(&self.0.sessions).values().cloned().collect();
        for s in all {
            s.stopping.store(true, Ordering::SeqCst);
            if let Some(c) = s.client() {
                c.close("TextMason is closing");
            }
            self.0.ended(&s);
        }
    }
    #[cfg(test)]
    pub(crate) fn stored_breakpoints(&self) -> Vec<(String, Vec<Value>)> {
        lock(&self.0.breakpoints).clone()
    }
    #[cfg(test)]
    pub(crate) fn stored_functions(&self) -> Vec<Value> {
        lock(&self.0.function_breakpoints).clone()
    }
    #[cfg(test)]
    pub(crate) fn stored_filters(&self) -> Vec<String> {
        lock(&self.0.exception_filters).clone()
    }
}

struct SessionHandler {
    inner: Arc<Inner>,
    session: Arc<Session>,
    rt: Handle,
}

impl Handler for SessionHandler {
    fn event(&self, event: &str, body: Value) {
        self.inner.on_event(&self.session, event, body);
    }
    fn reverse(&self, command: String, args: Value) -> BoxFuture<Result<Value, String>> {
        let (inner, s) = (self.inner.clone(), self.session.clone());
        Box::pin(async move { inner.reverse_request(&s, &command, args).await })
    }
    fn protocol_error(&self, message: String) {
        self.inner.output(&self.session, &(message + "\n"), "stderr");
    }
    fn closed(&self, _reason: &str) {
        let (inner, id) = (self.inner.clone(), self.session.id);
        self.rt.spawn(async move { inner.stop(id).await });
    }
}

impl Inner {
    fn emit(&self, payload: Value) {
        self.env.emit("debug:event", payload);
    }

    fn info(&self, s: &Session) -> Value {
        let mut m = Map::new();
        m.insert("id".into(), json!(s.id));
        m.insert("name".into(), json!(s.name));
        m.insert("type".into(), json!(s.ty));
        if let Some(r) = s.cfg.get("request") {
            m.insert("request".into(), r.clone());
        }
        m.insert("state".into(), json!(s.state()));
        m.insert("parent".into(), json!(s.parent.as_ref().map(|p| p.id)));
        m.insert("capabilities".into(), lock(&s.capabilities).clone());
        Value::Object(m)
    }

    fn notify(&self, s: &Session, kind: &str, extra: Value) {
        self.flush_output(s);
        let mut m = json!({"session": s.id, "kind": kind});
        if let (Some(dst), Some(src)) = (m.as_object_mut(), extra.as_object()) {
            dst.extend(src.iter().map(|(k, v)| (k.clone(), v.clone())));
        }
        self.emit(m);
    }

    fn set_state(&self, s: &Session, state: &'static str) {
        self.set_state_from(s, None, state);
    }

    /// Changes the state, with `from` only when that is the state it is in.
    fn set_state_from(&self, s: &Session, from: Option<&str>, state: &'static str) {
        {
            let mut cur = lock(&s.state);
            if *cur == state || *cur == "ended" || from.is_some_and(|f| f != *cur) {
                return;
            }
            *cur = state;
        }
        self.notify(s, "session", json!({"info": self.info(s)}));
    }

    /// Output is batched (16 ms or 64 KB) so a chatty debuggee cannot flood the UI with events.
    fn output(self: &Arc<Self>, s: &Arc<Session>, text: &str, category: &str) {
        let mut ready = vec![];
        let mut timer = None;
        {
            let mut out = lock(&s.out);
            if out.as_ref().is_some_and(|o| o.category != category) {
                ready.extend(out.take());
            }
            let buf = out.get_or_insert_with(|| {
                let generation = self.out_generation.fetch_add(1, Ordering::SeqCst);
                timer = Some(generation);
                OutBuf { category: category.to_string(), text: String::new(), generation }
            });
            buf.text.push_str(text);
            if buf.text.len() >= OUTPUT_MAX {
                ready.extend(out.take());
                timer = None;
            }
        }
        for buf in ready {
            self.emit_output(s, Some(buf));
        }
        if let Some(generation) = timer {
            let (inner, s) = (self.clone(), s.clone());
            tokio::spawn(async move {
                tokio::time::sleep(OUTPUT_FLUSH).await;
                // a newer buffer (after a category change) has its own timer
                let due = {
                    let mut out = lock(&s.out);
                    if out.as_ref().is_some_and(|o| o.generation == generation) { out.take() } else { None }
                };
                inner.emit_output(&s, due);
            });
        }
    }

    fn emit_output(&self, s: &Session, buf: Option<OutBuf>) {
        if let Some(o) = buf {
            self.emit(json!({"session": s.id, "kind": "event", "event": "output", "body": {"category": o.category, "output": o.text}}));
        }
    }

    fn flush_output(&self, s: &Session) {
        let buf = lock(&s.out).take();
        self.emit_output(s, buf);
    }

    // ---- starting

    async fn start(self: &Arc<Self>, o: StartOpts, parent: Option<Arc<Session>>) -> Result<Value, String> {
        if o.config.get("type").and_then(Value::as_str).is_none() {
            return Err("A debug configuration needs a \"type\"".into());
        }
        if let Some(b) = o.breakpoints {
            *lock(&self.breakpoints) = b;
        }
        if let Some(f) = o.function_breakpoints {
            *lock(&self.function_breakpoints) = f;
        }
        if let Some(f) = o.exception_filters {
            *lock(&self.exception_filters) = f;
        }
        let (cfg, spec) = match &parent {
            Some(p) => (o.config, lock(&p.child_spec).clone().ok_or("The parent debug session is not connected")?),
            None => {
                let env = process_env();
                let cfg = substitute_variables(&o.config, &VarContext { file: &o.file, workspace_folder: &o.folder, env: &env });
                let spec = adapter_for(&cfg, self.env.platform(), &self.env.settings())?;
                (cfg, spec)
            }
        };
        let ty = cfg["type"].as_str().unwrap_or_default().to_string();
        let name = cfg.get("name").filter(|n| truthy(n)).map(config::as_text).unwrap_or_else(|| ty.clone());
        let s = Arc::new(Session {
            id: self.seq.fetch_add(1, Ordering::SeqCst) + 1,
            name,
            ty,
            cfg,
            folder: o.folder,
            file: o.file,
            parent: parent.clone(),
            state: Mutex::new("starting"),
            capabilities: Mutex::new(json!({})),
            client: Mutex::new(None),
            child_spec: Mutex::new(None),
            procs: Mutex::new(vec![]),
            keep_open: Mutex::new(vec![]),
            children: Mutex::new(vec![]),
            configured: AtomicBool::new(false),
            stopping: AtomicBool::new(false),
            initialized: Notify::new(),
            out: Mutex::new(None),
        });
        if let Some(p) = &parent {
            lock(&p.children).push(s.id);
        }
        lock(&self.sessions).insert(s.id, s.clone());
        self.notify(&s, "session", json!({"info": self.info(&s)}));
        let started = match self.connect(&s, &spec).await {
            Ok(()) => self.handshake(&s).await,
            Err(e) => Err(e),
        };
        match started {
            Ok(()) => Ok(self.info(&s)),
            Err(e) => {
                self.stop(s.id).await;
                Err(e)
            }
        }
    }

    async fn require_trust(self: &Arc<Self>, folder: &str, reason: String) -> Result<(), String> {
        let (env, folder) = (self.env.clone(), folder.to_string());
        let trusted = tokio::task::spawn_blocking(move || env.request_trust(&folder, &reason)).await.unwrap_or(false);
        if trusted {
            Ok(())
        } else {
            Err("Debugging cancelled: the folder is not trusted.".into())
        }
    }

    async fn start_from_launch_json(self: &Arc<Self>, name: &str, o: StartOpts) -> Result<Value, String> {
        let text = tokio::fs::read_to_string(std::path::Path::new(&o.folder).join(".textmason").join("launch.json")).await.map_err(|_| format!("There is no .textmason/launch.json in {}", o.folder))?;
        let config = parse_launch_json(&text)?.into_iter().find(|c| c["name"].as_str() == Some(name)).ok_or_else(|| format!(".textmason/launch.json has no configuration named \"{name}\""))?;
        let env = process_env();
        let substituted = substitute_variables(&config, &VarContext { file: &o.file, workspace_folder: &o.folder, env: &env });
        let spec = adapter_for(&substituted, self.env.platform(), &self.env.settings())?;
        self.require_trust(&o.folder, format!("Run the debug adapter {} from .textmason/launch.json", describe_adapter(&spec))).await?;
        self.start(StartOpts { config, ..o }, None).await
    }

    async fn start_preset(self: &Arc<Self>, preset: &str, o: StartOpts) -> Result<Value, String> {
        let Some((_, config)) = launch_templates().into_iter().find(|(label, c)| *label == preset && c.get("adapter").is_none()) else {
            return Err(format!("Unknown debug preset \"{preset}\""));
        };
        if config.to_string().contains("${workspaceFolder}") {
            self.require_trust(&o.folder, format!("Debug with the \"{preset}\" preset, which runs programs from this folder")).await?;
        }
        self.start(StartOpts { config, ..o }, None).await
    }

    async fn connect(self: &Arc<Self>, s: &Arc<Session>, spec: &Spec) -> Result<(), String> {
        let timeout = Duration::from_millis(self.opts.timeout_ms);
        let handler = Arc::new(SessionHandler { inner: self.clone(), session: s.clone(), rt: Handle::current() });
        let client;
        if let Some(command) = &spec.command {
            let port = match spec.port {
                Some(0) => Some(free_port()?),
                p => p,
            };
            let args: Vec<String> = spec.args.iter().map(|a| port.map_or_else(|| a.clone(), |p| a.replace("${port}", &p.to_string()))).collect();
            let mut sp = spawn_adapter(spec, &args)?;
            lock(&s.procs).push(sp.proc.clone());
            if let Some(stderr) = sp.stderr.take() {
                self.pump(s, stderr, "stderr");
            }
            let (stdout, stdin) = (sp.stdout.take(), sp.stdin.take());
            match (port, stdout, stdin) {
                (None, Some(out), Some(inp)) => {
                    *lock(&s.child_spec) = Some(spec.clone());
                    client = Client::start(out, inp, timeout, handler);
                }
                (Some(port), out, inp) => {
                    if let Some(out) = out {
                        self.pump(s, out, "console");
                    }
                    lock(&s.keep_open).extend(inp);
                    let host = spec.host.clone().unwrap_or_else(|| "127.0.0.1".into());
                    let proc = sp.proc.clone();
                    let sock = connect_tcp(&host, port, timeout, move || proc.is_alive()).await?;
                    *lock(&s.child_spec) = Some(Spec { host: Some(host), port: Some(port), ..Spec::default() });
                    let (r, w) = tokio::io::split(sock);
                    client = Client::start(r, w, timeout, handler);
                }
                _ => return Err(format!("Cannot talk to the debug adapter \"{command}\": its pipes are missing")),
            }
        } else {
            let (host, port) = (spec.host.clone().unwrap_or_else(|| "127.0.0.1".into()), spec.port.unwrap_or(0));
            let sock = connect_tcp(&host, port, timeout, || false).await?;
            *lock(&s.child_spec) = Some(spec.clone());
            let (r, w) = tokio::io::split(sock);
            client = Client::start(r, w, timeout, handler);
        }
        *lock(&s.client) = Some(client);
        Ok(())
    }

    /// Forwards what a process prints to the Debug Console.
    fn pump<R: tokio::io::AsyncRead + Send + Unpin + 'static>(self: &Arc<Self>, s: &Arc<Session>, mut reader: R, category: &'static str) {
        let (inner, s) = (self.clone(), s.clone());
        tokio::spawn(async move {
            let mut buf = vec![0u8; 16 * 1024];
            while let Ok(n) = reader.read(&mut buf).await {
                if n == 0 {
                    break;
                }
                inner.output(&s, &String::from_utf8_lossy(&buf[..n]), category);
            }
        });
    }

    async fn handshake(self: &Arc<Self>, s: &Arc<Session>) -> Result<(), String> {
        let c = s.client().ok_or("The debug adapter is not running")?;
        let caps = c.request("initialize", json!({"clientID": "textmason", "clientName": "TextMason", "adapterID": s.ty, "locale": "en", "pathFormat": "path", "linesStartAt1": true, "columnsStartAt1": true, "supportsVariableType": true, "supportsRunInTerminalRequest": true, "supportsStartDebuggingRequest": true}), None).await?;
        *lock(&s.capabilities) = caps.clone();
        // Some adapters (debugpy) answer launch only after configurationDone, so breakpoints go out once "initialized" arrives.
        let launch_timeout = Duration::from_millis(self.opts.launch_timeout_ms);
        let command = if s.cfg["request"] == "attach" { "attach" } else { "launch" };
        let launched = {
            let (c, args) = (c.clone(), launch_arguments(&s.cfg));
            tokio::spawn(async move { c.request(command, args, Some(launch_timeout)).await })
        };
        tokio::pin!(launched);
        let mut early = None;
        let wait = async {
            tokio::select! {
                _ = s.initialized.notified() => Ok(()),
                r = &mut launched => {
                    early = Some(r.map_err(|e| e.to_string()).and_then(|r| r));
                    match &early {
                        Some(Err(e)) => Err(e.clone()),
                        _ => { s.initialized.notified().await; Ok(()) }
                    }
                }
            }
        };
        tokio::time::timeout(launch_timeout, wait).await.map_err(|_| format!("Waiting for the debug adapter to initialize timed out after {} ms", self.opts.launch_timeout_ms))??;
        let breakpoints = lock(&self.breakpoints).clone();
        for (path, list) in breakpoints {
            self.send_breakpoints(s, &path, &list).await?;
        }
        self.send_function_breakpoints(s).await?;
        self.send_exception_filters(s).await?;
        s.configured.store(true, Ordering::SeqCst);
        if truthy(&caps["supportsConfigurationDoneRequest"]) {
            c.request("configurationDone", json!({}), None).await?;
        }
        match early {
            Some(r) => r.map(|_| ())?,
            None => launched.await.map_err(|e| e.to_string())?.map(|_| ())?,
        }
        // in one step: the adapter's "stopped" may arrive at the same time and must not be replaced by "running"
        self.set_state_from(s, Some("starting"), "running");
        Ok(())
    }

    async fn send_breakpoints(self: &Arc<Self>, s: &Arc<Session>, path: &str, list: &[Value]) -> Result<(), String> {
        let c = s.client().ok_or("The debug adapter is not running")?;
        let bps: Vec<Value> = list.iter().map(|b| pick(b, &["line", "column", "condition", "hitCondition", "logMessage"])).collect();
        let r = c.request("setBreakpoints", json!({"source": {"path": path, "name": base_name(path)}, "breakpoints": bps, "sourceModified": false}), None).await?;
        let verified = r.get("breakpoints").filter(|b| truthy(b)).cloned().unwrap_or_else(|| json!([]));
        self.notify(s, "breakpoints", json!({"path": path, "breakpoints": verified}));
        Ok(())
    }

    async fn send_function_breakpoints(self: &Arc<Self>, s: &Arc<Session>) -> Result<(), String> {
        if !truthy(&lock(&s.capabilities)["supportsFunctionBreakpoints"]) {
            return Ok(());
        }
        let c = s.client().ok_or("The debug adapter is not running")?;
        let list: Vec<Value> = lock(&self.function_breakpoints).iter().map(|b| pick(b, &["name", "condition", "hitCondition"])).collect();
        c.request("setFunctionBreakpoints", json!({"breakpoints": list}), None).await.map(|_| ())
    }

    async fn send_exception_filters(self: &Arc<Self>, s: &Arc<Session>) -> Result<(), String> {
        let known: Vec<String> = lock(&s.capabilities)["exceptionBreakpointFilters"].as_array().map(|l| l.iter().filter_map(|f| f["filter"].as_str().map(String::from)).collect()).unwrap_or_default();
        if known.is_empty() {
            return Ok(());
        }
        let c = s.client().ok_or("The debug adapter is not running")?;
        let filters: Vec<String> = lock(&self.exception_filters).iter().filter(|f| known.contains(f)).cloned().collect();
        c.request("setExceptionBreakpoints", json!({"filters": filters}), None).await.map(|_| ())
    }

    /// Runs `f` on every configured session in turn; failures are shown in that session's Debug Console and returned.
    async fn each_session<F>(self: &Arc<Self>, f: F) -> Vec<String>
    where
        F: Fn(Arc<Inner>, Arc<Session>) -> BoxFuture<Result<(), String>>,
    {
        let sessions: Vec<Arc<Session>> = lock(&self.sessions).values().filter(|s| s.configured.load(Ordering::SeqCst) && s.state() != "ended").cloned().collect();
        let mut errors = vec![];
        for s in sessions {
            if let Err(e) = f(self.clone(), s.clone()).await {
                self.output(&s, &(e.clone() + "\n"), "stderr");
                errors.push(e);
            }
        }
        errors
    }

    fn on_event(self: &Arc<Self>, s: &Arc<Session>, event: &str, body: Value) {
        if event == "initialized" {
            s.initialized.notify_one();
            return;
        }
        if !FORWARDED.contains(&event) {
            return;
        }
        if event == "output" {
            if let Some(text) = body["output"].as_str() {
                self.output(s, text, body["category"].as_str().unwrap_or("console"));
            }
            return;
        }
        if event == "stopped" {
            self.set_state(s, "stopped");
        }
        if event == "continued" {
            self.set_state(s, "running");
        }
        self.notify(s, "event", json!({"event": event, "body": body}));
        if event == "terminated" {
            let (inner, id) = (self.clone(), s.id);
            tokio::spawn(async move { inner.stop(id).await });
        }
    }

    // ---- requests from the UI

    fn session(&self, id: u64) -> Result<Arc<Session>, String> {
        lock(&self.sessions).get(&id).cloned().ok_or_else(|| format!("No debug session {id}"))
    }

    async fn request(self: &Arc<Self>, id: u64, command: &str, args: Value) -> Result<Value, String> {
        let s = self.session(id)?;
        if !PASS_THROUGH.contains(&command) {
            return Err(format!("Debug request \"{command}\" is not allowed"));
        }
        if RESUMES.contains(&command) {
            self.set_state(&s, "running");
        }
        s.client().ok_or("The debug adapter is not running")?.request(command, args, None).await
    }

    async fn restart(self: &Arc<Self>, id: u64) -> Result<Value, String> {
        let mut s = self.session(id)?;
        while let Some(p) = s.parent.clone() {
            s = p;
        }
        if truthy(&lock(&s.capabilities)["supportsRestartRequest"]) {
            s.client().ok_or("The debug adapter is not running")?.request("restart", json!({"arguments": launch_arguments(&s.cfg)}), None).await?;
            return Ok(self.info(&s));
        }
        self.stop(s.id).await;
        self.start(StartOpts::new(s.cfg.clone(), &s.folder, &s.file), None).await
    }

    // ---- requests from the adapter

    async fn reverse_request(self: &Arc<Self>, s: &Arc<Session>, command: &str, args: Value) -> Result<Value, String> {
        match command {
            "runInTerminal" => self.run_in_terminal(s, &args).await,
            "startDebugging" => {
                let mut config = args["configuration"].clone();
                if let Some(m) = config.as_object_mut() {
                    m.insert("request".into(), args["request"].clone());
                }
                let (inner, parent) = (self.clone(), s.clone());
                tokio::spawn(async move {
                    let o = StartOpts::new(config, &parent.folder, &parent.file);
                    if let Err(e) = inner.start(o, Some(parent.clone())).await {
                        inner.output(&parent, &format!("Child debug session failed: {e}\n"), "stderr");
                    }
                });
                Ok(json!({}))
            }
            other => Err(format!("Unsupported request \"{other}\"")),
        }
    }

    async fn run_in_terminal(self: &Arc<Self>, s: &Arc<Session>, req: &Value) -> Result<Value, String> {
        let argv: Vec<String> = req["args"].as_array().map(|a| a.iter().map(config::as_text).collect()).unwrap_or_default();
        let Some(program) = argv.first() else { return Err("runInTerminal: no command given".into()) };
        let cwd = req["cwd"].as_str();
        let env: Vec<(String, Value)> = req["env"].as_object().map(|o| o.iter().map(|(k, v)| (k.clone(), v.clone())).collect()).unwrap_or_default();
        if req["kind"] == "external" {
            if let Some(p) = proc::open_external(&argv, cwd, &env, self.env.platform()) {
                if self.env.platform() == "win32" {
                    let pid = p.pid;
                    lock(&s.procs).push(p);
                    return Ok(json!({"processId": pid}));
                }
                return Ok(json!({}));
            }
        }
        // TextMason's terminal cannot run a given command, so the debuggee runs directly with its output in the Debug Console.
        let opts = SpawnOpts { cwd, env: &env, piped_output: true, ..SpawnOpts::default() };
        let mut sp = spawn_process(program, &argv[1..], &opts).map_err(|e| format!("Cannot start \"{program}\": {}", proc::not_found_text(&e)))?;
        lock(&s.procs).push(sp.proc.clone());
        if let Some(out) = sp.stdout.take() {
            self.pump(s, out, "stdout");
        }
        if let Some(err) = sp.stderr.take() {
            self.pump(s, err, "stderr");
        }
        Ok(json!({"processId": sp.proc.pid}))
    }

    // ---- ending

    fn stop(self: &Arc<Self>, id: u64) -> BoxFuture<bool> {
        let inner = self.clone();
        Box::pin(async move {
            let Ok(s) = inner.session(id) else { return false };
            if s.stopping.swap(true, Ordering::SeqCst) {
                return false;
            }
            let children = lock(&s.children).clone();
            for child in children {
                inner.stop(child).await;
            }
            if let Some(c) = s.client().filter(|c| !c.is_closed()) {
                let _ = c.request("disconnect", json!({"restart": false, "terminateDebuggee": s.cfg["request"] != "attach"}), Some(Duration::from_millis(2000))).await;
                c.close("Debugging stopped");
            }
            inner.ended(&s);
            true
        })
    }

    fn ended(&self, s: &Arc<Session>) {
        self.flush_output(s);
        for p in lock(&s.procs).iter() {
            kill_tree(p);
        }
        lock(&self.sessions).remove(&s.id);
        if let Some(p) = &s.parent {
            lock(&p.children).retain(|c| *c != s.id);
        }
        self.set_state(s, "ended");
    }
}
