//! Language Server Protocol client: one server process per (server config, workspace root), JSON-RPC 2.0 over stdio,
//! document sync, restart on crash, workspace trust for servers that live in the workspace, and the `lsp:*` channels
//! of the UI bridge (src/renderer/features/lsp.mjs). Events go to the UI as `lsp:event`.
mod config;
mod exec;
mod framing;
mod manager;
mod pathx;
mod proc;
mod server;
mod shared;
mod text;
mod uri;

pub use config::{client_capabilities, server_configs, ServerConfig};
pub use framing::{encode_message, Frame, MessageReader, MAX_MESSAGE_BYTES};
pub use manager::{Manager, OpenArgs, REQUEST_METHODS};
pub use server::{RpcErr, CANCELLED};
pub use shared::{Options, TrustGate};
pub use text::{apply_text_edits, Change};
pub use uri::{path_to_uri, uri_to_path};

use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use tm_core::{Args, Host, Res};

/// Kill every language server process at once. Call when the app quits.
pub fn kill_all() {
    proc::kill_all();
}

struct HostTrust<H>(H);

impl<H: Host> TrustGate for HostTrust<H> {
    fn is_trusted(&self, dir: &Path) -> bool {
        tm_trust::is_trusted(&self.0, dir)
    }
    fn request(&self, dir: &Path, reason: &str) -> bool {
        tm_trust::request(&self.0, dir, reason)
    }
}

/// The manager of a host (one per settings folder, created on first use).
fn manager_for<H: Host + Clone + 'static>(host: &H) -> Arc<Manager> {
    static REGISTRY: OnceLock<Mutex<HashMap<PathBuf, Arc<Manager>>>> = OnceLock::new();
    let mut reg = REGISTRY.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
    reg.entry(host.user_data())
        .or_insert_with(|| {
            let (h1, h2, h3) = (host.clone(), host.clone(), host.clone());
            let mut opts = Options::new(Arc::new(move |v| h1.emit("lsp:event", v)), Arc::new(move || tm_files::settings(&h2)), Arc::new(HostTrust(h3)));
            opts.platform = host.platform().to_string();
            Manager::new(opts)
        })
        .clone()
}

// ---- argument validation: every UI-supplied value is checked here
fn str_of<'a>(v: &'a Value, name: &str) -> Result<&'a str, String> {
    v.as_str().filter(|s| !s.is_empty()).ok_or_else(|| format!("{name} must be a non-empty string"))
}

fn int_of(v: &Value, name: &str) -> Result<i64, String> {
    v.as_i64().or_else(|| v.as_f64().filter(|f| f.fract() == 0.0 && f.abs() < 9.007e15).map(|f| f as i64)).ok_or_else(|| format!("{name} must be an integer"))
}

fn obj_of<'a>(v: &'a Value, name: &str) -> Result<&'a serde_json::Map<String, Value>, String> {
    v.as_object().ok_or_else(|| format!("{name} must be an object"))
}

/// JavaScript `String(v)` for the values the UI sends as text.
fn text_of(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "null".into(),
        v => v.to_string(),
    }
}

fn changes_of(v: &Value) -> Result<Vec<Change>, String> {
    let list = v.as_array().ok_or("changes must be an array")?;
    list.iter()
        .map(|c| {
            let c = obj_of(c, "change")?;
            let range = match c.get("range") {
                Some(r) if server::truthy(Some(r)) => Some(Value::Object(obj_of(r, "range")?.clone())),
                _ => None,
            };
            Ok(Change { range, text: c.get("text").map_or_else(|| "undefined".into(), text_of) })
        })
        .collect()
}

pub async fn handle<H: Host + Clone + 'static>(host: &H, channel: &str, args: &[Value]) -> Option<Res> {
    if !channel.starts_with("lsp:") {
        return None;
    }
    let mgr = manager_for(host);
    dispatch(&mgr, channel, args).await
}

