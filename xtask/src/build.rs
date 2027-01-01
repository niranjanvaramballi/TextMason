//! The release build of the app, without traces of the machine it was built on.
use crate::{root, Result};
use std::path::{Path, PathBuf};
use std::process::Command;

const PACKAGE: &str = "textmason-native";
/// As in the Tauri app: the Intel version runs on macOS 10.15, Apple Silicon starts at 11 anyway.
pub const MIN_MACOS: &str = "10.15";

pub fn host_triple() -> Result<String> {
    let out = Command::new("rustc").arg("-vV").output().map_err(|e| format!("rustc: {e}"))?;
    let text = String::from_utf8_lossy(&out.stdout);
    text.lines().find_map(|l| l.strip_prefix("host: ")).map(String::from).ok_or_else(|| "rustc did not name its host".into())
}

pub fn target_dir() -> PathBuf {
    std::env::var_os("CARGO_TARGET_DIR").map_or_else(|| root().join("target"), |d| root().join(d))
}

/// Apple's shader compiler writes the folder it works in into the program, and nothing can remap that. So Mac builds happen
/// in a folder that says nothing about the machine.
const NEUTRAL: &str = "/tmp/textmason-build";

pub fn executable(target: &str) -> PathBuf {
    target_dir().join(target).join("release").join(if target.contains("windows") { format!("{PACKAGE}.exe") } else { PACKAGE.into() })
}

pub fn cargo_home() -> PathBuf {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from).unwrap_or_default();
    std::env::var_os("CARGO_HOME").map_or_else(|| home.join(".cargo"), PathBuf::from)
}

/// Every folder with sources of the build; panic messages would show them.
fn source_folders() -> Vec<PathBuf> {
    let mut list = vec![cargo_home(), root(), target_dir(), NEUTRAL.into()];
    let registries = std::fs::read_dir(cargo_home().join("registry").join("src")).into_iter().flatten().flatten().map(|e| e.path());
    // rustc uses the last prefix that fits, so the longest come last
    list.extend(registries);
    list
}

fn rust_flags(target: &str, given: &str, folders: &[PathBuf]) -> Vec<String> {
    let mut flags: Vec<String> = given.split_whitespace().map(String::from).collect();
    if target.contains("msvc") {
        // a fresh Windows has no Visual C++ runtime
        flags.push("-Ctarget-feature=+crt-static".into());
    }
    flags.extend(folders.iter().map(|f| format!("--remap-path-prefix={}=", f.display())));
    flags
}

pub fn build(target: &str) -> Result<()> {
    // downloaded first, so that the folder of the registry has its final name
    cargo(&["fetch", "--locked", "--target", target], target, &[])?;
    let given = std::env::var("RUSTFLAGS").unwrap_or_default();
    let folders = source_folders();
    // C sources (tree-sitter, ring) name their files in assertions
    let c_flags: Vec<String> = if target.contains("msvc") { vec![] } else { folders.iter().map(|f| format!("-ffile-prefix-map={}/=", f.display())).collect() };
    let env = [
        // unlike RUSTFLAGS this allows spaces in paths
        ("CARGO_ENCODED_RUSTFLAGS", rust_flags(target, &given, &folders).join("\x1f")),
        ("CFLAGS", format!("{} {}", std::env::var("CFLAGS").unwrap_or_default(), c_flags.join(" ")).trim().to_string()),
        ("MACOSX_DEPLOYMENT_TARGET", MIN_MACOS.to_string()),
    ];
    let mut env = env.to_vec();
    if target.contains("apple") {
        env.push(("CARGO_TARGET_DIR", NEUTRAL.into()));
    }
    cargo(&["build", "--release", "--locked", "-p", PACKAGE, "--bin", PACKAGE, "--target", target], target, &env)?;
    if target.contains("apple") {
        let (from, to) = (Path::new(NEUTRAL).join(target).join("release").join(PACKAGE), executable(target));
        std::fs::create_dir_all(to.parent().unwrap_or(Path::new("."))).and_then(|()| std::fs::copy(&from, &to)).map_err(|e| format!("{} to {}: {e}", from.display(), to.display()))?;
    }
    Ok(())
}

fn cargo(args: &[&str], target: &str, env: &[(&str, String)]) -> Result<()> {
    let status = Command::new("cargo").args(args).envs(env.iter().map(|(k, v)| (k, v))).current_dir(root()).status().map_err(|e| format!("cargo: {e}"))?;
    if status.success() { Ok(()) } else { Err(format!("cargo {} failed for {target}", args[0])) }
}

/// The newest C library a Linux executable asks for, like "2.35": packages must not install where it cannot start.
pub fn glibc(exe: &Path) -> Result<String> {
    let bytes = std::fs::read(exe).map_err(|e| format!("{}: {e}", exe.display()))?;
    newest_glibc(&bytes).ok_or_else(|| format!("{} names no C library version", exe.display()))
}

fn newest_glibc(bytes: &[u8]) -> Option<String> {
    const NAME: &[u8] = b"GLIBC_2.";
    let minor = bytes.windows(NAME.len()).enumerate().filter(|(_, w)| *w == NAME).filter_map(|(i, _)| {
        let digits: String = bytes[i + NAME.len()..].iter().take_while(|b| b.is_ascii_digit()).map(|b| *b as char).collect();
        digits.parse::<u32>().ok()
    });
    minor.max().map(|m| format!("2.{m}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flags_keep_what_was_given_and_hide_folders() {
        let f = rust_flags("x86_64-pc-windows-msvc", "-Aunused -Zx", &[PathBuf::from("/my home/.cargo")]);
        assert_eq!(f, ["-Aunused", "-Zx", "-Ctarget-feature=+crt-static", "--remap-path-prefix=/my home/.cargo="]);
        assert!(rust_flags("x86_64-unknown-linux-gnu", "", &[]).is_empty());
    }

    #[test]
    fn newest_c_library() {
        assert_eq!(newest_glibc(b"\0GLIBC_2.4\0GLIBC_2.35\0GLIBC_2.17\0GLIBC_PRIVATE").as_deref(), Some("2.35"));
        assert_eq!(newest_glibc(b"nothing"), None);
    }
}
