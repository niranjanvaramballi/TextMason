//! AI assistant: chat with Claude through the Anthropic Messages API, streamed to the UI.
//!
//! Channels: `ai:setKey(key)`, `ai:hasKey()`, `ai:clearKey()`, `ai:chat({messages, system?, context?}) -> id`,
//! `ai:cancel(id) -> bool`, `ai:models() -> {models: [{id, name}], live}`.
//! Event `ai:event`: `{id, type: "delta", text}`, `{id, type: "done", usage, stopReason, cancelled?}` or
//! `{id, type: "error", text, code, status?}`. Exactly one `done` or `error` ends every request.
//!
//! The API key is kept in the OS credential store and in memory; it is never written to a file, a log or an event.
pub mod api;
pub mod secrets;
pub mod sse;

use api::{AiError, Reply, Step};
use secrets::{lock, KeyringStore, SecretStore};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Once, OnceLock};
use std::time::Duration;
use tm_core::{Args, Host, Res};
use tokio::sync::Notify;

pub const KEY_NAME: &str = "ai:anthropic-api-key";
const API_BASE: &str = "https://api.anthropic.com";
const MAX_ERROR_BODY: usize = 64 * 1024;

pub async fn handle<H: Host + Clone + 'static>(host: &H, channel: &str, args: &[Value]) -> Option<Res> {
    if !channel.starts_with("ai:") {
        return None;
    }
    static SERVICE: OnceLock<Arc<Service>> = OnceLock::new();
    let svc = SERVICE.get_or_init(|| Service::new(API_BASE, Arc::new(KeyringStore), false));
    svc.handle(host, channel, args).await
}

pub struct Service {
    base: String,
    allow_http: bool,
    store: Arc<dyn SecretStore>,
    /// The key once read or set, so the OS store (which may prompt on macOS) is asked at most once per session.
    key: Mutex<Option<String>>,
    running: Mutex<HashMap<String, Arc<Notify>>>,
    next_id: AtomicU64,
    client: OnceLock<Result<reqwest::Client, String>>,
}

impl Service {
    /// `allow_http` exists for tests against a local mock server; the app always uses https.
    pub fn new(base: &str, store: Arc<dyn SecretStore>, allow_http: bool) -> Arc<Self> {
        Arc::new(Self {
            base: base.trim_end_matches('/').to_string(),
            allow_http,
            store,
            key: Mutex::new(None),
            running: Mutex::new(HashMap::new()),
            next_id: AtomicU64::new(1),
            client: OnceLock::new(),
        })
    }

