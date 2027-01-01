//! Folder and binary comparison (port of src/main/folderCompare.mjs plus compareListings/compareBytes of
//! src/core/diff.mjs). Files are streamed; nothing is loaded whole.
use crate::io::{mtime_ms, read_at};
use serde_json::{json, Map, Value};
use sha1::{Digest, Sha1};
use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::path::Path;

const SKIP: [&str; 4] = [".git", ".svn", ".hg", "node_modules"];

#[derive(Debug)]
pub struct Listed {
    pub size: u64,
    pub mtime: f64,
    pub hash: Option<String>,
}

impl Listed {
    fn to_json(&self) -> Value {
        let mut o = Map::new();
        o.insert("size".into(), json!(self.size));
        o.insert("mtime".into(), json!(self.mtime));
        if let Some(h) = &self.hash {
            o.insert("hash".into(), json!(h));
        }
        Value::Object(o)
    }
}

/// Every regular file under `dir` (symlinks are not followed or compared), keyed by `/`-separated relative path.
pub fn list_tree(dir: &Path, max_files: usize) -> Result<HashMap<String, Listed>, String> {
    if !std::fs::metadata(dir).map(|m| m.is_dir()).unwrap_or(false) {
        return Err(format!("Not a folder: {}", dir.display()));
    }
    let mut out = HashMap::new();
    let mut stack = vec![String::new()];
    let mut seen = 0usize;
    while let Some(rel_dir) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(dir.join(&rel_dir)) else { continue };
        for e in rd.filter_map(Result::ok) {
            let name = e.file_name().to_string_lossy().into_owned();
            if SKIP.contains(&name.as_str()) {
                continue;
            }
            seen += 1;
            if seen > max_files * 2 {
                return Err(format!("More than {} entries; choose smaller folders", max_files * 2));
            }
            let rel = if rel_dir.is_empty() { name } else { format!("{rel_dir}/{name}") };
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() {
                stack.push(rel);
            } else if ft.is_file() {
                if out.len() >= max_files {
                    return Err(format!("More than {max_files} files; choose smaller folders"));
                }
                // deleted while listing: skip
                if let Ok(md) = std::fs::metadata(dir.join(&rel)) {
                    out.insert(rel, Listed { size: md.len(), mtime: mtime_ms(&md), hash: None });
                }
            }
        }
    }
    Ok(out)
}

