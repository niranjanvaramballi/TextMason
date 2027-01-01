//! Crash recovery for unsaved text, on the file service's `hotexit:*` channels. Every window writes journals under its
//! own session id (`native-<session>-<document>`) and holds a lock file while it runs, so a start-up only picks up
//! journals whose window is gone. Journals of the Tauri app (up to 0.3.0) have the same format and other ids; they are
//! picked up as well, so unsaved text survives the upgrade.
use crate::document::{disk_sig, DiskSig, Document};
use crate::services::Services;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};
use std::fs::{File, OpenOptions, TryLockError};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use tm_core::Host;

const PREFIX: &str = "native-";

fn lock_path(dir: &Path, session: &str) -> PathBuf {
    dir.join(format!("{PREFIX}{session}.lock"))
}

/// The session part of a journal id, when the native app wrote it.
pub fn session_of(id: &str) -> Option<&str> {
    let (session, doc) = id.strip_prefix(PREFIX)?.rsplit_once('-')?;
    (!session.is_empty() && !doc.is_empty()).then_some(session)
}

/// True while another window holds the session's lock file.
fn is_running(dir: &Path, session: &str) -> bool {
    match File::open(lock_path(dir, session)) {
        Ok(f) => matches!(f.try_lock(), Err(TryLockError::WouldBlock)),
        Err(_) => false,
    }
}

pub fn journal_of(id: &str, doc: &Document, text: String) -> Value {
    json!({
        "id": id, "path": doc.path.as_ref().map(|p| p.to_string_lossy()), "title": doc.title(), "text": text, "encoding": doc.encoding, "bom": doc.bom, "eol": doc.eol,
        "language": doc.language.name(), "diskMtime": doc.disk.map(|d| d.0), "diskSize": doc.disk.map(|d| d.1),
    })
}

/// A journal left by a window that did not close normally.
#[derive(Clone, Debug, PartialEq)]
pub struct Recovered {
    pub id: String,
    pub path: Option<PathBuf>,
    pub text: String,
    pub encoding: String,
    pub bom: bool,
    pub eol: &'static str,
    /// The file as it was when the text was last read or saved.
    pub disk: Option<DiskSig>,
    pub title: String,
}

pub fn parse_journal(v: &Value) -> Option<Recovered> {
    Some(Recovered {
        id: v["id"].as_str()?.to_string(),
        path: v["path"].as_str().filter(|p| !p.is_empty()).map(PathBuf::from),
        text: v["text"].as_str()?.to_string(),
        encoding: v["encoding"].as_str().unwrap_or("utf8").to_string(),
        bom: v["bom"].as_bool().unwrap_or(false),
        eol: match v["eol"].as_str() {
            Some("CRLF") => "CRLF",
            Some("CR") => "CR",
            _ => "LF",
        },
        disk: disk_sig(&json!({ "mtime": v["diskMtime"], "size": v["diskSize"] })),
        title: v["title"].as_str().unwrap_or_default().to_string(),
    })
}

struct Files {
    lock: Option<File>,
    written: HashSet<String>,
    closed: bool,
}

/// This window's journals. Calls block on the file service, so they run off the UI thread, except for the short
/// clean-up in [`HotExit::finish`].
#[derive(Clone)]
pub struct HotExit {
    svc: Services,
    session: String,
    files: Arc<Mutex<Files>>,
}

