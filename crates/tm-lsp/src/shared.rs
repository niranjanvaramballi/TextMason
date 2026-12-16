//! State shared by the manager and every server: settings, the event channel to the UI, the output-channel log, questions
//! to the UI (`lsp:respond`) and the workspace-boundary checks.
use crate::exec::{real_path, Env};
use crate::pathx::is_absolute;
use crate::server::Server;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::oneshot;

const LOG_LEVELS: [&str; 4] = ["error", "info", "messages", "verbose"];

/// Workspace trust as the manager needs it. Both calls may block (disk, native dialog) and are run off the async threads.
pub trait TrustGate: Send + Sync + 'static {
    fn is_trusted(&self, dir: &Path) -> bool;
    /// Ask the user (once per folder) and say whether the folder is trusted afterwards.
    fn request(&self, dir: &Path, reason: &str) -> bool;
}

pub struct Options {
    /// Delivers an `lsp:event` payload to the UI.
    pub emit: Arc<dyn Fn(Value) + Send + Sync>,
    /// The user settings object (flat keys such as `lsp.enabled`).
    pub settings: Arc<dyn Fn() -> Value + Send + Sync>,
    pub trust: Arc<dyn TrustGate>,
    pub platform: String,
    pub env: Env,
    pub timeout: Duration,
    pub start_timeout: Duration,
    pub backoff: Duration,
    pub renderer_timeout: Duration,
    pub pull_delay: Duration,
    pub idle: Duration,
}

impl Options {
    pub fn new(emit: Arc<dyn Fn(Value) + Send + Sync>, settings: Arc<dyn Fn() -> Value + Send + Sync>, trust: Arc<dyn TrustGate>) -> Self {
        Self {
            emit,
            settings,
            trust,
            platform: tm_core::platform().to_string(),
            env: std::env::vars().collect(),
            timeout: Duration::from_secs(10),
            start_timeout: Duration::from_secs(120),
            backoff: Duration::from_millis(500),
            renderer_timeout: Duration::from_secs(60),
            pull_delay: Duration::from_millis(250),
            idle: Duration::from_secs(60),
        }
    }
}

#[derive(Default)]
struct LogBuf {
    lines: Vec<String>,
    flush_scheduled: bool,
}

pub struct Shared {
    pub opts: Options,
    log_buf: Mutex<LogBuf>,
    asks: Mutex<HashMap<u64, oneshot::Sender<Value>>>,
    ask_seq: AtomicU64,
    pub folder: Mutex<Option<String>>,
    /// Open documents (by platform-normalised path) and the server that has each.
    pub docs: Mutex<HashMap<String, Arc<Server>>>,
}

fn clock(ms_since_epoch: u128) -> String {
    let ms = ms_since_epoch % 86_400_000;
    format!("{:02}:{:02}:{:02}.{:03}", ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000)
}

/// A request or response id as it reads in a log line.
fn id_text(id: &Value) -> String {
    match id {
        Value::String(s) => s.clone(),
        v => v.to_string(),
    }
}

impl Shared {
    pub fn new(opts: Options) -> Arc<Self> {
        Arc::new(Self { opts, log_buf: Default::default(), asks: Default::default(), ask_seq: AtomicU64::new(0), folder: Default::default(), docs: Default::default() })
    }

    pub fn win(&self) -> bool {
        self.opts.platform == "win32"
    }

    pub fn emit(&self, v: Value) {
        (self.opts.emit)(v)
    }

    pub fn setting(&self, key: &str) -> Option<Value> {
        (self.opts.settings)().get(key).cloned()
    }

    /// A boolean-ish setting with JavaScript truthiness (`null`, `false`, `0` and `""` are off).
    pub fn flag(&self, key: &str, default: bool) -> bool {
        match self.setting(key) {
            None => default,
            v => crate::server::truthy(v.as_ref()),
        }
    }

    pub fn key_of(&self, p: &str) -> String {
        if self.opts.platform == "linux" {
            p.to_string()
        } else {
            p.to_lowercase()
        }
    }

