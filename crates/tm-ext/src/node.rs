//! Finding Node.js and laying out the extension host's files.
//! Extension code is JavaScript, so it runs in the user's own Node.js; everything else is native.
use std::fs;
use std::path::{Path, PathBuf};

pub const NODE_REQUIRED: &str = "Node.js is required to run extensions";
/// The host uses `Module.registerHooks`, added in Node 22.15 (and 23.5).
pub const MIN_NODE: (u64, u64) = (22, 15);

pub const EXT_HOST: &str = include_str!("../host/extHost.mjs");
pub const EXT_MANIFEST: &str = include_str!("../host/extManifest.mjs");
pub const LAUNCHER: &str = include_str!("../host/launch.mjs");

/// Where Node usually lives when the app was started from a launcher with a minimal PATH (macOS dock, Linux desktop files).
fn fallback_dirs(platform: &str, program_files: Option<&str>) -> Vec<PathBuf> {
    match platform {
        "win32" => program_files.map(|p| vec![Path::new(p).join("nodejs")]).unwrap_or_default(),
        "darwin" => vec!["/opt/homebrew/bin".into(), "/usr/local/bin".into()],
        _ => vec!["/usr/local/bin".into(), "/usr/bin".into()],
    }
}

/// Candidate locations of the Node binary in search order: the `node.path` setting, every PATH entry, then well-known folders.
pub fn node_candidates(setting: Option<&str>, path_env: &str, platform: &str, program_files: Option<&str>) -> Vec<PathBuf> {
    let (sep, exe) = if platform == "win32" { (';', "node.exe") } else { (':', "node") };
    let mut out: Vec<PathBuf> = vec![];
    if let Some(s) = setting.map(str::trim).filter(|s| !s.is_empty()) {
        out.push(PathBuf::from(s));
    }
    let dirs = path_env.split(sep).filter(|d| !d.is_empty()).map(PathBuf::from).chain(fallback_dirs(platform, program_files));
    out.extend(dirs.map(|d| d.join(exe)));
    out
}

/// The first candidate that is a file.
pub fn find_node(setting: Option<&str>, path_env: &str, platform: &str, program_files: Option<&str>, is_file: impl Fn(&Path) -> bool) -> Option<PathBuf> {
    node_candidates(setting, path_env, platform, program_files).into_iter().find(|p| is_file(p))
}

/// `v22.15.0` -> (22, 15).
pub fn parse_node_version(out: &str) -> Option<(u64, u64)> {
    let mut it = out.trim().strip_prefix('v')?.split('.');
    Some((it.next()?.parse().ok()?, it.next()?.parse().ok()?))
}

pub fn version_supported(v: (u64, u64)) -> bool {
    v >= MIN_NODE
}

/// Writes the host's three files below `dir` (`main/extHost.mjs` imports `../core/extManifest.mjs`) and returns the launcher path.
/// Files are only rewritten when they differ, so a running host is never touched by a second start.
pub fn write_host_files(dir: &Path) -> Result<PathBuf, String> {
    let put = |rel: &str, text: &str| -> Result<PathBuf, String> {
        let p = dir.join(rel);
        if fs::read_to_string(&p).is_ok_and(|cur| cur == text) {
            return Ok(p);
        }
        let parent = p.parent().ok_or("bad host path")?;
        fs::create_dir_all(parent).map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
        let tmp = p.with_extension("tmp");
        fs::write(&tmp, text).and_then(|_| fs::rename(&tmp, &p)).map_err(|e| format!("cannot write {}: {e}", p.display()))?;
        Ok(p)
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new().recursive(true).mode(0o700).create(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    }
    put("core/extManifest.mjs", EXT_MANIFEST)?;
    put("main/extHost.mjs", EXT_HOST)?;
    put("main/launch.mjs", LAUNCHER)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tm_core::testing::temp_dir;

    #[test]
    fn candidates_for_every_platform() {
        let c = node_candidates(Some(" /custom/node "), "/a:/b::", "linux", None);
        assert_eq!(c[..3], [PathBuf::from("/custom/node"), PathBuf::from("/a/node"), PathBuf::from("/b/node")]);
        assert_eq!(c.last().unwrap(), Path::new("/usr/bin/node"));
        let w = node_candidates(None, r"C:\Tools;D:\bin", "win32", Some(r"C:\Program Files"));
        assert_eq!(w, [Path::new(r"C:\Tools").join("node.exe"), Path::new(r"D:\bin").join("node.exe"), Path::new(r"C:\Program Files").join("nodejs").join("node.exe")]);
        assert_eq!(node_candidates(None, "", "win32", None).len(), 0);
        let m = node_candidates(None, "", "darwin", None);
        assert_eq!(m, [PathBuf::from("/opt/homebrew/bin/node"), PathBuf::from("/usr/local/bin/node")]);
        assert_eq!(node_candidates(Some("  "), "", "darwin", None).len(), 2, "a blank setting is ignored");
    }

    #[test]
    fn find_node_takes_the_first_existing_file() {
        let present = |p: &Path| p == Path::new("/b/node") || p == Path::new("/usr/bin/node");
        assert_eq!(find_node(None, "/a:/b", "linux", None, present), Some(PathBuf::from("/b/node")));
        assert_eq!(find_node(Some("/missing/node"), "/a:/b", "linux", None, present), Some(PathBuf::from("/b/node")));
        assert_eq!(find_node(None, "", "linux", None, present), Some(PathBuf::from("/usr/bin/node")));
        assert_eq!(find_node(None, "/a", "linux", None, |_| false), None);
    }

    #[test]
    fn node_versions() {
        assert_eq!(parse_node_version("v22.15.0\n"), Some((22, 15)));
        assert_eq!(parse_node_version("22.15.0"), None);
        assert_eq!(parse_node_version("vx.y"), None);
        assert!(version_supported((22, 15)) && version_supported((24, 0)) && !version_supported((22, 14)) && !version_supported((20, 99)));
    }

    #[test]
    fn host_files_are_written_once_and_replaced_when_they_differ() {
        let dir = temp_dir("ext-host").join("host");
        let launcher = write_host_files(&dir).unwrap();
        assert_eq!(launcher, dir.join("main/launch.mjs"));
        assert_eq!(fs::read_to_string(dir.join("main/extHost.mjs")).unwrap(), EXT_HOST);
        assert_eq!(fs::read_to_string(dir.join("core/extManifest.mjs")).unwrap(), EXT_MANIFEST);
        let before = fs::metadata(dir.join("main/extHost.mjs")).unwrap().modified().unwrap();
        write_host_files(&dir).unwrap();
        assert_eq!(fs::metadata(dir.join("main/extHost.mjs")).unwrap().modified().unwrap(), before);
        fs::write(dir.join("main/extHost.mjs"), "tampered").unwrap();
        write_host_files(&dir).unwrap();
        assert_eq!(fs::read_to_string(dir.join("main/extHost.mjs")).unwrap(), EXT_HOST);
        let blocked = temp_dir("ext-host-blocked");
        fs::write(blocked.join("host"), "a file where the folder should be").unwrap();
        assert!(write_host_files(&blocked.join("host")).is_err());
    }

    /// While the JavaScript back end still exists, the embedded copies must be the very files it uses.
    #[test]
    fn embedded_copies_match_the_originals() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        for (copy, original) in [(EXT_HOST, "src/main/extHost.mjs"), (EXT_MANIFEST, "src/core/extManifest.mjs")] {
            if let Ok(text) = fs::read_to_string(root.join(original)) {
                assert_eq!(copy, text, "crates/tm-ext/host/ is out of date with {original}");
            }
        }
    }
}
