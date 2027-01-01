//! Reading with encoding detection, safe save, directory operations (port of src/main/fileService.mjs).
use crate::encoding;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Maximum text per bridge message, in UTF-16 units like the JS original (what the UI's `slice` assumes).
pub const CHUNK: usize = 4 * 1024 * 1024;
const BACKUPS_KEPT: usize = 3;

pub fn io_code(raw: Option<i32>, kind: io::ErrorKind, windows: bool) -> &'static str {
    match (windows, raw) {
        (true, Some(2 | 3)) => "ENOENT",
        (true, Some(5)) => "EPERM",
        (true, Some(32 | 33)) => "EBUSY",
        (true, Some(80 | 183)) => "EEXIST",
        (true, Some(112)) => "ENOSPC",
        (true, Some(145)) => "ENOTEMPTY",
        (true, Some(267)) => "ENOTDIR",
        (false, Some(1)) => "EPERM",
        (false, Some(2)) => "ENOENT",
        (false, Some(13)) => "EACCES",
        (false, Some(16)) => "EBUSY",
        (false, Some(17)) => "EEXIST",
        (false, Some(20)) => "ENOTDIR",
        (false, Some(21)) => "EISDIR",
        (false, Some(28)) => "ENOSPC",
        _ => match kind {
            io::ErrorKind::NotFound => "ENOENT",
            io::ErrorKind::PermissionDenied => "EACCES",
            io::ErrorKind::AlreadyExists => "EEXIST",
            _ => "EIO",
        },
    }
}

pub fn code_of(e: &io::Error) -> &'static str {
    io_code(e.raw_os_error(), e.kind(), cfg!(windows))
}

fn describe(code: &str) -> &'static str {
    match code {
        "ENOENT" => "no such file or directory",
        "EACCES" => "permission denied",
        "EPERM" => "operation not permitted",
        "EEXIST" => "file already exists",
        "EISDIR" => "illegal operation on a directory",
        "ENOTDIR" => "not a directory",
        "ENOTEMPTY" => "directory not empty",
        "EBUSY" => "resource busy or locked",
        "ENOSPC" => "no space left on device",
        _ => "i/o error",
    }
}

/// Error text in Node's shape (`ENOENT: no such file or directory, open 'x'`), which is what the UI shows.
pub fn node_err(e: &io::Error, syscall: &str, path: &Path) -> String {
    let code = code_of(e);
    format!("{code}: {}, {syscall} '{}'", describe(code), path.display())
}

pub fn mtime_ms(t: SystemTime) -> f64 {
    t.duration_since(UNIX_EPOCH).map_or_else(|e| -(e.duration().as_secs_f64() * 1000.0), |d| d.as_secs_f64() * 1000.0)
}

pub fn is_readonly(m: &std::fs::Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        m.permissions().mode() & 0o200 == 0
    }
    #[cfg(not(unix))]
    {
        m.permissions().readonly()
    }
}

fn make_writable(p: &Path, m: &std::fs::Metadata) -> io::Result<()> {
    let mut perms = m.permissions();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        perms.set_mode(perms.mode() | 0o200);
    }
    #[cfg(not(unix))]
    {
        #[allow(clippy::permissions_set_readonly_false)]
        perms.set_readonly(false);
    }
    std::fs::set_permissions(p, perms)
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Sig {
    pub exists: bool,
    pub mtime: f64,
    pub size: u64,
}

pub fn sig(p: &Path) -> Sig {
    match std::fs::metadata(p) {
        Ok(m) => Sig { exists: true, mtime: m.modified().map_or(0.0, mtime_ms), size: m.len() },
        Err(_) => Sig { exists: false, mtime: 0.0, size: 0 },
    }
}

pub fn stat(p: &Path) -> Value {
    match std::fs::metadata(p) {
        Ok(m) => json!({
            "exists": true, "size": m.len(), "mtime": m.modified().map_or(0.0, mtime_ms), "isDir": m.is_dir(),
            "readonly": is_readonly(&m), "ctime": m.created().or_else(|_| m.modified()).map_or(0.0, mtime_ms),
        }),
        Err(_) => json!({ "exists": false }),
    }
}

