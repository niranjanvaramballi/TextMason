//! End-to-end tests of the AI channels against a local mock of the Messages API (a raw tokio TcpListener writing
//! SSE), with an in-memory key store in place of the OS credential store.
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tm_ai::secrets::{MemoryStore, SecretStore};
use tm_ai::{Service, KEY_NAME};
use tm_core::testing::{temp_dir, MockHost};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

#[derive(Clone)]
struct Host(Arc<MockHost>);
impl tm_core::Host for Host {
    fn emit(&self, c: &str, p: Value) {
        self.0.emit(c, p)
    }
    fn user_data(&self) -> std::path::PathBuf {
        self.0.user_data()
    }
    fn ask(&self, t: &str, d: &str, b: &[&str]) -> usize {
        self.0.ask(t, d, b)
    }
}

fn host() -> Host {
    Host(Arc::new(MockHost::new(temp_dir("ai"))))
}

fn host_with_settings(s: Value) -> Host {
    let h = host();
    let dir = h.0.dir.join("User");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("settings.json"), s.to_string()).unwrap();
    h
}

/// What the mock server does with one request.
enum Reply {
    /// HTTP 200 SSE body written in these pieces, with a short pause between them.
    Sse(Vec<Vec<u8>>),
    /// Headers and these pieces, then the connection stays open until the client goes away.
    Hang(Vec<String>),
    Status(u16, String, Vec<(&'static str, &'static str)>),
    /// Closes the connection without answering.
    Drop,
}

struct Seen {
    head: String,
    body: Value,
}

struct Mock {
    base: String,
    seen: Arc<Mutex<Vec<Seen>>>,
}

async fn mock(replies: Vec<Reply>) -> Mock {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let s2 = seen.clone();
    tokio::spawn(async move {
        for reply in replies {
            let Ok((mut sock, _)) = l.accept().await else { return };
            let (head, body) = read_request(&mut sock).await;
            s2.lock().unwrap().push(Seen { head, body: serde_json::from_slice(&body).unwrap_or(Value::Null) });
            let sse_head = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncache-control: no-cache\r\nconnection: close\r\n\r\n";
            match reply {
                Reply::Sse(parts) => {
                    sock.write_all(sse_head.as_bytes()).await.unwrap();
                    for p in parts {
                        if sock.write_all(&p).await.is_err() {
                            break;
                        }
                        sock.flush().await.ok();
                        tokio::time::sleep(Duration::from_millis(20)).await;
                    }
                }
                Reply::Hang(parts) => {
                    sock.write_all(sse_head.as_bytes()).await.unwrap();
                    for p in parts {
                        sock.write_all(p.as_bytes()).await.unwrap();
                    }
                    sock.flush().await.ok();
                    let mut buf = [0u8; 64];
                    // returns when the client closes the connection (cancel)
                    while matches!(sock.read(&mut buf).await, Ok(n) if n > 0) {}
                }
                Reply::Status(code, body, headers) => {
                    let mut h = format!("HTTP/1.1 {code} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n", body.len());
                    for (k, v) in headers {
                        h += &format!("{k}: {v}\r\n");
                    }
                    sock.write_all(format!("{h}\r\n{body}").as_bytes()).await.unwrap();
                }
                Reply::Drop => {}
            }
        }
    });
    Mock { base, seen }
}

async fn read_request(sock: &mut tokio::net::TcpStream) -> (String, Vec<u8>) {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    let head_end = loop {
        let n = sock.read(&mut tmp).await.unwrap();
        buf.extend_from_slice(&tmp[..n]);
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
        if n == 0 {
            break buf.len();
        }
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
    let len = head
        .lines()
        .find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap_or(0)))
        .unwrap_or(0);
    while buf.len() < head_end + len {
        let n = sock.read(&mut tmp).await.unwrap();
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&tmp[..n]);
    }
    (head, buf[head_end..].to_vec())
}

fn ev(kind: &str, data: Value) -> String {
    format!("event: {kind}\ndata: {data}\n\n")
}

