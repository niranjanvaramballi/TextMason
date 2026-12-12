//! The workspace Java index: background build with an on-disk cache, buffer updates and lookups
//! (the java.* half of src/indexer/engine.mjs).
use crate::io::mtime_ms;
use crate::java::{resolve_java_symbol, Hit, Info, JavaIndex, Query};
use crate::walk::{WalkOptions, Walker};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};
use tm_core::Host;

#[derive(Default)]
struct State {
    index: JavaIndex,
    /// file -> (mtime ms, size) at the time it was indexed; what the cache validates against.
    meta: HashMap<String, (f64, u64)>,
    root: Option<String>,
    cache_path: Option<PathBuf>,
}

fn state() -> MutexGuard<'static, State> {
    static S: OnceLock<Mutex<State>> = OnceLock::new();
    S.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Serialize, Deserialize)]
struct CacheEntry {
    mtime: f64,
    size: u64,
    info: Info,
}

#[derive(Serialize, Deserialize)]
struct CacheFile {
    root: String,
    files: HashMap<String, CacheEntry>,
}

fn load_cache(path: &Path, root: &str) -> HashMap<String, CacheEntry> {
    std::fs::read(path)
        .ok()
        .and_then(|b| serde_json::from_slice::<CacheFile>(&b).ok())
        .filter(|c| c.root == root)
        .map(|c| c.files)
        .unwrap_or_default()
}

/// Blocking: (re)build the index for `root`, reporting progress through `java:event`.
pub fn build<H: Host>(host: &H, id: u64, root: &str, exclude: &[String], cache_file: &Path) {
    {
        let mut s = state();
        s.root = Some(root.to_string());
        s.cache_path = Some(cache_file.to_path_buf());
        s.index.clear();
        s.meta.clear();
    }
    let cached = load_cache(cache_file, root);
    let t0 = Instant::now();
    let mut names: Vec<String> = vec![".git".into(), "node_modules".into()];
    names.extend(exclude.iter().cloned());
    let walker = Walker::new(
        Path::new(root),
        WalkOptions { exclude: names, include: vec!["**/*.java".into(), "*.java".into()], include_hidden: true, case_insensitive: host.platform() == "win32", ..Default::default() },
    );
    let mut n = 0u64;
    if let Ok(walker) = walker {
        for file in walker {
            n += 1;
            index_file(&file, cached.get(file.to_string_lossy().as_ref()));
            if n % 300 == 0 {
                host.emit("java:event", json!({ "id": id, "type": "progress", "files": n }));
            }
        }
    }
    host.emit("java:event", json!({ "id": id, "type": "done", "files": n, "ms": t0.elapsed().as_millis() as u64 }));
}

fn index_file(file: &Path, cached: Option<&CacheEntry>) {
    let key = file.to_string_lossy().into_owned();
    let Ok(md) = std::fs::metadata(file) else { return };
    let (mtime, size) = (mtime_ms(&md), md.len());
    match cached {
        Some(c) if c.mtime == mtime && c.size == size => state().index.update_parsed(&key, c.info.clone()),
        _ => {
            let Ok(bytes) = std::fs::read(file) else { return };
            let src = String::from_utf8_lossy(&bytes);
            // parsing happens outside the lock so lookups stay responsive during a large build
            let info = crate::java::parse_java(&src);
            state().index.update_parsed(&key, info);
        }
    }
    state().meta.insert(key, (mtime, size));
}

static SAVE_GEN: AtomicU64 = AtomicU64::new(0);

/// Write the cache 2 s after the last change (debounced), off the async threads.
pub fn schedule_cache_save() {
    let gen = SAVE_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(2)).await;
        if SAVE_GEN.load(Ordering::SeqCst) == gen {
            let _ = tokio::task::spawn_blocking(save_cache_now).await;
        }
    });
}

pub fn save_cache_now() {
    let (path, body) = {
        let s = state();
        let Some(path) = s.cache_path.clone() else { return };
        let files: HashMap<String, CacheEntry> = s
            .index
            .files
            .iter()
            .filter_map(|(f, info)| s.meta.get(f).map(|&(mtime, size)| (f.clone(), CacheEntry { mtime, size, info: info.clone() })))
            .collect();
        let Ok(body) = serde_json::to_vec(&CacheFile { root: s.root.clone().unwrap_or_default(), files }) else { return };
        (path, body)
    };
    // a cache that cannot be written only costs a re-parse next time
    let _ = std::fs::write(path, body);
}

/// `java.update`: a saved or unsaved buffer replaces the file's entry; `None` removes it.
pub fn update(file: &str, text: Option<&str>) {
    let mut s = state();
    match text {
        None => s.index.remove(file),
        Some(t) => {
            s.index.update(file, t);
            if let Ok(md) = std::fs::metadata(file) {
                s.meta.insert(file.to_string(), (mtime_ms(&md), md.len()));
            }
        }
    }
}

pub fn indexed_files() -> usize {
    state().index.size()
}

/// `java.resolve`: at most 50 results in the shape the UI expects.
pub fn resolve(q: &Query) -> Vec<Value> {
    // the lock is held while reading owner files that are not indexed yet; those are rare and small
    let hits: Vec<Hit> = resolve_java_symbol(q, &state().index, &|f| std::fs::read(f).ok().map(|b| String::from_utf8_lossy(&b).into_owned()));
    hits.into_iter()
        .take(50)
        .map(|h| {
            let name = h.name.clone().or_else(|| h.simple.clone());
            let mut o = serde_json::Map::new();
            o.insert("file".into(), json!(h.file));
            o.insert("line".into(), json!(h.line));
            o.insert("column".into(), json!(h.column));
            o.insert("kind".into(), json!(h.kind));
            for (k, v) in [("name", name), ("qualified", h.qualified), ("owner", h.owner), ("package", h.package)] {
                if let Some(v) = v {
                    o.insert(k.into(), json!(v));
                }
            }
            Value::Object(o)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tm_core::testing::temp_dir;

    #[test]
    fn cache_is_ignored_for_another_root_or_garbage() {
        let d = temp_dir("jcache");
        let f = d.join("c.json");
        let info = crate::java::parse_java("class A {}");
        let body = serde_json::to_vec(&CacheFile { root: "/r".into(), files: HashMap::from([("/r/A.java".to_string(), CacheEntry { mtime: 1.5, size: 3, info })]) }).unwrap();
        std::fs::write(&f, body).unwrap();
        assert_eq!(load_cache(&f, "/r").len(), 1);
        assert!(load_cache(&f, "/other").is_empty());
        std::fs::write(&f, "not json").unwrap();
        assert!(load_cache(&f, "/r").is_empty());
        assert!(load_cache(&d.join("missing.json"), "/r").is_empty());
    }

    #[test]
    fn saving_without_a_cache_path_does_nothing() {
        *state() = State::default();
        save_cache_now();
        assert_eq!(indexed_files(), 0);
        update("/x/A.java", Some("class A {}"));
        assert_eq!(indexed_files(), 1);
        update("/x/A.java", None);
        assert_eq!(indexed_files(), 0);
    }
}