/// Case-insensitive comparison key on Windows and macOS, exact on Linux.
pub fn norm_for(platform: &str, p: &str) -> String {
    let cwd = std::env::current_dir().unwrap_or_default();
    let abs = if Path::new(p).is_absolute() { PathBuf::from(p) } else { cwd.join(p) };
    let mut out = PathBuf::new();
    for c in abs.components() {
        match c {
            std::path::Component::ParentDir => {
                out.pop();
            }
            std::path::Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    let s = out.to_string_lossy().into_owned();
    if platform == "win32" || platform == "darwin" { s.to_lowercase() } else { s }
}

pub fn norm(p: &str) -> String {
    norm_for(tm_core::platform(), p)
}

// ---- own-write tracking: a save we made ourselves must not come back as an external change

fn own_writes() -> &'static Mutex<HashMap<String, (f64, u64)>> {
    static W: OnceLock<Mutex<HashMap<String, (f64, u64)>>> = OnceLock::new();
    W.get_or_init(Default::default)
}

fn remember_own_write(p: &str, mtime: f64, size: u64) {
    own_writes().lock().unwrap_or_else(|e| e.into_inner()).insert(norm(p), (mtime, size));
}

pub fn is_own_write(p: &str, s: &Sig) -> bool {
    own_writes().lock().unwrap_or_else(|e| e.into_inner()).get(&norm(p)).is_some_and(|(m, size)| s.exists && (m - s.mtime).abs() < 2.0 && *size == s.size)
}

fn saving() -> &'static Mutex<HashMap<String, u32>> {
    static S: OnceLock<Mutex<HashMap<String, u32>>> = OnceLock::new();
    S.get_or_init(Default::default)
}

/// Held while a file is being saved. The new bytes are on disk before the save is recorded as ours (syncing a slow or
/// network disk can take seconds), so the watcher leaves the file alone until this is dropped.
pub(crate) struct Saving(String);

impl Saving {
    pub(crate) fn begin(p: &str) -> Saving {
        let key = norm(p);
        *saving().lock().unwrap_or_else(|e| e.into_inner()).entry(key.clone()).or_default() += 1;
        Saving(key)
    }
}

impl Drop for Saving {
    fn drop(&mut self) {
        let mut m = saving().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(n) = m.get_mut(&self.0) {
            *n -= 1;
            if *n == 0 {
                m.remove(&self.0);
            }
        }
    }
}

/// `key` is a path already passed through [`norm`].
pub(crate) fn is_saving(key: &str) -> bool {
    saving().lock().unwrap_or_else(|e| e.into_inner()).contains_key(key)
}

// ---- chunked transfers

fn pending_reads() -> &'static Mutex<HashMap<String, Vec<String>>> {
    static R: OnceLock<Mutex<HashMap<String, Vec<String>>>> = OnceLock::new();
    R.get_or_init(Default::default)
}

fn pending_writes() -> &'static Mutex<HashMap<String, Vec<String>>> {
    static W: OnceLock<Mutex<HashMap<String, Vec<String>>>> = OnceLock::new();
    W.get_or_init(Default::default)
}

pub fn new_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(1);
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.subsec_nanos() as u64 ^ d.as_secs());
    let mut v = (nanos << 16) ^ N.fetch_add(1, Ordering::Relaxed).wrapping_mul(0x9e37_79b9);
    let mut s = String::new();
    while v > 0 {
        s.push(char::from_digit((v % 36) as u32, 36).unwrap_or('0'));
        v /= 36;
    }
    format!("{s}{}", N.load(Ordering::Relaxed))
}