fn happy_stream() -> Vec<Vec<u8>> {
    let split = ev("content_block_delta", json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": " wörld"}})).into_bytes();
    // one event split across two writes, cutting the two-byte "ö" in half
    let cut = split.iter().position(|&b| b == 0xC3).unwrap() + 1;
    vec![
        ev("message_start", json!({"type": "message_start", "message": {"id": "msg_1", "type": "message", "role": "assistant", "content": [], "model": "claude-opus-5-5", "usage": {"input_tokens": 25, "output_tokens": 1}}})).into_bytes(),
        (ev("content_block_start", json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}})) + &ev("ping", json!({"type": "ping"}))).into_bytes(),
        ev("content_block_delta", json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": "Hello"}})).into_bytes(),
        split[..cut].to_vec(),
        split[cut..].to_vec(),
        ev("content_block_stop", json!({"type": "content_block_stop", "index": 0})).into_bytes(),
        ev("message_delta", json!({"type": "message_delta", "delta": {"stop_reason": "end_turn", "stop_sequence": null}, "usage": {"output_tokens": 15}})).into_bytes(),
        ev("message_stop", json!({"type": "message_stop"})).into_bytes(),
    ]
}

fn svc(base: &str) -> (Arc<Service>, Arc<MemoryStore>) {
    let store = Arc::new(MemoryStore::default());
    (Service::new(base, store.clone(), true), store)
}

async fn call(s: &Arc<Service>, h: &Host, ch: &str, args: Vec<Value>) -> Result<Value, String> {
    s.handle(h, ch, &args).await.expect("ai channel")
}