/// The `lsp:*` channels for a given manager (the tests drive it with their own manager).
pub async fn dispatch(mgr: &Manager, channel: &str, args: &[Value]) -> Option<Res> {
    let a = Args(args);
    Some(match channel {
        "lsp:open" => open(mgr, a.val(0)).await,
        "lsp:change" => (|| {
            let o = obj_of(a.val(0), "change")?;
            let path = str_of(o.get("path").unwrap_or(&Value::Null), "path")?;
            let version = int_of(o.get("version").unwrap_or(&Value::Null), "version")?;
            let changes = changes_of(o.get("changes").unwrap_or(&Value::Null))?;
            mgr.change(path, version, &changes).map(Value::Bool)
        })(),
        "lsp:save" => str_of(a.val(0), "path").map(|p| json!(mgr.save(p))),
        "lsp:close" => str_of(a.val(0), "path").map(|p| json!(mgr.close(p))),
        "lsp:request" => request(mgr, a).await,
        "lsp:cancel" => int_of(a.val(0), "token").map(|t| json!(mgr.cancel(t))),
        "lsp:workspaceSymbol" => {
            let q = match a.val(0) {
                Value::Null => String::new(),
                v => text_of(v),
            };
            Ok(mgr.workspace_symbol(&q).await)
        }
        "lsp:servers" => Ok(json!({ "running": mgr.list(), "available": mgr.available() })),
        "lsp:restart" => match str_of(a.val(0), "key") {
            Ok(k) => Ok(json!(mgr.restart(k).await)),
            Err(e) => Err(e),
        },
        "lsp:stop" => match str_of(a.val(0), "key") {
            Ok(k) => Ok(json!(mgr.stop_server(k).await)),
            Err(e) => Err(e),
        },
        "lsp:respond" => int_of(a.val(0), "id").map(|id| json!(u64::try_from(id).is_ok_and(|id| mgr.respond(id, a.val(1).clone())))),
        "lsp:configure" => Ok(json!(mgr.configure().await)),
        "lsp:outside" => (|| {
            let list = a.val(0).as_array().ok_or("paths must be an array")?;
            let paths = list.iter().map(|p| str_of(p, "path").map(str::to_string)).collect::<Result<Vec<_>, _>>()?;
            Ok(json!(mgr.outside(&paths)))
        })(),
        _ => return None,
    })
}

async fn open(mgr: &Manager, v: &Value) -> Res {
    let o = obj_of(v, "document")?;
    let field = |k: &str| o.get(k).unwrap_or(&Value::Null);
    let args = OpenArgs {
        path: str_of(field("path"), "path")?.to_string(),
        language_id: str_of(field("languageId"), "languageId")?.to_string(),
        text: match field("text") {
            Value::Null => String::new(),
            t => text_of(t),
        },
        version: int_of(field("version"), "version")?,
        folder: field("folder").as_str().map(str::to_string),
    };
    Ok(mgr.open(args).await)
}

async fn request(mgr: &Manager, a: Args<'_>) -> Res {
    let method = a.val(1).as_str().unwrap_or("");
    if !REQUEST_METHODS.contains(&method) {
        return Err(format!("LSP method not allowed: {}", text_of(a.val(1))));
    }
    let path = str_of(a.val(0), "path")?;
    let params = match a.val(2) {
        Value::Null => json!({}),
        p => p.clone(),
    };
    let token = a.val(3).as_i64();
    match mgr.request(path, method, params, token).await {
        Ok(v) => Ok(v),
        // the editor cancels requests constantly while typing: a cancelled request answers null instead of an error
        Err(e) if e.code == Some(CANCELLED) => Ok(Value::Null),
        Err(e) => Err(e.message),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validation_messages() {
        assert_eq!(str_of(&json!(""), "path").unwrap_err(), "path must be a non-empty string");
        assert_eq!(str_of(&json!("a"), "path").unwrap(), "a");
        assert_eq!(int_of(&json!(1.5), "version").unwrap_err(), "version must be an integer");
        assert_eq!(int_of(&json!(2.0), "version").unwrap(), 2);
        assert_eq!(int_of(&json!(-3), "version").unwrap(), -3);
        assert!(int_of(&json!("1"), "v").is_err());
        assert_eq!(obj_of(&json!([]), "document").unwrap_err(), "document must be an object");
        assert_eq!((text_of(&json!(1)), text_of(&json!(null)), text_of(&json!("x"))), ("1".into(), "null".into(), "x".into()));
    }

    #[test]
    fn changes_are_validated() {
        let ok = changes_of(&json!([{ "text": "a" }, { "range": { "start": {} }, "text": 1 }, { "range": null }])).unwrap();
        assert_eq!(ok[0], Change { range: None, text: "a".into() });
        assert_eq!(ok[1].text, "1");
        assert!(ok[1].range.is_some());
        assert_eq!(ok[2], Change { range: None, text: "undefined".into() });
        assert_eq!(changes_of(&json!("x")).unwrap_err(), "changes must be an array");
        assert_eq!(changes_of(&json!([{ "range": "x", "text": "" }])).unwrap_err(), "range must be an object");
        assert_eq!(changes_of(&json!([null])).unwrap_err(), "change must be an object");
    }
}
