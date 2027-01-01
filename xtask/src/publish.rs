//! Keeps the newest installers in releases/<version>/. A file replaces only its own counterpart of any version, so one
//! system's installers can be published while another's are still being built.
use crate::{check, Result};
use std::path::Path;
use std::process::Command;

/// Whether `name` is the same installer as `new` in some version: TextMason_0.3.0_amd64.deb for TextMason_0.4.0_amd64.deb.
fn counterpart(name: &str, new: &str, version: &str) -> bool {
    let Some((before, after)) = new.split_once(version) else { return false };
    let number = name.strip_prefix(before).and_then(|n| n.strip_suffix(after));
    number.is_some_and(|n| n.split('.').count() == 3 && n.split('.').all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit())))
}

/// Copies the installers and returns their names.
fn replace(releases: &Path, from: &Path, version: &str) -> Result<Vec<String>> {
    let text = |e: std::io::Error| e.to_string();
    let list = check::installers(from)?;
    if list.is_empty() {
        return Err(format!("no installers in {}", from.display()));
    }
    let names: Vec<String> = list.iter().filter_map(|p| Some(p.file_name()?.to_string_lossy().into_owned())).collect();
    if let Some(odd) = names.iter().find(|n| !n.contains(version)) {
        return Err(format!("{odd} is not of version {version}"));
    }
    let dir = releases.join(version);
    std::fs::create_dir_all(&dir).map_err(text)?;
    for (file, name) in list.iter().zip(&names) {
        for v in std::fs::read_dir(releases).map_err(text)?.flatten().filter(|v| v.path().is_dir()) {
            for old in std::fs::read_dir(v.path()).map_err(text)?.flatten() {
                if counterpart(&old.file_name().to_string_lossy(), name, version) {
                    std::fs::remove_file(old.path()).map_err(text)?;
                }
            }
        }
        std::fs::copy(file, dir.join(name)).map_err(text)?;
    }
    Ok(names)
}

pub fn publish(root: &Path, from: &Path, version: &str) -> Result<()> {
    for name in replace(&root.join("releases"), from, version)? {
        println!("releases/{version}/{name}");
    }
    let status = Command::new("git").args(["add", "-A", "releases"]).current_dir(root).status().map_err(|e| format!("git: {e}"))?;
    if status.success() { Ok(()) } else { Err("git add failed".into()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replaces_only_the_same_kind_of_installer() {
        assert!(counterpart("TextMason_0.3.0_amd64.deb", "TextMason_0.4.0_amd64.deb", "0.4.0"));
        assert!(!counterpart("TextMason_0.3.0_x64.dmg", "TextMason_0.4.0_aarch64.dmg", "0.4.0"));
        assert!(!counterpart("TextMason_0.3.0_x64-setup.exe", "TextMason_0.4.0_x64.dmg", "0.4.0"));

        let dir = std::env::temp_dir().join(format!("xtask-publish-{}", std::process::id()));
        let (releases, new) = (dir.join("releases"), dir.join("new").join("deb"));
        std::fs::create_dir_all(releases.join("0.3.0")).unwrap();
        std::fs::create_dir_all(&new).unwrap();
        for f in ["TextMason_0.3.0_amd64.deb", "TextMason_0.3.0_x64.dmg"] {
            std::fs::write(releases.join("0.3.0").join(f), "old").unwrap();
        }
        std::fs::write(new.join("TextMason_0.4.0_amd64.deb"), "new").unwrap();
        std::fs::write(new.join("control.tar.gz"), "leftover of the packager").unwrap();
        assert_eq!(replace(&releases, &dir.join("new"), "0.4.0").unwrap(), ["TextMason_0.4.0_amd64.deb"]);
        assert!(releases.join("0.4.0/TextMason_0.4.0_amd64.deb").is_file());
        assert!(!releases.join("0.3.0/TextMason_0.3.0_amd64.deb").exists());
        assert!(releases.join("0.3.0/TextMason_0.3.0_x64.dmg").is_file(), "the Mac version is not ready yet");
        assert!(replace(&releases, &dir.join("new"), "0.5.0").is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
