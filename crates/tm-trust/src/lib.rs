//! Workspace trust: before TextMason runs anything a folder controls (repo-configured git programs, launch.json
//! adapters, workspace-local language servers), the user confirms in a dialog shown by the host process.
//! The UI can ask for the dialog but can never grant trust itself.
//! A trusted folder is recorded by real path, device/inode (volume serial/file index on Windows) and creation time,
//! so a deleted and re-created folder is not trusted. The file format is the one the Electron build wrote
//! (`workspace-trust.json`, `{"folders": [{path, dev, ino, born, at}]}`), so existing grants carry over.
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use tm_core::{ok, Args, Host, Res};

pub const FILE_NAME: &str = "workspace-trust.json";

/// What identifies a folder: where it really is and which filesystem object it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Identity {
    pub path: String,
    pub dev: String,
    pub ino: String,
    pub born: String,
}

#[derive(Clone, Debug)]
struct Entry {
    id: Identity,
    /// Entries written by very old builds have no creation time; they match any.
    has_born: bool,
    at: u64,
}

/// Builds an identity from what the OS reported. Case-insensitive filesystems (Windows, macOS) compare lower-cased paths.
pub fn make_identity(real: &str, case_insensitive: bool, dev: u64, ino: u64, born_ms: u64) -> Identity {
    Identity {
        path: if case_insensitive { real.to_lowercase() } else { real.to_string() },
        dev: dev.to_string(),
        ino: ino.to_string(),
        born: born_ms.to_string(),
    }
}

/// Windows FILETIME (100 ns ticks since 1601) to milliseconds since the Unix epoch, rounded; 0 when before 1970.
pub fn filetime_to_unix_ms(ticks: u64) -> u64 {
    const EPOCH_DIFF_TICKS: u64 = 116_444_736_000_000_000;
    ticks.checked_sub(EPOCH_DIFF_TICKS).map_or(0, |t| (t + 5_000) / 10_000)
}

/// Windows file index from the two halves the API returns.
pub fn file_index(high: u32, low: u32) -> u64 {
    (u64::from(high) << 32) | u64::from(low)
}

/// `canonicalize` on Windows returns `\\?\C:\x` or `\\?\UNC\srv\share`; this is what users and settings call `C:\x`.
pub fn strip_verbatim(p: &str) -> String {
    if let Some(rest) = p.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = p.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        p.to_string()
    }
}

/// `child` lies below `parent` (path comparison only).
pub fn is_below(parent: &str, child: &str, sep: char) -> bool {
    child.len() > parent.len() && child.starts_with(parent) && child[parent.len()..].starts_with(sep)
}

fn covers(entry: &Entry, id: &Identity) -> bool {
    entry.id.dev == id.dev && entry.id.ino == id.ino && entry.id.path == id.path && (!entry.has_born || entry.id.born == id.born)
}

#[cfg(unix)]
fn raw_identity(real: &Path, meta: &fs::Metadata) -> Option<(u64, u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    let _ = real;
    let born = meta.created().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| (d.as_nanos() as u64 + 500_000) / 1_000_000);
    Some((meta.dev(), meta.ino(), born))
}

#[cfg(windows)]
fn raw_identity(real: &Path, _meta: &fs::Metadata) -> Option<(u64, u64, u64)> {
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, FILE_FLAG_BACKUP_SEMANTICS};
    // BACKUP_SEMANTICS is what lets CreateFile open a directory; access 0 asks for attributes only.
    let f = fs::OpenOptions::new().access_mode(0).custom_flags(FILE_FLAG_BACKUP_SEMANTICS).open(real).ok()?;
    // SAFETY: the handle is valid for the lifetime of `f` and the struct is plain data the call fills in.
    let info = unsafe {
        let mut info: BY_HANDLE_FILE_INFORMATION = std::mem::zeroed();
        if GetFileInformationByHandle(f.as_raw_handle() as _, &mut info) == 0 {
            return None;
        }
        info
    };
    let ticks = (u64::from(info.ftCreationTime.dwHighDateTime) << 32) | u64::from(info.ftCreationTime.dwLowDateTime);
    Some((u64::from(info.dwVolumeSerialNumber), file_index(info.nFileIndexHigh, info.nFileIndexLow), filetime_to_unix_ms(ticks)))
}