    pub async fn handle<H: Host + Clone + 'static>(self: &Arc<Self>, host: &H, channel: &str, args: &[Value]) -> Option<Res> {
        let a = Args(args);
        Some(match channel {
            "ai:setKey" => self.set_key(a.opt_str(0).unwrap_or("")).await.map(|_| json!(true)),
            "ai:hasKey" => Ok(json!(self.get_key().await.is_some())),
            "ai:clearKey" => self.clear_key().await.map(|_| json!(true)),
            "ai:chat" => self.chat(host, a).await,
            "ai:cancel" => Ok(json!(self.cancel(a.opt_str(0).unwrap_or("")))),
            "ai:models" => Ok(self.models().await),
            _ => return None,
        })
    }

    async fn set_key(&self, raw: &str) -> Result<(), String> {
        let key = secrets::normalize_key(raw)?;
        let (store, k) = (self.store.clone(), key.clone());
        blocking(move || store.set(KEY_NAME, &k)).await??;
        *lock(&self.key) = Some(key);
        Ok(())
    }

    async fn get_key(&self) -> Option<String> {
        if let Some(k) = lock(&self.key).clone() {
            return Some(k);
        }
        let store = self.store.clone();
        let k = blocking(move || store.get(KEY_NAME)).await.ok().flatten()?;
        *lock(&self.key) = Some(k.clone());
        Some(k)
    }

    async fn clear_key(&self) -> Result<(), String> {
        *lock(&self.key) = None;
        let store = self.store.clone();
        blocking(move || store.delete(KEY_NAME)).await?
    }

    async fn chat<H: Host + Clone + 'static>(self: &Arc<Self>, host: &H, a: Args<'_>) -> Res {
        let cfg = api::config(&tm_files::settings(host))?;
        if !cfg.enabled {
            return Err("The AI assistant is turned off (setting ai.enabled).".into());
        }
        let req: api::ChatRequest = a.de(0).map_err(|_| "ai:chat expects {messages: [{role, content}], system?, context?}".to_string())?;
        let body = api::body(&cfg, &req)?;
        let key = self.get_key().await.ok_or_else(|| api::no_key().message)?;
        let client = self.client()?;
        let id = format!("ai-{}", self.next_id.fetch_add(1, Ordering::Relaxed));
        let cancel = Arc::new(Notify::new());
        lock(&self.running).insert(id.clone(), cancel.clone());
        let (svc, host, rid) = (self.clone(), host.clone(), id.clone());
        tokio::spawn(async move { svc.run(host, client, rid, key, body, cancel).await });
        Ok(json!(id))
    }

    fn cancel(&self, id: &str) -> bool {
        match lock(&self.running).get(id) {
            Some(n) => {
                n.notify_one();
                true
            }
            None => false,
        }
    }

    async fn run<H: Host>(self: Arc<Self>, host: H, client: reqwest::Client, id: String, key: String, body: Value, cancel: Arc<Notify>) {
        let mut reply = Reply::default();
        let outcome = tokio::select! {
            r = self.stream(&host, &client, &id, &key, &body, &mut reply) => r.map(|_| false),
            _ = cancel.notified() => Ok(true),
        };
        lock(&self.running).remove(&id);
        // text that arrived in the same chunk as message_stop (or just before a cancel) still reaches the UI
        if !reply.pending.is_empty() {
            host.emit("ai:event", json!({ "id": id, "type": "delta", "text": std::mem::take(&mut reply.pending) }));
        }
        let ev = match outcome {
            Ok(cancelled) => {
                let mut ev = json!({ "id": id, "type": "done", "usage": reply.usage.json(), "stopReason": reply.stop_reason });
                if cancelled {
                    ev["cancelled"] = json!(true);
                }
                ev
            }
            Err(e) => {
                if e.code == "auth" {
                    // a rejected key stays in the OS store (the user may fix the account); only the session copy is dropped
                    *lock(&self.key) = None;
                }
                json!({ "id": id, "type": "error", "text": e.message, "code": e.code, "status": e.status })
            }
        };
        host.emit("ai:event", ev);
    }

    async fn stream<H: Host>(&self, host: &H, client: &reqwest::Client, id: &str, key: &str, body: &Value, reply: &mut Reply) -> Result<(), AiError> {
        let bytes = serde_json::to_vec(body).map_err(|e| AiError::new("bad_request", e.to_string()))?;
        let mut res = client
            .post(format!("{}/v1/messages", self.base))
            .header("x-api-key", key)
            .header("anthropic-version", api::API_VERSION)
            .header("content-type", "application/json")
            .header("accept", "text/event-stream")
            .body(bytes)
            .send()
            .await
            .map_err(|e| net_error(&e))?;
        let status = res.status().as_u16();
        if !res.status().is_success() {
            let retry = res.headers().get("retry-after").and_then(|v| v.to_str().ok()).map(str::to_string);
            let text = read_capped(&mut res).await;
            return Err(api::http_error(status, &text, retry.as_deref()));
        }
        let mut parser = sse::Parser::default();
        loop {
            let chunk = match res.chunk().await.map_err(|e| net_error(&e))? {
                Some(c) => c,
                None => return Err(AiError::new("incomplete", "The connection closed before the reply was complete. Try again.")),
            };
            let events = parser.push(&chunk).map_err(|e| AiError::new("server", e))?;
            let mut step = Step::More;
            for ev in events {
                let Ok(data) = serde_json::from_str::<Value>(&ev.data) else { continue };
                step = api::apply(reply, &data);
                if step != Step::More {
                    break;
                }
            }
            match step {
                Step::Done => return Ok(()),
                Step::Failed(e) => return Err(e),
                Step::More => {}
            }
            // one UI event per network chunk, not per token
            if !reply.pending.is_empty() {
                host.emit("ai:event", json!({ "id": id, "type": "delta", "text": std::mem::take(&mut reply.pending) }));
            }
        }
    }

    /// The live model list when a key is set and the API answers; otherwise the built-in list.
    async fn models(&self) -> Value {
        let builtin = || json!({ "models": api::BUILTIN_MODELS.iter().map(|(id, name)| json!({"id": id, "name": name})).collect::<Vec<_>>(), "live": false });
        let (Some(key), Ok(client)) = (self.get_key().await, self.client()) else { return builtin() };
        let res = client
            .get(format!("{}/v1/models?limit=100", self.base))
            .header("x-api-key", key)
            .header("anthropic-version", api::API_VERSION)
            .send()
            .await;
        let Ok(mut res) = res else { return builtin() };
        if !res.status().is_success() {
            return builtin();
        }
        let v: Value = serde_json::from_str(&read_capped_n(&mut res, 4 * 1024 * 1024).await).unwrap_or(Value::Null);
        let models: Vec<Value> = v
            .get("data")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|m| {
                let id = m.get("id")?.as_str()?;
                Some(json!({ "id": id, "name": m.get("display_name").and_then(Value::as_str).unwrap_or(id) }))
            })
            .collect();
        if models.is_empty() {
            return builtin();
        }
        json!({ "models": models, "live": true })
    }

    fn client(&self) -> Result<reqwest::Client, String> {
        self.client.get_or_init(|| make_client(self.allow_http)).clone()
    }
}

