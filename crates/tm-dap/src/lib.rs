//! Debugger: a Debug Adapter Protocol client. Starts adapters over stdio or TCP, runs the
//! initialize → launch/attach → breakpoints → configurationDone handshake, answers the adapter's own requests
//! (runInTerminal, startDebugging) and forwards events to the UI on `debug:event`.
//!
//! Security: the UI names a launch.json configuration or a built-in preset; it never sends a command line to run.
//! A launch.json can name any program, so its folder must be trusted first.
mod client;
pub mod config;
pub mod framing;
pub mod proc;
mod service;

use serde_json::{json, Map, Value};
use std::path::Path;
use std::sync::{Arc, OnceLock};
use tm_core::{ok, Args, Host, Res};

pub use service::{Env, Options, Service, StartOpts};

const CHANNELS: &[&str] = &["debug:start", "debug:request", "debug:stop", "debug:restart", "debug:sessions", "debug:setBreakpoints", "debug:setFunctionBreakpoints", "debug:setExceptionFilters"];

fn is_object(v: &Value) -> bool {
    v.is_object()
}

/// A non-empty string, else None.
fn opt_str(v: &Value) -> Option<&str> {
    v.as_str().filter(|s| !s.is_empty())
}

fn session_id(v: &Value) -> Result<u64, String> {
    let n = match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse::<f64>().ok(),
        _ => None,
    };
    n.filter(|f| f.fract() == 0.0 && *f >= 1.0 && *f <= 9_007_199_254_740_991.0).map(|f| f as u64).ok_or_else(|| "session id must be a positive integer".to_string())
}

fn integer(v: &Value) -> Option<i64> {
    v.as_i64().or_else(|| v.as_f64().filter(|f| f.fract() == 0.0 && f.abs() < 9e15).map(|f| f as i64))
}

/// Validates breakpoints sent by the UI and keeps only the fields the adapter understands.
pub fn breakpoint_list(list: &Value) -> Result<Vec<Value>, String> {
    let Some(items) = list.as_array() else { return Err("breakpoints must be an array".into()) };
    items
        .iter()
        .map(|b| {
            let line = b.as_object().and_then(|_| integer(&b["line"])).filter(|l| *l >= 1).ok_or("each breakpoint needs a positive integer \"line\"")?;
            let mut m = Map::new();
            m.insert("line".into(), json!(line));
            if let Some(c) = integer(&b["column"]) {
                m.insert("column".into(), json!(c));
            }
            for key in ["condition", "hitCondition", "logMessage"] {
                if let Some(t) = opt_str(&b[key]) {
                    m.insert(key.into(), json!(t));
                }
            }
            Ok(Value::Object(m))
        })
        .collect()
}

fn name_list(list: &Value) -> Vec<Value> {
    list.as_array()
        .map(|l| {
            l.iter()
                .filter(|x| is_object(x) && opt_str(&x["name"]).is_some())
                .map(|x| {
                    let mut m = Map::new();
                    for key in ["name", "condition", "hitCondition"] {
                        if let Some(t) = opt_str(&x[key]) {
                            m.insert(key.into(), json!(t));
                        }
                    }
                    Value::Object(m)
                })
                .collect()
        })
        .unwrap_or_default()
}