#[cfg(not(any(unix, windows)))]
fn raw_identity(_real: &Path, _meta: &fs::Metadata) -> Option<(u64, u64, u64)> {
    None
}

/// Identity of a folder, or None when it does not exist or is not a folder.
pub fn identify(dir: &Path) -> Option<Identity> {
    identify_with_name(dir).map(|(_, id)| id)
}

/// The folder's real path as it is written on disk, and its identity (whose path may be lower-cased).
fn identify_with_name(dir: &Path) -> Option<(String, Identity)> {
    if dir.as_os_str().is_empty() {
        return None;
    }
    let real = fs::canonicalize(dir).ok()?;
    let meta = fs::metadata(&real).ok()?;
    if !meta.is_dir() {
        return None;
    }
    let (dev, ino, born) = raw_identity(&real, &meta)?;
    let real_s = strip_verbatim(&real.to_string_lossy());
    let id = make_identity(&real_s, !cfg!(target_os = "linux"), dev, ino, born);
    Some((real_s, id))
}

/// One trust list stored in one file.
pub struct Trust {
    file: PathBuf,
    cache: Mutex<Option<Vec<Entry>>>,
    now: fn() -> u64,
}

fn system_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

impl Trust {
    pub fn new(file: PathBuf) -> Self {
        Self { file, cache: Mutex::new(None), now: system_now }
    }

    #[cfg(test)]
    fn with_clock(file: PathBuf, now: fn() -> u64) -> Self {
        Self { file, cache: Mutex::new(None), now }
    }

    fn load(&self) -> Vec<Entry> {
        let mut guard = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(list) = guard.as_ref() {
            return list.clone();
        }
        let list = match fs::read_to_string(&self.file).map_err(|e| (e.kind() == std::io::ErrorKind::NotFound, e.to_string())).and_then(|t| serde_json::from_str::<Value>(&t).map_err(|e| (false, e.to_string()))) {
            Ok(v) => v.get("folders").and_then(Value::as_array).map(|a| a.iter().filter_map(parse_entry).collect()).unwrap_or_default(),
            Err((missing, _)) => {
                if !missing {
                    // Set the unreadable file aside instead of overwriting it, and carry on with an empty list.
                    let mut name = self.file.clone().into_os_string();
                    name.push(format!(".corrupt-{}", (self.now)()));
                    let _ = fs::rename(&self.file, name);
                }
                Vec::new()
            }
        };
        *guard = Some(list.clone());
        list
    }

    fn save(&self, list: Vec<Entry>) -> Result<(), String> {
        let folders: Vec<Value> = list.iter().map(|e| json!({ "path": e.id.path, "dev": e.id.dev, "ino": e.id.ino, "born": e.id.born, "at": e.at })).collect();
        let text = serde_json::to_string_pretty(&json!({ "folders": folders })).map_err(|e| e.to_string())?;
        let mut tmp = self.file.clone().into_os_string();
        tmp.push(".tmp");
        let tmp = PathBuf::from(tmp);
        if let Some(parent) = self.file.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("Cannot save workspace trust: {e}"))?;
        }
        let write = || -> std::io::Result<()> {
            use std::io::Write;
            let mut f = fs::File::create(&tmp)?;
            f.write_all(text.as_bytes())?;
            f.sync_all()?;
            fs::rename(&tmp, &self.file)
        };
        write().map_err(|e| {
            let _ = fs::remove_file(&tmp);
            format!("Cannot save workspace trust: {e}")
        })?;
        *self.cache.lock().unwrap_or_else(|e| e.into_inner()) = Some(list);
        Ok(())
    }

    pub fn is_trusted(&self, dir: &Path) -> bool {
        match identify(dir) {
            Some(id) => self.is_trusted_id(&id),
            None => false,
        }
    }

    fn is_trusted_id(&self, id: &Identity) -> bool {
        let list = self.load();
        if list.iter().any(|e| covers(e, id)) {
            return true;
        }
        // A trusted parent folder covers its subfolders; the parent's own identity is re-checked so a replaced parent does not.
        list.iter().any(|e| is_below(&e.id.path, &id.path, std::path::MAIN_SEPARATOR) && identify(Path::new(&e.id.path)).is_some_and(|pid| covers(e, &pid)))
    }

    /// Ask once per folder. `dialog(folder, reason)` shows the confirmation and says whether the user trusted it.
    pub fn request(&self, dir: &Path, reason: &str, dialog: impl FnOnce(&str, &str) -> bool) -> bool {
        let Some((name, id)) = identify_with_name(dir) else { return false };
        if self.is_trusted_id(&id) {
            return true;
        }
        let reason: String = reason.chars().take(400).collect();
        if !dialog(&name, &reason) {
            return false;
        }
        let mut list = self.load();
        list.push(Entry { id, has_born: true, at: (self.now)() });
        self.save(list).is_ok()
    }

    pub fn revoke(&self, dir: &Path) -> Result<bool, String> {
        let Some(id) = identify(dir) else { return Ok(false) };
        let list: Vec<Entry> = self.load().into_iter().filter(|e| !covers(e, &id)).collect();
        self.save(list)?;
        Ok(true)
    }

    pub fn list(&self) -> Vec<String> {
        self.load().into_iter().map(|e| e.id.path).collect()
    }
}

