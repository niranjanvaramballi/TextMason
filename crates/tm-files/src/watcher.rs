//! Change notification for the files open in the editor (`fs:watch` / `fs:changed`).
//!
//! A polling watcher on purpose: the list is the handful of open files, one `stat` each every 200 ms costs
//! nothing, it behaves the same on every OS and on network shares (where native notifications are unreliable;
//! the JS version already fell back to a focus re-stat there), and it avoids the `notify` crate with its
//! per-platform backends. A change is reported once the file has stayed unchanged for a poll (the debounce).
use crate::fileservice::{is_own_write, is_saving, norm, sig, stat, Sig};
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use tm_core::{serde_json::json, Host};

pub const POLL: Duration = Duration::from_millis(200);

struct Entry {
    path: String,
    key: String,
    last: Sig,
    pending: Option<Sig>,
}

fn watched() -> &'static Mutex<Vec<Entry>> {
    static W: OnceLock<Mutex<Vec<Entry>>> = OnceLock::new();
    W.get_or_init(Default::default)
}

/// Replace the watched set; files that stay in the set keep their baseline.
pub fn set_files(paths: &[String]) {
    let mut w = watched().lock().unwrap_or_else(|e| e.into_inner());
    let mut next: Vec<Entry> = vec![];
    for p in paths {
        let key = norm(p);
        if next.iter().any(|e| e.key == key) {
            continue;
        }
        match w.iter().position(|e| e.key == key) {
            Some(i) => next.push(w.swap_remove(i)),
            None => next.push(Entry { path: p.clone(), last: sig(Path::new(p)), key, pending: None }),
        }
    }
    *w = next;
}

/// Paths whose state changed and has settled since the previous poll.
pub fn poll() -> Vec<String> {
    let mut w = watched().lock().unwrap_or_else(|e| e.into_inner());
    let mut out = vec![];
    for e in w.iter_mut() {
        if is_saving(&e.key) {
            e.pending = None;
            continue;
        }
        let cur = sig(Path::new(&e.path));
        if cur == e.last {
            e.pending = None;
        } else if e.pending == Some(cur) {
            e.last = cur;
            e.pending = None;
            out.push(e.path.clone());
        } else {
            e.pending = Some(cur);
        }
    }
    out
}

pub async fn run<H: Host>(host: Arc<H>, interval: Duration) {
    loop {
        tokio::time::sleep(interval).await;
        let changed = tokio::task::spawn_blocking(poll).await.unwrap_or_default();
        for p in changed {
            if is_own_write(&p, &sig(Path::new(&p))) {
                continue;
            }
            let mut payload = stat(Path::new(&p));
            if let Some(o) = payload.as_object_mut() {
                o.insert("path".into(), json!(p));
            }
            host.emit("fs:changed", payload);
        }
    }
}

/// Start the watcher loop once at application start-up (it needs an owned handle to the host to emit events).
pub fn start<H: Host>(host: Arc<H>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(run(host, POLL))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fileservice::Saving;

    #[test]
    fn a_file_is_not_reported_while_it_is_being_saved() {
        let f = tm_core::testing::temp_dir("watch-saving").join("a.txt");
        std::fs::write(&f, "1").unwrap();
        let p = f.to_string_lossy().into_owned();
        set_files(&[p.clone()]);
        let (first, second) = (Saving::begin(&p), Saving::begin(&p));
        std::fs::write(&f, "written, but the disk is still syncing").unwrap();
        assert!((0..3).all(|_| poll().is_empty()));
        drop(first);
        assert!((0..3).all(|_| poll().is_empty()), "another save of the same file is still running");
        drop(second);
        assert!(poll().is_empty(), "a change has to settle for one poll");
        assert_eq!(poll(), [p], "compared with the recorded saves only now");
        set_files(&[]);
    }
}