fn string_list(list: &Value) -> Vec<String> {
    list.as_array().map(|l| l.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default()
}

fn start_options(opts: &Value) -> Result<StartOpts, String> {
    let breakpoints = match opts["breakpoints"].as_object() {
        Some(m) => Some(m.iter().map(|(p, l)| breakpoint_list(l).map(|l| (p.clone(), l))).collect::<Result<Vec<_>, _>>()?),
        None => None,
    };
    Ok(StartOpts {
        config: Value::Null,
        folder: opt_str(&opts["folder"]).unwrap_or_default().to_string(),
        file: opt_str(&opts["file"]).unwrap_or_default().to_string(),
        breakpoints,
        function_breakpoints: config::truthy(&opts["functionBreakpoints"]).then(|| name_list(&opts["functionBreakpoints"])),
        exception_filters: config::truthy(&opts["exceptionFilters"]).then(|| string_list(&opts["exceptionFilters"])),
    })
}

impl Service {
    /// Answers one `debug:*` channel; None when the channel is not a debug channel.
    pub async fn call(&self, channel: &str, args: &[Value]) -> Option<Res> {
        let a = Args(args);
        Some(match channel {
            "debug:start" => self.start_channel(a.val(0)).await,
            "debug:request" => match session_id(a.val(0)) {
                Ok(id) => self.request(id, &config::as_text(a.val(1)), if is_object(a.val(2)) { a.val(2).clone() } else { json!({}) }).await,
                Err(e) => Err(e),
            },
            "debug:stop" => match session_id(a.val(0)) {
                Ok(id) => ok(self.stop(id).await),
                Err(e) => Err(e),
            },
            "debug:restart" => match session_id(a.val(0)) {
                Ok(id) => self.restart(id).await,
                Err(e) => Err(e),
            },
            "debug:sessions" => Ok(self.list()),
            "debug:setBreakpoints" => match (opt_str(a.val(0)), breakpoint_list(a.val(1))) {
                (None, _) => Err("path must be a non-empty string".into()),
                (Some(_), Err(e)) => Err(e),
                (Some(path), Ok(list)) => ok(self.set_breakpoints(path, list).await),
            },
            "debug:setFunctionBreakpoints" => ok(self.set_function_breakpoints(name_list(a.val(0))).await),
            "debug:setExceptionFilters" => ok(self.set_exception_filters(string_list(a.val(0))).await),
            _ => return None,
        })
    }

    async fn start_channel(&self, opts: &Value) -> Res {
        let (name, preset) = (opt_str(&opts["name"]), opt_str(&opts["preset"]));
        if !is_object(opts) || (name.is_none() && preset.is_none()) {
            return Err("debug:start needs { name } or { preset }".into());
        }
        let o = start_options(opts)?;
        match (name, preset) {
            (Some(_), _) if o.folder.is_empty() => Err("debug:start with a configuration name needs the workspace folder".into()),
            (Some(name), _) => self.start_from_launch_json(name, o).await,
            (None, Some(preset)) => self.start_preset(preset, o).await,
            (None, None) => Err("debug:start needs { name } or { preset }".into()),
        }
    }
}

/// The application's view for the service: events and settings from the host, trust through the shared trust list.
struct HostEnv<H: Host>(H);

impl<H: Host> Env for HostEnv<H> {
    fn emit(&self, channel: &str, payload: Value) {
        self.0.emit(channel, payload);
    }
    fn settings(&self) -> Value {
        let text = std::fs::read_to_string(self.0.user_data().join("User").join("settings.json")).unwrap_or_default();
        serde_json::from_str(&config::strip_json_comments(&text)).ok().filter(Value::is_object).unwrap_or_else(|| json!({}))
    }
    fn request_trust(&self, folder: &str, reason: &str) -> bool {
        tm_trust::request(&self.0, Path::new(folder), reason)
    }
    fn platform(&self) -> &'static str {
        self.0.platform()
    }
}

static SERVICE: OnceLock<Service> = OnceLock::new();

/// `H: Clone` for symmetry with the other services; the host is cloned into the process-wide service on first use.
pub async fn handle<H: Host + Clone>(host: &H, channel: &str, args: &[Value]) -> Option<Res> {
    if !CHANNELS.contains(&channel) {
        return None;
    }
    let service = SERVICE.get_or_init(|| Service::new(Arc::new(HostEnv(host.clone())), Options::default()));
    service.call(channel, args).await
}

/// Kills every adapter and debuggee tree. Call when the app quits or the page reloads (the UI no longer sees the sessions).
pub fn dispose() {
    if let Some(s) = SERVICE.get() {
        s.dispose();
    }
}

#[cfg(test)]
mod tests;