/// Split into pieces of at most `limit` UTF-16 units without cutting a character.
pub fn split_chunks(text: &str, limit: usize) -> Vec<String> {
    let mut out = vec![];
    let mut cur = String::new();
    let mut units = 0;
    for c in text.chars() {
        let n = c.len_utf16();
        if units + n > limit {
            out.push(std::mem::take(&mut cur));
            units = 0;
        }
        cur.push(c);
        units += n;
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

pub fn store_chunks(chunks: Vec<String>) -> (String, usize) {
    let id = new_id();
    let count = chunks.len();
    pending_reads().lock().unwrap_or_else(|e| e.into_inner()).insert(id.clone(), chunks);
    (id, count)
}

pub fn expire_read(id: &str) {
    pending_reads().lock().unwrap_or_else(|e| e.into_inner()).remove(id);
}

pub fn read_chunk(id: &str, i: usize) -> Result<String, String> {
    let mut m = pending_reads().lock().unwrap_or_else(|e| e.into_inner());
    let c = m.get(id).ok_or("expired")?;
    let t = c.get(i).cloned().unwrap_or_default();
    if i + 1 >= c.len() {
        m.remove(id);
    }
    Ok(t)
}

pub fn write_begin() -> String {
    let id = new_id();
    pending_writes().lock().unwrap_or_else(|e| e.into_inner()).insert(id.clone(), vec![]);
    id
}

pub fn write_chunk(id: &str, text: String) -> Result<(), String> {
    pending_writes().lock().unwrap_or_else(|e| e.into_inner()).get_mut(id).map(|v| v.push(text)).ok_or_else(|| "Unknown write session".to_string())
}

pub fn write_take(id: &str) -> Result<String, String> {
    pending_writes().lock().unwrap_or_else(|e| e.into_inner()).remove(id).map(|v| v.concat()).ok_or_else(|| "Unknown write session".to_string())
}

// ---- reading

pub struct ReadCfg {
    pub threshold_mb: f64,
    pub fallback: String,
    pub eol_pref: String,
    pub platform: &'static str,
}

#[derive(Default)]
pub struct ReadOpts {
    pub encoding: Option<String>,
    pub force: bool,
}

pub fn detect_eol(t: &str) -> Option<&'static str> {
    let b = t.as_bytes();
    let (mut crlf, mut lf, mut cr) = (0, 0, 0);
    for (i, &c) in b.iter().enumerate() {
        match c {
            b'\n' if i > 0 && b[i - 1] == b'\r' => crlf += 1,
            b'\n' => lf += 1,
            b'\r' if b.get(i + 1) != Some(&b'\n') => cr += 1,
            _ => {}
        }
    }
    if crlf + lf + cr == 0 {
        None
    } else if crlf >= lf && crlf >= cr {
        Some("CRLF")
    } else if lf >= cr {
        Some("LF")
    } else {
        Some("CR")
    }
}

/// Open a file. Large or binary files return a descriptor instead of text; the caller chunks a long `text`.
pub fn read(p: &str, opts: &ReadOpts, cfg: &ReadCfg) -> Result<(Map<String, Value>, Option<String>), String> {
    let path = Path::new(p);
    let st = std::fs::metadata(path).map_err(|e| node_err(&e, "stat", path))?;
    if st.is_dir() {
        return Err("Is a directory".into());
    }
    let mut base = Map::new();
    base.insert("path".into(), json!(p));
    base.insert("size".into(), json!(st.len()));
    base.insert("mtime".into(), json!(st.modified().map_or(0.0, mtime_ms)));
    base.insert("readonly".into(), json!(is_readonly(&st)));
    if st.len() as f64 > cfg.threshold_mb * 1024.0 * 1024.0 && !opts.force {
        base.insert("large".into(), json!(true));
        return Ok((base, None));
    }
    let buf = std::fs::read(path).map_err(|e| node_err(&e, "open", path))?;
    let explicit = opts.encoding.as_deref().filter(|e| !e.is_empty());
    if explicit.is_none() && encoding::is_binary(&buf) && !opts.force {
        base.insert("binary".into(), json!(true));
        return Ok((base, None));
    }
    let d = encoding::decode(&buf, explicit, &cfg.fallback)?;
    let eol = detect_eol(&d.text).unwrap_or(match cfg.eol_pref.as_str() {
        "LF" => "LF",
        "CRLF" => "CRLF",
        _ if cfg.platform == "win32" => "CRLF",
        _ => "LF",
    });
    let t = d.text.as_bytes();
    let has_crlf = t.windows(2).any(|w| w == b"\r\n");
    let bare_lf = t.iter().enumerate().any(|(i, &c)| c == b'\n' && (i == 0 || t[i - 1] != b'\r'));
    base.insert("encoding".into(), json!(d.encoding));
    base.insert("bom".into(), json!(d.bom));
    base.insert("lossless".into(), json!(d.lossless));
    base.insert("eol".into(), json!(eol));
    base.insert("mixedEol".into(), json!(has_crlf && bare_lf));
    Ok((base, Some(d.text)))
}

pub fn read_bytes(p: &str, offset: u64, length: usize) -> Result<Vec<u8>, String> {
    let path = Path::new(p);
    let mut f = std::fs::File::open(path).map_err(|e| node_err(&e, "open", path))?;
    f.seek(SeekFrom::Start(offset)).map_err(|e| node_err(&e, "read", path))?;
    let mut out = Vec::new();
    f.take(length as u64).read_to_end(&mut out).map_err(|e| node_err(&e, "read", path))?;
    Ok(out)
}

// ---- directory operations

pub fn list(dir: &str) -> Result<Value, String> {
    let d = Path::new(dir);
    let rd = std::fs::read_dir(d).map_err(|e| node_err(&e, "scandir", d))?;
    let mut entries: Vec<(String, PathBuf, bool)> = vec![];
    for e in rd.flatten() {
        let full = e.path();
        let is_dir = match e.file_type() {
            Ok(t) if t.is_dir() => true,
            Ok(t) if t.is_symlink() => std::fs::metadata(&full).is_ok_and(|m| m.is_dir()),
            _ => false,
        };
        entries.push((e.file_name().to_string_lossy().into_owned(), full, is_dir));
    }
    // Folders first, then names case-insensitively (localeCompare with base sensitivity).
    entries.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.0.to_lowercase().cmp(&b.0.to_lowercase())));
    Ok(Value::Array(entries.into_iter().map(|(name, full, is_dir)| json!({ "name": name, "path": full.to_string_lossy(), "isDir": is_dir })).collect()))
}

pub fn mkdir(p: &str) -> Result<(), String> {
    std::fs::create_dir_all(p).map_err(|e| node_err(&e, "mkdir", Path::new(p)))
}