impl HotExit {
    pub fn new(svc: Services) -> Self {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis());
        let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let session = format!("{}_{ms}_{n}", std::process::id());
        Self { svc, session, files: Arc::new(Mutex::new(Files { lock: None, written: HashSet::new(), closed: false })) }
    }

    fn dir(&self) -> PathBuf {
        self.svc.host().user_data().join("HotExit")
    }

    fn files(&self) -> MutexGuard<'_, Files> {
        self.files.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn id_for(&self, doc: u64) -> String {
        format!("{PREFIX}{}-{doc}", self.session)
    }

    /// Write one journal. The lock file is taken first: a journal without a running owner counts as left over.
    pub fn write(&self, id: &str, journal: Value) -> Result<(), String> {
        let mut f = self.files();
        if f.closed {
            return Ok(());
        }
        if f.lock.is_none() {
            let dir = self.dir();
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            let lock = OpenOptions::new().create(true).write(true).truncate(false).open(lock_path(&dir, &self.session)).map_err(|e| e.to_string())?;
            // some network drives have no locks; the journal is still worth writing there
            let _ = lock.try_lock();
            f.lock = Some(lock);
        }
        self.svc.call_blocking("hotexit:write", vec![json!(id), journal])?;
        f.written.insert(id.to_string());
        Ok(())
    }

    pub fn remove(&self, id: &str) {
        let mut f = self.files();
        if f.written.remove(id) {
            let _ = self.svc.call_blocking("hotexit:remove", vec![json!(id)]);
        }
    }

    /// A normal close: every document is saved or was given up on purpose, so nothing is left to recover. Waits for a
    /// write in progress and ignores later ones.
    pub fn finish(&self) {
        let mut f = self.files();
        f.closed = true;
        for id in std::mem::take(&mut f.written) {
            let _ = self.svc.call_blocking("hotexit:remove", vec![json!(id)]);
        }
        if f.lock.take().is_some() {
            let _ = std::fs::remove_file(lock_path(&self.dir(), &self.session));
        }
    }

    /// A close that keeps the unsaved text: the journals stay, and count as left over from now on.
    pub fn keep(&self) {
        let mut f = self.files();
        f.closed = true;
        if f.lock.take().is_some() {
            let _ = std::fs::remove_file(lock_path(&self.dir(), &self.session));
        }
    }

    /// Journals of windows that are no longer running, and of the versions before this one.
    pub fn left_over(&self) -> Vec<Recovered> {
        let dir = self.dir();
        let Ok(list) = self.svc.call_blocking("hotexit:list", vec![]) else { return vec![] };
        let mut running: BTreeMap<String, bool> = BTreeMap::new();
        list.as_array()
            .into_iter()
            .flatten()
            .filter_map(parse_journal)
            .filter(|j| match session_of(&j.id) {
                Some(s) if s != self.session => !*running.entry(s.to_string()).or_insert_with(|| is_running(&dir, s)),
                Some(_) => false,
                // written by the Tauri app, up to version 0.3.0: this one takes its place
                None => true,
            })
            .collect()
    }

    /// Forget a recovered journal once its text is safe again (journaled by this window, or already on disk).
    pub fn forget(&self, id: &str) {
        let _ = self.svc.call_blocking("hotexit:remove", vec![json!(id)]);
        if let Some(s) = session_of(id) {
            let more = self.left_over().iter().any(|j| session_of(&j.id) == Some(s));
            if !more {
                let _ = std::fs::remove_file(lock_path(&self.dir(), s));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::NativeHost;

    fn services(dir: &Path) -> Services {
        Services::new(NativeHost::with_user_data(dir.to_path_buf()).0).unwrap()
    }

    #[test]
    fn session_ids() {
        assert_eq!(session_of("native-12_99_0-3"), Some("12_99_0"));
        assert_eq!(session_of("native--3"), None);
        assert_eq!(session_of("native-12-"), None);
        assert_eq!(session_of("d7"), None, "a journal of version 0.3.0");
    }

    #[test]
    fn journals_round_trip_the_file_format() {
        let mut d = Document::open(PathBuf::from("/w/a.py"), "x", "utf16le".into(), true, "CRLF");
        d.disk = Some((12.5, 4));
        let r = parse_journal(&journal_of("native-1-1", &d, "xy".into())).unwrap();
        assert_eq!(r, Recovered { id: "native-1-1".into(), path: Some("/w/a.py".into()), text: "xy".into(), encoding: "utf16le".into(), bom: true, eol: "CRLF", disk: Some((12.5, 4)), title: "a.py".into() });
        let u = parse_journal(&journal_of("native-1-2", &Document::untitled(1), "t".into())).unwrap();
        assert_eq!((u.path, u.disk), (None, None));
        assert!(parse_journal(&json!({"id": "x"})).is_none());
    }

    #[test]
    fn only_journals_of_windows_that_are_gone_are_recovered() {
        let dir = tm_core::testing::temp_dir("native-hot");
        let svc = services(&dir);
        let first = HotExit::new(svc.clone());
        let id = first.id_for(1);
        first.write(&id, journal_of(&id, &Document::untitled(1), "draft".into())).unwrap();
        let second = HotExit::new(svc.clone());
        assert!(second.left_over().is_empty(), "the first window is still running");
        first.keep();
        first.write(&id, json!({"id": id, "text": "late"})).unwrap();
        let left = second.left_over();
        assert_eq!(left.iter().map(|j| j.text.as_str()).collect::<Vec<_>>(), ["draft"]);
        second.forget(&id);
        assert!(second.left_over().is_empty());
        let names: Vec<String> = std::fs::read_dir(dir.join("HotExit")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        assert!(names.is_empty(), "{names:?}");
    }

    #[test]
    fn unsaved_text_of_version_0_3_0_is_taken_over() {
        let dir = tm_core::testing::temp_dir("native-hot-old");
        let h = HotExit::new(services(&dir));
        std::fs::create_dir_all(dir.join("HotExit")).unwrap();
        std::fs::write(dir.join("HotExit").join("mm2re7zj3l9j.json"), include_str!("../testdata/0.3.0/HotExit/mm2re7zj3l9j.json")).unwrap();
        let left = h.left_over();
        assert_eq!(left.iter().map(|j| (j.id.as_str(), j.text.as_str(), j.title.as_str())).collect::<Vec<_>>(), [("mm2re7zj3l9j", "draft that was never saved", "Untitled-1")]);
        h.forget("mm2re7zj3l9j");
        assert!(h.left_over().is_empty());
    }

    #[test]
    fn a_normal_close_leaves_nothing_and_stops_late_writes() {
        let dir = tm_core::testing::temp_dir("native-hot2");
        let h = HotExit::new(services(&dir));
        let (a, b) = (h.id_for(1), h.id_for(2));
        for id in [&a, &b] {
            h.write(id, journal_of(id, &Document::untitled(1), "t".into())).unwrap();
        }
        h.remove(&a);
        h.remove("native-other-1");
        h.finish();
        h.write(&b, json!({"id": b, "text": "late"})).unwrap();
        assert_eq!(std::fs::read_dir(dir.join("HotExit")).unwrap().count(), 0);
    }
}
