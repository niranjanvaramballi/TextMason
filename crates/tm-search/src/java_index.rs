//! The workspace Java index: background build with an on-disk cache, buffer updates and lookups
//! (the java.* half of src/indexer/engine.mjs).
use crate::io::mtime_ms;
use crate::java::{resolve_java_symbol, Hit, Info, JavaIndex, Query};
use crate::walk::{WalkOptions, Walker};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};
use tm_core::Host;

#[derive(Default)]
struct State {
    /// The build that fills the index; an older one that is still running stops.
    build: u64,
    /// Goes up with every change that has to reach the cache.
    saves: u64,
    index: JavaIndex,
    /// file -> (mtime ms, size) at the time it was indexed; what the cache validates against.
    meta: HashMap<String, (f64, u64)>,
    root: Option<String>,
    cache_path: Option<PathBuf>,
}

/// The index of one settings folder, which is one running app.
#[derive(Clone, Default)]
pub struct Shared(Arc<Mutex<State>>);

pub fn of(user_data: &Path) -> Shared {
    static ALL: OnceLock<Mutex<HashMap<PathBuf, Shared>>> = OnceLock::new();
    ALL.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner()).entry(user_data.to_path_buf()).or_default().clone()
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

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Blocking: (re)build the index for `root`, reporting progress through `java:event`. False when a newer build took
    /// over, which then reports instead.
    pub fn build<H: Host>(&self, host: &H, id: u64, root: &str, exclude: &[String], cache_file: &Path) -> bool {
        {
            let mut s = self.state();
            if id < s.build {
                return false;
            }
            s.build = id;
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
                if !self.index_file(id, &file, cached.get(file.to_string_lossy().as_ref())) {
                    return false;
                }
                if n % 300 == 0 {
                    host.emit("java:event", json!({ "id": id, "type": "progress", "files": n }));
                }
            }
        }
        host.emit("java:event", json!({ "id": id, "type": "done", "files": n, "ms": t0.elapsed().as_millis() as u64 }));
        true
    }

    /// False when build `id` is not the current one any more.
    fn index_file(&self, id: u64, file: &Path, cached: Option<&CacheEntry>) -> bool {
        let key = file.to_string_lossy().into_owned();
        let Ok(md) = std::fs::metadata(file) else { return true };
        let (mtime, size) = (mtime_ms(&md), md.len());
        let info = match cached {
            Some(c) if c.mtime == mtime && c.size == size => c.info.clone(),
            _ => {
                let Ok(bytes) = std::fs::read(file) else { return true };
                // parsing happens outside the lock so lookups stay responsive during a large build
                crate::java::parse_java(&String::from_utf8_lossy(&bytes))
            }
        };
        let mut s = self.state();
        if s.build != id {
            return false;
        }
        s.index.update_parsed(&key, info);
        s.meta.insert(key, (mtime, size));
        true
    }

    /// Write the cache 2 s after the last change (debounced), off the async threads.
    pub fn schedule_cache_save(&self) {
        let turn = {
            let mut s = self.state();
            s.saves += 1;
            s.saves
        };
        let me = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(2)).await;
            if me.state().saves == turn {
                let _ = tokio::task::spawn_blocking(move || me.save_cache_now()).await;
            }
        });
    }

    pub fn save_cache_now(&self) {
        let (path, body) = {
            let s = self.state();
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
    pub fn update(&self, file: &str, text: Option<&str>) {
        let mut s = self.state();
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

    pub fn indexed_files(&self) -> usize {
        self.state().index.size()
    }

    /// `java.resolve`: at most 50 results in the shape the UI expects.
    pub fn resolve(&self, q: &Query) -> Vec<Value> {
        // the lock is held while reading owner files that are not indexed yet; those are rare and small
        let hits: Vec<Hit> = resolve_java_symbol(q, &self.state().index, &|f| std::fs::read(f).ok().map(|b| String::from_utf8_lossy(&b).into_owned()));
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
        let s = Shared::default();
        s.save_cache_now();
        assert_eq!(s.indexed_files(), 0);
        s.update("/x/A.java", Some("class A {}"));
        assert_eq!(s.indexed_files(), 1);
        s.update("/x/A.java", None);
        assert_eq!(s.indexed_files(), 0);
    }

    #[test]
    fn each_app_has_its_own_index_and_an_older_build_gives_way() {
        let (d, host) = (temp_dir("jbuilds"), tm_core::testing::MockHost::new(temp_dir("jbuilds-host")));
        std::fs::write(d.join("A.java"), "class A {}").unwrap();
        let (one, other, cache, root) = (of(&d.join("one")), of(&d.join("other")), d.join("c.json"), d.to_string_lossy().into_owned());
        assert!(one.build(&host, 5, &root, &[], &cache));
        assert_eq!((of(&d.join("one")).indexed_files(), other.indexed_files()), (1, 0));
        assert!(!one.build(&host, 4, "/elsewhere", &[], &cache));
        assert!(!one.index_file(4, &d.join("A.java"), None));
        assert_eq!(one.indexed_files(), 1);
    }
}