fn parse_entry(v: &Value) -> Option<Entry> {
    let s = |k: &str| v.get(k).and_then(|x| x.as_str().map(str::to_string).or_else(|| x.as_u64().map(|n| n.to_string())));
    let born = s("born");
    Some(Entry { id: Identity { path: s("path")?, dev: s("dev")?, ino: s("ino")?, born: born.clone().unwrap_or_default() }, has_born: born.is_some(), at: v.get("at").and_then(Value::as_u64).unwrap_or(0) })
}

/// Title and detail of the confirmation shown by the host.
pub fn dialog_text(folder: &str, reason: &str) -> (String, String) {
    let name = Path::new(folder).file_name().map(|n| n.to_string_lossy().into_owned()).filter(|n| !n.is_empty()).unwrap_or_else(|| folder.to_string());
    let lead = if reason.is_empty() { String::new() } else { format!("{reason}\n\n") };
    (
        format!("Do you trust the authors of \"{name}\"?"),
        format!("{lead}A trusted folder can make TextMason run programs it names: Git hooks and filters, debug adapters from .textmason/launch.json, and language servers installed inside the folder.\n\nFolder: {folder}"),
    )
}

/// The trust list of the host's settings folder (one per folder, shared by every caller in the process).
pub fn for_host<H: Host>(host: &H) -> Arc<Trust> {
    static REGISTRY: OnceLock<Mutex<HashMap<PathBuf, Arc<Trust>>>> = OnceLock::new();
    let file = host.user_data().join(FILE_NAME);
    let mut reg = REGISTRY.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
    reg.entry(file.clone()).or_insert_with(|| Arc::new(Trust::new(file))).clone()
}

pub fn is_trusted<H: Host>(host: &H, dir: &Path) -> bool {
    for_host(host).is_trusted(dir)
}

/// Shows the native confirmation (blocking) unless the folder is trusted already. True when trusted.
pub fn request<H: Host>(host: &H, dir: &Path, reason: &str) -> bool {
    for_host(host).request(dir, reason, |folder, reason| {
        let (title, detail) = dialog_text(folder, reason);
        host.ask(&title, &detail, &["Trust Folder", "Cancel"]) == 0
    })
}

pub fn revoke<H: Host>(host: &H, dir: &Path) -> Result<bool, String> {
    for_host(host).revoke(dir)
}

pub async fn handle<H: Host>(host: &H, channel: &str, args: &[Value]) -> Option<Res> {
    let a = Args(args);
    Some(match channel {
        "trust:status" => a.str(0).and_then(|d| ok(is_trusted(host, Path::new(d)))),
        "trust:request" => a.str(0).and_then(|d| ok(request(host, Path::new(d), a.opt_str(1).unwrap_or("")))),
        "trust:revoke" => a.str(0).and_then(|d| revoke(host, Path::new(d)).and_then(ok)),
        _ => return None,
    })
}

#[cfg(test)]
mod tests;