pub fn create_file(p: &str) -> Result<(), String> {
    let path = Path::new(p);
    std::fs::OpenOptions::new().write(true).create_new(true).open(path).map(|_| ()).map_err(|e| node_err(&e, "open", path))
}

/// Never overwrites an existing target; a case-only rename is allowed.
pub fn rename(a: &str, b: &str) -> Result<(), String> {
    if Path::new(b).exists() && norm(a) != norm(b) {
        let name = Path::new(b).file_name().map_or_else(|| b.to_string(), |n| n.to_string_lossy().into_owned());
        return Err(format!("\"{name}\" already exists"));
    }
    std::fs::rename(a, b).map_err(|e| node_err(&e, "rename", Path::new(a)))
}

// ---- backups

/// FNV-1a: only needs to tell paths apart inside one backup name.
fn path_hash(p: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in p.bytes() {
        h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")[..10].to_string()
}

fn now_ms() -> u128 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis())
}

/// Copy the current bytes to `<name>.<pathhash>.<time>.bak` and keep the newest three; None when impossible.
pub fn backup(backup_dir: &Path, p: &str) -> Option<PathBuf> {
    std::fs::create_dir_all(backup_dir).ok()?;
    let base = Path::new(p).file_name()?.to_string_lossy().into_owned();
    let key = format!("{base}.{}", path_hash(&norm(p)));
    let dest = backup_dir.join(format!("{key}.{}.bak", now_ms()));
    std::fs::copy(p, &dest).ok()?;
    prune_backups(backup_dir, &key);
    Some(dest)
}

pub fn prune_backups(backup_dir: &Path, key: &str) {
    let Ok(rd) = std::fs::read_dir(backup_dir) else { return };
    let prefix = format!("{key}.");
    let mut mine: Vec<(u128, PathBuf)> = rd
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let stamp = name.strip_prefix(&prefix)?.strip_suffix(".bak")?;
            (!stamp.is_empty() && stamp.bytes().all(|b| b.is_ascii_digit())).then(|| stamp.parse().ok().map(|n| (n, e.path())))?
        })
        .collect();
    mine.sort();
    let excess = mine.len().saturating_sub(BACKUPS_KEPT);
    for (_, f) in mine.into_iter().take(excess) {
        let _ = std::fs::remove_file(f);
    }
}

// ---- safe save

#[derive(Default)]
pub struct WriteOpts {
    pub encoding: Option<String>,
    pub eol: Option<String>,
    pub on_unrepresentable: Option<String>,
    pub clear_readonly: bool,
    pub no_bom: bool,
}

pub fn convert_eol(text: &str, eol: &str) -> String {
    let to = match eol {
        "CRLF" => "\r\n",
        "LF" => "\n",
        "CR" => "\r",
        _ => return text.to_string(),
    };
    let mut out = String::with_capacity(text.len());
    let mut it = text.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '\r' => {
                if it.peek() == Some(&'\n') {
                    it.next();
                }
                out.push_str(to);
            }
            '\n' => out.push_str(to),
            _ => out.push(c),
        }
    }
    out
}

/// Run `op` up to four times, restoring the original after each failure and backing off on the errors a virus
/// scanner or indexer holding the file produces. `delay_ms` is the first back-off (doubles each time).
pub fn with_retries(mut op: impl FnMut() -> io::Result<()>, mut restore: impl FnMut(), delay_ms: u64) -> Result<(), io::Error> {
    let mut last = None;
    for attempt in 0..4u32 {
        match op() {
            Ok(()) => return Ok(()),
            Err(e) => {
                restore();
                let retry = matches!(code_of(&e), "EBUSY" | "EPERM" | "EACCES");
                last = Some(e);
                if !retry {
                    break;
                }
                if attempt < 3 {
                    std::thread::sleep(Duration::from_millis(delay_ms << attempt));
                }
            }
        }
    }
    Err(last.unwrap_or_else(|| io::Error::other("write failed")))
}

fn write_atomic(p: &Path, bytes: &[u8]) -> io::Result<()> {
    let dir = p.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
    let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let tmp = dir.join(format!(".{name}.textmason-{}-{}.tmp", std::process::id(), now_ms()));
    let r = (|| {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, p)
    })();
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r
}

fn write_in_place(p: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut f = std::fs::OpenOptions::new().read(true).write(true).open(p)?;
    f.write_all(bytes)?;
    f.set_len(bytes.len() as u64)?;
    f.sync_all()
}