    // ---- logging ("Language Servers" output channel)
    pub fn log(self: &Arc<Self>, server: &str, level: &str, text: &str) {
        let wanted = match self.setting("lsp.log") {
            None => Some("info".to_string()),
            Some(Value::String(s)) => Some(s),
            Some(_) => None,
        };
        let idx = |l: &str| LOG_LEVELS.iter().position(|x| *x == l).map_or(-1, |i| i as i32);
        if idx(level) > wanted.as_deref().map_or(-1, idx) {
            return;
        }
        let ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis());
        let schedule = {
            let mut b = self.log_buf.lock().unwrap_or_else(|e| e.into_inner());
            b.lines.push(format!("[{}] [{server}] {text}", clock(ms)));
            !std::mem::replace(&mut b.flush_scheduled, true)
        };
        if schedule {
            let me = self.clone();
            // Lines are batched for 100 ms so a chatty server does not flood the UI with events.
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(100)).await;
                let lines = {
                    let mut b = me.log_buf.lock().unwrap_or_else(|e| e.into_inner());
                    b.flush_scheduled = false;
                    std::mem::take(&mut b.lines)
                };
                me.emit(json!({ "type": "log", "lines": lines }));
            });
        }
    }

    /// Message trace for the `messages` and `verbose` log levels.
    pub fn trace(self: &Arc<Self>, server: &str, dir: &str, msg: &Value) {
        let level = self.setting("lsp.log");
        let level = level.as_ref().and_then(Value::as_str).unwrap_or("info");
        if level != "messages" && level != "verbose" {
            return;
        }
        let id = msg.get("id");
        let what = match msg.get("method").and_then(Value::as_str).filter(|m| !m.is_empty()) {
            Some(m) => format!("{m}{}", id.map(|i| format!(" #{}", id_text(i))).unwrap_or_default()),
            None => {
                let err = msg.get("error").map(|e| format!(" error {}: {}", e.get("code").map(id_text).unwrap_or_default(), e.get("message").map(id_text).unwrap_or_default())).unwrap_or_default();
                format!("response #{}{err}", id.map(id_text).unwrap_or_default())
            }
        };
        let body = if level == "verbose" {
            let payload = msg.get("params").filter(|v| !v.is_null()).or_else(|| msg.get("result")).cloned().unwrap_or(Value::Null);
            format!(" {}", payload.to_string().chars().take(4000).collect::<String>())
        } else {
            String::new()
        };
        self.log(server, "messages", &format!("{dir} {what}{body}"));
    }

    // ---- questions to the UI
    /// Ask the UI to answer a server's request (`lsp:event` type `request`, answered through `lsp:respond`).
    pub async fn ask_renderer(&self, server: &str, method: &str, params: Value) -> Value {
        let id = self.ask_seq.fetch_add(1, Ordering::Relaxed) + 1;
        let (tx, rx) = oneshot::channel();
        self.asks.lock().unwrap_or_else(|e| e.into_inner()).insert(id, tx);
        self.emit(json!({ "type": "request", "id": id, "name": server, "method": method, "params": params }));
        match tokio::time::timeout(self.opts.renderer_timeout, rx).await {
            Ok(Ok(v)) => v,
            _ => {
                self.asks.lock().unwrap_or_else(|e| e.into_inner()).remove(&id);
                if method == "workspace/applyEdit" {
                    json!({ "applied": false, "failureReason": "timed out" })
                } else {
                    Value::Null
                }
            }
        }
    }

    pub fn respond(&self, id: u64, result: Value) -> bool {
        match self.asks.lock().unwrap_or_else(|e| e.into_inner()).remove(&id) {
            Some(tx) => {
                let _ = tx.send(result);
                true
            }
            None => false,
        }
    }

    // ---- workspace boundary
    /// Is `p` (symlinks resolved) one of `roots` or below one of them?
    pub fn inside(&self, p: &str, roots: &[String]) -> bool {
        let k = |x: &str| self.key_of(&real_path(x));
        let rp = k(p);
        roots.iter().filter(|r| !r.is_empty()).any(|r| {
            let kr = k(r);
            let base = kr.strip_suffix(['/', '\\']).unwrap_or(&kr);
            rp == kr || rp.starts_with(&format!("{base}{}", std::path::MAIN_SEPARATOR))
        })
    }

    /// Paths that are neither open documents nor inside the open folder or one of `roots` (URIs that are not files and
    /// relative paths count as outside).
    pub fn outside(&self, paths: &[String], roots: &[String]) -> Vec<String> {
        let mut all: Vec<String> = self.folder.lock().unwrap_or_else(|e| e.into_inner()).iter().cloned().collect();
        all.extend(roots.iter().cloned());
        let docs = self.docs.lock().unwrap_or_else(|e| e.into_inner());
        paths.iter().filter(|p| !is_absolute(p, self.win()) || !(docs.contains_key(&self.key_of(p)) || self.inside(p, &all))).cloned().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_is_utc_time_of_day() {
        assert_eq!(clock(0), "00:00:00.000");
        assert_eq!(clock(86_400_000 + 3_723_004), "01:02:03.004");
        assert_eq!(clock(86_399_999), "23:59:59.999");
    }

    #[test]
    fn id_text_has_no_quotes() {
        assert_eq!(id_text(&json!(7)), "7");
        assert_eq!(id_text(&json!("s1")), "s1");
        assert_eq!(id_text(&Value::Null), "null");
    }
}
