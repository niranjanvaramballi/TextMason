use super::*;
use std::sync::Mutex;
use tm_core::testing::{temp_dir, MockHost};

struct NoEnv {
    trust: bool,
    asked: Mutex<Vec<(String, String)>>,
}

impl Env for NoEnv {
    fn emit(&self, _channel: &str, _payload: Value) {}
    fn settings(&self) -> Value {
        json!({})
    }
    fn request_trust(&self, folder: &str, reason: &str) -> bool {
        self.asked.lock().unwrap().push((folder.into(), reason.into()));
        self.trust
    }
    fn platform(&self) -> &'static str {
        "linux"
    }
}

fn service(trust: bool) -> (Service, Arc<NoEnv>) {
    let env = Arc::new(NoEnv { trust, asked: Mutex::new(vec![]) });
    (Service::new(env.clone(), Options::default()), env)
}

#[test]
fn breakpoint_list_validates_ui_input() {
    let list = breakpoint_list(&json!([{"line": 3, "condition": "x > 1", "hitCondition": "", "logMessage": "v={x}", "column": 2, "junk": 1}, {"line": 4, "column": "a"}, {"line": 5.0}])).unwrap();
    assert_eq!(list, [json!({"line": 3, "column": 2, "condition": "x > 1", "logMessage": "v={x}"}), json!({"line": 4}), json!({"line": 5})]);
    assert!(breakpoint_list(&json!("x")).unwrap_err().contains("array"));
    assert!(breakpoint_list(&json!([{"line": 0}])).unwrap_err().contains("positive integer"));
    assert!(breakpoint_list(&json!([{"line": 1.5}])).unwrap_err().contains("positive integer"));
    assert!(breakpoint_list(&json!([null])).unwrap_err().contains("positive integer"));
}

#[test]
fn name_and_string_lists_drop_bad_entries() {
    assert_eq!(name_list(&json!([{"name": "f", "condition": "a", "hitCondition": ""}, {"nope": 1}, {"name": ""}, 3])), [json!({"name": "f", "condition": "a"})]);
    assert!(name_list(&json!("bad")).is_empty());
    assert_eq!(string_list(&json!(["raised", 3, null])), ["raised"]);
    assert!(string_list(&Value::Null).is_empty());
}

#[test]
fn session_ids_must_be_positive_integers() {
    assert_eq!(session_id(&json!(3)).unwrap(), 3);
    assert_eq!(session_id(&json!("4")).unwrap(), 4);
    for bad in [json!("x"), json!(0), json!(-1), json!(1.5), Value::Null, json!(1e300)] {
        assert!(session_id(&bad).unwrap_err().contains("positive integer"), "{bad}");
    }
}

#[test]
fn start_options_follow_the_js_truthiness_rules() {
    let o = start_options(&json!({"folder": "/w", "file": 7, "breakpoints": {"/a.py": [{"line": 1}]}, "functionBreakpoints": [{"name": "f"}, {"nope": 1}], "exceptionFilters": ["raised", 3]})).unwrap();
    assert_eq!((o.folder.as_str(), o.file.as_str()), ("/w", ""));
    assert_eq!(o.breakpoints.unwrap(), [("/a.py".to_string(), vec![json!({"line": 1})])]);
    assert_eq!(o.function_breakpoints.unwrap(), [json!({"name": "f"})]);
    assert_eq!(o.exception_filters.unwrap(), ["raised"]);
    let o = start_options(&json!({"functionBreakpoints": "bad", "exceptionFilters": []})).unwrap();
    assert_eq!(o.function_breakpoints.unwrap().len(), 0);
    assert_eq!(o.exception_filters.unwrap().len(), 0);
    let o = start_options(&json!({"functionBreakpoints": null})).unwrap();
    assert!(o.function_breakpoints.is_none() && o.exception_filters.is_none() && o.breakpoints.is_none());
    assert!(start_options(&json!({"breakpoints": {"/a": [{"line": -1}]}})).is_err());
}

#[tokio::test]
async fn channels_validate_their_arguments() {
    let (svc, _) = service(true);
    let call = |ch: &'static str, args: Vec<Value>| {
        let svc = svc.clone();
        async move { svc.call(ch, &args).await.unwrap() }
    };
    assert!(svc.call("debug:other", &[]).await.is_none());
    assert!(call("debug:start", vec![Value::Null]).await.unwrap_err().contains("needs { name } or { preset }"));
    // a raw configuration with a command line is never accepted from the UI
    assert!(call("debug:start", vec![json!({"config": {"type": "x", "adapter": {"command": "sh"}}})]).await.unwrap_err().contains("needs { name } or { preset }"));
    assert!(call("debug:start", vec![json!({"name": "Fake"})]).await.unwrap_err().contains("workspace folder"));
    assert!(call("debug:start", vec![json!({"preset": "Nope"})]).await.unwrap_err().contains("Unknown debug preset \"Nope\""));
    assert!(call("debug:start", vec![json!({"preset": "Custom adapter (command)"})]).await.unwrap_err().contains("Unknown debug preset"));
    assert!(call("debug:request", vec![json!("x"), json!("threads")]).await.unwrap_err().contains("positive integer"));
    assert!(call("debug:request", vec![json!(9), json!("threads")]).await.unwrap_err().contains("No debug session 9"));
    assert!(call("debug:stop", vec![json!(0)]).await.unwrap_err().contains("positive integer"));
    assert_eq!(call("debug:stop", vec![json!(9)]).await.unwrap(), json!(false));
    assert!(call("debug:restart", vec![json!(null)]).await.unwrap_err().contains("positive integer"));
    assert!(call("debug:restart", vec![json!(9)]).await.unwrap_err().contains("No debug session 9"));
    assert_eq!(call("debug:sessions", vec![]).await.unwrap(), json!([]));
    assert!(call("debug:setBreakpoints", vec![json!(""), json!([])]).await.unwrap_err().contains("non-empty"));
    assert!(call("debug:setBreakpoints", vec![json!("/a"), json!([{"line": -1}])]).await.unwrap_err().contains("positive integer"));
    assert_eq!(call("debug:setBreakpoints", vec![json!("/a"), json!([{"line": 2}])]).await.unwrap(), json!([]));
    assert_eq!(svc.stored_breakpoints(), [("/a".to_string(), vec![json!({"line": 2})])]);
    call("debug:setBreakpoints", vec![json!("/a"), json!([{"line": 3}])]).await.unwrap();
    call("debug:setBreakpoints", vec![json!("/b"), json!([{"line": 1}])]).await.unwrap();
    assert_eq!(svc.stored_breakpoints()[0], ("/a".to_string(), vec![json!({"line": 3})]));
    call("debug:setBreakpoints", vec![json!("/a"), json!([])]).await.unwrap();
    call("debug:setBreakpoints", vec![json!("/zzz"), json!([])]).await.unwrap();
    assert_eq!(svc.stored_breakpoints().len(), 1);
    assert_eq!(call("debug:setFunctionBreakpoints", vec![json!("bad")]).await.unwrap(), json!([]));
    assert!(svc.stored_functions().is_empty());
    assert_eq!(call("debug:setExceptionFilters", vec![json!(["raised"])]).await.unwrap(), json!([]));
    assert_eq!(svc.stored_filters(), ["raised"]);
}

