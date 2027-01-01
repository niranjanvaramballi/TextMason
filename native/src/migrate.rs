//! First run after the Electron version: brings its settings, unsaved files and backups into this version's folder.
//! The old folder is only read, nothing that already exists here is overwritten, and it happens once.
//! Extensions are left out on purpose: they are reinstalled so their permissions are confirmed again.
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// The folder the Electron version kept its data in, for a platform ("win32", "darwin", "linux").
pub fn electron_dir(platform: &str, env: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    let var = |k: &str| env(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    let base = match platform {
        "win32" => var("APPDATA")?,
        "darwin" => var("HOME")?.join("Library").join("Application Support"),
        _ => var("XDG_CONFIG_HOME").filter(|p| p.is_absolute()).or_else(|| var("HOME").map(|h| h.join(".config")))?,
    };
    Some(base.join("TextMason"))
}

/// Run before anything reads settings. A portable copy keeps to its own folder.
pub fn on_start(user_data: &Path) {
    let portable = std::env::current_exe().ok().and_then(|e| crate::host::portable_data_dir(&e, Path::is_file)).is_some();
    if portable {
        return;
    }
    if let Some(old) = electron_dir(tm_core::platform(), |k| std::env::var(k).ok()) {
        from_electron(&old, user_data);
    }
}

/// What the Electron version kept in its folder and this version reads in the same format.
const ITEMS: [&str; 5] = ["User", "HotExit", "Backups", "spelling.json", "workspace-trust.json"];
const MARKER: &str = "migrated-from-electron";

/// Copies a file or folder. Links are skipped, so nothing outside the old folder can be pulled in.
fn copy_tree(from: &Path, to: &Path) -> io::Result<()> {
    let kind = fs::symlink_metadata(from)?.file_type();
    if kind.is_file() {
        fs::copy(from, to)?;
    } else if kind.is_dir() {
        fs::create_dir_all(to)?;
        for e in fs::read_dir(from)? {
            let e = e?;
            copy_tree(&e.path(), &to.join(e.file_name()))?;
        }
    }
    Ok(())
}

/// Copies next to the target first and then renames, so an interrupted copy never looks like a finished one.
fn copy_item(old: &Path, new: &Path, name: &str) -> io::Result<bool> {
    let (from, to) = (old.join(name), new.join(name));
    let real = fs::symlink_metadata(&from).is_ok_and(|m| m.is_file() || m.is_dir());
    if !real || to.exists() {
        return Ok(false);
    }
    let tmp = new.join(format!("{name}.migrating"));
    if tmp.is_dir() { fs::remove_dir_all(&tmp)?; } else if tmp.exists() { fs::remove_file(&tmp)?; }
    copy_tree(&from, &tmp)?;
    fs::rename(&tmp, &to)?;
    Ok(true)
}

/// Returns the items copied. An item that fails is reported and retried on the next start.
pub fn from_electron(old: &Path, new: &Path) -> Vec<&'static str> {
    if !old.is_dir() || new.join(MARKER).exists() {
        return vec![];
    }
    let (mut copied, mut failed) = (vec![], false);
    for name in ITEMS {
        match copy_item(old, new, name) {
            Ok(true) => copied.push(name),
            Ok(false) => {}
            Err(e) => { failed = true; eprintln!("Could not bring over {name} from the previous version: {e}"); }
        }
    }
    if !failed {
        let _ = fs::write(new.join(MARKER), "");
    }
    copied
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dirs(name: &str) -> (std::path::PathBuf, std::path::PathBuf) {
        let d = tm_core::testing::temp_dir(name);
        let (old, new) = (d.join("TextMason"), d.join("com.textmason.app"));
        fs::create_dir_all(old.join("User").join("templates")).unwrap();
        fs::create_dir_all(old.join("HotExit")).unwrap();
        fs::create_dir_all(&new).unwrap();
        fs::write(old.join("User").join("settings.json"), "old").unwrap();
        fs::write(old.join("User").join("templates").join("a.txt"), "t").unwrap();
        fs::write(old.join("HotExit").join("draft.json"), "unsaved").unwrap();
        (old, new)
    }

    #[test]
    fn the_old_folder_per_platform() {
        let env = |pairs: &'static [(&'static str, &'static str)]| move |k: &str| pairs.iter().find(|(n, _)| *n == k).map(|(_, v)| v.to_string());
        assert_eq!(electron_dir("win32", env(&[("APPDATA", "C:\\r")])), Some(PathBuf::from("C:\\r").join("TextMason")));
        assert_eq!(electron_dir("darwin", env(&[("HOME", "/Users/a")])), Some(PathBuf::from("/Users/a/Library/Application Support/TextMason")));
        assert_eq!(electron_dir("linux", env(&[("HOME", "/home/a"), ("XDG_CONFIG_HOME", "rel")])), Some(PathBuf::from("/home/a/.config/TextMason")));
        #[cfg(not(windows))]
        assert_eq!(electron_dir("linux", env(&[("HOME", "/home/a"), ("XDG_CONFIG_HOME", "/x")])), Some(PathBuf::from("/x/TextMason")));
        assert_eq!(electron_dir("win32", env(&[])), None);
    }

    #[test]
    fn copies_once_and_leaves_the_old_folder_alone() {
        let (old, new) = dirs("migrate-once");
        assert_eq!(from_electron(&old, &new), ["User", "HotExit"]);
        assert_eq!(fs::read_to_string(new.join("User").join("templates").join("a.txt")).unwrap(), "t");
        assert_eq!(fs::read_to_string(new.join("HotExit").join("draft.json")).unwrap(), "unsaved");
        assert_eq!(fs::read_to_string(old.join("User").join("settings.json")).unwrap(), "old");
        // something the user deletes later must not come back
        fs::remove_dir_all(new.join("HotExit")).unwrap();
        assert!(from_electron(&old, &new).is_empty());
        assert!(!new.join("HotExit").exists());
    }

    #[test]
    fn never_overwrites_and_cleans_up_an_interrupted_copy() {
        let (old, new) = dirs("migrate-keep");
        fs::create_dir_all(new.join("User")).unwrap();
        fs::write(new.join("User").join("settings.json"), "new").unwrap();
        fs::create_dir_all(new.join("HotExit.migrating")).unwrap();
        fs::write(new.join("HotExit.migrating").join("half.json"), "x").unwrap();
        assert_eq!(from_electron(&old, &new), ["HotExit"]);
        assert_eq!(fs::read_to_string(new.join("User").join("settings.json")).unwrap(), "new");
        assert!(!new.join("HotExit").join("half.json").exists());
    }

    #[test]
    fn no_old_version_means_nothing_happens() {
        let (old, new) = dirs("migrate-none");
        assert!(from_electron(&old.join("missing"), &new).is_empty());
        assert!(!new.join(MARKER).exists());
    }

    #[test]
    fn links_are_not_followed() {
        let (old, new) = dirs("migrate-links");
        let elsewhere = tm_core::testing::temp_dir("migrate-elsewhere");
        tm_core::testing::link_dir(&elsewhere, &old.join("User").join("etc"));
        tm_core::testing::link_dir(&elsewhere, &old.join("Backups"));
        assert_eq!(from_electron(&old, &new), ["User", "HotExit"]);
        assert!(!new.join("User").join("etc").exists() && !new.join("Backups").exists());
    }

    #[test]
    fn a_failed_item_is_retried_next_time() {
        let (old, new) = dirs("migrate-retry");
        // a file where the folder should be makes every copy fail, so no marker is left
        let target = new.join("blocked");
        fs::write(&target, "").unwrap();
        assert!(from_electron(&old, &target).is_empty());
        fs::remove_file(&target).unwrap();
        fs::create_dir_all(&target).unwrap();
        assert_eq!(from_electron(&old, &target), ["User", "HotExit"]);
    }
}
