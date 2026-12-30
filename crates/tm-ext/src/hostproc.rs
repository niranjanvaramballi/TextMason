//! The extension host process: Node.js running `host/main/launch.mjs` (which loads extHost.mjs), supervised from here.
//! Newline-delimited JSON over stdin/stdout; every message from the host must carry the per-host secret key, so
//! extension code that writes to the pipe itself cannot pose as the host. A host that dies is restarted with
//! exponential backoff; an extension that was activating when it died is quarantined until re-enabled.
use crate::fsx::random_hex;
use crate::manifest::show;
use crate::node::{find_node, parse_node_version, version_supported, write_host_files, NODE_REQUIRED};
use crate::service::{HostConn, Service, State};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{mpsc, oneshot, watch};

const STOP_GRACE: Duration = Duration::from_secs(3);
const EXIT_WAIT: Duration = Duration::from_secs(5);
/// A host that ran this long before crashing starts the backoff from the beginning again.
const HEALTHY_RUN: Duration = Duration::from_secs(60);

/// Backoff before restart number `crashes` (0-based).
pub fn restart_delay(base: Duration, max: Duration, crashes: u32) -> Duration {
    base.checked_mul(2u32.saturating_pow(crashes)).map_or(max, |d| d.min(max))
}

fn drop_host(st: &mut State) -> Option<HostConn> {
    let conn = st.host.take();
    for (_, w) in st.waiters.drain() {
        let _ = w.send(Err("extension host stopped".into()));
    }
    // UI requests of the old host can no longer be answered to anyone
    st.renderer_waiters.clear();
    for r in st.installed.values_mut() {
        if r.state == "active" || r.state == "activating" {
            r.state = "inactive".into();
        }
    }
    conn
}

async fn kill_and_wait(mut conn: HostConn) {
    if let Some(k) = conn.kill.take() {
        let _ = k.send(());
    }
    let _ = tokio::time::timeout(EXIT_WAIT, conn.exited.wait_for(|done| *done)).await;
}

impl Service {
    /// The Node binary: `Ctx.node`, else the `node.path` setting, PATH and the usual install folders; version-checked once.
    async fn node_binary(&self) -> Result<PathBuf, String> {
        let found = match &self.ctx.node {
            Some(p) => Some(p.clone()).filter(|p| p.is_file()),
            None => {
                let s = (self.hooks.settings)();
                let setting = s.get("node.path").or_else(|| s.pointer("/node/path")).and_then(Value::as_str).map(String::from);
                let path_env = std::env::var("PATH").unwrap_or_default();
                let program_files = std::env::var("ProgramFiles").ok();
                find_node(setting.as_deref(), &path_env, self.hooks.platform, program_files.as_deref(), |p| p.is_file())
            }
        };
        let node = found.ok_or_else(|| format!("{NODE_REQUIRED} (install it from nodejs.org or set \"node.path\" in settings)"))?;
        if let Some((p, r)) = &self.st().node_checked {
            if *p == node {
                return r.clone().map(|_| node);
            }
        }
        let mut cmd = tokio::process::Command::new(&node);
        cmd.arg("--version").stdin(Stdio::null()).stderr(Stdio::null()).kill_on_drop(true);
        #[cfg(windows)]
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        let out = tokio::time::timeout(Duration::from_secs(10), cmd.output()).await;
        let text = match out {
            Ok(Ok(o)) => String::from_utf8_lossy(&o.stdout).into_owned(),
            Ok(Err(e)) => return Err(format!("{NODE_REQUIRED}: cannot run {} ({e})", node.display())),
            Err(_) => return Err(format!("{NODE_REQUIRED}: {} did not answer", node.display())),
        };
        let res = match parse_node_version(&text) {
            Some(v) if version_supported(v) => Ok(()),
            _ => Err(format!("Extensions need Node.js 22.15 or newer; {} is {}", node.display(), text.trim())),
        };
        self.st().node_checked = Some((node.clone(), res.clone()));
        res.map(|_| node)
    }

