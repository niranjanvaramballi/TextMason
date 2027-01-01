//! Integration tests: the manager against the scripted fake language server (tests/support/fake_lsp.rs) as a real
//! process over real pipes.
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tm_core::testing::{link_dir, make_executable, real_path, temp_dir};
use tm_lsp::{dispatch, path_to_uri, Change, Manager, OpenArgs, Options, ServerConfig, TrustGate, CANCELLED};

const FAKE: &str = env!("CARGO_BIN_EXE_fake-lsp");

/// `rel` below `dir`, with this system's separators.
fn at(dir: &Path, rel: &str) -> String {
    format!("{}{}{}", dir.display(), std::path::MAIN_SEPARATOR, rel.replace('/', std::path::MAIN_SEPARATOR_STR))
}

#[derive(Clone, Copy, PartialEq)]
enum Answer {
    Yes,
    No,
    Fail,
    /// Wait until `release` is called, then say yes.
    Hold,
}

struct MockTrust {
    trusted: Mutex<bool>,
    answer: Mutex<Answer>,
    asked: Mutex<Vec<(PathBuf, String)>>,
    released: Mutex<bool>,
}

impl MockTrust {
    fn set(&self, a: Answer) {
        *self.answer.lock().unwrap() = a;
    }
    fn release(&self) {
        *self.released.lock().unwrap() = true;
    }
}

impl TrustGate for MockTrust {
    fn is_trusted(&self, _dir: &Path) -> bool {
        *self.trusted.lock().unwrap()
    }
    fn request(&self, dir: &Path, reason: &str) -> bool {
        self.asked.lock().unwrap().push((dir.to_path_buf(), reason.to_string()));
        match *self.answer.lock().unwrap() {
            Answer::Yes => true,
            Answer::No => false,
            Answer::Fail => panic!("no dialog"),
            Answer::Hold => {
                while !*self.released.lock().unwrap() {
                    std::thread::sleep(Duration::from_millis(5));
                }
                true
            }
        }
    }
}

struct T {
    mgr: Arc<Manager>,
    events: Arc<Mutex<Vec<Value>>>,
    settings: Arc<Mutex<Value>>,
    trust: Arc<MockTrust>,
    dir: PathBuf,
}

fn workspace() -> PathBuf {
    let d = real_path(&temp_dir("lsp-it"));
    std::fs::create_dir_all(d.join("proj/src")).unwrap();
    std::fs::write(d.join("proj/root.marker"), "").unwrap();
    d
}

fn fake_settings() -> Value {
    json!({ "lsp.enabled": true, "lsp.log": "verbose", "lsp.servers": { "fake": {
        "command": FAKE, "languages": ["plaintext"], "rootPatterns": ["root.marker"], "settings": { "fake": { "level": 2 } }, "initializationOptions": { "a": 1 } } } })
}

fn setup_with(extra_env: &[(&str, &str)], settings: Value, tweak: impl FnOnce(&mut Options)) -> T {
    let events = Arc::new(Mutex::new(Vec::new()));
    let settings = Arc::new(Mutex::new(settings));
    let trust = Arc::new(MockTrust { trusted: Mutex::new(false), answer: Mutex::new(Answer::Yes), asked: Mutex::new(vec![]), released: Mutex::new(false) });
    let (ev, st) = (events.clone(), settings.clone());
    let mut opts = Options::new(Arc::new(move |v| ev.lock().unwrap().push(v)), Arc::new(move || st.lock().unwrap().clone()), trust.clone());
    opts.backoff = Duration::from_millis(20);
    for (k, v) in extra_env {
        // Windows: the same variable may be there as "Path"
        opts.env.retain(|name, _| !(cfg!(windows) && name.eq_ignore_ascii_case(k)));
        opts.env.insert(k.to_string(), v.to_string());
    }
    tweak(&mut opts);
    T { mgr: Manager::new(opts), events, settings, trust, dir: workspace() }
}

fn setup() -> T {
    setup_with(&[], fake_settings(), |_| {})
}

