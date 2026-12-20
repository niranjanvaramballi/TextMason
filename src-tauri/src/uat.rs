//! Test-only UI acceptance driver. This module exists only in builds made with `--features uat`; release builds do not
//! compile it, so no environment variable can switch it on in a shipped binary.
//!
//! With TEXTMASON_UAT=<steps.mjs> and TEXTMASON_UAT_OUT=<results.json> the app starts Node on test/uat/run-tauri.mjs, which
//! imports the steps and drives this window. The driver asks for page scripts on its stdout (one JSON string per line after
//! `PREFIX`); the page answers through the `tm_uat_reply` command, written back to the driver's stdin as one JSON line.
//! When the driver exits the app exits with the driver's exit code (0 = every step passed).
use serde_json::Value;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{ChildStdin, Command, Stdio};
use std::sync::{Mutex, OnceLock};
use tauri::{AppHandle, Manager};

pub const PREFIX: &str = "\u{1}uat ";

#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    pub steps: PathBuf,
    pub out: PathBuf,
    pub driver: PathBuf,
    pub node: String,
    pub user_data: Option<PathBuf>,
    pub trust_answer: Option<String>,
}

/// The acceptance run the environment asks for: both TEXTMASON_UAT and TEXTMASON_UAT_OUT must be set. Relative paths are
/// taken from `cwd` (CI starts the app from the repository root).
pub fn request(env: &HashMap<String, String>, cwd: &Path) -> Option<Request> {
    let get = |k: &str| env.get(k).map(String::as_str).filter(|v| !v.trim().is_empty());
    let abs = |p: &str| cwd.join(p);
    Some(Request {
        steps: abs(get("TEXTMASON_UAT")?),
        out: abs(get("TEXTMASON_UAT_OUT")?),
        driver: abs(get("TEXTMASON_UAT_DRIVER").unwrap_or("test/uat/run-tauri.mjs")),
        node: get("TEXTMASON_UAT_NODE").unwrap_or("node").to_string(),
        user_data: get("TEXTMASON_USER_DATA").map(abs),
        trust_answer: get("TEXTMASON_TRUST_ANSWER").map(String::from),
    })
}

static ACTIVE: OnceLock<Option<Request>> = OnceLock::new();
static DRIVER_STDIN: Mutex<Option<ChildStdin>> = Mutex::new(None);

/// Takes the run settings from the environment once at start-up.
pub fn init(env: &HashMap<String, String>) {
    ACTIVE.get_or_init(|| request(env, &std::env::current_dir().unwrap_or_default()));
}

fn active() -> Option<&'static Request> {
    ACTIVE.get().and_then(Option::as_ref)
}

/// A throw-away settings folder for the run, so a test never touches the user's own settings.
pub fn user_data() -> Option<PathBuf> {
    active().and_then(|r| r.user_data.clone())
}

/// Native question boxes cannot be clicked by the driver: answer them as TEXTMASON_TRUST_ANSWER says (like the Electron hook).
pub fn answer(buttons: usize) -> Option<usize> {
    let r = active()?;
    Some(if r.trust_answer.as_deref() == Some("trust") { 0 } else { buttons.saturating_sub(1) })
}

/// Native boxes and file pickers opened from the UI would block the run (the command sweep opens many): during a run each
/// one is answered as if the user cancelled it.
pub fn dialog_answer(channel: &str, args: &[Value]) -> Option<Value> {
    active()?;
    cancelled(channel, args)
}

fn cancelled(channel: &str, args: &[Value]) -> Option<Value> {
    match channel {
        "dialog:message" => {
            let opts = args.first().unwrap_or(&Value::Null);
            let n = opts["buttons"].as_array().map_or(1, Vec::len).max(1);
            Some(opts["cancelId"].as_u64().map_or(Value::from(n - 1), Value::from))
        }
        "dialog:open" => Some(Value::Array(Vec::new())),
        "dialog:save" => Some(Value::Null),
        "store:export" | "store:import" if args.is_empty() => Some(Value::Bool(false)),
        "git:locate" if args.is_empty() => Some(Value::Null),
        _ => None,
    }
}

#[tauri::command]
pub fn tm_uat_reply(reply: Value) {
    let mut guard = DRIVER_STDIN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(stdin) = guard.as_mut() {
        let _ = writeln!(stdin, "{reply}").and_then(|_| stdin.flush());
    }
}