    /// Starts the host if code extensions are enabled and it is not running. Ok(true) when a host is running.
    pub(crate) async fn ensure_host(self: &Arc<Self>) -> Result<bool, String> {
        let _g = self.start_gate.lock().await;
        if self.st().host.is_some() {
            return Ok(true);
        }
        if self.code_extensions().is_empty() {
            return Ok(false);
        }
        match self.start_host().await {
            Ok(()) => Ok(true),
            Err(e) => {
                self.log(&format!("extension host failed to start: {e}"), "error", None);
                Err(e)
            }
        }
    }

    async fn start_host(self: &Arc<Self>) -> Result<(), String> {
        let node = self.node_binary().await?;
        let host_dir = self.root.join(".host");
        let launcher = {
            let d = host_dir.clone();
            tokio::task::spawn_blocking(move || write_host_files(&d)).await.map_err(|e| e.to_string())??
        };
        let mut cmd = tokio::process::Command::new(&node);
        cmd.arg("--disable-warning=ExperimentalWarning")
            .args(&self.ctx.node_args)
            .arg(&launcher)
            .current_dir(&host_dir)
            // NODE_OPTIONS could preload code that runs before the guards are installed
            .env_remove("NODE_OPTIONS")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        #[cfg(windows)]
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        let mut child = cmd.spawn().map_err(|e| format!("cannot start {}: {e}", node.display()))?;
        let (Some(mut stdin), Some(stdout), Some(stderr)) = (child.stdin.take(), child.stdout.take(), child.stderr.take()) else {
            return Err("cannot connect to the extension host".into());
        };
        let gen = self.gen_seq.fetch_add(1, Ordering::Relaxed) + 1;
        let (tx, mut rx) = mpsc::unbounded_channel::<String>();
        let (kill_tx, kill_rx) = oneshot::channel::<()>();
        let (exited_tx, exited_rx) = watch::channel(false);
        let key = random_hex(16)?;
        {
            let mut st = self.st();
            st.host = Some(HostConn { gen, pid: child.id(), tx, kill: Some(kill_tx), exited: exited_rx });
            st.host_key = key.clone();
            st.host_started = Some(Instant::now());
            st.stopping = false;
            st.registered.clear();
        }
        tokio::spawn(async move {
            while let Some(line) = rx.recv().await {
                if stdin.write_all(line.as_bytes()).await.is_err() || stdin.write_all(b"\n").await.is_err() {
                    break;
                }
            }
        });
        let svc = self.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(stdout).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                svc.on_host_line(gen, &line);
            }
        });
        let svc = self.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(stderr).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                svc.log(&line, "info", None);
            }
        });
        let svc = self.clone();
        tokio::spawn(async move {
            let status = tokio::select! {
                s = child.wait() => s.ok(),
                _ = kill_rx => { let _ = child.start_kill(); child.wait().await.ok() }
            };
            let _ = exited_tx.send(true);
            svc.on_host_exit(gen, status.and_then(|s| s.code()));
        });

        let ready = async {
            let exts: Vec<Value> = self
                .code_extensions()
                .into_iter()
                .map(|(id, dir, m, granted)| {
                    json!({ "id": id, "dir": dir.to_string_lossy(), "main": m.main, "permissions": granted, "activationEvents": m.activation_events,
                        "commands": m.contributes.commands.iter().map(|c| c.id.clone()).collect::<Vec<_>>() })
                })
                .collect();
            let root = self.st().root_path.clone();
            let config = self.config();
            let init = json!({ "t": "init", "key": key, "extensions": exts, "rootPath": root.map(|r| r.to_string_lossy().into_owned()), "config": config });
            self.host_call(init, Some(self.ctx.start_timeout)).await?;
            let (docs, active, fired) = {
                let st = self.st();
                (st.docs.iter().map(|(_, d)| d.clone()).collect::<Vec<_>>(), st.active.clone(), st.fired.clone())
            };
            for d in docs {
                self.post(json!({ "t": "event", "name": "docOpen", "data": d }));
            }
            if let Some(a) = active {
                self.post(json!({ "t": "event", "name": "active", "data": a }));
            }
            for e in fired {
                self.host_call(json!({ "t": "activate", "event": e }), None).await?;
            }
            Ok::<(), String>(())
        };
        if let Err(e) = ready.await {
            let conn = {
                let mut st = self.st();
                if st.host.as_ref().is_some_and(|h| h.gen == gen) { drop_host(&mut st) } else { None }
            };
            if let Some(c) = conn {
                kill_and_wait(c).await;
            }
            return Err(e);
        }
        Ok(())
    }

    pub(crate) fn post(&self, m: Value) {
        if let Some(h) = &self.st().host {
            let _ = h.tx.send(m.to_string());
        }
    }

    pub(crate) async fn host_call(&self, mut msg: Value, timeout: Option<Duration>) -> Result<Value, String> {
        let id = self.host_seq.fetch_add(1, Ordering::Relaxed) + 1;
        let (tx, rx) = oneshot::channel();
        {
            let mut st = self.st();
            let line = {
                msg["id"] = json!(id);
                msg.to_string()
            };
            let Some(h) = &st.host else { return Err("extension host is not running".into()) };
            let _ = h.tx.send(line);
            st.waiters.insert(id, tx);
        }
        let r = match timeout {
            Some(d) => match tokio::time::timeout(d, rx).await {
                Ok(r) => r,
                Err(_) => {
                    self.st().waiters.remove(&id);
                    return Err(format!("timed out after {} ms", d.as_millis()));
                }
            },
            None => rx.await,
        };
        r.unwrap_or_else(|_| Err("extension host stopped".into()))
    }

    /// Gracefully stops the host: deactivate() every extension, then end the process.
    pub async fn stop_host(self: &Arc<Self>) {
        let gen = {
            let mut st = self.st();
            if let Some(t) = st.restart.take() {
                t.abort();
            }
            let Some(gen) = st.host.as_ref().map(|h| h.gen) else { return };
            st.stopping = true;
            gen
        };
        drop(self.start_gate.lock().await);
        let _ = self.host_call(json!({ "t": "call", "method": "deactivateAll" }), Some(STOP_GRACE)).await;
        let conn = {
            let mut st = self.st();
            if st.host.as_ref().is_some_and(|h| h.gen == gen) { drop_host(&mut st) } else { None }
        };
        if let Some(c) = conn {
            kill_and_wait(c).await;
        }
        self.emit(json!({ "type": "hostReset" }));
    }

    fn on_host_exit(self: &Arc<Self>, gen: u64, code: Option<i32>) {
        let (activating, delay) = {
            let mut st = self.st();
            if st.host.as_ref().is_none_or(|h| h.gen != gen) {
                return;
            }
            let mut activating: Vec<String> = st.installed.values().filter(|r| r.state == "activating").map(|r| r.id.clone()).collect();
            activating.sort();
            let was_stopping = st.stopping;
            drop_host(&mut st);
            if was_stopping {
                return;
            }
            for id in &activating {
                st.crashed.insert(id.clone());
                if let Some(r) = st.installed.get_mut(id) {
                    r.state = "crashed".into();
                }
            }
            if st.host_started.is_some_and(|t| t.elapsed() > HEALTHY_RUN) {
                st.crashes = 0;
            }
            let delay = restart_delay(self.ctx.restart_delay, self.ctx.max_restart_delay, st.crashes);
            st.crashes += 1;
            (activating, delay)
        };
        for id in &activating {
            self.emit(json!({ "type": "state", "id": id, "state": "crashed", "error": "the extension host exited while it was activating" }));
        }
        let code = code.map_or("null".to_string(), |c| c.to_string());
        let quarantined = if activating.is_empty() { String::new() } else { format!("; not restarting {} until it is re-enabled", activating.join(", ")) };
        self.log(&format!("extension host exited unexpectedly (code {code}){quarantined}"), "error", None);
        self.emit(json!({ "type": "hostReset" }));
        self.log(&format!("restarting extension host in {} ms", delay.as_millis()), "info", None);
        let svc = self.clone();
        let task = tokio::spawn(async move {
            tokio::time::sleep(delay).await;
            svc.st().restart = None;
            let _ = svc.ensure_host().await;
        });
        self.st().restart = Some(task);
    }

    fn on_host_line(self: &Arc<Self>, gen: u64, line: &str) {
        let Ok(m) = serde_json::from_str::<Value>(line) else { return };
        let key = {
            let st = self.st();
            if st.host.as_ref().is_none_or(|h| h.gen != gen) {
                return;
            }
            st.host_key.clone()
        };
        if m.get("k").and_then(Value::as_str) != Some(key.as_str()) {
            let claimed = show(m.get("ext"));
            return self.log(&format!("ignored a message to TextMason that did not come from the extension host itself (claimed extension: {claimed})"), "error", None);
        }
        let ext = m.get("ext").and_then(Value::as_str).map(String::from);
        match m.get("t").and_then(Value::as_str) {
            Some("res") => {
                let Some(w) = m.get("id").and_then(Value::as_u64).and_then(|id| self.st().waiters.remove(&id)) else { return };
                let error = m.get("error").filter(|e| !matches!(e, Value::Null | Value::Bool(false)) && e.as_str() != Some(""));
                let _ = w.send(match error {
                    Some(e) => Err(show(Some(e))),
                    None => Ok(m.get("result").cloned().unwrap_or(Value::Null)),
                });
            }
            Some("log") => {
                let level = m.get("level").and_then(Value::as_str).unwrap_or("info");
                self.log(&show(m.get("text")), level, ext.as_deref());
            }
            Some("state") => {
                let state = show(m.get("state"));
                let error = m.get("error").and_then(Value::as_str).map(String::from);
                if let Some(id) = &ext {
                    if let Some(r) = self.st().installed.get_mut(id) {
                        r.state = state.clone();
                        r.error = error.clone();
                    }
                }
                self.emit(json!({ "type": "state", "id": ext, "state": state, "error": error }));
            }
            Some("notify") => {
                let params = m.get("params").filter(|p| p.is_object()).cloned().unwrap_or_else(|| json!({}));
                self.on_notify(ext.as_deref().unwrap_or(""), &show(m.get("method")), params);
            }
            Some("req") => {
                let svc = self.clone();
                tokio::spawn(async move {
                    let id = m.get("id").cloned().unwrap_or(Value::Null);
                    let params = m.get("params").filter(|p| p.is_object()).cloned().unwrap_or_else(|| json!({}));
                    let r = svc.handle_host_request(ext.as_deref().unwrap_or(""), &show(m.get("method")), &params).await;
                    let reply = match r {
                        Ok(result) => json!({ "t": "res", "id": id, "result": result }),
                        Err(error) => json!({ "t": "res", "id": id, "error": error }),
                    };
                    // only the host that asked may get the answer
                    let st = svc.st();
                    if let Some(h) = st.host.as_ref().filter(|h| h.gen == gen) {
                        let _ = h.tx.send(reply.to_string());
                    }
                });
            }
            _ => {}
        }
    }

    #[cfg(test)]
    pub(crate) fn host_pid(&self) -> Option<u32> {
        self.st().host.as_ref().and_then(|h| h.pid)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_doubles_up_to_the_cap() {
        let (b, max) = (Duration::from_millis(1000), Duration::from_millis(30_000));
        let d: Vec<u128> = (0..7).map(|n| restart_delay(b, max, n).as_millis()).collect();
        assert_eq!(d, [1000, 2000, 4000, 8000, 16000, 30000, 30000]);
        assert_eq!(restart_delay(b, max, 100), max);
    }
}
