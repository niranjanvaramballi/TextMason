//! File, settings-store and hot-exit services: `store:*`, `fs:*` and `hotexit:*` channels.
//!
//! The shell must call [`start_watcher`] once at start-up (events need an owned host handle) and must answer
//! `store:export` / `store:import` itself: it shows the file dialog and then calls [`handle`] with the chosen path
//! as the only argument (`Host` has no file dialogs).
#![recursion_limit = "512"]
mod encoding;
mod fileservice;
mod stores;
mod watcher;

use fileservice as fsv;
use serde_json::{json, Map, Value};
use std::path::PathBuf;
use tm_core::{bytes, ok, Args, Host, Res};

pub use stores::{default_settings, strip_json_comments, STORE_NAMES};
pub use watcher::start as start_watcher;
#[doc(hidden)]
pub use watcher::run as run_watcher;

const CHANNELS: &[&str] = &[
    "store:get", "store:set", "store:defaults", "store:export", "store:import", "fs:read", "fs:readChunk", "fs:write", "fs:writeBegin", "fs:writeChunk", "fs:writeEnd",
    "fs:stat", "fs:list", "fs:readBytes", "fs:patchBytes", "fs:readText", "fs:mkdir", "fs:createFile", "fs:rename", "fs:trash", "fs:watch", "fs:templates", "fs:normalize",
    "hotexit:write", "hotexit:remove", "hotexit:list", "hotexit:clearExcept",
];

const READ_EXPIRY: std::time::Duration = std::time::Duration::from_secs(120);
const MAX_READ_BYTES: u64 = 16 * 1024 * 1024;

/// The current settings object (other services read git/terminal/lsp options from it).
pub fn settings<H: Host>(host: &H) -> Value {
    stores::get(&stores_dir(host), "settings").unwrap_or_else(|_| default_settings())
}

fn stores_dir<H: Host>(host: &H) -> PathBuf {
    host.user_data().join("User")
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T, String> {
    tokio::task::spawn_blocking(f).await.map_err(|e| e.to_string())
}

/// `str()` of main.mjs: a non-empty string or a readable error.
fn nstr<'a>(a: &Args<'a>, i: usize, name: &str) -> Result<&'a str, String> {
    match a.val(i).as_str() {
        Some(s) if !s.is_empty() => Ok(s),
        _ => Err(format!("{name} must be a non-empty string")),
    }
}

fn js_string(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "null".into(),
        other => other.to_string(),
    }
}

fn write_opts(v: &Value) -> fsv::WriteOpts {
    let s = |k: &str| v.get(k).and_then(Value::as_str).filter(|s| !s.is_empty()).map(String::from);
    fsv::WriteOpts {
        encoding: s("encoding"),
        eol: s("eol"),
        on_unrepresentable: s("onUnrepresentable"),
        clear_readonly: v.get("clearReadonly").is_some_and(|b| b.as_bool().unwrap_or(!b.is_null())),
        no_bom: v.get("bom") == Some(&json!(false)),
    }
}

fn read_cfg<H: Host>(host: &H) -> fsv::ReadCfg {
    let s = settings(host);
    let text = |k: &str| s.get(k).and_then(Value::as_str).map(String::from);
    fsv::ReadCfg {
        threshold_mb: s.get("files.largeFileThresholdMB").and_then(Value::as_f64).unwrap_or(32.0),
        fallback: text("files.fallbackEncoding").filter(|f| !f.is_empty()).unwrap_or_else(|| "windows1252".into()),
        eol_pref: text("files.eol").unwrap_or_default(),
        platform: host.platform(),
    }
}

async fn do_read<H: Host>(host: &H, p: &str, opts: &Value) -> Result<(Map<String, Value>, Option<String>), String> {
    let ro = fsv::ReadOpts { encoding: opts.get("encoding").and_then(Value::as_str).map(String::from), force: opts.get("force").is_some_and(|f| f.as_bool().unwrap_or(!f.is_null())) };
    let cfg = read_cfg(host);
    let p = p.to_string();
    blocking(move || fsv::read(&p, &ro, &cfg)).await?
}