pub fn hash_file(path: &Path) -> std::io::Result<String> {
    let mut f = File::open(path)?;
    let mut h = Sha1::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Compare two folders: only files whose sizes match are hashed (different sizes are already "modified").
pub fn compare_folders(left: &str, right: &str) -> Result<Value, String> {
    compare_folders_with(left, right, 50000)
}

pub fn compare_folders_with(left: &str, right: &str, max_files: usize) -> Result<Value, String> {
    let (lp, rp) = (Path::new(left), Path::new(right));
    let mut l = list_tree(lp, max_files)?;
    let mut r = list_tree(rp, max_files)?;
    for (rel, le) in l.iter_mut() {
        if let Some(re) = r.get_mut(rel) {
            if re.size == le.size {
                le.hash = Some(hash_file(&lp.join(rel)).unwrap_or_else(|_| "unreadable-left".into()));
                re.hash = Some(hash_file(&rp.join(rel)).unwrap_or_else(|_| "unreadable-right".into()));
            }
        }
    }
    let mut rels: Vec<&String> = l.keys().chain(r.keys().filter(|k| !l.contains_key(*k))).collect();
    rels.sort();
    let mut counts = [0u64; 4];
    let entries: Vec<Value> = rels
        .into_iter()
        .map(|rel| match (l.get(rel), r.get(rel)) {
            (Some(a), None) => {
                counts[2] += 1;
                json!({ "rel": rel, "status": "leftOnly", "left": a.to_json() })
            }
            (None, Some(b)) => {
                counts[3] += 1;
                json!({ "rel": rel, "status": "rightOnly", "right": b.to_json() })
            }
            (Some(a), Some(b)) => {
                let same = a.size == b.size && a.hash == b.hash;
                counts[if same { 0 } else { 1 }] += 1;
                json!({ "rel": rel, "status": if same { "same" } else { "modified" }, "left": a.to_json(), "right": b.to_json() })
            }
            (None, None) => Value::Null,
        })
        .collect();
    Ok(json!({
        "left": left, "right": right, "entries": entries,
        "counts": { "same": counts[0], "modified": counts[1], "leftOnly": counts[2], "rightOnly": counts[3] },
        "skipped": SKIP,
    }))
}

/// Byte-by-byte comparison in 1 MB chunks; reports up to 1000 differing offsets.
pub fn compare_binary(a: &str, b: &str) -> Result<Value, String> {
    compare_binary_with(a, b, 1000, 1 << 20)
}

pub fn compare_binary_with(a: &str, b: &str, max_diffs: usize, chunk: usize) -> Result<Value, String> {
    let (fa, fb) = (File::open(a).map_err(|e| e.to_string())?, File::open(b).map_err(|e| e.to_string())?);
    let (sa, sb) = (fa.metadata().map_err(|e| e.to_string())?.len(), fb.metadata().map_err(|e| e.to_string())?.len());
    let common = sa.min(sb);
    let (mut ba, mut bb) = (vec![0u8; chunk], vec![0u8; chunk]);
    let (mut offset, mut diff_count) = (0u64, 0u64);
    let mut diffs: Vec<Value> = Vec::new();
    while offset < common {
        let len = (chunk as u64).min(common - offset) as usize;
        let ra = read_at(&fa, &mut ba[..len], offset).map_err(|e| e.to_string())?;
        let rb = read_at(&fb, &mut bb[..len], offset).map_err(|e| e.to_string())?;
        if ra == 0 || rb == 0 {
            break; // a file shrank while reading
        }
        let n = ra.min(rb);
        for i in 0..n {
            if ba[i] != bb[i] {
                diff_count += 1;
                if diffs.len() < max_diffs {
                    diffs.push(json!({ "offset": offset + i as u64, "a": ba[i], "b": bb[i] }));
                }
            }
        }
        offset += n as u64;
    }
    Ok(json!({
        "sizeA": sa, "sizeB": sb, "equal": sa == sb && diff_count == 0, "diffCount": diff_count,
        "sizeDifference": sb as i64 - sa as i64, "truncated": diff_count > diffs.len() as u64, "diffs": diffs,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tm_core::testing::temp_dir;

    fn w(d: &Path, rel: &str, c: &str) {
        let p = d.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, c).unwrap();
    }

    #[test]
    fn listing_limits_and_errors() {
        let d = temp_dir("cmp-list");
        for i in 0..5 {
            w(&d, &format!("f{i}"), "x");
        }
        w(&d, ".git/x", "x");
        assert_eq!(list_tree(&d, 50).unwrap().len(), 5);
        assert!(list_tree(&d, 3).unwrap_err().starts_with("More than 3 files"));
        assert!(list_tree(&d, 0).unwrap_err().starts_with("More than 0 entries"));
        assert!(list_tree(&d.join("none"), 5).unwrap_err().starts_with("Not a folder"));
        assert!(list_tree(&d.join("f0"), 5).unwrap_err().starts_with("Not a folder"));
        assert!(compare_folders_with(d.to_str().unwrap(), d.to_str().unwrap(), 2).is_err());
    }

    #[test]
    fn unreadable_files_are_reported_not_fatal() {
        let (l, r) = (temp_dir("cmp-l"), temp_dir("cmp-r"));
        w(&l, "a.txt", "same");
        w(&r, "a.txt", "same");
        #[cfg(unix)]
        let mode = |p: &Path, mode: u32| std::fs::set_permissions(p, std::os::unix::fs::PermissionsExt::from_mode(mode)).unwrap();
        #[cfg(unix)]
        mode(&l.join("a.txt"), 0o000);
        // Windows: another program has the file to itself
        #[cfg(windows)]
        let _held = std::os::windows::fs::OpenOptionsExt::share_mode(std::fs::OpenOptions::new().read(true), 0).open(l.join("a.txt")).unwrap();
        if File::open(l.join("a.txt")).is_ok() {
            return; // running as root: permissions do not apply
        }
        let res = compare_folders(l.to_str().unwrap(), r.to_str().unwrap()).unwrap();
        assert_eq!(res["entries"][0]["status"], "modified");
        assert_eq!(res["entries"][0]["left"]["hash"], "unreadable-left");
        // a folder that cannot be listed; Windows has no mode to take away
        #[cfg(unix)]
        {
            let locked = l.join("locked");
            std::fs::create_dir(&locked).unwrap();
            mode(&locked, 0o000);
            assert!(list_tree(&l, 10).unwrap().contains_key("a.txt"));
            mode(&locked, 0o755);
        }
    }

    #[test]
    fn hashing_and_chunked_binary_compare() {
        let d = temp_dir("cmp-bin");
        w(&d, "h", "abc");
        assert_eq!(hash_file(&d.join("h")).unwrap(), "a9993e364706816aba3e25717850c26c9cd0d89d");
        assert!(hash_file(&d.join("missing")).is_err());
        let (a, b) = (d.join("a"), d.join("b"));
        std::fs::write(&a, [0u8, 1, 2, 3, 4, 5, 6, 7]).unwrap();
        std::fs::write(&b, [0u8, 9, 2, 9, 4, 5, 6, 7, 8, 9]).unwrap();
        let r = compare_binary_with(a.to_str().unwrap(), b.to_str().unwrap(), 1, 3).unwrap();
        assert_eq!((r["equal"].clone(), r["diffCount"].clone(), r["sizeDifference"].clone(), r["truncated"].clone(), r["diffs"][0]["offset"].clone()), (json!(false), json!(2), json!(2), json!(true), json!(1)));
        let same = compare_binary(a.to_str().unwrap(), a.to_str().unwrap()).unwrap();
        assert_eq!(same["equal"], true);
        assert!(compare_binary(a.to_str().unwrap(), "/no/such").is_err());
        let smaller = compare_binary_with(b.to_str().unwrap(), a.to_str().unwrap(), 10, 4).unwrap();
        assert_eq!(smaller["sizeDifference"], -2);
    }
}