#[tokio::test]
async fn launch_json_is_read_only_from_a_trusted_folder() {
    let ws = temp_dir("dap-ws");
    let (svc, env) = service(false);
    let start = |v: Value| {
        let svc = svc.clone();
        async move { svc.call("debug:start", &[v]).await.unwrap() }
    };
    let folder = ws.display().to_string();
    assert!(start(json!({"name": "Fake", "folder": folder})).await.unwrap_err().contains("no .textmason/launch.json"));
    std::fs::create_dir_all(ws.join(".textmason")).unwrap();
    std::fs::write(ws.join(".textmason/launch.json"), "// test\n{\"configurations\": [{\"name\": \"Fake\", \"type\": \"x\", \"request\": \"launch\", \"adapter\": {\"command\": \"my-adapter\", \"args\": [\"--x\", \"${workspaceFolder}\"]}}, {\"name\": \"Bad\", \"type\": \"cobol\", \"request\": \"launch\"}]}").unwrap();
    assert!(start(json!({"name": "Nope", "folder": folder})).await.unwrap_err().contains("no configuration named \"Nope\""));
    assert!(start(json!({"name": "Bad", "folder": folder})).await.unwrap_err().contains("Unknown debug type"));
    assert!(env.asked.lock().unwrap().is_empty());
    assert!(start(json!({"name": "Fake", "folder": folder})).await.unwrap_err().contains("not trusted"));
    let asked = env.asked.lock().unwrap().clone();
    assert_eq!(asked[0].0, folder);
    assert_eq!(asked[0].1, format!("Run the debug adapter \"my-adapter --x {folder}\" from .textmason/launch.json"));
    // presets that run programs from the folder need trust too
    assert!(start(json!({"preset": "C/C++/Rust (gdb 14+)", "folder": folder})).await.unwrap_err().contains("not trusted"));
    assert!(env.asked.lock().unwrap()[1].1.contains("\"C/C++/Rust (gdb 14+)\" preset"));
    // a preset for the open file asks nothing (it then fails on the missing setting, before any program starts)
    assert!(start(json!({"preset": "Java (jdtls + java-debug)", "folder": folder})).await.unwrap_err().contains("debug.javaDebugPort"));
    assert_eq!(env.asked.lock().unwrap().len(), 2);
    assert!(svc.list().as_array().unwrap().is_empty());
}

#[derive(Clone)]
struct SharedHost(Arc<MockHost>);

impl Host for SharedHost {
    fn emit(&self, channel: &str, payload: Value) {
        self.0.emit(channel, payload)
    }
    fn user_data(&self) -> std::path::PathBuf {
        self.0.user_data()
    }
    fn ask(&self, title: &str, detail: &str, buttons: &[&str]) -> usize {
        self.0.ask(title, detail, buttons)
    }
}

#[tokio::test]
async fn host_env_reads_settings_and_asks_the_shared_trust_list() {
    let host = SharedHost(Arc::new(MockHost::new(temp_dir("dap-host"))));
    let env = HostEnv(host.clone());
    assert_eq!(env.settings(), json!({}));
    std::fs::create_dir_all(host.0.dir.join("User")).unwrap();
    std::fs::write(host.0.dir.join("User/settings.json"), "{ // c\n \"debug.pythonPath\": \"/venv/py\", }").unwrap();
    assert_eq!(env.settings()["debug.pythonPath"], "/venv/py");
    assert_eq!(env.platform(), tm_core::platform());
    let ws = temp_dir("dap-trust");
    host.0.answer(&[1]);
    assert!(!env.request_trust(&ws.display().to_string(), "x"));
    host.0.answer(&[0]);
    assert!(env.request_trust(&ws.display().to_string(), "x"));
    env.emit("debug:event", json!({"k": 1}));
    assert_eq!(host.0.events_named("debug:event"), [json!({"k": 1})]);

    assert!(handle(&host, "pty:create", &[]).await.is_none());
    assert_eq!(handle(&host, "debug:sessions", &[]).await.unwrap().unwrap(), json!([]));
    dispose();
}