impl T {
    fn p(&self, rel: &str) -> String {
        at(&self.dir, rel)
    }
    fn a(&self) -> String {
        self.p("proj/src/a.txt")
    }
    fn b(&self) -> String {
        self.p("proj/src/b.txt")
    }
    fn proj(&self) -> String {
        self.p("proj")
    }
    async fn open(&self, path: &str, text: &str, version: i64) -> Value {
        self.mgr.open(OpenArgs { path: path.into(), language_id: "plaintext".into(), text: text.into(), version, folder: Some(self.proj()) }).await
    }
    fn clear(&self) {
        self.events.lock().unwrap().clear();
    }
    fn all(&self) -> Vec<Value> {
        self.events.lock().unwrap().clone()
    }
    fn logs(&self) -> String {
        self.all().iter().filter(|e| e["type"] == "log").flat_map(|e| e["lines"].as_array().cloned().unwrap_or_default()).map(|l| l.as_str().unwrap_or("").to_string()).collect::<Vec<_>>().join("\n")
    }
    async fn until(&self, what: &str, pred: impl Fn(&Value) -> bool) -> Value {
        self.until_ms(what, 8000, pred).await
    }
    async fn until_ms(&self, what: &str, ms: u64, pred: impl Fn(&Value) -> bool) -> Value {
        let t0 = Instant::now();
        while t0.elapsed() < Duration::from_millis(ms) {
            if let Some(hit) = self.all().into_iter().find(|e| pred(e)) {
                return hit;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let seen: Vec<String> = self.all().iter().map(|e| format!("{}:{}{}", e["type"], e["state"], e["detail"])).collect();
        panic!("timeout waiting for {what}; events: {seen:?}\nlogs:\n{}", self.logs());
    }
    async fn until_log(&self, needle: &str) {
        let n = needle.to_string();
        self.until(needle, move |e| e["type"] == "log" && e["lines"].as_array().is_some_and(|l| l.iter().any(|x| x.as_str().unwrap_or("").contains(&n)))).await;
    }
    async fn exec(&self, file: &str, command: &str, args: Value) -> Result<Value, tm_lsp::RpcErr> {
        self.mgr.request(file, "workspace/executeCommand", json!({ "command": command, "arguments": args }), None).await
    }
}

fn is_state(e: &Value, s: &str) -> bool {
    e["type"] == "state" && e["state"] == s
}

fn range(l1: u32, c1: u32, l2: u32, c2: u32) -> Value {
    json!({ "start": { "line": l1, "character": c1 }, "end": { "line": l2, "character": c2 } })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn lifecycle_sync_requests_and_close() {
    let t = setup();
    let (a, b) = (t.a(), t.b());
    let info = t.open(&a, "def foo\nfoo bad\n", 1).await;
    assert_eq!((info["name"].clone(), info["root"].clone(), info["state"].clone()), (json!("fake"), json!(t.proj()), json!("starting")));
    let md = t.mgr.open(OpenArgs { path: t.p("x.md"), language_id: "markdown".into(), text: String::new(), version: 1, folder: None }).await;
    assert_eq!(md, Value::Null, "no server for the language");
    let ready = t.until("ready", |e| is_state(e, "ready")).await;
    assert_eq!(ready["capabilities"]["hoverProvider"], true);
    let diag = t.until("diagnostics", |e| e["type"] == "diagnostics" && e["path"] == json!(a)).await;
    assert_eq!(diag["diagnostics"].as_array().unwrap().len(), 1);
    assert_eq!(diag["diagnostics"][0]["range"]["start"], json!({ "line": 1, "character": 4 }));
    t.open(&b, "use foo here\n", 1).await;
    assert_eq!(t.mgr.list().len(), 1, "same root, same server");
    assert_eq!(t.mgr.list()[0]["documents"], 2);

    // incremental change: replace "bad" with "ok"; the markers clear
    t.clear();
    assert!(t.mgr.change(&a, 2, &[Change { range: Some(range(1, 4, 1, 7)), text: "ok".into() }]).unwrap());
    t.until("cleared", |e| e["type"] == "diagnostics" && e["path"] == json!(a) && e["diagnostics"] == json!([])).await;
    assert!(!t.mgr.change(&t.p("none.txt"), 1, &[]).unwrap());
    assert!(t.mgr.change(&a, 3, &[Change { range: Some(json!({ "start": 1 })), text: String::new() }]).is_err(), "a malformed range is an error");

    let hover = t.mgr.request(&a, "textDocument/hover", json!({ "position": { "line": 1, "character": 1 } }), None).await.unwrap();
    assert_eq!(hover["contents"]["value"], "**foo** (fake)");
    let syms = t.mgr.request(&a, "textDocument/documentSymbol", Value::Null, None).await.unwrap();
    assert_eq!(syms, json!([{ "name": "foo", "kind": 12 }]));
    let ws = t.mgr.workspace_symbol("fo").await;
    assert_eq!(ws.as_array().unwrap().len(), 1, "entries that are not objects are dropped");
    assert_eq!((ws[0]["path"].clone(), ws[0]["server"].clone()), (json!(a), json!("fake")));
    assert_eq!(t.mgr.request(&t.p("none.txt"), "textDocument/hover", json!({}), None).await.unwrap(), Value::Null);

    // multi-byte text: the server's copy (UTF-16 positions) matches the editor's
    t.mgr.change(&a, 4, &[Change { range: None, text: "héllo 😀 wörld\n日本 bad\n".into() }]).unwrap();
    t.mgr.change(&a, 5, &[Change { range: Some(range(0, 9, 0, 14)), text: "ñ🎉".into() }, Change { range: Some(range(1, 0, 1, 2)), text: "語".into() }]).unwrap();
    let copy = t.exec(&a, "text", json!([path_to_uri(&a)])).await.unwrap();
    assert_eq!(copy, json!("héllo 😀 ñ🎉\n語 bad\n"));
    t.until("utf16 diagnostics", |e| e["type"] == "diagnostics" && e["diagnostics"][0]["range"]["start"] == json!({ "line": 1, "character": 2 })).await;
    let hover = t.mgr.request(&a, "textDocument/hover", json!({ "position": { "line": 0, "character": 10 } }), None).await.unwrap();
    assert_eq!(hover["contents"]["value"], "**ñ** (fake)");

    assert!(t.mgr.save(&a));
    assert!(!t.mgr.save(&t.p("none.txt")));
    t.until_log("saved 19").await;

    assert!(t.mgr.close(&b));
    assert!(!t.mgr.close(&b));
    assert!(t.all().iter().any(|e| e["type"] == "diagnostics" && e["path"] == json!(b) && e["diagnostics"] == json!([])));
    t.until_log("closed file://").await;
    let logs = t.logs();
    for needle in ["→ textDocument/didOpen", "← response #", "settings {\"fake\":{\"level\":2}}", "open \"plaintext\" 1", "change v2 with 1 change(s) incremental", "Starting "] {
        assert!(logs.contains(needle), "{needle} missing from logs:\n{logs}");
    }
    t.mgr.dispose().await;
    assert!(t.all().iter().any(|e| is_state(e, "stopped")));
    assert!(!t.mgr.running());
    assert!(t.mgr.list().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn server_requests_progress_errors_cancel_and_framing() {
    let t = setup_with(&[], fake_settings(), |o| {
        // the UI's time runs out well before the request's, also on a slow machine
        o.timeout = Duration::from_millis(3000);
        o.renderer_timeout = Duration::from_millis(200);
    });
    let a = t.a();
    t.open(&a, "x", 1).await;
    assert_eq!(t.exec(&a, "configuration", json!(["fake.level"])).await.unwrap(), json!([2, { "fake": { "level": 2 } }]));
    assert_eq!(t.exec(&a, "configuration", json!(["missing.key"])).await.unwrap(), json!([null, { "fake": { "level": 2 } }]));
    assert_eq!(t.exec(&a, "badConfiguration", json!([])).await.unwrap()["code"], -32602);
    assert_eq!(t.exec(&a, "folders", json!([])).await.unwrap(), json!([{ "uri": path_to_uri(&t.proj()), "name": "proj" }]));

    // applyEdit is answered by the UI through lsp:respond
    let mgr = t.mgr.clone();
    let a2 = a.clone();
    let pending = tokio::spawn(async move { mgr.request(&a2, "workspace/executeCommand", json!({ "command": "applyEdit", "arguments": [{ "changes": {} }] }), None).await });
    let ask = t.until("ask", |e| e["type"] == "request" && e["method"] == "workspace/applyEdit").await;
    assert_eq!(ask["name"], "fake");
    let id = ask["id"].as_u64().unwrap();
    assert!(t.mgr.respond(id, json!({ "applied": true })));
    assert!(!t.mgr.respond(id, json!({})));
    assert_eq!(pending.await.unwrap().unwrap(), json!({ "applied": true }));
    // no answer from the UI: defaults after the timeout
    assert_eq!(t.exec(&a, "applyEdit", json!([{ "changes": {} }])).await.unwrap(), json!({ "applied": false, "failureReason": "timed out" }));
    assert_eq!(t.exec(&a, "showMessageRequest", json!([])).await.unwrap(), Value::Null);

    t.clear();
    t.exec(&a, "register", json!([])).await.unwrap();
    let st = t.until("registration", |e| e["type"] == "state" && e["registrations"].as_array().is_some_and(|r| !r.is_empty())).await;
    assert_eq!(st["registrations"], json!(["workspace/didChangeWatchedFiles"]), "methods are listed once");
    assert!(st.get("detail").is_none());
    let progress = t.until("progress", |e| e["type"] == "progress").await;
    assert_eq!((progress["token"].clone(), progress["value"].clone()), (json!("p1"), json!({ "kind": "begin", "title": "Indexing" })));
    t.exec(&a, "unregister", json!([])).await.unwrap();
    assert_eq!(t.mgr.list()[0]["registrations"], json!([]));
    assert_eq!(t.exec(&a, "unknown", json!([])).await.unwrap()["code"], -32601, "unknown server requests get MethodNotFound");
    t.exec(&a, "showMessage", json!([])).await.unwrap();
    let m = t.until("message", |e| e["type"] == "message").await;
    assert_eq!(m, json!({ "type": "message", "name": "fake", "level": 2, "text": "hello" }));
    t.until_log("an error line").await;

    // bad header, bad JSON, a non-object body and orphan responses are survived
    t.exec(&a, "garbage", json!([])).await.unwrap();
    t.until_log("Bad message: LSP message header without Content-Length").await;
    t.until_log("Bad message: LSP message is not an object").await;
    // a response and a notification arriving one byte at a time, split inside multi-byte characters
    assert_eq!(t.exec(&a, "split", json!([])).await.unwrap(), json!("héllo 😀 日本語"));
    t.until_log("split ✓ 日本 😀").await;
    t.exec(&a, "stderr", json!([])).await.unwrap();
    t.until_log("[stderr] something on stderr").await;

    let e = t.exec(&a, "fail", json!([])).await.unwrap_err();
    assert_eq!((e.code, e.message.as_str()), (Some(-32001), "command failed"));
    assert_eq!(t.exec(&a, "hang", json!([])).await.unwrap_err().message, "workspace/executeCommand timed out after 3000 ms");

    // cancellation by the UI's token
    let mgr = t.mgr.clone();
    let a2 = a.clone();
    let pending = tokio::spawn(async move { mgr.request(&a2, "workspace/executeCommand", json!({ "command": "hang" }), Some(42)).await });
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert!(t.mgr.cancel(42));
    assert!(!t.mgr.cancel(42));
    assert_eq!(pending.await.unwrap().unwrap_err().code, Some(CANCELLED));
    t.until_log("$/cancelRequest").await;
    t.until_log("cancel ").await; // the server received it
    t.mgr.dispose().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn crash_restart_with_backoff_then_manual_restart_and_stop() {
    let marker = real_path(&temp_dir("lsp-crash")).join("crash.flag");
    let mut s = fake_settings();
    s["lsp.log"] = json!("error");
    let t = setup_with(&[("FAKE_LSP_CRASH_FILE", marker.to_str().unwrap()), ("FAKE_LSP_SYNC", "1")], s, |_| {});
    let a = t.a();
    t.open(&a, "bad", 1).await;
    t.until("diagnostics", |e| e["type"] == "diagnostics").await;
    // full sync: the server receives the whole text
    t.mgr.change(&a, 2, &[Change { range: Some(range(0, 0, 0, 3)), text: "fine".into() }]).unwrap();
    t.until("cleared", |e| e["type"] == "diagnostics" && e["diagnostics"] == json!([])).await;
    t.clear();
    let e = t.exec(&a, "crash", json!([])).await.unwrap_err();
    assert_eq!(e.message, "Language server exited");
    t.until("restarting", |e| is_state(e, "error") && e["detail"].as_str().is_some_and(|d| d.starts_with("restarting in 20 ms"))).await;
    t.until("ready again", |e| is_state(e, "ready")).await;
    t.until("re-opened document", |e| e["type"] == "diagnostics" && e["path"] == json!(a)).await;
    assert_eq!(t.mgr.list()[0]["restarts"], 1);
    assert_eq!(t.exec(&a, "text", json!([path_to_uri(&a)])).await.unwrap(), json!("fine"), "re-synced with the latest text");
    // the server keeps dying on open: it gives up after 3 restarts
    std::fs::write(&marker, "").unwrap();
    let _ = t.exec(&a, "crash", json!([])).await;
    t.until_ms("gave up", 10000, |e| is_state(e, "error") && e["detail"] == "stopped after 3 restarts").await;
    assert!(t.logs().contains("Exited unexpectedly (code 3)"));
    let e = t.mgr.request(&a, "textDocument/hover", json!({}), None).await.unwrap_err();
    assert!(e.message.contains("exited") || e.message.contains("not running"), "{}", e.message);
    std::fs::remove_file(&marker).unwrap();
    let key = t.mgr.list()[0]["key"].as_str().unwrap().to_string();
    t.clear();
    assert!(t.mgr.restart(&key).await);
    assert!(!t.mgr.restart("nope").await);
    t.until("restarted", |e| is_state(e, "ready") && e["restarts"] == 0).await;
    assert!(t.mgr.stop_server(&key).await);
    assert!(!t.mgr.stop_server(&key).await);
    assert!(t.mgr.list().is_empty());
    assert!(!t.mgr.save(&a), "documents of a stopped server are forgotten");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn shutdown_stop_while_starting_configure_and_unstartable_commands() {
    let mut s = fake_settings();
    s["lsp.log"] = json!("info");
    let t = setup_with(&[("FAKE_LSP_HANG_SHUTDOWN", "1")], s, |_| {});
    let a = t.a();
    t.open(&a, "", 1).await;
    t.until("ready", |e| is_state(e, "ready")).await;
    let t0 = Instant::now();
    t.mgr.dispose().await;
    assert!(t0.elapsed() >= Duration::from_millis(900), "waited for shutdown, then killed");
    assert!(!t.mgr.running());
    // stop while still starting
    t.open(&a, "", 1).await;
    t.mgr.dispose().await;
    assert!(t.logs().contains("[fake] Starting"));
    // re-open the same document in a ready server: close + open
    t.clear();
    t.open(&a, "bad", 1).await;
    t.open(&a, "bad bad", 2).await;
    t.until("two markers", |e| e["type"] == "diagnostics" && e["diagnostics"].as_array().is_some_and(|d| d.len() == 2)).await;
    // configure: same command keeps the server and pushes settings; changed args restart it; disabling stops all
    t.settings.lock().unwrap()["lsp.servers"]["fake"]["settings"] = json!({ "fake": { "level": 3 } });
    assert!(t.mgr.configure().await);
    assert_eq!(t.mgr.list().len(), 1);
    t.until_log("settings {\"fake\":{\"level\":3}}").await;
    t.settings.lock().unwrap()["lsp.servers"]["fake"]["args"] = json!(["--x"]);
    t.mgr.configure().await;
    assert!(t.mgr.list().is_empty());
    t.open(&a, "", 1).await;
    t.settings.lock().unwrap()["lsp.enabled"] = json!(false);
    t.mgr.configure().await;
    assert!(t.mgr.list().is_empty());
    assert_eq!(t.open(&a, "", 1).await, Value::Null);

    // a file that cannot be executed: error, retries, gives up. Its interpreter is missing (an empty file would not do:
    // macOS runs it as an empty shell script); on Windows it is not in the format of a program
    let bogus = t.p(if cfg!(windows) { "proj/not-a-program.exe" } else { "proj/not-a-program" });
    std::fs::write(&bogus, "#!/no/such/interpreter\n").unwrap();
    make_executable(Path::new(&bogus));
    let t2 = setup_with(&[], json!({ "lsp.servers": { "broken": { "command": bogus, "languages": ["plaintext"] } } }), |_| {});
    t2.open(&t2.a(), "", 1).await;
    t2.until_ms("gave up", 10000, |e| is_state(e, "error") && e["detail"] == "stopped after 3 restarts").await;
    assert!(t2.logs().contains("Cannot start:"));
    t2.mgr.dispose().await;
    // availability uses the PATH lookup
    let t3 = setup_with(&[("PATH", "/nonexistent"), ("HOME", "/nonexistent")], json!({ "lsp.servers": {} }), |_| {});
    let avail = t3.mgr.available();
    assert!(avail.as_array().unwrap().iter().all(|c| c["path"].is_null() || c["path"].as_str().unwrap().starts_with("/usr") || c["path"].as_str().unwrap().starts_with("/opt")));
    assert_eq!(t3.mgr.open(OpenArgs { path: t3.p("a.go"), language_id: "go".into(), text: String::new(), version: 1, folder: None }).await.is_null(), avail.as_array().unwrap().iter().find(|c| c["id"] == "go").unwrap()["path"].is_null());
    t3.mgr.dispose().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pull_diagnostics_on_open_change_and_refresh() {
    let t = setup_with(&[("FAKE_LSP_PULL", "1")], fake_settings(), |o| o.pull_delay = Duration::from_millis(10));
    let a = t.a();
    t.open(&a, "bad bad", 1).await;
    let d = t.until("pulled", |e| e["type"] == "diagnostics" && e["path"] == json!(a)).await;
    assert_eq!(d["diagnostics"].as_array().unwrap().len(), 2);
    t.clear();
    t.mgr.change(&a, 2, &[Change { range: None, text: "bad".into() }]).unwrap();
    assert_eq!(t.until("pulled again", |e| e["type"] == "diagnostics").await["diagnostics"].as_array().unwrap().len(), 1);
    t.clear();
    t.exec(&a, "refresh", json!([])).await.unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(!t.all().iter().any(|e| e["type"] == "diagnostics"), "an unchanged result keeps the markers");
    t.mgr.change(&a, 3, &[Change { range: None, text: "PULLFAIL".into() }]).unwrap();
    t.until_log("server cancelled").await;
    t.mgr.change(&a, 4, &[Change { range: None, text: "x".into() }]).unwrap();
    t.mgr.close(&a); // the pending pull is dropped
    tokio::time::sleep(Duration::from_millis(100)).await;
    t.mgr.dispose().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn initialize_error_is_final() {
    let t = setup_with(&[("FAKE_LSP_INIT_FAIL", "1")], fake_settings(), |_| {});
    let a = t.a();
    t.open(&a, "", 1).await;
    assert_eq!(t.until("error", |e| is_state(e, "error")).await["detail"], "no toolchain");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(t.all().iter().filter(|e| is_state(e, "starting")).count(), 1, "no restart loop");
    assert_eq!(t.mgr.request(&a, "textDocument/hover", json!({}), None).await.unwrap_err().message, "no toolchain");
    t.mgr.dispose().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ipc_validation_and_routing() {
    let t = setup();
    let m = &*t.mgr;
    let call = |ch: &'static str, args: Vec<Value>| async move { dispatch(m, ch, &args).await.expect("lsp channel") };
    let (a, b) = (t.a(), t.b());
    assert!(dispatch(m, "other:x", &[]).await.is_none());
    assert_eq!(call("lsp:open", vec![Value::Null]).await.unwrap_err(), "document must be an object");
    assert_eq!(call("lsp:open", vec![json!({ "path": "", "languageId": "x", "version": 1 })]).await.unwrap_err(), "path must be a non-empty string");
    assert_eq!(call("lsp:open", vec![json!({ "path": a, "version": 1 })]).await.unwrap_err(), "languageId must be a non-empty string");
    assert_eq!(call("lsp:open", vec![json!({ "path": a, "languageId": "plaintext", "version": 1.5 })]).await.unwrap_err(), "version must be an integer");
    let info = call("lsp:open", vec![json!({ "path": a, "languageId": "plaintext", "text": "def foo", "version": 1, "folder": t.proj() })]).await.unwrap();
    assert_eq!(info["name"], "fake");
    assert_eq!(call("lsp:open", vec![json!({ "path": b, "languageId": "plaintext", "version": 1, "folder": 5 })]).await.unwrap()["name"], "fake");
    t.until("ready", |e| is_state(e, "ready")).await;
    assert_eq!(call("lsp:change", vec![json!({ "path": a, "version": 2, "changes": "x" })]).await.unwrap_err(), "changes must be an array");
    assert_eq!(call("lsp:change", vec![json!("x")]).await.unwrap_err(), "change must be an object");
    let ok = call("lsp:change", vec![json!({ "path": a, "version": 2, "changes": [{ "text": "def foo\nfoo" }, { "range": range(1, 3, 1, 3), "text": 1 }] })]).await;
    assert_eq!(ok.unwrap(), json!(true));
    assert_eq!(call("lsp:change", vec![json!({ "path": a, "version": 3, "changes": [{ "range": "x", "text": "" }] })]).await.unwrap_err(), "range must be an object");
    assert_eq!(call("lsp:save", vec![json!(a)]).await.unwrap(), json!(true));
    assert_eq!(call("lsp:save", vec![json!(1)]).await.unwrap_err(), "path must be a non-empty string");
    assert_eq!(call("lsp:request", vec![json!(a), json!("workspace/fileOperations"), json!({})]).await.unwrap_err(), "LSP method not allowed: workspace/fileOperations");
    let hover = call("lsp:request", vec![json!(a), json!("textDocument/hover"), json!({ "position": { "line": 1, "character": 1 } }), json!(7)]).await.unwrap();
    assert_eq!(hover["contents"]["value"], "**foo1** (fake)", "a number is sent as text");
    assert_eq!(call("lsp:request", vec![json!(a), json!("textDocument/documentSymbol"), Value::Null, json!("tok")]).await.unwrap().as_array().unwrap().len(), 1);
    assert_eq!(call("lsp:request", vec![json!(a), json!("workspace/executeCommand"), json!({ "command": "fail" })]).await.unwrap_err(), "command failed");
    // a cancelled request answers null
    let hang = [json!(a), json!("workspace/executeCommand"), json!({ "command": "hang" }), json!(9)];
    let pending = dispatch(m, "lsp:request", &hang);
    let canceller = async {
        tokio::time::sleep(Duration::from_millis(80)).await;
        dispatch(m, "lsp:cancel", &[json!(9)]).await
    };
    let (r, c) = tokio::join!(pending, canceller);
    assert_eq!((r.unwrap().unwrap(), c.unwrap().unwrap()), (Value::Null, json!(true)));
    assert_eq!(call("lsp:cancel", vec![json!(7)]).await.unwrap(), json!(false));
    assert_eq!(call("lsp:cancel", vec![json!("x")]).await.unwrap_err(), "token must be an integer");
    assert_eq!(call("lsp:workspaceSymbol", vec![json!("foo")]).await.unwrap().as_array().unwrap().len(), 1);
    assert_eq!(call("lsp:workspaceSymbol", vec![]).await.unwrap(), call("lsp:workspaceSymbol", vec![json!("")]).await.unwrap());
    let st = call("lsp:servers", vec![]).await.unwrap();
    assert_eq!(st["running"].as_array().unwrap().len(), 1);
    assert!(st["available"].as_array().unwrap().iter().any(|c| c["id"] == "fake" && c["path"] == FAKE));
    assert_eq!(call("lsp:respond", vec![json!(99), Value::Null]).await.unwrap(), json!(false));
    assert_eq!(call("lsp:respond", vec![json!(-1)]).await.unwrap(), json!(false));
    assert_eq!(call("lsp:configure", vec![]).await.unwrap(), json!(true));
    assert_eq!(call("lsp:outside", vec![json!("x")]).await.unwrap_err(), "paths must be an array");
    assert_eq!(call("lsp:outside", vec![json!([1])]).await.unwrap_err(), "path must be a non-empty string");
    assert_eq!(call("lsp:outside", vec![json!([a, "/etc/hosts"])]).await.unwrap(), json!(["/etc/hosts"]));
    assert_eq!(call("lsp:close", vec![json!(b)]).await.unwrap(), json!(true));
    let key = st["running"][0]["key"].clone();
    assert_eq!(call("lsp:restart", vec![key.clone()]).await.unwrap(), json!(true));
    assert_eq!(call("lsp:restart", vec![Value::Null]).await.unwrap_err(), "key must be a non-empty string");
    assert_eq!(call("lsp:stop", vec![key]).await.unwrap(), json!(true));
    assert_eq!(call("lsp:stop", vec![json!(3)]).await.unwrap_err(), "key must be a non-empty string");
    assert!(tm_lsp::REQUEST_METHODS.contains(&"textDocument/rename"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn apply_edit_outside_the_workspace_is_refused() {
    let t = setup_with(&[], fake_settings(), |o| o.renderer_timeout = Duration::from_secs(5));
    let a = t.a();
    t.open(&a, "x", 1).await;
    let edit = |uri: String| json!({ "changes": { uri: [{ "range": range(0, 0, 0, 0), "newText": "x" }] } });
    let outside_dir = real_path(&temp_dir("lsp-out"));
    std::fs::write(outside_dir.join("rc"), "").unwrap();
    link_dir(&outside_dir, Path::new(&t.p("proj/link")));
    for target in [outside_dir.join("rc").to_string_lossy().into_owned(), t.p("proj/link/rc"), t.p("proj/../x.txt")] {
        let r = t.exec(&a, "applyEdit", json!([edit(path_to_uri(&target))])).await.unwrap();
        assert_eq!(r, json!({ "applied": false, "failureReason": "Edits outside the workspace are not allowed" }), "{target}");
    }
    let raw = json!({ "changes": { "file:///w/../../etc/passwd": [] } });
    assert_eq!(t.exec(&a, "applyEdit", json!([raw])).await.unwrap()["applied"], false);
    assert_eq!(t.exec(&a, "applyEdit", json!([edit("untitled:x".into())])).await.unwrap()["applied"], false);
    assert!(!t.all().iter().any(|e| e["type"] == "request"), "nothing reached the UI");
    t.until_log("Refused workspace/applyEdit").await;
    // inside (also a file that does not exist yet) and open documents are forwarded to the UI
    let mgr = t.mgr.clone();
    let (a2, inside) = (a.clone(), json!({ "changes": { path_to_uri(&t.p("proj/src/new/n.txt")): [], path_to_uri(&a): [] } }));
    let p = tokio::spawn(async move { mgr.request(&a2, "workspace/executeCommand", json!({ "command": "applyEdit", "arguments": [inside] }), None).await });
    let ask = t.until("ask", |e| e["type"] == "request" && e["method"] == "workspace/applyEdit").await;
    t.mgr.respond(ask["id"].as_u64().unwrap(), json!({ "applied": true }));
    assert_eq!(p.await.unwrap().unwrap(), json!({ "applied": true }));
    let out = outside_dir.join("rc").to_string_lossy().into_owned();
    assert_eq!(t.mgr.outside(&[a.clone(), out.clone(), "relative.txt".into()]), vec![out, "relative.txt".to_string()]);
    t.mgr.dispose().await;
}

const SCRIPT: &str = if cfg!(windows) { "ls.cmd" } else { "ls.sh" };

fn local_server(t: &T) -> String {
    std::fs::create_dir_all(t.p("proj/bin")).unwrap();
    let script = t.p(&format!("proj/bin/{SCRIPT}"));
    std::fs::write(&script, if cfg!(windows) { format!("@\"{FAKE}\"\r\n") } else { format!("#!/bin/sh\nexec \"{FAKE}\"\n") }).unwrap();
    make_executable(Path::new(&script));
    script
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_server_inside_the_workspace_needs_trust() {
    for relative in [false, true] {
        let t = setup_with(&[], json!({}), |_| {});
        let script = local_server(&t);
        let command = if relative { format!("./bin/{SCRIPT}") } else { script };
        *t.settings.lock().unwrap() = json!({ "lsp.servers": { "local": { "command": command, "languages": ["plaintext"], "rootPatterns": ["root.marker"] } } });
        t.trust.set(Answer::No);
        assert_eq!(t.open(&t.a(), "", 1).await, Value::Null);
        assert_eq!(t.open(&t.b(), "", 1).await, Value::Null, "asked once per session");
        let asked = t.trust.asked.lock().unwrap().clone();
        assert_eq!(asked.len(), 1);
        assert_eq!(asked[0].0, PathBuf::from(t.proj()));
        assert!(asked[0].1.starts_with(&format!("Start language server {SCRIPT} from this folder (")), "{}", asked[0].1);
        assert!(t.all().iter().any(|e| e["type"] == "message" && e["text"].as_str().is_some_and(|s| s.contains("not trusted"))));
        assert!(t.mgr.list().is_empty());
        t.trust.set(Answer::Yes);
        t.mgr.configure().await; // a settings change asks again
        assert_eq!(t.open(&t.a(), "", 1).await["name"], "local");
        t.until("ready", |e| is_state(e, "ready")).await;
        t.mgr.dispose().await;
    }
    let t4 = setup_with(&[], json!({ "lsp.servers": { "local": { "command": "./bin/none.sh", "languages": ["plaintext"] } } }), |_| {});
    assert_eq!(t4.open(&t4.a(), "", 1).await, Value::Null);
    let t5 = setup();
    t5.trust.set(Answer::Fail);
    let script5 = local_server(&t5);
    let cfg = ServerConfig { id: "x".into(), command: script5.clone(), args: vec![], languages: vec![], root_patterns: vec![], initialization_options: None, settings: None, resolved: Some(script5), relative: false };
    assert_eq!(t5.mgr.prepare(&cfg, &t5.proj()).await, None, "a failing dialog counts as refused");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn typescript_gets_an_explicit_tsserver_and_workspace_typescript_only_when_trusted() {
    let t = setup();
    let g = t.dir.join("global");
    let tsls = at(&g, "bin/typescript-language-server");
    let gjs = PathBuf::from(at(&g, "lib/node_modules/typescript/lib/tsserver.js"));
    let root = t.dir.join("tsws");
    let ljs = PathBuf::from(at(&root, "node_modules/typescript/lib/tsserver.js"));
    std::fs::create_dir_all(&root).unwrap();
    let root_s = root.to_string_lossy().into_owned();
    let c = ServerConfig { id: "typescript".into(), command: "typescript-language-server".into(), args: vec![], languages: vec![], root_patterns: vec![], initialization_options: None, settings: None, resolved: Some(tsls), relative: false };
    let path_of = |r: Option<ServerConfig>| r.and_then(|c| c.initialization_options).map(|o| o["tsserver"]["path"].clone());
    assert_eq!(t.mgr.prepare(&c, &root_s).await, None, "no TypeScript at all: the tsgo preset serves the files");
    std::fs::create_dir_all(ljs.parent().unwrap()).unwrap();
    std::fs::write(&ljs, "").unwrap();
    t.trust.set(Answer::No);
    assert_eq!(t.mgr.prepare(&c, &root_s).await, None, "only a workspace copy, and trust refused");
    assert!(t.trust.asked.lock().unwrap()[0].1.contains("tsserver.js"));
    t.trust.set(Answer::Yes);
    assert_eq!(path_of(t.mgr.prepare(&c, &root_s).await), Some(json!(ljs.to_string_lossy())));
    std::fs::create_dir_all(gjs.parent().unwrap()).unwrap();
    std::fs::write(&gjs, "").unwrap();
    assert_eq!(path_of(t.mgr.prepare(&c, &root_s).await), Some(json!(gjs.to_string_lossy())), "untrusted folder: global TypeScript");
    *t.trust.trusted.lock().unwrap() = true;
    assert_eq!(path_of(t.mgr.prepare(&c, &root_s).await), Some(json!(ljs.to_string_lossy())), "trusted folder: its own TypeScript");
    let user = ServerConfig { initialization_options: Some(json!({ "tsserver": { "path": "/opt/ts/tsserver.js" } })), ..c.clone() };
    assert_eq!(path_of(t.mgr.prepare(&user, &root_s).await), Some(json!("/opt/ts/tsserver.js")), "the user's setting wins");
    let missing = ServerConfig { resolved: None, ..c };
    assert_eq!(t.mgr.prepare(&missing, &root_s).await, None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn oversized_message_close_while_opening_and_idle_stop() {
    let t = setup_with(&[], fake_settings(), |o| o.idle = Duration::from_millis(50));
    let a = t.a();
    t.open(&a, "", 1).await;
    t.until("ready", |e| is_state(e, "ready")).await;
    let mgr = t.mgr.clone();
    let a2 = a.clone();
    tokio::spawn(async move { mgr.request(&a2, "workspace/executeCommand", json!({ "command": "huge" }), None).await });
    let err = t.until("error", |e| is_state(e, "error")).await;
    assert!(err["detail"].as_str().unwrap().contains("exceeds"), "{err}");
    t.mgr.dispose().await;

    // close while the trust dialog is still open
    let t2 = setup_with(&[], json!({ "lsp.servers": {} }), |o| o.idle = Duration::from_millis(50));
    let script = local_server(&t2);
    *t2.settings.lock().unwrap() = json!({ "lsp.servers": { "local": { "command": script, "languages": ["plaintext"], "rootPatterns": ["root.marker"] } } });
    t2.trust.set(Answer::Hold);
    let mgr = t2.mgr.clone();
    let (a2, proj) = (t2.a(), t2.proj());
    let pending = tokio::spawn(async move { mgr.open(OpenArgs { path: a2, language_id: "plaintext".into(), text: String::new(), version: 1, folder: Some(proj) }).await });
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(!t2.mgr.close(&t2.a()));
    t2.trust.release();
    assert_eq!(pending.await.unwrap(), Value::Null);
    assert!(!t2.mgr.save(&t2.a()), "no document left behind");

    // last document closed: the server stops after the idle delay
    let t3 = setup_with(&[], fake_settings(), |o| o.idle = Duration::from_millis(50));
    let (a3, b3) = (t3.a(), t3.b());
    t3.open(&a3, "", 1).await;
    t3.until("ready", |e| is_state(e, "ready")).await;
    t3.open(&b3, "", 1).await;
    t3.mgr.close(&a3);
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!(t3.mgr.list().len(), 1, "still has a document");
    t3.mgr.close(&b3);
    t3.until("stopped", |e| is_state(e, "stopped")).await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(t3.mgr.list().is_empty());
    // re-opening within the idle delay keeps the server
    t3.open(&a3, "", 1).await;
    t3.until("ready", |e| is_state(e, "ready") && e["documents"].is_null()).await;
    t3.mgr.close(&a3);
    t3.open(&a3, "", 2).await;
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!(t3.mgr.list().len(), 1);
    t2.mgr.dispose().await;
    t3.mgr.dispose().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_batch_shim_with_an_unsafe_argument_is_not_started() {
    // Windows rules on a Linux file: the .bat cannot be run through node, and cmd.exe cannot quote the argument
    let t = setup_with(&[("PATHEXT", ".EXE;.BAT")], json!({}), |o| o.platform = "win32".into());
    let bat = t.p("ls.bat");
    std::fs::write(&bat, "@echo off\r\n").unwrap();
    *t.settings.lock().unwrap() = json!({ "lsp.servers": { "bat": { "command": bat, "args": ["%USERPROFILE%"], "languages": ["plaintext"] } } });
    let info = t.mgr.open(OpenArgs { path: t.a(), language_id: "plaintext".into(), text: String::new(), version: 1, folder: None }).await;
    assert_eq!(info["state"], "error");
    let e = t.until("error", |e| is_state(e, "error")).await;
    assert_eq!(e["detail"], "Argument cannot be passed safely to ls.bat");
    assert!(t.mgr.request(&t.a(), "textDocument/hover", json!({}), None).await.unwrap_err().message.contains("cannot be passed safely"));
    t.mgr.dispose().await;
}