/// Safe save: the previous bytes are backed up first, then the file is rewritten in place (keeping its inode,
/// ACLs and hard links); without a backup the write goes through a temp file and rename instead.
pub fn write(backup_dir: &Path, p: &str, text: &str, opts: &WriteOpts) -> Result<Value, String> {
    let mut encoding = opts.encoding.clone().filter(|e| !e.is_empty()).unwrap_or_else(|| "utf8".into());
    let text = match &opts.eol {
        Some(e) => convert_eol(text, e),
        None => text.to_string(),
    };
    let bad = encoding::unrepresentable(&text, &encoding, 10)?;
    if !bad.is_empty() {
        match opts.on_unrepresentable.as_deref() {
            None | Some("ask") => return Ok(json!({ "ok": false, "error": "unrepresentable", "chars": bad.iter().map(char::to_string).collect::<Vec<_>>() })),
            Some("utf8") => encoding = "utf8".into(),
            _ => {}
        }
    }
    let bytes = encoding::encode(&text, &encoding, !opts.no_bom)?;
    let path = Path::new(p);
    let exists = path.exists();
    let mut backup_file = None;
    if exists {
        if let Ok(m) = std::fs::metadata(path) {
            if is_readonly(&m) {
                if !opts.clear_readonly {
                    return Ok(json!({ "ok": false, "error": "readonly" }));
                }
                if let Err(e) = make_writable(path, &m) {
                    return Ok(json!({ "ok": false, "error": code_of(&e), "message": e.to_string() }));
                }
            }
        }
        backup_file = backup(backup_dir, p);
    } else if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        if let Err(e) = std::fs::create_dir_all(dir) {
            return Ok(json!({ "ok": false, "error": code_of(&e), "message": e.to_string() }));
        }
    }
    let _saving = Saving::begin(p); // until the save has been recorded below
    let atomic = !exists || backup_file.is_none();
    let result = with_retries(
        || if atomic { write_atomic(path, &bytes) } else { write_in_place(path, &bytes) },
        || {
            if let (false, Some(b)) = (atomic, &backup_file) {
                let _ = std::fs::copy(b, path);
            }
        },
        100,
    );
    match result {
        Ok(()) => {
            let s = sig(path);
            remember_own_write(p, s.mtime, s.size);
            Ok(json!({ "ok": true, "mtime": s.mtime, "size": s.size, "encoding": encoding }))
        }
        Err(e) => Ok(json!({ "ok": false, "error": code_of(&e), "message": e.to_string() })),
    }
}

