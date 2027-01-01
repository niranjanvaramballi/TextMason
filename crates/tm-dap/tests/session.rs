//! Debug sessions against the scripted adapter in src/bin/fake_dap_adapter.rs (stdio and TCP).
use serde_json::{json, Value};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tm_core::testing::process_alive;
use tm_dap::{Env, Options, Service, StartOpts};

const FAKE: &str = env!("CARGO_BIN_EXE_fake-dap-adapter");

struct TestEnv {
    log: Mutex<Vec<Value>>,
    trust: Mutex<bool>,
}

impl Env for TestEnv {
    fn emit(&self, channel: &str, payload: Value) {
        assert_eq!(channel, "debug:event");
        self.log.lock().unwrap().push(payload);
    }
    fn settings(&self) -> Value {
        json!({})
    }
    fn request_trust(&self, _folder: &str, _reason: &str) -> bool {
        *self.trust.lock().unwrap()
    }
    fn platform(&self) -> &'static str {
        "linux"
    }
}

struct H {
    svc: Service,
    env: Arc<TestEnv>,
}

fn harness(timeout_ms: u64, launch_timeout_ms: u64) -> H {
    let env = Arc::new(TestEnv { log: Mutex::new(vec![]), trust: Mutex::new(true) });
    H { svc: Service::new(env.clone(), Options { timeout_ms, launch_timeout_ms }), env }
}

fn is_event(m: &Value, name: &str, session: Option<u64>) -> bool {
    m["kind"] == "event" && m["event"] == name && session.is_none_or(|s| m["session"] == s)
}

fn ended(m: &Value, session: Option<u64>) -> bool {
    m["kind"] == "session" && m["info"]["state"] == "ended" && session.is_none_or(|s| m["session"] == s)
}