/// Long text is cut into bridge-sized pieces the UI fetches with `fs:readChunk`.
fn finish_read(mut base: Map<String, Value>, text: Option<String>) -> Value {
    if let Some(t) = text {
        if t.len() <= fsv::CHUNK || t.encode_utf16().count() <= fsv::CHUNK {
            base.insert("text".into(), json!(t));
        } else {
            let (id, count) = fsv::store_chunks(fsv::split_chunks(&t, fsv::CHUNK));
            let expiring = id.clone();
            tokio::spawn(async move {
                tokio::time::sleep(READ_EXPIRY).await;
                fsv::expire_read(&expiring);
            });
            base.insert("chunked".into(), json!({ "id": id, "count": count }));
        }
    }
    Value::Object(base)
}

async fn template_files(user_data: PathBuf) -> Res {
    blocking(move || {
        let dir = user_data.join("User").join("templates");
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let names = |d: &PathBuf| -> Result<Vec<String>, String> {
            let mut v: Vec<String> = std::fs::read_dir(d).map_err(|e| e.to_string())?.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
            v.sort();
            Ok(v)
        };
        if names(&dir)?.is_empty() {
            for (n, body) in TEMPLATES {
                std::fs::write(dir.join(n), body).map_err(|e| e.to_string())?;
            }
        }
        let files: Vec<String> = names(&dir)?.iter().map(|n| dir.join(n).to_string_lossy().into_owned()).collect();
        Ok(json!({ "dir": dir.to_string_lossy(), "files": files }))
    })
    .await?
}

const TEMPLATES: [(&str, &str); 3] = [
    ("HTML page.html", "<!doctype html>\n<html lang=\"en\">\n<head>\n  <meta charset=\"utf-8\">\n  <title>Untitled</title>\n</head>\n<body>\n\n</body>\n</html>\n"),
    ("Java class.java", "public class Untitled {\n\n    public static void main(String[] args) {\n    }\n}\n"),
    ("Python script.py", "#!/usr/bin/env python3\n\"\"\"Description.\"\"\"\n\n\ndef main():\n    pass\n\n\nif __name__ == \"__main__\":\n    main()\n"),
];

async fn trash(p: String) -> Res {
    blocking(move || trash::delete(&p).map(|_| json!(true)).map_err(|e| e.to_string())).await?
}

pub async fn handle<H: Host>(host: &H, channel: &str, args: &[Value]) -> Option<Res> {
    if !CHANNELS.contains(&channel) {
        return None;
    }
    Some(route(host, channel, Args(args)).await)
}

