//! What must hold for everything that is shipped.
use crate::{build, root, Result};
use std::path::{Path, PathBuf};

const LIMIT: u64 = 50 << 20;
const INSTALLERS: [&str; 6] = ["exe", "msi", "dmg", "deb", "rpm", "zip"];
/// Printed by test builds of the native app (native/src/main.rs).
const TEST_BUILD: &str = "TEXTMASON_TEST_SUPPORT";
/// Test code: the marker above, the test programs of the native app and the driver of the Tauri app.
const TEST_CODE: [&str; 4] = [TEST_BUILD, "native-fake-", "TEXTMASON_UAT", "tm_uat_reply"];
/// A Windows without the Visual C++ runtime cannot start a program that needs it.
const RUNTIME: [&str; 2] = ["VCRUNTIME140", "MSVCP140"];

fn contains(bytes: &[u8], text: &str) -> bool {
    bytes.windows(text.len()).any(|w| w.eq_ignore_ascii_case(text.as_bytes()))
}

/// What a shipped executable must not contain, of `folders` and the lists above.
fn findings(bytes: &[u8], folders: &[PathBuf]) -> Vec<String> {
    let test = TEST_CODE.iter().filter(|t| contains(bytes, t)).map(|t| format!("test code: {t}"));
    let runtime = RUNTIME.iter().filter(|t| contains(bytes, t)).map(|t| format!("needs the Visual C++ runtime: {t}"));
    let paths = folders.iter().map(|f| f.to_string_lossy().into_owned()).chain([".cargo/registry".into(), ".cargo\\registry".into()]);
    let paths = paths.filter(|p| contains(bytes, p)).map(|p| format!("path of the build machine: {p}"));
    test.chain(runtime).chain(paths).collect()
}

fn read(file: &Path) -> Result<Vec<u8>> {
    std::fs::read(file).map_err(|e| format!("{}: {e}", file.display()))
}

fn size_line(file: &Path) -> Result<(bool, String)> {
    let size = std::fs::metadata(file).map_err(|e| format!("{}: {e}", file.display()))?.len();
    let ok = size < LIMIT;
    Ok((ok, format!("{} {:6.1} MB  {}", if ok { "ok  " } else { "FAIL" }, size as f64 / 1048576.0, file.display())))
}

pub fn executable(exe: &Path) -> Result<()> {
    let found = findings(&read(exe)?, &[build::cargo_home(), root(), build::target_dir()]);
    if !found.is_empty() {
        return Err(format!("FAIL {}\n  {}", exe.display(), found.join("\n  ")));
    }
    let (ok, line) = size_line(exe)?;
    println!("{line}");
    if ok { Ok(()) } else { Err("the executable must be under 50 MB".into()) }
}

/// Proves that [`executable`] can see test code.
pub fn is_test_build(exe: &Path) -> Result<()> {
    if contains(&read(exe)?, TEST_BUILD) {
        println!("ok   {} is a test build", exe.display());
        return Ok(());
    }
    Err(format!("{} is not a test build", exe.display()))
}

/// All installers below a folder.
pub fn installers(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut found = vec![];
    for e in std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?.flatten() {
        let p = e.path();
        if p.is_dir() {
            found.extend(installers(&p)?);
        } else if p.extension().is_some_and(|x| INSTALLERS.iter().any(|i| x.eq_ignore_ascii_case(i))) {
            found.push(p);
        }
    }
    found.sort();
    Ok(found)
}

pub fn sizes(dir: &Path) -> Result<()> {
    let list = installers(dir)?;
    if list.is_empty() {
        return Err(format!("no installers in {}", dir.display()));
    }
    let mut fits = true;
    for f in &list {
        let (ok, line) = size_line(f)?;
        println!("{line}");
        fits &= ok;
    }
    if fits { Ok(()) } else { Err("every installer must be under 50 MB".into()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_test_code_paths_and_runtime() {
        assert!(findings(b"a normal program", &["/home/me/src".into()]).is_empty());
        let bad = b"..textmason_uat..vcruntime140.dll../home/me/src/x.rs..C:\\Users\\r\\.cargo\\registry\\src";
        let all = findings(bad, &["/home/me/src".into()]);
        assert_eq!(all.len(), 4, "{all:?}");
    }
}