/// Starts the driver once the window exists; its exit ends the app.
pub fn start(app: AppHandle) {
    let Some(req) = active() else { return };
    std::thread::spawn(move || {
        let code = drive(&app, req).unwrap_or_else(|e| {
            eprintln!("UAT driver: {e}");
            2
        });
        tm_term::kill_all();
        tm_remote::kill_all();
        tm_lsp::kill_all();
        tm_dap::dispose();
        tauri::async_runtime::block_on(async { tm_ext::shutdown().await; tm_git::dispose().await; });
        app.exit(code);
    });
}

fn drive(app: &AppHandle, req: &Request) -> Result<i32, String> {
    let mut child = Command::new(&req.node)
        .arg(&req.driver)
        .env("TEXTMASON_UAT", &req.steps)
        .env("TEXTMASON_UAT_OUT", &req.out)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|e| format!("cannot start {} {}: {e}", req.node, req.driver.display()))?;
    *DRIVER_STDIN.lock().unwrap_or_else(|e| e.into_inner()) = child.stdin.take();
    let out = child.stdout.take().ok_or("driver has no stdout")?;
    for line in BufReader::new(out).lines() {
        let line = line.map_err(|e| e.to_string())?;
        match line.strip_prefix(PREFIX) {
            Some(encoded) => {
                let script: String = serde_json::from_str(encoded).map_err(|e| format!("bad driver message: {e}"))?;
                if let Some(w) = app.get_webview_window("main") {
                    let _ = w.eval(&script);
                }
            }
            None => println!("{line}"),
        }
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    DRIVER_STDIN.lock().unwrap_or_else(|e| e.into_inner()).take();
    Ok(status.code().unwrap_or(1))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn env(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn both_variables_are_needed() {
        let cwd = Path::new("/repo");
        assert_eq!(request(&env(&[]), cwd), None);
        assert_eq!(request(&env(&[("TEXTMASON_UAT", "test/uat/uat.mjs")]), cwd), None);
        assert_eq!(request(&env(&[("TEXTMASON_UAT", " "), ("TEXTMASON_UAT_OUT", "r.json")]), cwd), None);
        let r = request(&env(&[("TEXTMASON_UAT", "test/uat/uat.mjs"), ("TEXTMASON_UAT_OUT", "/tmp/r.json")]), cwd).unwrap();
        assert_eq!(r.steps, Path::new("/repo/test/uat/uat.mjs"));
        assert_eq!(r.out, Path::new("/tmp/r.json"));
        assert_eq!(r.driver, Path::new("/repo/test/uat/run-tauri.mjs"));
        assert_eq!((r.node.as_str(), r.user_data, r.trust_answer), ("node", None, None));
    }

    #[test]
    fn optional_settings_are_read() {
        let r = request(&env(&[("TEXTMASON_UAT", "s.mjs"), ("TEXTMASON_UAT_OUT", "o.json"), ("TEXTMASON_UAT_DRIVER", "d.mjs"), ("TEXTMASON_UAT_NODE", "/opt/node"),
            ("TEXTMASON_USER_DATA", "ud"), ("TEXTMASON_TRUST_ANSWER", "trust")]), Path::new("/w")).unwrap();
        assert_eq!(r.driver, Path::new("/w/d.mjs"));
        assert_eq!(r.node, "/opt/node");
        assert_eq!(r.user_data.as_deref(), Some(Path::new("/w/ud")));
        assert_eq!(r.trust_answer.as_deref(), Some("trust"));
    }

    #[test]
    fn every_native_dialog_is_cancelled() {
        assert_eq!(cancelled("dialog:message", &[json!({ "buttons": ["Save", "Don't Save", "Cancel"] })]), Some(json!(2)));
        assert_eq!(cancelled("dialog:message", &[json!({ "buttons": ["Yes", "No"], "cancelId": 0 })]), Some(json!(0)));
        assert_eq!(cancelled("dialog:message", &[]), Some(json!(0)));
        assert_eq!(cancelled("dialog:open", &[json!({ "folder": true })]), Some(json!([])));
        assert_eq!(cancelled("dialog:save", &[]), Some(Value::Null));
        assert_eq!(cancelled("store:export", &[]), Some(json!(false)));
        assert_eq!(cancelled("store:export", &[json!("/tmp/x.json")]), None);
        assert_eq!(cancelled("git:locate", &[]), Some(Value::Null));
        assert_eq!(cancelled("fs:read", &[json!("/x")]), None);
    }

    #[test]
    fn nothing_is_answered_without_an_active_run() {
        // init() is never called in unit tests, so the hooks stay off.
        assert_eq!(answer(2), None);
        assert_eq!(dialog_answer("dialog:open", &[]), None);
        assert_eq!(user_data(), None);
        tm_uat_reply(json!({ "id": 1 })); // no driver: dropped
    }
}
