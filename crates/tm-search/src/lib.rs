//! Search and indexing service: Find in Files, the built-in Java symbol index, the Large File Viewer and folder /
//! binary comparison. Replaces the Electron utility process (src/indexer/*) and the matching handlers in
//! src/main/main.mjs; channel names, arguments, return values and `search:event` / `java:event` / `large:event`
//! payloads are unchanged.
//!
//! Streaming operations answer immediately with an id and keep emitting events from a background task, so the host
//! must be `Clone` (the Tauri host is a cheap handle).
mod compare;
mod enc;
mod glob;
mod io;
mod java;
mod java_index;
mod large;
mod matcher;
mod search;
mod walk;

use serde_json::{json, Map, Value};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tm_core::{ok, Args, Host, Res};

/// Ids shared by every operation, like the JS request counter; the UI correlates events by id.
fn next_id() -> u64 {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    SEQ.fetch_add(1, Ordering::SeqCst) + 1
}

/// The UI subscribes to events only after the call that started them returns, so background work waits a moment
/// before its first event (Electron's IPC ordering made this implicit).
async fn settle() {
    tokio::time::sleep(Duration::from_millis(25)).await;
}

fn settings<H: Host>(host: &H) -> Value {
    std::fs::read(host.user_data().join("User").join("settings.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or(Value::Null)
}

fn non_empty<'a>(a: &Args<'a>, i: usize) -> Result<&'a str, String> {
    match a.opt_str(i) {
        Some(s) if !s.is_empty() => Ok(s),
        _ => Err("argument must be a non-empty string".into()),
    }
}

fn join_err(e: tokio::task::JoinError) -> String {
    format!("Internal error: {e}")
}

pub async fn handle<H: Host + Clone>(host: &H, channel: &str, args: &[Value]) -> Option<Res> {
    let a = Args(args);
    Some(match channel {
        "search:start" => search_start(host, &a),
        "search:files" => list_files(host, &a).await,
        "search:cancel" => {
            if let (Some(id), Ok(mut c)) = (a.val(0).as_u64(), search::cancelled().lock()) {
                c.insert(id);
            }
            ok(true)
        }
        "java.index" => java_index_start(host, &a),
        "java.update" => java_update(host, &a),
        "java.resolve" => java_resolve(host, &a),
        "large:open" => large_open(host, &a).await,
        "large:lines" => large_lines(&a).await,
        "large:search" => large_search(host, &a),
        "large:close" => {
            let id = next_id();
            large::close(a.val(0).as_u64().unwrap_or(0));
            ok(json!({ "id": id, "type": "done" }))
        }
        "fs:compareFolders" => compare_two(&a, compare::compare_folders).await,
        "fs:compareBinary" => compare_two(&a, compare::compare_binary).await,
        _ => return None,
    })
}

/// Folder names skipped when `files.exclude` is not set.
const DEFAULT_EXCLUDE: [&str; 7] = [".git", "node_modules", ".svn", ".hg", "__pycache__", ".idea", ".vs"];

/// Every file under a folder for Go to File: the Find in Files walker with the same excludes, .gitignore and hidden-file
/// settings, without opening any file. Answers `{ files, truncated }`; `max` (argument 2) defaults to 50 000.
async fn list_files<H: Host>(host: &H, a: &Args<'_>) -> Res {
    let root = non_empty(a, 0)?.to_string();
    let max = a.val(1).as_u64().filter(|n| *n > 0).unwrap_or(50_000) as usize;
    let s = settings(host);
    let opts = walk::WalkOptions {
        exclude: s.get("files.exclude").and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or_else(|| DEFAULT_EXCLUDE.map(String::from).to_vec()),
        use_gitignore: s.get("search.useGitignore") != Some(&json!(false)),
        include_hidden: s.get("search.includeHidden") != Some(&json!(false)),
        case_insensitive: host.platform() == "win32",
        ..Default::default()
    };
    let mut files = tokio::task::spawn_blocking(move || walk::Walker::new(std::path::Path::new(&root), opts).map(|w| w.take(max + 1).map(|p| p.to_string_lossy().into_owned()).collect::<Vec<_>>()))
        .await
        .map_err(join_err)??;
    let truncated = files.len() > max;
    files.truncate(max);
    ok(json!({ "files": files, "truncated": truncated }))
}

fn search_start<H: Host + Clone>(host: &H, a: &Args) -> Res {
    let s = settings(host);
    // the same merge main.mjs did: settings first, the UI's query on top, hidden-files setting last
    let mut q = Map::new();
    for (key, setting) in [("exclude", "files.exclude"), ("useGitignore", "search.useGitignore"), ("maxResults", "search.maxResults"), ("fallbackEncoding", "files.fallbackEncoding")] {
        if let Some(v) = s.get(setting).filter(|v| !v.is_null()) {
            q.insert(key.into(), v.clone());
        }
    }
    q.entry("exclude").or_insert_with(|| json!(DEFAULT_EXCLUDE));
    if let Some(o) = a.val(0).as_object() {
        q.extend(o.iter().filter(|(_, v)| !v.is_null()).map(|(k, v)| (k.clone(), v.clone())));
    }
    q.insert("includeHidden".into(), json!(s.get("search.includeHidden") != Some(&json!(false))));
    let query: search::SearchQuery = serde_json::from_value(Value::Object(q)).map_err(|e| format!("Bad argument 1: {e}"))?;
    let id = next_id();
    let host = host.clone();
    tokio::spawn(async move {
        settle().await;
        let h = host.clone();
        if let Err(e) = tokio::task::spawn_blocking(move || search::run(&h, id, query)).await {
            host.emit("search:event", json!({ "id": id, "type": "error", "message": join_err(e) }));
        }
    });
    ok(id)
}