impl H {
    fn log(&self) -> Vec<Value> {
        self.env.log.lock().unwrap().clone()
    }
    fn clear(&self) {
        self.env.log.lock().unwrap().clear();
    }
    async fn until(&self, pred: impl Fn(&Value) -> bool) -> Value {
        let t0 = Instant::now();
        while t0.elapsed() < Duration::from_secs(10) {
            if let Some(hit) = self.log().into_iter().find(|m| pred(m)) {
                return hit;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let log = self.log();
        panic!("timed out; log: {:?}", &log[log.len().saturating_sub(8)..]);
    }
    fn output(&self) -> String {
        self.log().iter().filter(|m| is_event(m, "output", None)).filter_map(|m| m["body"]["output"].as_str().map(String::from)).collect()
    }
    async fn until_output(&self, needle: &str) {
        let t0 = Instant::now();
        while !self.output().contains(needle) {
            assert!(t0.elapsed() < Duration::from_secs(10), "no {needle:?} in output: {}", self.output());
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
    async fn req(&self, id: u64, command: &str, args: Value) -> Result<Value, String> {
        self.svc.request(id, command, args).await
    }
}

fn tmp() -> std::path::PathBuf {
    tm_core::testing::temp_dir("dap-it")
}

fn fake(extra: Value, flags: &[&str]) -> Value {
    let mut args = vec![];
    args.extend(flags.iter().map(|f| f.to_string()));
    let mut cfg = json!({"name": "Fake", "type": "fake", "request": "launch", "program": "/w/prog.txt", "adapter": {"command": FAKE, "args": args}});
    for (k, v) in extra.as_object().unwrap() {
        cfg[k] = v.clone();
    }
    cfg
}

fn opts(config: Value) -> StartOpts {
    StartOpts::new(config, "", "")
}

fn id(info: &Value) -> u64 {
    info["id"].as_u64().unwrap()
}

async fn until_gone(pid: u32) {
    let t0 = Instant::now();
    while process_alive(pid) {
        assert!(t0.elapsed() < Duration::from_secs(10), "process {pid} is still running");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// The running adapters that were started with `--pids=<dir>`.
fn adapter_pids(dir: &Path) -> Vec<u32> {
    std::fs::read_dir(dir).unwrap().map(|f| f.unwrap().file_name().to_string_lossy().parse().unwrap()).filter(|p| process_alive(*p)).collect()
}

fn pids_flag(dir: &Path) -> String {
    format!("--pids={}", dir.display())
}

#[tokio::test]
async fn stdio_breakpoints_stack_variables_evaluate_step_continue_to_exit() {
    let h = harness(3000, 5000);
    let dir = tmp();
    let prog = format!("{}/prog.txt", dir.display()); // as ${workspaceFolder}/prog.txt reads
    let mut o = StartOpts::new(fake(json!({"program": "${workspaceFolder}/prog.txt"}), &[]), &dir.display().to_string(), &prog);
    o.breakpoints = Some(vec![(prog.clone(), vec![json!({"line": 3, "condition": "x > 0", "hitCondition": ""}), json!({"line": 9})])]);
    o.function_breakpoints = Some(vec![json!({"name": "main"})]);
    o.exception_filters = Some(vec!["uncaught".into(), "bogus".into()]);
    let info = h.svc.start(o).await.unwrap();
    let sid = id(&info);
    assert_eq!(info["capabilities"]["supportsConfigurationDoneRequest"], true);
    assert_eq!((info["request"].as_str(), info["parent"].is_null(), info["name"].as_str(), info["type"].as_str()), (Some("launch"), true, Some("Fake"), Some("fake")));
    let bps = h.until(|m| m["kind"] == "breakpoints").await;
    assert_eq!(bps["path"], prog.as_str());
    assert_eq!(bps["breakpoints"].as_array().unwrap().iter().map(|b| b["verified"].clone()).collect::<Vec<_>>(), [json!(true), json!(false)]);
    assert_eq!(bps["breakpoints"][0]["condition"], "x > 0");
    h.until(|m| is_event(m, "stopped", None)).await;
    assert_eq!(h.svc.list()[0]["state"], "stopped");
    let states: Vec<Value> = h.log().iter().filter(|m| m["kind"] == "session").map(|m| m["info"]["state"].clone()).collect();
    // the adapter may report "stopped" before its launch response, in which case the session never shows "running"
    assert_eq!((states.first(), states.last()), (Some(&json!("starting")), Some(&json!("stopped"))));
    let threads = h.req(sid, "threads", json!({})).await.unwrap();
    let frames = h.req(sid, "stackTrace", json!({"threadId": threads["threads"][0]["id"]})).await.unwrap();
    assert_eq!(frames["stackFrames"][0]["line"], 3);
    assert_eq!(frames["stackFrames"][0]["source"]["path"], prog.as_str());
    let scopes = h.req(sid, "scopes", json!({"frameId": 7})).await.unwrap();
    let vars = h.req(sid, "variables", json!({"variablesReference": scopes["scopes"][0]["variablesReference"]})).await.unwrap();
    assert_eq!(vars["variables"].as_array().unwrap().iter().map(|v| v["name"].as_str().unwrap()).collect::<Vec<_>>(), ["x", "obj"]);
    assert_eq!(h.req(sid, "variables", json!({"variablesReference": 101})).await.unwrap()["variables"][0]["name"], "a");
    assert_eq!(h.req(sid, "evaluate", json!({"expression": "filters", "context": "repl"})).await.unwrap()["result"], "[\"uncaught\"]");
    assert_eq!(h.req(sid, "evaluate", json!({"expression": "boom", "context": "watch"})).await.unwrap_err(), "NameError (evaluate)");
    assert_eq!(h.req(sid, "setVariable", json!({"variablesReference": 100, "name": "x", "value": "41"})).await.unwrap()["value"], "41");
    h.clear();
    h.req(sid, "next", json!({"threadId": 1})).await.unwrap();
    h.until(|m| is_event(m, "stopped", None)).await;
    assert_eq!(h.log().iter().filter(|m| m["kind"] == "session").map(|m| m["info"]["state"].clone()).collect::<Vec<_>>(), [json!("running"), json!("stopped")]);
    assert_eq!(h.req(sid, "stackTrace", json!({"threadId": 1})).await.unwrap()["stackFrames"][0]["line"], 4);
    assert_eq!(h.req(sid, "evaluate", json!({"expression": "x", "context": "hover"})).await.unwrap()["result"], "42");
    h.req(sid, "pause", json!({"threadId": 1})).await.unwrap();
    h.req(sid, "stepIn", json!({"threadId": 1})).await.unwrap();
    h.req(sid, "continue", json!({"threadId": 1})).await.unwrap();
    h.until(|m| is_event(m, "continued", None)).await;
    h.until(|m| is_event(m, "exited", None)).await;
    h.until(|m| ended(m, Some(sid))).await;
    assert!(h.output().contains("program finished"));
    assert!(h.svc.list().as_array().unwrap().is_empty());
    assert!(!h.log().iter().any(|m| is_event(m, "progressStart", None)), "unknown events are not forwarded");
}

#[tokio::test]
async fn errors_disallowed_requests_timeouts_missing_programs_failed_launch_missing_initialized() {
    let pids = tmp();
    let tag = pids_flag(&pids);
    let h = harness(300, 600);
    let info = h.svc.start(opts(fake(json!({"stopOnEntry": true}), &[&tag]))).await.unwrap();
    let sid = id(&info);
    assert!(h.req(sid, "launch", json!({})).await.unwrap_err().contains("not allowed"));
    assert!(h.req(sid, "disconnect", json!({})).await.unwrap_err().contains("not allowed"));
    assert!(h.req(99, "threads", json!({})).await.unwrap_err().contains("No debug session 99"));
    assert!(h.svc.restart(99).await.unwrap_err().contains("No debug session 99"));
    assert!(h.req(sid, "source", json!({"sourceReference": 1})).await.unwrap_err().contains("timed out after 300 ms"));
    assert_eq!(h.req(sid, "modules", json!({})).await.unwrap_err(), "Unknown request (modules)");
    assert!(h.svc.stop(sid).await);
    assert!(!h.svc.stop(sid).await);
    assert!(h.svc.start(opts(json!({"name": "x"}))).await.unwrap_err().contains("needs a \"type\""));
    let e = h.svc.start(opts(fake(json!({"adapter": {"command": "textmason-no-such-adapter", "args": []}}), &[]))).await.unwrap_err();
    assert!(e.contains("Cannot start debug adapter \"textmason-no-such-adapter\": program not found"), "{e}");
    assert_eq!(h.svc.start(opts(fake(json!({"failLaunch": true}), &[&tag]))).await.unwrap_err(), "Launch failed (launch)");
    assert!(h.svc.start(opts(fake(json!({"noInitialized": true}), &[&tag]))).await.unwrap_err().contains("initialize timed out after 600 ms"));
    assert!(h.svc.start(opts(json!({"name": "c", "type": "cobol", "request": "launch"}))).await.unwrap_err().contains("Unknown debug type"));
    assert!(h.svc.list().as_array().unwrap().is_empty());
    // every failed start was cleaned up: no adapter left running
    assert!(std::fs::read_dir(&pids).unwrap().count() >= 2);
    for pid in adapter_pids(&pids) {
        until_gone(pid).await;
    }
}

#[tokio::test]
async fn run_in_terminal_runs_the_debuggee_with_its_environment_and_setters_reach_live_sessions() {
    for kind in ["integrated", "external"] {
        let h = harness(3000, 5000);
        let info = h.svc.start(opts(fake(json!({"runInTerminal": kind, "stopOnEntry": true}), &[]))).await.unwrap();
        h.until(|m| is_event(m, "stopped", None)).await;
        // FAKE_DAP was added and HOME removed through the request's env
        h.until_output("hello from debuggee 1 home-unset").await;
        assert!(h.output().contains("runInTerminal: {\"processId\":"), "{}", h.output());
        h.svc.stop(id(&info)).await;
    }

    let h = harness(3000, 5000);
    let info = h.svc.start(opts(fake(json!({"stopOnEntry": true}), &[]))).await.unwrap();
    let sid = id(&info);
    h.until(|m| is_event(m, "stopped", None)).await;
    assert!(h.svc.set_breakpoints("/p/a.py", vec![json!({"line": 2})]).await.is_empty());
    let bp = h.until(|m| m["kind"] == "breakpoints" && m["path"] == "/p/a.py").await;
    assert_eq!(bp["breakpoints"][0]["source"]["path"], "/p/a.py");
    h.svc.set_breakpoints("/p/a.py", vec![]).await;
    assert!(h.svc.set_function_breakpoints(vec![json!({"name": "f", "condition": "a"})]).await.is_empty());
    assert!(h.svc.set_exception_filters(vec!["raised".into(), "nope".into()]).await.is_empty());
    assert_eq!(h.req(sid, "evaluate", json!({"expression": "filters"})).await.unwrap()["result"], "[\"raised\"]");
    h.svc.stop(sid).await;
}

#[tokio::test]
async fn tcp_server_mode_child_session_restart_without_support_and_stop_kills_the_tree() {
    let pids = tmp();
    let h = harness(3000, 5000);
    let info = h.svc.start(opts(fake(json!({"startChild": true, "stopOnEntry": true, "adapter": {"command": FAKE, "args": ["--server", "${port}", pids_flag(&pids)], "port": 0}}), &[]))).await.unwrap();
    let sid = id(&info);
    // the child stops on entry; its "stopped" may come before its launch response, and then it never shows "running"
    let up = |m: &Value, parent: u64| m["kind"] == "session" && m["info"]["parent"] == parent && (m["info"]["state"] == "running" || m["info"]["state"] == "stopped");
    let child = h.until(|m| up(m, sid)).await;
    let child_id = child["session"].as_u64().unwrap();
    h.until_output("startDebugging: {}").await;
    h.until_output("listening").await;
    h.until(|m| is_event(m, "stopped", Some(sid))).await;
    assert_eq!(h.svc.list().as_array().unwrap().len(), 2);
    let adapter = adapter_pids(&pids);
    assert_eq!(adapter.len(), 1);
    // no restart support: the top-level session is stopped and started again
    let again = h.svc.restart(child_id).await.unwrap();
    assert_ne!(id(&again), sid);
    h.until(|m| ended(m, Some(sid))).await;
    h.until(|m| ended(m, Some(child_id))).await;
    until_gone(adapter[0]).await;
    h.until(|m| up(m, id(&again))).await;
    h.svc.dispose();
    assert!(h.svc.list().as_array().unwrap().is_empty());
}

#[tokio::test]
async fn restart_request_when_supported_connect_only_attach_and_connection_failures() {
    let h = harness(3000, 5000);
    let info = h.svc.start(opts(fake(json!({"stopOnEntry": true}), &["--restart"]))).await.unwrap();
    h.until(|m| is_event(m, "stopped", None)).await;
    h.clear();
    assert_eq!(id(&h.svc.restart(id(&info)).await.unwrap()), id(&info));
    h.until(|m| is_event(m, "exited", None)).await;

    let port = tm_dap::proc::free_port().unwrap();
    let mut server = tokio::process::Command::new(FAKE).args(["--server", &port.to_string()]).stdout(std::process::Stdio::piped()).kill_on_drop(true).spawn().unwrap();
    let mut line = String::new();
    tokio::io::AsyncBufReadExt::read_line(&mut tokio::io::BufReader::new(server.stdout.take().unwrap()), &mut line).await.unwrap();
    let s2 = h.svc.start(opts(json!({"name": "tcp", "type": "x", "request": "attach", "debugServer": port, "stopOnEntry": true}))).await.unwrap();
    assert_eq!(s2["request"], "attach");
    assert!(h.svc.stop(id(&s2)).await);
    server.kill().await.unwrap();
    let e = h.svc.start(opts(json!({"name": "dead", "type": "x", "request": "attach", "debugServer": port}))).await.unwrap_err();
    assert!(e.contains("Cannot connect"), "{e}");
    // an adapter server that exits at once is not waited for until the timeout (Windows needs 2 s to refuse a connection)
    let h = harness(20_000, 20_000);
    let t0 = Instant::now();
    let e = h.svc.start(opts(fake(json!({"adapter": {"command": FAKE, "args": ["--exit=3"], "port": 0}}), &[]))).await.unwrap_err();
    assert!(e.contains("Cannot connect") && t0.elapsed() < Duration::from_secs(10), "{e}");
}

#[tokio::test]
async fn adapter_crash_rejects_waiting_requests_and_ends_the_session() {
    let h = harness(3000, 5000);
    let info = h.svc.start(opts(fake(json!({"stopOnEntry": true}), &[]))).await.unwrap();
    let sid = id(&info);
    h.until(|m| is_event(m, "stopped", None)).await;
    let e = h.req(sid, "evaluate", json!({"expression": "crash"})).await.unwrap_err();
    assert!(e.contains("closed the connection"), "{e}");
    h.until(|m| ended(m, Some(sid))).await;
    assert!(h.req(sid, "threads", json!({})).await.unwrap_err().contains("No debug session"));

    let e = h.svc.start(opts(fake(json!({"crashAtConfigurationDone": true}), &[]))).await.unwrap_err();
    assert!(e.contains("closed the connection"), "{e}");
    assert!(h.svc.list().as_array().unwrap().is_empty());
}

#[tokio::test]
async fn framing_survives_split_writes_reports_junk_and_batches_big_output() {
    let h = harness(3000, 5000);
    let info = h.svc.start(opts(fake(json!({"stopOnEntry": true, "bigOutput": true}), &["--slow", "--junk"]))).await.unwrap();
    let sid = id(&info);
    h.until(|m| is_event(m, "stopped", None)).await;
    let err: String = h.log().iter().filter(|m| is_event(m, "output", None) && m["body"]["category"] == "stderr").filter_map(|m| m["body"]["output"].as_str().map(String::from)).collect();
    assert!(err.contains("DAP header without Content-Length: X-Junk: 1"), "{err}");
    assert!(err.contains("Invalid DAP message"), "{err}");
    assert!(err.contains("DAP message is not an object"), "{err}");
    let big: Vec<usize> = h.log().iter().filter(|m| is_event(m, "output", None) && m["body"]["category"] == "stdout").map(|m| m["body"]["output"].as_str().unwrap().len()).collect();
    assert_eq!(big.iter().sum::<usize>(), 300_000);
    assert_eq!(big.len(), 1, "one adapter event is one console message");
    assert_eq!(h.req(sid, "threads", json!({})).await.unwrap()["threads"][0]["name"], "MainThread");
    // output is flushed before the event that follows it, so the console order is kept
    let log = h.log();
    let out_at = log.iter().position(|m| is_event(m, "output", None) && m["body"]["category"] == "stdout").unwrap();
    let stop_at = log.iter().position(|m| is_event(m, "stopped", None)).unwrap();
    assert!(out_at < stop_at);
    h.svc.stop(sid).await;
}

#[tokio::test]
async fn chatty_adapter_output_is_batched_by_time_and_size() {
    let h = harness(3000, 5000);
    let info = h.svc.start(opts(fake(json!({"stopOnEntry": true}), &["--chatty"]))).await.unwrap();
    h.until(|m| is_event(m, "stopped", None)).await;
    let sizes: Vec<usize> = h.log().iter().filter(|m| is_event(m, "output", None) && m["body"]["category"] == "stderr").map(|m| m["body"]["output"].as_str().unwrap().len()).collect();
    assert_eq!(sizes.iter().sum::<usize>(), 3000 * 51);
    assert!(sizes.len() >= 3 && sizes.len() < 100, "{sizes:?}");
    assert!(sizes.iter().all(|s| *s < 64 * 1024 + 16 * 1024), "{sizes:?}");
    h.svc.stop(id(&info)).await;
}

#[tokio::test]
async fn dispose_kills_every_adapter_at_once() {
    let dir = tmp();
    let h = harness(3000, 5000);
    let a = h.svc.start(opts(fake(json!({"stopOnEntry": true}), &[&pids_flag(&dir)]))).await.unwrap();
    let b = h.svc.start(opts(fake(json!({"stopOnEntry": true}), &[&pids_flag(&dir)]))).await.unwrap();
    assert_ne!(id(&a), id(&b));
    let pids = adapter_pids(&dir);
    assert_eq!(pids.len(), 2);
    h.svc.dispose();
    assert!(h.svc.list().as_array().unwrap().is_empty());
    for pid in pids {
        until_gone(pid).await;
    }
    assert!(h.log().iter().filter(|m| ended(m, None)).count() >= 2);
}

#[tokio::test]
async fn launch_json_session_through_the_channels_after_trust() {
    let h = harness(3000, 5000);
    let ws = tmp();
    std::fs::create_dir_all(ws.join(".textmason")).unwrap();
    let launch = json!({"configurations": [fake(json!({"name": "Fake", "stopOnEntry": true}), &[])]});
    std::fs::write(ws.join(".textmason/launch.json"), format!("// test\n{launch}")).unwrap();
    let folder = ws.display().to_string();
    *h.env.trust.lock().unwrap() = false;
    assert!(h.svc.call("debug:start", &[json!({"name": "Fake", "folder": folder})]).await.unwrap().unwrap_err().contains("not trusted"));
    assert!(h.svc.list().as_array().unwrap().is_empty());
    *h.env.trust.lock().unwrap() = true;
    let info = h.svc.call("debug:start", &[json!({"name": "Fake", "folder": folder, "breakpoints": {"/a.py": [{"line": 1}]}})]).await.unwrap().unwrap();
    let sid = info["id"].clone();
    h.until(|m| is_event(m, "stopped", None)).await;
    assert_eq!(h.svc.call("debug:sessions", &[]).await.unwrap().unwrap()[0]["id"], sid);
    assert_eq!(h.svc.call("debug:request", &[sid.clone(), json!("threads"), json!(null)]).await.unwrap().unwrap()["threads"][0]["id"], 1);
    assert_eq!(h.svc.call("debug:setBreakpoints", &[json!("/a.py"), json!([{"line": 2}])]).await.unwrap().unwrap(), json!([]));
    assert_eq!(h.svc.call("debug:setFunctionBreakpoints", &[json!("bad")]).await.unwrap().unwrap(), json!([]));
    assert_eq!(h.svc.call("debug:setExceptionFilters", &[json!(null)]).await.unwrap().unwrap(), json!([]));
    let r = h.svc.call("debug:restart", std::slice::from_ref(&sid)).await.unwrap().unwrap();
    assert_ne!(r["id"], sid);
    assert_eq!(h.svc.call("debug:stop", &[r["id"].clone()]).await.unwrap().unwrap(), json!(true));
}

/// Starts the fake adapter with a program of its own and returns it with that program's process id.
async fn tree(flags: &[&str]) -> (tm_dap::proc::Proc, u32) {
    let file = tmp().join("child.pid");
    let mut args = vec![format!("--tree={}", file.display())];
    args.extend(flags.iter().map(|f| f.to_string()));
    let s = tm_dap::proc::spawn_process(FAKE, &args, &Default::default()).unwrap();
    let t0 = Instant::now();
    while !file.exists() {
        assert!(t0.elapsed() < Duration::from_secs(10), "the child was not started");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    (s.proc, std::fs::read_to_string(file).unwrap().parse().unwrap())
}

#[tokio::test]
async fn stopping_ends_what_the_program_started() {
    // --own-group: as debugpy starts the debuggee on macOS and Linux
    for flags in [&[][..], &["--own-group"]] {
        let (proc, child) = tree(flags).await;
        assert!(proc.is_alive() && process_alive(child));
        tm_dap::proc::kill_tree(&proc);
        until_gone(proc.pid).await;
        until_gone(child).await;
    }
}

#[tokio::test]
async fn stopping_ends_what_is_left_of_a_program_that_has_ended_itself() {
    let (proc, child) = tree(&["--leave"]).await;
    until_gone(proc.pid).await;
    assert!(process_alive(child));
    tm_dap::proc::kill_tree(&proc);
    until_gone(child).await;
}
