//! File-system helpers with the security rules of the extension manager: containment of workspace paths
//! (also through links), copying extension folders without links, bounded workspace listing, ids and timestamps.
use crate::zip::{mb, MAX_EXTENSION_BYTES};
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

/// Lexical `path.resolve`: joins onto `base` when relative and folds `.` and `..` without touching the disk.
pub fn resolve(base: &Path, p: &str) -> PathBuf {
    let joined = if Path::new(p).is_absolute() { PathBuf::from(p) } else { base.join(p) };
    let mut out = PathBuf::new();
    for c in joined.components() {
        match c {
            Component::ParentDir => {
                if !matches!(out.components().next_back(), None | Some(Component::RootDir) | Some(Component::Prefix(_))) {
                    out.pop();
                }
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// `p` is strictly below `root` (Windows compares without case).
pub fn inside(root: &Path, p: &Path, case_insensitive: bool) -> bool {
    let fold = |c: Component| {
        let s = c.as_os_str().to_string_lossy().into_owned();
        if case_insensitive { s.to_lowercase() } else { s }
    };
    let r: Vec<String> = root.components().map(fold).collect();
    let q: Vec<String> = p.components().map(fold).collect();
    q.len() > r.len() && q[..r.len()] == r[..]
}

const WINDOWS_PATHS: bool = cfg!(windows);

/// Resolves `p` inside `root`, following links: the deepest existing ancestor must really be inside the root.
/// Returns the lexical path (what the caller opens); a link that points out of the folder is an error.
pub fn contained_path(root: &Path, p: &str) -> Result<PathBuf, String> {
    let full = resolve(root, p);
    if !inside(root, &full, WINDOWS_PATHS) {
        return Err(format!("{p} is outside the workspace folder"));
    }
    let mut rest: Vec<std::ffi::OsString> = vec![];
    let mut probe = full.clone();
    while fs::symlink_metadata(&probe).is_err() {
        let Some(name) = probe.file_name().map(|n| n.to_os_string()) else { break };
        rest.insert(0, name);
        if !probe.pop() {
            break;
        }
    }
    let mut real = fs::canonicalize(&probe).map_err(|_| format!("{p}: cannot resolve {}", probe.display()))?;
    real.extend(rest);
    let real_root = fs::canonicalize(root).map_err(|e| e.to_string())?;
    if !inside(&real_root, &real, WINDOWS_PATHS) {
        return Err(format!("{p} is outside the workspace folder (through a link)"));
    }
    Ok(full)
}

fn is_link(e: &fs::DirEntry) -> io::Result<bool> {
    let t = e.file_type()?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // junctions are directories with a reparse point
        if e.metadata()?.file_attributes() & 0x400 != 0 {
            return Ok(true);
        }
    }
    Ok(t.is_symlink())
}

/// Copies a folder tree, refusing links and enforcing a size cap. Skips `.git`. Returns the bytes copied.
pub fn copy_tree(from: &Path, to: &Path, max_bytes: u64) -> Result<u64, String> {
    fn walk(src: &Path, dst: &Path, total: &mut u64, max: u64) -> Result<(), String> {
        fs::create_dir_all(dst).map_err(|e| e.to_string())?;
        let mut entries: Vec<fs::DirEntry> = fs::read_dir(src).map_err(|e| format!("{}: {e}", src.display()))?.filter_map(Result::ok).collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let (s, d) = (e.path(), dst.join(e.file_name()));
            let t = e.file_type().map_err(|e| e.to_string())?;
            if is_link(&e).map_err(|e| e.to_string())? {
                return Err(format!("symbolic links are not allowed in extensions: {}", s.display()));
            }
            if t.is_dir() {
                if e.file_name() != ".git" {
                    walk(&s, &d, total, max)?;
                }
                continue;
            }
            if !t.is_file() {
                continue;
            }
            *total += e.metadata().map_err(|e| e.to_string())?.len();
            if *total > max {
                return Err(format!("extension is larger than {} MB", mb(max)));
            }
            fs::copy(&s, &d).map_err(|e| format!("{}: {e}", s.display()))?;
        }
        Ok(())
    }
    let mut total = 0;
    walk(from, to, &mut total, max_bytes)?;
    Ok(total)
}

pub fn copy_extension(from: &Path, to: &Path) -> Result<u64, String> {
    copy_tree(from, to, MAX_EXTENSION_BYTES)
}

const SKIP_DIRS: [&str; 2] = [".git", "node_modules"];

/// Workspace-relative file paths (forward slashes) for `workspaceContains` activation: bounded in count and depth,
/// skipping `.git` and `node_modules`.
pub fn list_workspace(root: &Path, limit: usize) -> Vec<String> {
    let mut out = vec![];
    let mut stack: Vec<(String, usize)> = vec![(String::new(), 0)];
    while let Some((rel, depth)) = stack.pop() {
        if out.len() >= limit {
            break;
        }
        let Ok(entries) = fs::read_dir(root.join(&rel)) else { continue };
        for e in entries.filter_map(Result::ok) {
            let name = e.file_name().to_string_lossy().into_owned();
            let r = if rel.is_empty() { name.clone() } else { format!("{rel}/{name}") };
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                if !SKIP_DIRS.contains(&name.as_str()) && depth < 8 {
                    stack.push((r, depth + 1));
                }
            } else {
                out.push(r);
            }
        }
    }
    out
}

pub fn remove_tree(p: &Path) {
    let _ = fs::remove_dir_all(p);
}

pub fn random_hex(bytes: usize) -> Result<String, String> {
    let mut b = vec![0u8; bytes];
    getrandom::fill(&mut b).map_err(|e| format!("no random numbers available: {e}"))?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}

/// `new Date().toISOString()` for a Unix time in milliseconds.
pub fn iso_timestamp(ms: u64) -> String {
    let (secs, millis) = (ms / 1000, ms % 1000);
    let (days, rem) = ((secs / 86_400) as i64, secs % 86_400);
    // civil-from-days (Howard Hinnant's algorithm)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{millis:03}Z", rem / 3600, rem % 3600 / 60, rem % 60)
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tm_core::testing::temp_dir;

    #[test]
    fn resolve_folds_dots_without_leaving_the_root_of_the_filesystem() {
        let base = Path::new("/ws/proj");
        assert_eq!(resolve(base, "a/./b/../c"), Path::new("/ws/proj/a/c"));
        assert_eq!(resolve(base, "../x"), Path::new("/ws/x"));
        assert_eq!(resolve(base, "/abs/y"), Path::new("/abs/y"));
        assert_eq!(resolve(base, "../../../../.."), Path::new("/"));
    }

    #[test]
    fn inside_is_strict_and_case_aware() {
        let root = Path::new("/ws/proj");
        assert!(inside(root, Path::new("/ws/proj/a"), false));
        assert!(!inside(root, Path::new("/ws/proj"), false), "the root itself is not 'inside'");
        assert!(!inside(root, Path::new("/ws/project/a"), false));
        assert!(!inside(root, Path::new("/ws/PROJ/a"), false));
        assert!(inside(root, Path::new("/ws/PROJ/a"), true));
    }

    #[test]
    fn contained_path_checks_lexically_and_through_links() {
        let ws = fs::canonicalize(temp_dir("ext-ws")).unwrap();
        fs::write(ws.join("a.txt"), "x").unwrap();
        assert_eq!(contained_path(&ws, "a.txt").unwrap(), ws.join("a.txt"));
        assert_eq!(contained_path(&ws, "new/deeper/file.txt").unwrap(), ws.join("new/deeper/file.txt"));
        assert!(contained_path(&ws, "../outside.txt").unwrap_err().contains("is outside the workspace folder"));
        assert!(contained_path(&ws, "").unwrap_err().contains("outside"), "the root itself is refused");
        #[cfg(unix)]
        {
            let out = fs::canonicalize(temp_dir("ext-out")).unwrap();
            fs::write(out.join("secret.txt"), "s").unwrap();
            std::os::unix::fs::symlink(&out, ws.join("out")).unwrap();
            std::os::unix::fs::symlink(out.join("secret.txt"), ws.join("pw")).unwrap();
            std::os::unix::fs::symlink(out.join("nothing-yet"), ws.join("dangling")).unwrap();
            assert!(contained_path(&ws, "out/secret.txt").unwrap_err().contains("(through a link)"));
            assert!(contained_path(&ws, "pw").unwrap_err().contains("through a link"));
            assert!(contained_path(&ws, "out/new/deeper.txt").unwrap_err().contains("through a link"));
            assert!(contained_path(&ws, "dangling").unwrap_err().contains("cannot resolve"));
            std::os::unix::fs::symlink(ws.join("a.txt"), ws.join("inner")).unwrap();
            assert!(contained_path(&ws, "inner").is_ok(), "links that stay inside are fine");
            assert!(!out.join("nothing-yet").exists() && !out.join("new").exists());
        }
        assert!(contained_path(&ws.join("gone"), "x").is_err(), "a missing workspace root is an error");
    }

    #[test]
    fn copy_tree_skips_git_refuses_links_and_caps_size() {
        let src = temp_dir("ext-src");
        fs::create_dir_all(src.join("sub")).unwrap();
        fs::write(src.join("sub/f.txt"), "12345").unwrap();
        fs::create_dir_all(src.join(".git")).unwrap();
        fs::write(src.join(".git/HEAD"), "x").unwrap();
        let dst = temp_dir("ext-dst").join("copy");
        assert_eq!(copy_tree(&src, &dst, 100).unwrap(), 5);
        assert!(dst.join("sub/f.txt").is_file() && !dst.join(".git").exists());
        assert!(copy_tree(&src, &temp_dir("ext-cap").join("c"), 3).unwrap_err().contains("extension is larger than"));
        assert_eq!(copy_extension(&src, &temp_dir("ext-c2").join("c")).unwrap(), 5);
        assert!(copy_tree(&src.join("missing"), &temp_dir("ext-m").join("c"), 3).is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("/etc/hostname", src.join("link")).unwrap();
            assert!(copy_tree(&src, &temp_dir("ext-l").join("c"), 100).unwrap_err().contains("symbolic links are not allowed"));
        }
    }

    #[test]
    fn list_workspace_skips_vendor_folders_and_bounds_the_walk() {
        let ws = temp_dir("ext-list");
        fs::create_dir_all(ws.join("node_modules/x")).unwrap();
        fs::create_dir_all(ws.join(".git")).unwrap();
        fs::create_dir_all(ws.join("a/b")).unwrap();
        fs::write(ws.join("node_modules/x/skip.zig"), "").unwrap();
        fs::write(ws.join(".git/config"), "").unwrap();
        fs::write(ws.join("Cargo.toml"), "").unwrap();
        fs::write(ws.join("a/b/c.rs"), "").unwrap();
        let mut files = list_workspace(&ws, 100);
        files.sort();
        assert_eq!(files, ["Cargo.toml", "a/b/c.rs"]);
        assert!(list_workspace(&ws, 1).len() <= 2);
        assert!(list_workspace(&ws.join("missing"), 10).is_empty());
        let mut deep = ws.join("deep");
        for i in 0..12 {
            deep = deep.join(format!("d{i}"));
        }
        fs::create_dir_all(&deep).unwrap();
        fs::write(deep.join("too-deep.txt"), "").unwrap();
        assert!(!list_workspace(&ws, 1000).iter().any(|f| f.ends_with("too-deep.txt")));
    }

    #[test]
    fn hex_ids_and_iso_timestamps() {
        let a = random_hex(8).unwrap();
        assert_eq!(a.len(), 16);
        assert_ne!(a, random_hex(8).unwrap());
        assert_eq!(iso_timestamp(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(iso_timestamp(1_709_164_800_123), "2024-02-29T00:00:00.123Z");
        assert_eq!(iso_timestamp(1_767_225_599_999), "2025-12-31T23:59:59.999Z");
        assert!(now_ms() > 1_700_000_000_000);
    }
}