fn java_index_start<H: Host + Clone>(host: &H, a: &Args) -> Res {
    let root = non_empty(a, 0)?.to_string();
    let exclude: Vec<String> = settings(host)
        .get("java.index.exclude")
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_else(|| ["target", "build", "out", "bin", ".gradle"].map(String::from).to_vec());
    let cache = host.user_data().join("java-index-cache.json");
    let id = next_id();
    let host = host.clone();
    tokio::spawn(async move {
        settle().await;
        let h = host.clone();
        let index = java_index::of(&host.user_data());
        let building = index.clone();
        match tokio::task::spawn_blocking(move || building.build(&h, id, &root, &exclude, &cache)).await {
            Ok(true) => index.schedule_cache_save(),
            Ok(false) => {}
            Err(e) => host.emit("java:event", json!({ "id": id, "type": "error", "message": join_err(e) })),
        }
    });
    ok(id)
}

fn java_update<H: Host>(host: &H, a: &Args) -> Res {
    let file = non_empty(a, 0)?;
    let text = match a.val(1) {
        Value::Null => None,
        Value::String(s) => Some(s.as_str()),
        _ => return Err("Argument 2 must be a string or null".into()),
    };
    let index = java_index::of(&host.user_data());
    index.update(file, text);
    if text.is_some() {
        index.schedule_cache_save();
    }
    ok(json!({ "id": next_id(), "type": "done" }))
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct JavaQuery {
    file: String,
    src: String,
    word: String,
    qualifier: Option<String>,
    offset: Option<usize>,
}

fn java_resolve<H: Host>(host: &H, a: &Args) -> Res {
    let q: JavaQuery = a.de(0)?;
    let index = java_index::of(&host.user_data());
    let results = index.resolve(&java::Query { file: &q.file, src: &q.src, word: &q.word, qualifier: q.qualifier.as_deref(), offset: q.offset });
    ok(json!({ "id": next_id(), "type": "done", "results": results, "indexed": index.indexed_files() }))
}

async fn large_open<H: Host + Clone>(host: &H, a: &Args<'_>) -> Res {
    let file = non_empty(a, 0)?.to_string();
    let id = next_id();
    let f = file.clone();
    let opened = tokio::task::spawn_blocking(move || large::open(id, &f)).await.map_err(join_err)?;
    match opened {
        Err(message) => {
            let m = json!({ "id": id, "type": "error", "message": message });
            host.emit("large:event", m.clone());
            ok(m)
        }
        Ok((mut msg, doc)) => {
            host.emit("large:event", msg.clone());
            let h = host.clone();
            tokio::spawn(async move {
                settle().await;
                let _ = tokio::task::spawn_blocking(move || large::index_in_background(&h, id, &doc)).await;
            });
            msg["doc"] = json!(id);
            ok(msg)
        }
    }
}

async fn large_lines(a: &Args<'_>) -> Res {
    let (doc, start, count) = (a.u64(0)?, a.u64(1)?, a.u64(2)?);
    let id = next_id();
    ok(tokio::task::spawn_blocking(move || large::lines(id, doc, start, count)).await.map_err(join_err)?)
}

fn large_search<H: Host + Clone>(host: &H, a: &Args) -> Res {
    let doc = a.u64(0)?;
    let q = a.val(1);
    let query = q.get("query").and_then(Value::as_str).ok_or("query must be a string")?.to_string();
    let flag = |k: &str| q.get(k).and_then(Value::as_bool).unwrap_or(false);
    let (is_regex, match_case) = (flag("isRegex"), flag("matchCase"));
    let max = q.get("max").and_then(Value::as_u64).unwrap_or(1000) as usize;
    let id = next_id();
    let host = host.clone();
    tokio::spawn(async move {
        settle().await;
        let h = host.clone();
        if let Err(e) = tokio::task::spawn_blocking(move || large::search(&h, id, doc, &query, is_regex, match_case, max)).await {
            host.emit("large:event", json!({ "id": id, "type": "error", "message": join_err(e) }));
        }
    });
    ok(id)
}

async fn compare_two(a: &Args<'_>, f: fn(&str, &str) -> Res) -> Res {
    let (x, y) = (non_empty(a, 0)?.to_string(), non_empty(a, 1)?.to_string());
    tokio::task::spawn_blocking(move || f(&x, &y)).await.map_err(join_err)?
}