fn make_client(allow_http: bool) -> Result<reqwest::Client, String> {
    static PROVIDER: Once = Once::new();
    // reqwest is built without a bundled TLS provider; another crate may already have installed one, which is fine.
    #[allow(deprecated)]
    PROVIDER.call_once(|| {
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
    let mut b = reqwest::Client::builder()
        // the API never redirects; following one could hand the key to another host
        .redirect(reqwest::redirect::Policy::none())
        .https_only(!allow_http)
        .connect_timeout(Duration::from_secs(15))
        // the API sends pings while a reply is being produced, so a long silence means a dead connection
        .read_timeout(Duration::from_secs(120))
        .user_agent(concat!("TextMason/", env!("CARGO_PKG_VERSION")));
    if allow_http {
        // tests talk to 127.0.0.1; a proxy from the environment would not reach it
        b = b.no_proxy();
    }
    b.build().map_err(|e| format!("Cannot start a network client: {e}"))
}

/// The innermost cause ("connection refused", "dns error") says more than reqwest's "error sending request".
fn net_error(e: &reqwest::Error) -> AiError {
    let mut msg = e.to_string();
    let mut src = std::error::Error::source(e);
    while let Some(s) = src {
        msg = format!("{msg}: {s}");
        src = s.source();
    }
    let what = if e.is_timeout() { "The Claude API did not answer in time" } else { "Cannot reach the Claude API" };
    AiError::new("network", format!("{what} ({msg}). Check your internet connection or proxy."))
}

async fn read_capped(res: &mut reqwest::Response) -> String {
    read_capped_n(res, MAX_ERROR_BODY).await
}

async fn read_capped_n(res: &mut reqwest::Response, cap: usize) -> String {
    let mut out = Vec::new();
    while let Ok(Some(c)) = res.chunk().await {
        out.extend_from_slice(&c);
        if out.len() > cap {
            break;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T, String> {
    tokio::task::spawn_blocking(f).await.map_err(|e| e.to_string())
}