/// Overwrite single bytes of a file without changing its size (the hex view). `seen` is the time and size the file had
/// when it was read: with another one, nothing is written. A write that fails part-way is taken back.
pub fn patch_bytes(backup_dir: &Path, p: &str, edits: &[(u64, u8)], seen: (Option<f64>, Option<u64>), clear_readonly: bool) -> Result<Value, String> {
    let path = Path::new(p);
    let meta = std::fs::metadata(path).map_err(|e| node_err(&e, "open", path))?;
    let now = sig(path);
    if seen.0.is_some_and(|t| t != now.mtime) || seen.1.is_some_and(|s| s != now.size) {
        return Ok(json!({ "ok": false, "error": "changed" }));
    }
    if edits.iter().any(|(at, _)| *at >= now.size) {
        return Err("A change lies past the end of the file".into());
    }
    let failed = |e: io::Error| Ok(json!({ "ok": false, "error": code_of(&e), "message": e.to_string() }));
    if is_readonly(&meta) {
        if !clear_readonly {
            return Ok(json!({ "ok": false, "error": "readonly" }));
        }
        if let Err(e) = make_writable(path, &meta) {
            return failed(e);
        }
    }
    backup(backup_dir, p);
    let _saving = Saving::begin(p); // until the save has been recorded below
    let write = |f: &mut std::fs::File, list: &[(u64, u8)]| -> io::Result<()> {
        for (at, b) in list {
            f.seek(SeekFrom::Start(*at))?;
            f.write_all(&[*b])?;
        }
        f.sync_all()
    };
    let result = (|| {
        let mut f = std::fs::OpenOptions::new().read(true).write(true).open(path)?;
        let mut old = Vec::with_capacity(edits.len());
        for (at, _) in edits {
            let mut b = [0u8];
            f.seek(SeekFrom::Start(*at))?;
            f.read_exact(&mut b)?;
            old.push((*at, b[0]));
        }
        write(&mut f, edits).inspect_err(|_| {
            old.reverse();
            let _ = write(&mut f, &old);
        })
    })();
    if let Err(e) = result {
        return failed(e);
    }
    let s = sig(path);
    remember_own_write(p, s.mtime, s.size);
    Ok(json!({ "ok": true, "mtime": s.mtime, "size": s.size }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tm_core::testing::temp_dir;

    fn cfg() -> ReadCfg {
        ReadCfg { threshold_mb: 32.0, fallback: "windows1252".into(), eol_pref: "auto".into(), platform: "linux" }
    }

    #[test]
    fn error_codes_per_platform() {
        let k = io::ErrorKind::Other;
        assert_eq!(io_code(Some(2), k, false), "ENOENT");
        assert_eq!(io_code(Some(21), k, false), "EISDIR");
        assert_eq!(io_code(Some(16), k, false), "EBUSY");
        assert_eq!(io_code(Some(5), k, true), "EPERM");
        assert_eq!(io_code(Some(32), k, true), "EBUSY");
        assert_eq!(io_code(Some(183), k, true), "EEXIST");
        assert_eq!(io_code(Some(112), k, true), "ENOSPC");
        assert_eq!(io_code(Some(3), k, true), "ENOENT");
        assert_eq!(io_code(None, io::ErrorKind::NotFound, false), "ENOENT");
        assert_eq!(io_code(None, io::ErrorKind::PermissionDenied, true), "EACCES");
        assert_eq!(io_code(None, io::ErrorKind::AlreadyExists, true), "EEXIST");
        assert_eq!(io_code(Some(9999), k, false), "EIO");
        for (code, text) in [("ENOENT", "no such"), ("EACCES", "permission"), ("EPERM", "not permitted"), ("EEXIST", "exists"), ("EISDIR", "directory"), ("ENOTDIR", "not a directory"),
            ("ENOTEMPTY", "not empty"), ("EBUSY", "busy"), ("ENOSPC", "space"), ("EIO", "i/o")]
        {
            assert!(describe(code).contains(text), "{code}");
        }
        let e = io::Error::from(io::ErrorKind::NotFound);
        assert_eq!(node_err(&e, "open", Path::new("/x")), "ENOENT: no such file or directory, open '/x'");
    }

    #[test]
    fn eol_detection_and_conversion() {
        assert_eq!(detect_eol("a\r\nb\r\n"), Some("CRLF"));
        assert_eq!(detect_eol("a\nb\r\nc\n"), Some("LF"));
        assert_eq!(detect_eol("a\rb\rc\n"), Some("CR"));
        assert_eq!(detect_eol("none"), None);
        assert_eq!(detect_eol("\n\r\n"), Some("CRLF"));
        assert_eq!(convert_eol("a\r\nb\rc\n", "LF"), "a\nb\nc\n");
        assert_eq!(convert_eol("a\nb", "CRLF"), "a\r\nb");
        assert_eq!(convert_eol("a\nb", "CR"), "a\rb");
        assert_eq!(convert_eol("a\nb", "weird"), "a\nb");
    }

    #[test]
    fn chunks_respect_utf16_units_and_character_boundaries() {
        assert_eq!(split_chunks("abcde", 2), ["ab", "cd", "e"]);
        assert_eq!(split_chunks("a😀b", 2), ["a", "😀", "b"]);
        assert!(split_chunks("", 4).is_empty());
        let (id, n) = store_chunks(vec!["x".into(), "y".into()]);
        assert_eq!(n, 2);
        assert_eq!(read_chunk(&id, 0).unwrap(), "x");
        assert_eq!(read_chunk(&id, 1).unwrap(), "y");
        assert_eq!(read_chunk(&id, 0).unwrap_err(), "expired");
        let (id, _) = store_chunks(vec!["x".into()]);
        expire_read(&id);
        assert!(read_chunk(&id, 0).is_err());
        assert_ne!(new_id(), new_id());
    }

    #[test]
    fn write_sessions_collect_chunks() {
        let id = write_begin();
        write_chunk(&id, "hello ".into()).unwrap();
        write_chunk(&id, "world".into()).unwrap();
        assert_eq!(write_take(&id).unwrap(), "hello world");
        assert!(write_take(&id).is_err());
        assert!(write_chunk(&id, "x".into()).is_err());
    }

    #[test]
    fn norm_resolves_dots_and_folds_case_per_platform() {
        let cwd = std::env::current_dir().unwrap();
        // a path without a drive is on the current one
        let here = |p: &str| if cfg!(windows) { format!("{}{}", &cwd.to_string_lossy()[..2], p.replace('/', "\\")) } else { p.to_string() };
        assert_eq!(norm_for("linux", "/a/B/../c"), here("/a/c"));
        assert_eq!(norm_for("linux", "/a/./b/"), here("/a/b"));
        assert_eq!(norm_for("darwin", "/a/B/../C"), here("/a/c").to_lowercase());
        assert_eq!(norm_for("win32", "/A/B"), here("/a/b").to_lowercase());
        assert_eq!(norm_for("linux", "/.."), here("/"));
        assert_eq!(norm_for("linux", "rel/x"), cwd.join("rel").join("x").to_string_lossy());
    }

    #[test]
    fn retries_back_off_on_busy_and_give_up_after_four_tries() {
        let busy = || io::Error::from_raw_os_error(if cfg!(windows) { 32 } else { 16 });
        let (mut calls, mut restores) = (0, 0);
        let r = with_retries(|| { calls += 1; if calls < 3 { Err(busy()) } else { Ok(()) } }, || restores += 1, 1);
        assert!(r.is_ok());
        assert_eq!((calls, restores), (3, 2));
        let mut calls = 0;
        let r = with_retries(|| { calls += 1; Err(io::Error::from(io::ErrorKind::PermissionDenied)) }, || {}, 1);
        assert_eq!((calls, code_of(&r.unwrap_err())), (4, "EACCES"));
        let mut calls = 0;
        let r = with_retries(|| { calls += 1; Err(io::Error::from(io::ErrorKind::NotFound)) }, || {}, 1);
        assert_eq!((calls, r.is_err()), (1, true));
    }

    #[test]
    fn backups_keep_the_newest_three_per_file_only() {
        let dir = temp_dir("bak");
        for ms in [1, 2, 3, 4, 5] {
            std::fs::write(dir.join(format!("f.txt.abc.{ms}.bak")), "").unwrap();
        }
        std::fs::write(dir.join("f.txt.abc.x.bak"), "").unwrap();
        std::fs::write(dir.join("other.txt.abc.1.bak"), "").unwrap();
        prune_backups(&dir, "f.txt.abc");
        let mut left: Vec<String> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        left.sort();
        assert_eq!(left, ["f.txt.abc.3.bak", "f.txt.abc.4.bak", "f.txt.abc.5.bak", "f.txt.abc.x.bak", "other.txt.abc.1.bak"]);
        prune_backups(&dir.join("absent"), "k");
        assert_eq!(path_hash("/a/b").len(), 10);
        assert_ne!(path_hash("/a/b"), path_hash("/a/c"));
    }

    #[test]
    fn backup_is_best_effort() {
        let d = temp_dir("bak2");
        let f = d.join("f.txt");
        std::fs::write(&f, "x").unwrap();
        let blocker = d.join("file");
        std::fs::write(&blocker, "x").unwrap();
        assert!(backup(&blocker.join("sub"), f.to_str().unwrap()).is_none());
        assert!(backup(&d.join("b"), d.join("missing").to_str().unwrap()).is_none());
        assert!(backup(&d.join("b"), f.to_str().unwrap()).unwrap().exists());
    }

    #[test]
    fn save_without_a_backup_folder_still_works_via_temp_and_rename() {
        let d = temp_dir("nobak");
        let blocker = d.join("file");
        std::fs::write(&blocker, "x").unwrap();
        let f = d.join("t.txt");
        std::fs::write(&f, "old").unwrap();
        let r = write(&blocker.join("Backups"), f.to_str().unwrap(), "new", &WriteOpts::default()).unwrap();
        assert_eq!(r["ok"], true);
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "new");
        let names: Vec<_> = std::fs::read_dir(&d).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        assert!(!names.iter().any(|n| n.ends_with(".tmp")), "{names:?}");
    }

    #[test]
    fn single_bytes_are_overwritten_in_the_file_that_was_read() {
        let d = temp_dir("patch");
        let f = d.join("a.bin");
        std::fs::write(&f, [0u8, 1, 2, 3]).unwrap();
        let (p, bak) = (f.to_str().unwrap(), d.join("B"));
        let seen = (Some(sig(&f).mtime), Some(4));
        let r = patch_bytes(&bak, p, &[(3, 0xff), (0, 0x7f)], seen, false).unwrap();
        assert_eq!((&r["ok"], &r["size"]), (&json!(true), &json!(4)));
        assert_eq!(std::fs::read(&f).unwrap(), [0x7f, 1, 2, 0xff]);
        assert_eq!(std::fs::read_dir(&bak).unwrap().count(), 1, "the old file is kept");
        assert!(patch_bytes(&bak, p, &[(4, 0)], (None, None), false).is_err());
        std::fs::write(&f, [9u8; 5]).unwrap();
        assert_eq!(patch_bytes(&bak, p, &[(0, 0)], seen, false).unwrap()["error"], "changed");
        assert_eq!(std::fs::read(&f).unwrap(), [9u8; 5]);
        let mut perm = std::fs::metadata(&f).unwrap().permissions();
        perm.set_readonly(true);
        std::fs::set_permissions(&f, perm).unwrap();
        assert_eq!(patch_bytes(&bak, p, &[(0, 0)], (None, None), false).unwrap()["error"], "readonly");
        assert_eq!(patch_bytes(&bak, p, &[(0, 0)], (None, None), true).unwrap()["ok"], true);
        assert!(patch_bytes(&bak, d.join("none").to_str().unwrap(), &[], (None, None), false).is_err());
    }

    #[test]
    fn writing_onto_a_folder_reports_an_error_code() {
        let d = temp_dir("dirw");
        std::fs::create_dir(d.join("adir")).unwrap();
        let r = write(&d.join("B"), d.join("adir").to_str().unwrap(), "x", &WriteOpts::default()).unwrap();
        assert_eq!(r["ok"], false);
        assert!(r["error"].is_string() && !r["message"].is_null());
    }

    #[test]
    fn writing_below_a_file_reports_an_error_code() {
        let d = temp_dir("filew");
        std::fs::write(d.join("f"), "x").unwrap();
        let r = write(&d.join("B"), d.join("f/sub/x.txt").to_str().unwrap(), "x", &WriteOpts::default()).unwrap();
        assert_eq!(r["ok"], false);
    }

    #[test]
    fn read_errors_use_node_wording() {
        let d = temp_dir("rerr");
        assert!(read(d.join("none").to_str().unwrap(), &ReadOpts::default(), &cfg()).unwrap_err().starts_with("ENOENT: no such file or directory, stat"));
        assert_eq!(read(d.to_str().unwrap(), &ReadOpts::default(), &cfg()).unwrap_err(), "Is a directory");
        assert!(list(d.join("none").to_str().unwrap()).unwrap_err().contains("scandir"));
        assert!(create_file(d.join("no/such/f").to_str().unwrap()).is_err());
        assert!(mkdir(d.join("f").to_str().map(|p| { std::fs::write(p, "x").unwrap(); p }).unwrap()).is_err());
        assert!(rename(d.join("none").to_str().unwrap(), d.join("n2").to_str().unwrap()).is_err());
        assert!(read_bytes(d.join("none").to_str().unwrap(), 0, 4).is_err());
    }

    #[test]
    fn explicit_unknown_encoding_is_an_error() {
        let d = temp_dir("badenc");
        std::fs::write(d.join("a.txt"), "x").unwrap();
        let o = ReadOpts { encoding: Some("nope".into()), force: false };
        assert!(read(d.join("a.txt").to_str().unwrap(), &o, &cfg()).is_err());
        let w = WriteOpts { encoding: Some("nope".into()), ..Default::default() };
        assert!(write(&d.join("B"), d.join("a.txt").to_str().unwrap(), "x", &w).is_err());
    }

    #[test]
    fn eol_default_follows_settings_then_platform_for_files_without_line_breaks() {
        let d = temp_dir("eoldef");
        let f = d.join("a.txt");
        std::fs::write(&f, "one line").unwrap();
        let p = f.to_str().unwrap();
        let get = |pref: &str, platform: &'static str| read(p, &ReadOpts::default(), &ReadCfg { eol_pref: pref.into(), platform, ..cfg() }).unwrap().0["eol"].clone();
        assert_eq!((get("LF", "win32"), get("CRLF", "linux"), get("auto", "win32"), get("auto", "linux")), ("LF".into(), "CRLF".into(), "CRLF".into(), "LF".into()));
    }

    #[test]
    fn stat_and_signature() {
        let d = temp_dir("stat");
        let f = d.join("a.txt");
        std::fs::write(&f, "abc").unwrap();
        let s = stat(&f);
        assert_eq!((s["exists"].clone(), s["size"].clone(), s["isDir"].clone(), s["readonly"].clone()), (json!(true), json!(3), json!(false), json!(false)));
        assert!(s["mtime"].as_f64().unwrap() > 1.0e12 && s["ctime"].as_f64().unwrap() > 1.0e12);
        assert_eq!(stat(&d.join("none")), json!({ "exists": false }));
        assert_eq!(sig(&f).size, 3);
        assert!(!sig(&d.join("none")).exists);
        assert!(is_own_write("/never/written", &sig(&f)) == false);
    }

    #[test]
    fn readonly_files_need_confirmation_then_save() {
        let d = temp_dir("ro");
        let f = d.join("ro.txt");
        std::fs::write(&f, "x").unwrap();
        let mut perms = std::fs::metadata(&f).unwrap().permissions();
        perms.set_readonly(true);
        std::fs::set_permissions(&f, perms).unwrap();
        assert_eq!(stat(&f)["readonly"], true);
        assert_eq!(read(f.to_str().unwrap(), &ReadOpts::default(), &cfg()).unwrap().0["readonly"], true);
        let p = f.to_str().unwrap();
        assert_eq!(write(&d.join("B"), p, "y", &WriteOpts::default()).unwrap()["error"], "readonly");
        let r = write(&d.join("B"), p, "y", &WriteOpts { clear_readonly: true, ..Default::default() }).unwrap();
        assert_eq!(r["ok"], true);
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "y");
    }

    #[test]
    fn symlinked_folders_list_as_folders_and_broken_links_do_not() {
        let d = temp_dir("links");
        std::fs::create_dir(d.join("real")).unwrap();
        tm_core::testing::link_dir(&d.join("real"), &d.join("link"));
        std::fs::create_dir(d.join("target")).unwrap();
        tm_core::testing::link_dir(&d.join("target"), &d.join("broken"));
        std::fs::remove_dir(d.join("target")).unwrap();
        let l = list(d.to_str().unwrap()).unwrap();
        let get = |n: &str| l.as_array().unwrap().iter().find(|e| e["name"] == n).unwrap()["isDir"].clone();
        assert_eq!((get("link"), get("broken"), get("real")), (json!(true), json!(false), json!(true)));
    }
}