async fn route<H: Host>(host: &H, channel: &str, a: Args<'_>) -> Res {
    match channel {
        "store:get" => stores::get(&stores_dir(host), nstr(&a, 0, "argument")?),
        "store:set" => stores::set(&stores_dir(host), nstr(&a, 0, "argument")?, a.val(1).clone()),
        "store:defaults" => stores::defaults(nstr(&a, 0, "argument")?),
        "store:export" => {
            let (dir, to) = (stores_dir(host), a.str(0).map_err(|_| "A target file is required".to_string())?.to_string());
            blocking(move || {
                let text = serde_json::to_string_pretty(&stores::export_all(&dir)?).map_err(|e| e.to_string())?;
                std::fs::write(&to, text).map_err(|e| e.to_string())?;
                Ok(json!(to))
            })
            .await?
        }
        "store:import" => {
            let (dir, from) = (stores_dir(host), a.str(0).map_err(|_| "A source file is required".to_string())?.to_string());
            blocking(move || {
                let text = std::fs::read_to_string(&from).map_err(|e| e.to_string())?;
                stores::import_all(&dir, &serde_json::from_str(&text).map_err(|e| e.to_string())?)?;
                Ok(json!(true))
            })
            .await?
        }
        "fs:read" => {
            let (base, text) = do_read(host, nstr(&a, 0, "path")?, a.val(1)).await?;
            Ok(finish_read(base, text))
        }
        "fs:readChunk" => fsv::read_chunk(a.str(0)?, a.u64(1)? as usize).map(Value::String),
        "fs:write" => {
            let (dir, p, text, opts) = (host.user_data().join("Backups"), nstr(&a, 0, "path")?.to_string(), js_string(a.val(1)), write_opts(a.val(2)));
            blocking(move || fsv::write(&dir, &p, &text, &opts)).await?
        }
        "fs:writeBegin" => ok(fsv::write_begin()),
        "fs:writeChunk" => fsv::write_chunk(a.str(0)?, js_string(a.val(1))).map(|_| Value::Null),
        "fs:writeEnd" => {
            let id = a.str(0)?;
            let text = fsv::write_take(id)?;
            let (dir, p, opts) = (host.user_data().join("Backups"), nstr(&a, 1, "argument")?.to_string(), write_opts(a.val(2)));
            blocking(move || fsv::write(&dir, &p, &text, &opts)).await?
        }
        "fs:stat" => {
            let p = nstr(&a, 0, "argument")?.to_string();
            blocking(move || fsv::stat(std::path::Path::new(&p))).await
        }
        "fs:list" => {
            let p = nstr(&a, 0, "argument")?.to_string();
            blocking(move || fsv::list(&p)).await?
        }
        "fs:readBytes" => {
            let p = nstr(&a, 0, "argument")?.to_string();
            let offset = a.val(1).as_f64().filter(|n| *n > 0.0).unwrap_or(0.0) as u64;
            let len = a.val(2).as_f64().filter(|n| *n > 0.0).unwrap_or(65536.0).min(MAX_READ_BYTES as f64) as usize;
            blocking(move || fsv::read_bytes(&p, offset, len)).await?.map(|b| bytes::encode(&b))
        }
        "fs:patchBytes" => {
            let (dir, p) = (host.user_data().join("Backups"), nstr(&a, 0, "path")?.to_string());
            let edits: Option<Vec<(u64, u8)>> = a.val(1).as_array().and_then(|l| l.iter().map(|e| Some((e[0].as_u64()?, u8::try_from(e[1].as_u64()?).ok()?))).collect());
            let edits = edits.ok_or("Changes must be [offset, byte] pairs")?;
            let opts = a.val(2);
            let (seen, clear) = ((opts["mtime"].as_f64(), opts["size"].as_u64()), opts["clearReadonly"] == true);
            blocking(move || fsv::patch_bytes(&dir, &p, &edits, seen, clear)).await?
        }
        "fs:readText" => {
            let (_, text) = do_read(host, nstr(&a, 0, "argument")?, &Value::Null).await?;
            Ok(text.map_or(Value::Null, Value::String))
        }
        "fs:mkdir" => {
            let p = nstr(&a, 0, "argument")?.to_string();
            blocking(move || fsv::mkdir(&p)).await?.map(|_| json!(true))
        }
        "fs:createFile" => {
            let p = nstr(&a, 0, "argument")?.to_string();
            blocking(move || fsv::create_file(&p)).await?.map(|_| json!(true))
        }
        "fs:rename" => {
            let (from, to) = (nstr(&a, 0, "argument")?.to_string(), nstr(&a, 1, "argument")?.to_string());
            blocking(move || fsv::rename(&from, &to)).await?.map(|_| json!(true))
        }
        "fs:trash" => trash(nstr(&a, 0, "argument")?.to_string()).await,
        "fs:watch" => {
            let paths: Vec<String> = a.val(0).as_array().map(|v| v.iter().filter_map(|p| p.as_str().map(String::from)).collect()).unwrap_or_default();
            blocking(move || watcher::set_files(&paths)).await?;
            Ok(json!(true))
        }
        "fs:templates" => template_files(host.user_data()).await,
        "fs:normalize" => Ok(json!(fsv::norm_for(host.platform(), nstr(&a, 0, "argument")?))),
        "hotexit:write" => {
            let (dir, id, data) = (host.user_data().join("HotExit"), nstr(&a, 0, "argument")?.to_string(), a.val(1).clone());
            blocking(move || stores::hot_write(&dir, &id, &data)).await??;
            Ok(json!(true))
        }
        "hotexit:remove" => {
            let (dir, id) = (host.user_data().join("HotExit"), nstr(&a, 0, "argument")?.to_string());
            blocking(move || stores::hot_remove(&dir, &id)).await?;
            Ok(json!(true))
        }
        "hotexit:list" => {
            let dir = host.user_data().join("HotExit");
            Ok(Value::Array(blocking(move || stores::hot_list(&dir)).await?))
        }
        "hotexit:clearExcept" => {
            let dir = host.user_data().join("HotExit");
            let ids: Vec<String> = a.val(0).as_array().map(|v| v.iter().map(js_string).collect()).unwrap_or_default();
            blocking(move || stores::hot_clear_except(&dir, &ids)).await?;
            Ok(Value::Null)
        }
        _ => Err(format!("Channel not available: {channel}")),
    }
}