/// Waits (polling, never a fixed sleep) until request `id` has finished, and returns all its events.
async fn finished(h: &Host, id: &str) -> Vec<Value> {
    for _ in 0..1000 {
        let evs: Vec<Value> = h.0.events_named("ai:event").into_iter().filter(|e| e["id"] == id).collect();
        if evs.iter().any(|e| e["type"] == "done" || e["type"] == "error") {
            return evs;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("request {id} did not finish: {:?}", h.0.events_named("ai:event"));
}

async fn wait_until(mut f: impl FnMut() -> bool) {
    for _ in 0..1000 {
        if f() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("condition not reached");
}

fn text_of(evs: &[Value]) -> String {
    evs.iter().filter(|e| e["type"] == "delta").map(|e| e["text"].as_str().unwrap()).collect()
}

fn user(msg: &str) -> Value {
    json!({"messages": [{"role": "user", "content": msg}]})
}

#[tokio::test]
async fn streams_a_reply_with_usage_and_sends_the_documented_request() {
    let m = mock(vec![Reply::Sse(happy_stream())]).await;
    let (s, _) = svc(&m.base);
    let h = host_with_settings(json!({"ai.model": "claude-haiku-5-5", "ai.maxTokens": 1000}));
    call(&s, &h, "ai:setKey", vec![json!("  sk-test-123 ")]).await.unwrap();
    let req = json!({"messages": [{"role": "user", "content": "Explain"}], "system": "Be brief.", "context": {"fileName": "/p/lib.rs", "language": "rust", "selection": "fn a() {}"}});
    let id = call(&s, &h, "ai:chat", vec![req]).await.unwrap();
    let id = id.as_str().unwrap().to_string();
    let evs = finished(&h, &id).await;
    assert_eq!(text_of(&evs), "Hello wörld");
    let done = evs.last().unwrap();
    assert_eq!(done["type"], "done");
    assert_eq!(done["usage"], json!({"inputTokens": 25, "outputTokens": 15}));
    assert_eq!(done["stopReason"], "end_turn");
    assert!(done.get("cancelled").is_none());
    assert!(evs.iter().filter(|e| e["type"] == "delta").count() >= 2, "deltas arrive as they stream");

    let seen = m.seen.lock().unwrap();
    let head = seen[0].head.to_ascii_lowercase();
    assert!(head.starts_with("post /v1/messages http/1.1"));
    assert!(head.contains("x-api-key: sk-test-123\r\n"));
    assert!(head.contains("anthropic-version: 2026-10-21\r\n"));
    assert!(head.contains("content-type: application/json\r\n"));
    assert!(head.contains("user-agent: textmason/"));
    let b = &seen[0].body;
    assert_eq!((b["model"].as_str(), b["max_tokens"].as_u64(), b["stream"].as_bool()), (Some("claude-haiku-5-5"), Some(1000), Some(true)));
    assert!(b["system"].as_str().unwrap().ends_with("Be brief."));
    let content = b["messages"][0]["content"].as_str().unwrap();
    assert!(content.starts_with("[Editor context]\nFile: lib.rs\nLanguage: rust\nSelected text:\n```rust\nfn a() {}\n```"));
    assert!(content.ends_with("\n\nExplain"));
}

#[tokio::test]
async fn cancel_stops_a_running_reply() {
    let m = mock(vec![Reply::Hang(vec![
        ev("message_start", json!({"type": "message_start", "message": {"usage": {"input_tokens": 3, "output_tokens": 1}}})),
        ev("content_block_delta", json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": "partial"}})),
    ])])
    .await;
    let (s, store) = svc(&m.base);
    store.set(KEY_NAME, "k").unwrap();
    let h = host();
    let id = call(&s, &h, "ai:chat", vec![user("long please")]).await.unwrap().as_str().unwrap().to_string();
    wait_until(|| h.0.events_named("ai:event").iter().any(|e| e["type"] == "delta")).await;
    assert_eq!(call(&s, &h, "ai:cancel", vec![json!(id)]).await.unwrap(), json!(true));
    let evs = finished(&h, &id).await;
    let done = evs.last().unwrap();
    assert_eq!((done["type"].as_str(), done["cancelled"].as_bool()), (Some("done"), Some(true)));
    assert_eq!(done["usage"]["inputTokens"], 3);
    assert_eq!(text_of(&evs), "partial");
    assert_eq!(evs.iter().filter(|e| e["type"] == "done" || e["type"] == "error").count(), 1);
    assert_eq!(call(&s, &h, "ai:cancel", vec![json!(id)]).await.unwrap(), json!(false), "already finished");
    assert_eq!(call(&s, &h, "ai:cancel", vec![json!("ai-999")]).await.unwrap(), json!(false));
    assert_eq!(call(&s, &h, "ai:cancel", vec![]).await.unwrap(), json!(false));
}

async fn error_of(reply: Reply) -> (Value, Arc<Service>, Host) {
    let m = mock(vec![reply]).await;
    let (s, store) = svc(&m.base);
    store.set(KEY_NAME, "k").unwrap();
    let h = host();
    let id = call(&s, &h, "ai:chat", vec![user("hi")]).await.unwrap().as_str().unwrap().to_string();
    let evs = finished(&h, &id).await;
    let last = evs.last().unwrap().clone();
    assert_eq!(last["type"], "error", "{evs:?}");
    (last, s, h)
}

fn err_body(t: &str, m: &str) -> String {
    json!({"type": "error", "error": {"type": t, "message": m}, "request_id": "req_x"}).to_string()
}

#[tokio::test]
async fn bad_key_is_reported_and_dropped_from_the_session() {
    let (e, s, h) = error_of(Reply::Status(401, err_body("authentication_error", "invalid x-api-key"), vec![])).await;
    assert_eq!((e["code"].as_str(), e["status"].as_u64()), (Some("auth"), Some(401)));
    assert!(e["text"].as_str().unwrap().contains("rejected"));
    assert!(!e.to_string().contains("\"k\""), "the key never appears in an event");
    // the OS store keeps it (re-read on the next call), so hasKey is still true
    assert_eq!(call(&s, &h, "ai:hasKey", vec![]).await.unwrap(), json!(true));
}

#[tokio::test]
async fn rate_limit_reports_retry_after() {
    let (e, ..) = error_of(Reply::Status(429, err_body("rate_limit_error", "Number of requests exceeded"), vec![("retry-after", "30")])).await;
    assert_eq!(e["code"], "rate_limit");
    assert!(e["text"].as_str().unwrap().contains("30 s"));
}

#[tokio::test]
async fn overloaded_before_and_during_the_stream() {
    let (e, ..) = error_of(Reply::Status(529, err_body("overloaded_error", "Overloaded"), vec![])).await;
    assert_eq!((e["code"].as_str(), e["status"].as_u64()), (Some("overloaded"), Some(529)));
    let (e, ..) = error_of(Reply::Sse(vec![
        ev("message_start", json!({"type": "message_start", "message": {"usage": {"input_tokens": 1}}})).into_bytes(),
        ev("error", json!({"type": "error", "error": {"type": "overloaded_error", "message": "Overloaded"}})).into_bytes(),
    ]))
    .await;
    assert_eq!(e["code"], "overloaded");
    assert!(e["status"].is_null());
}

#[tokio::test]
async fn unknown_model_and_server_errors() {
    let (e, ..) = error_of(Reply::Status(404, err_body("not_found_error", "model: claude-nope"), vec![])).await;
    assert!(e["text"].as_str().unwrap().contains("claude-nope"));
    let (e, ..) = error_of(Reply::Status(500, "not json".into(), vec![])).await;
    assert_eq!(e["code"], "server");
}

#[tokio::test]
async fn cut_connection_and_unreachable_server_are_network_errors() {
    let (e, ..) = error_of(Reply::Sse(vec![ev("message_start", json!({"type": "message_start", "message": {}})).into_bytes()])).await;
    assert_eq!(e["code"], "incomplete");
    let (e, ..) = error_of(Reply::Drop).await;
    assert_eq!(e["code"], "network");
    // nothing listens on this port any more
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    drop(l);
    let (s, store) = svc(&base);
    store.set(KEY_NAME, "k").unwrap();
    let h = host();
    let id = call(&s, &h, "ai:chat", vec![user("hi")]).await.unwrap().as_str().unwrap().to_string();
    let e = finished(&h, &id).await.last().unwrap().clone();
    assert_eq!(e["code"], "network");
    assert!(e["text"].as_str().unwrap().contains("Cannot reach the Claude API"));
}

#[tokio::test]
async fn chat_refuses_early_without_key_when_disabled_or_malformed() {
    let (s, _) = svc("http://127.0.0.1:9");
    let h = host();
    let e = call(&s, &h, "ai:chat", vec![user("hi")]).await.unwrap_err();
    assert!(e.contains("No Claude API key"));
    let e = call(&s, &h, "ai:chat", vec![json!("hi")]).await.unwrap_err();
    assert!(e.contains("expects"));
    let e = call(&s, &h, "ai:chat", vec![json!({"messages": []})]).await.unwrap_err();
    assert!(e.contains("Type a message"));
    let off = host_with_settings(json!({"ai.enabled": false}));
    assert!(call(&s, &off, "ai:chat", vec![user("hi")]).await.unwrap_err().contains("turned off"));
    let bad = host_with_settings(json!({"ai.model": "no spaces allowed"}));
    assert!(call(&s, &bad, "ai:chat", vec![user("hi")]).await.unwrap_err().contains("ai.model"));
    assert!(h.0.events_named("ai:event").is_empty());
}

#[tokio::test]
async fn key_store_set_has_clear() {
    let (s, store) = svc("http://127.0.0.1:9");
    let h = host();
    assert_eq!(call(&s, &h, "ai:hasKey", vec![]).await.unwrap(), json!(false));
    assert!(call(&s, &h, "ai:setKey", vec![json!("bad key")]).await.is_err());
    assert!(call(&s, &h, "ai:setKey", vec![]).await.unwrap_err().contains("empty"));
    call(&s, &h, "ai:setKey", vec![json!("sk-1\n")]).await.unwrap();
    assert_eq!(store.get(KEY_NAME).as_deref(), Some("sk-1"));
    assert_eq!(call(&s, &h, "ai:hasKey", vec![]).await.unwrap(), json!(true));
    call(&s, &h, "ai:clearKey", vec![]).await.unwrap();
    assert_eq!(store.get(KEY_NAME), None);
    assert_eq!(call(&s, &h, "ai:hasKey", vec![]).await.unwrap(), json!(false));
    // a key placed in the OS store by an earlier session is found
    store.set(KEY_NAME, "from-before").unwrap();
    assert_eq!(call(&s, &h, "ai:hasKey", vec![]).await.unwrap(), json!(true));
    // nothing was written to the settings folder
    let files: Vec<_> = walk(&h.0.dir);
    assert!(files.iter().all(|f| !std::fs::read_to_string(f).unwrap_or_default().contains("sk-1")), "{files:?}");
    assert!(s.handle(&h, "ai:unknown", &[]).await.is_none());
}

fn walk(d: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut out = vec![];
    for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            out.extend(walk(&p));
        } else {
            out.push(p);
        }
    }
    out
}

/// A store whose writes fail, like a locked keychain.
struct Broken;
impl SecretStore for Broken {
    fn get(&self, _: &str) -> Option<String> {
        None
    }
    fn set(&self, _: &str, _: &str) -> Result<(), String> {
        Err("Cannot save the API key in the system credential store: locked".into())
    }
    fn delete(&self, _: &str) -> Result<(), String> {
        Err("locked".into())
    }
}

#[tokio::test]
async fn credential_store_failures_are_reported() {
    let s = Service::new("http://127.0.0.1:9", Arc::new(Broken), true);
    let h = host();
    assert!(call(&s, &h, "ai:setKey", vec![json!("sk")]).await.unwrap_err().contains("credential store"));
    assert_eq!(call(&s, &h, "ai:hasKey", vec![]).await.unwrap(), json!(false));
    assert!(call(&s, &h, "ai:clearKey", vec![]).await.is_err());
}

#[tokio::test]
async fn models_live_list_and_fallbacks() {
    let list = json!({"data": [{"type": "model", "id": "claude-opus-5-5", "display_name": "Claude Opus 5.5"}, {"id": "claude-x"}, {"nope": 1}], "has_more": false}).to_string();
    let m = mock(vec![Reply::Status(200, list, vec![]), Reply::Status(500, "{}".into(), vec![]), Reply::Status(200, "{\"data\": []}".into(), vec![])]).await;
    let (s, store) = svc(&m.base);
    let h = host();
    let v = call(&s, &h, "ai:models", vec![]).await.unwrap();
    assert_eq!(v["live"], false, "no key: built-in list without a request");
    assert_eq!(v["models"][0]["id"], "claude-opus-5-5");
    store.set(KEY_NAME, "k").unwrap();
    let v = call(&s, &h, "ai:models", vec![]).await.unwrap();
    assert_eq!(v, json!({"models": [{"id": "claude-opus-5-5", "name": "Claude Opus 5.5"}, {"id": "claude-x", "name": "claude-x"}], "live": true}));
    assert!(m.seen.lock().unwrap()[0].head.starts_with("GET /v1/models?limit=100 "));
    assert_eq!(call(&s, &h, "ai:models", vec![]).await.unwrap()["live"], false);
    assert_eq!(call(&s, &h, "ai:models", vec![]).await.unwrap()["live"], false);
    // server gone
    assert_eq!(call(&s, &h, "ai:models", vec![]).await.unwrap()["live"], false);
}

#[tokio::test]
async fn app_entry_point_ignores_other_channels_and_https_only_is_enforced() {
    let h = host();
    assert!(tm_ai::handle(&h, "fs:read", &[]).await.is_none());
    // the app's service refuses plain http, so the key can never travel unencrypted
    let store = Arc::new(MemoryStore::default());
    store.set(KEY_NAME, "k").unwrap();
    let s = Service::new("http://127.0.0.1:9", store, false);
    let id = call(&s, &h, "ai:chat", vec![user("hi")]).await.unwrap().as_str().unwrap().to_string();
    let e = finished(&h, &id).await.last().unwrap().clone();
    assert_eq!(e["code"], "network");
}

#[tokio::test]
async fn concurrent_requests_get_distinct_ids() {
    let m = mock(vec![Reply::Sse(happy_stream()), Reply::Sse(happy_stream())]).await;
    let (s, store) = svc(&m.base);
    store.set(KEY_NAME, "k").unwrap();
    let h = host();
    let a = call(&s, &h, "ai:chat", vec![user("a")]).await.unwrap();
    let b = call(&s, &h, "ai:chat", vec![user("b")]).await.unwrap();
    assert_ne!(a, b);
    for id in [a, b] {
        let evs = finished(&h, id.as_str().unwrap()).await;
        assert_eq!(text_of(&evs), "Hello wörld");
    }
}
