//! Extension manager: manifests, install / uninstall / enable state, packaging, declarative contributions and the
//! supervised extension host. Extension code is JavaScript, so the host runs in the user's Node.js as a child
//! process; everything else is native. Events go to the UI as `ext:event`.
mod fsx;
mod hostproc;
mod jsonc;
mod manifest;
mod market;
mod node;
mod semver;
mod service;
mod zip;

pub use service::{Ctx, Service};

use manifest::is_activation_event;
use serde_json::{Map, Value};
use service::Hooks;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Mutex};
use tm_core::{ok, Args, Host, Res};

/// One service per extensions folder (one per app; tests use several).
static SERVICES: LazyLock<Mutex<HashMap<PathBuf, Arc<Service>>>> = LazyLock::new(Default::default);

fn service<H: Host + Clone + 'static>(host: &H, ctx: &Ctx) -> Arc<Service> {
    let root = host.user_data().join("extensions");
    let mut all = SERVICES.lock().unwrap_or_else(|e| e.into_inner());
    all.entry(root.clone())
        .or_insert_with(|| {
            let (h1, h2, h3) = (host.clone(), host.clone(), host.clone());
            let hooks = Hooks {
                emit: Box::new(move |p| h1.emit("ext:event", p)),
                ask: Box::new(move |t, d, b| h2.ask(t, d, b)),
                settings: Box::new(move || tm_files::settings(&h3)),
                platform: host.platform(),
            };
            Arc::new(Service::new(root, ctx.clone(), hooks))
        })
        .clone()
}

/// Stops every extension host gracefully (each extension's deactivate() runs). Call before the app exits.
pub async fn shutdown() {
    let all: Vec<Arc<Service>> = SERVICES.lock().unwrap_or_else(|e| e.into_inner()).values().cloned().collect();
    for s in all {
        s.stop_host().await;
    }
}

pub async fn handle<H: Host + Clone + 'static>(host: &H, channel: &str, args: &[Value]) -> Option<Res> {
    handle_with(host, &Ctx::system(), channel, args).await
}

/// `str()` of extensions.mjs: a non-empty string or a readable error.
fn nstr<'a>(a: &Args<'a>, i: usize, name: &str) -> Result<&'a str, String> {
    a.val(i).as_str().filter(|s| !s.is_empty()).ok_or_else(|| format!("{name} must be a non-empty string"))
}
fn obj(v: &Value, name: &str) -> Result<Map<String, Value>, String> {
    v.as_object().cloned().ok_or_else(|| format!("{name} must be an object"))
}
fn integer(v: &Value, name: &str) -> Result<i64, String> {
    v.as_i64().or_else(|| v.as_f64().filter(|f| f.fract() == 0.0 && f.abs() < 9e15).map(|f| f as i64)).ok_or_else(|| format!("{name} must be an integer"))
}

pub(crate) async fn handle_with<H: Host + Clone + 'static>(host: &H, ctx: &Ctx, channel: &str, args: &[Value]) -> Option<Res> {
    if !channel.starts_with("ext:") {
        return None;
    }
    let a = Args(args);
    let svc = service(host, ctx);
    Some(match channel {
        "ext:list" => match svc.loaded().await {
            Ok(()) => Ok(svc.list()),
            Err(e) => Err(e),
        },
        "ext:inspect" => match nstr(&a, 0, "path") {
            Ok(p) => svc.inspect(p).await,
            Err(e) => Err(e),
        },
        "ext:install" => match nstr(&a, 0, "token") {
            Ok(t) => svc.install(t).await,
            Err(e) => Err(e),
        },
        "ext:discard" => match nstr(&a, 0, "token") {
            Ok(t) => Ok(svc.discard(t).await),
            Err(e) => Err(e),
        },
        "ext:uninstall" => match nstr(&a, 0, "id") {
            Ok(id) => svc.uninstall(id).await,
            Err(e) => Err(e),
        },
        "ext:setEnabled" => match nstr(&a, 0, "id") {
            Ok(id) => svc.set_enabled(id, a.val(1) == &Value::Bool(true)).await,
            Err(e) => Err(e),
        },
        "ext:reload" => svc.reload().await,
        "ext:contributions" => match svc.loaded().await {
            Ok(()) => svc.contributions().await,
            Err(e) => Err(e),
        },
        "ext:activate" => {
            let event = a.val(0).as_str().filter(|e| is_activation_event(e) && !e.starts_with("workspaceContains:"));
            match event {
                None => Err("invalid activation event".into()),
                Some(e) => match svc.loaded().await {
                    Ok(()) => svc.activate(e).await,
                    Err(err) => Err(err),
                },
            }
        }
        "ext:setWorkspace" => {
            let root = if a.val(0).is_null() { Ok(None) } else { nstr(&a, 0, "root").map(Some) };
            match root {
                Err(e) => Err(e),
                Ok(r) => match svc.loaded().await {
                    Ok(()) => svc.set_workspace(r).await,
                    Err(e) => Err(e),
                },
            }
        }
        "ext:executeCommand" => match nstr(&a, 0, "command") {
            Ok(c) => svc.execute_command(c, a.val(1).as_array().cloned().unwrap_or_default()).await,
            Err(e) => Err(e),
        },
        "ext:provide" => match integer(a.val(0), "handle").and_then(|h| obj(a.val(1), "params").map(|p| (h, p))) {
            Ok((h, p)) => Ok(svc.provide(h, p).await),
            Err(e) => Err(e),
        },
        "ext:docEvent" => nstr(&a, 0, "event").and_then(|n| obj(a.val(1), "data").and_then(|d| svc.doc_event(n, Value::Object(d)))),
        "ext:respond" => integer(a.val(0), "rid").map(|rid| {
            let payload = if a.val(1).is_object() { a.val(1).clone() } else { Value::Object(Map::new()) };
            Value::Bool(u64::try_from(rid).is_ok_and(|rid| svc.respond(rid, &payload)))
        }),
        "ext:configChanged" => ok(svc.config_changed()),
        // optional {refresh: true} skips the one-hour cache
        "ext:marketplace" => svc.marketplace(a.val(0).get("refresh") == Some(&Value::Bool(true))).await,
        "ext:marketplaceInstall" => match nstr(&a, 0, "id") {
            Ok(id) => svc.marketplace_install(id).await,
            Err(e) => Err(e),
        },
        _ => return None,
    })
}

#[cfg(test)]
mod tests;
