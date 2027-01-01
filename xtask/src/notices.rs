//! THIRD_PARTY_NOTICES.md: everything that is linked into the app on any platform, and the spelling dictionary.
use crate::{root, Result};
use serde_json::Value;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fmt::Write;
use std::path::Path;
use std::process::Command;

const FILE: &str = "THIRD_PARTY_NOTICES.md";
const APP: &str = "textmason-native";
const DICTIONARY: &str = "crates/tm-spell/dict/LICENSE-dictionary-en";
/// Permissive licences, and MPL-2.0, which asks only for the source of the library itself.
const ALLOWED: [&str; 18] = [
    "MIT", "MIT-0", "Apache-2.0", "Apache-2.0 WITH LLVM-exception", "BSD-1-Clause", "BSD-2-Clause", "BSD-3-Clause", "ISC", "Zlib",
    "0BSD", "CC0-1.0", "Unlicense", "Unicode-3.0", "Unicode-DFS-2016", "BSL-1.0", "MPL-2.0", "CDLA-Permissive-2.0", "bzip2-1.0.6",
];

/// Whether one of the alternatives of a licence expression consists of allowed licences only.
fn allowed(license: &str) -> bool {
    let plain = license.replace(['(', ')'], "").replace('/', " OR ");
    plain.split(" OR ").any(|alternative| alternative.split(" AND ").all(|l| ALLOWED.contains(&l.trim())))
}

fn is_license_file(name: &str) -> bool {
    let name = name.to_lowercase();
    ["license", "licence", "copying", "notice", "unlicense"].iter().any(|p| name.starts_with(p))
}

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or_default()
}

fn list<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v[key].as_array().map_or(&[], Vec::as_slice)
}

/// The crates from elsewhere that `app` reaches through normal dependencies: no build scripts, tests or macros.
fn crates<'a>(meta: &'a Value, app: &str) -> Result<Vec<&'a Value>> {
    let by_id = |v: &'a [Value]| v.iter().map(|p| (text(p, "id"), p)).collect::<HashMap<_, _>>();
    let (packages, nodes) = (by_id(list(meta, "packages")), by_id(list(&meta["resolve"], "nodes")));
    let is_macro = |p: &Value| list(p, "targets").iter().any(|t| list(t, "kind").iter().any(|k| k == "proc-macro"));
    let start = packages.values().find(|p| text(p, "name") == app && p["source"].is_null()).ok_or(format!("no package {app}"))?;
    let (mut seen, mut open) = (HashSet::new(), vec![text(start, "id")]);
    while let Some(id) = open.pop() {
        let (package, node) = packages.get(id).zip(nodes.get(id)).ok_or(format!("no package {id}"))?;
        if !is_macro(package) && seen.insert(id) {
            let normal = |d: &&Value| list(d, "dep_kinds").iter().any(|k| k["kind"].is_null());
            open.extend(list(node, "deps").iter().filter(normal).map(|d| text(d, "pkg")));
        }
    }
    let mut found: Vec<_> = seen.iter().map(|id| packages[id]).filter(|p| !p["source"].is_null()).collect();
    found.sort_by_key(|p| (text(p, "name"), text(p, "version")));
    Ok(found)
}

fn read(path: &Path) -> Result<String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(String::from_utf8_lossy(&bytes).replace('\r', "").trim_start_matches('\u{feff}').trim().to_string())
}

/// The licence texts of the crates, each once, with the names of the crates that have it.
fn license_texts<'a>(crates: &[&'a Value]) -> Result<Vec<(String, BTreeSet<&'a str>)>> {
    let (mut texts, mut index) = (Vec::<(String, BTreeSet<&str>)>::new(), HashMap::new());
    for p in crates {
        let dir = Path::new(text(p, "manifest_path")).parent().unwrap_or(Path::new(""));
        let entries = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?.flatten().map(|e| e.path());
        let mut files: Vec<_> = entries.filter(|f| f.is_file() && f.file_name().is_some_and(|n| is_license_file(&n.to_string_lossy()))).collect();
        files.sort();
        for file in files {
            let content = read(&file)?;
            let key = content.split_whitespace().collect::<Vec<_>>().join(" ");
            let i = *index.entry(key).or_insert(texts.len());
            if i == texts.len() {
                texts.push((content, BTreeSet::new()));
            }
            texts[i].1.insert(text(p, "name"));
        }
    }
    Ok(texts)
}

/// The file, and a line about what is in it.
fn generate() -> Result<(String, String)> {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let run = Command::new(cargo).args(["metadata", "--format-version", "1", "--locked"]).current_dir(root()).output();
    let run = run.map_err(|e| format!("cargo metadata: {e}"))?;
    if !run.status.success() {
        return Err(format!("cargo metadata: {}", String::from_utf8_lossy(&run.stderr)));
    }
    let meta = serde_json::from_slice(&run.stdout).map_err(|e| format!("cargo metadata: {e}"))?;
    let crates = crates(&meta, APP)?;
    let line = |p: &Value| format!("{} {}: {}", text(p, "name"), text(p, "version"), p["license"]);
    let bad: Vec<_> = crates.iter().filter(|p| !allowed(text(p, "license"))).map(|p| line(p)).collect();
    if !bad.is_empty() {
        return Err(format!("Licenses to review:\n  {}", bad.join("\n  ")));
    }

    let mut out = format!(
        "# Third-Party Notices\n\nTextMason is original software. It includes the third-party components below.\n\n\
         # Spelling dictionary\n\n## dictionary-en\n\n```\n{}\n```\n\n\
         # Rust libraries\n\nSource code of every crate, including those under MPL-2.0, is available from https://crates.io.\n\n\
         | Crate | Version | License |\n|---|---|---|\n",
        read(&root().join(DICTIONARY))?
    );
    for p in &crates {
        let (name, version) = (text(p, "name"), text(p, "version"));
        let _ = writeln!(out, "| [{name}](https://crates.io/crates/{name}/{version}) | {version} | {} |", text(p, "license"));
    }
    out += "\n## License texts\n\n";
    let texts = license_texts(&crates)?;
    for (text, used) in &texts {
        let _ = write!(out, "### {}\n\n~~~\n{text}\n~~~\n\n", used.iter().copied().collect::<Vec<_>>().join(", "));
    }
    let summary = format!("{} crates, {} license texts, {} KB", crates.len(), texts.len(), out.len() / 1024);
    Ok((out, summary))
}

/// Writes the file, or with `check` only compares it.
pub fn notices(check: bool) -> Result<()> {
    let (new, summary) = generate()?;
    let file = root().join(FILE);
    if !check {
        std::fs::write(&file, new).map_err(|e| format!("{FILE}: {e}"))?;
        println!("Wrote {FILE}: {summary}");
    } else if same(&std::fs::read_to_string(&file).map_err(|e| format!("{FILE}: {e}"))?, &new) {
        println!("ok   {FILE}: {summary}");
    } else {
        return Err(format!("{FILE} is out of date: run `cargo xtask notices`"));
    }
    Ok(())
}

/// Git may have changed the line endings.
fn same(a: &str, b: &str) -> bool {
    a.replace('\r', "") == b.replace('\r', "")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn licence_expressions() {
        for ok in ["MIT", "MIT/Apache-2.0", "GPL-3.0 OR MIT", "(MIT OR Apache-2.0) AND Unicode-3.0", "Apache-2.0 WITH LLVM-exception"] {
            assert!(allowed(ok), "{ok}");
        }
        for bad in ["", "GPL-3.0", "MIT AND GPL-3.0", "LGPL-2.1 OR GPL-2.0", "MITX"] {
            assert!(!allowed(bad), "{bad}");
        }
        assert!(is_license_file("LICENSE-MIT") && is_license_file("Copying") && !is_license_file("README.md"));
        assert!(same("a\r\nb\r\n", "a\nb\n") && !same("a\nb", "a\nc"));
    }

    #[test]
    fn follows_normal_dependencies_only() {
        let package = |name: &str, kind: &str, source: Value| json!({ "id": name, "name": name, "version": "1.0.0", "source": source, "targets": [{ "kind": [kind] }] });
        let dep = |to: &str, kind: Value| json!({ "pkg": to, "dep_kinds": [{ "kind": kind }] });
        let node = |id: &str, deps: Vec<Value>| json!({ "id": id, "deps": deps });
        let meta = json!({
            "packages": [package("app", "bin", json!(null)), package("own", "lib", json!(null)), package("z", "lib", json!("r")), package("a", "lib", json!("r")),
                package("derive", "proc-macro", json!("r")), package("syn", "lib", json!("r")), package("cc", "lib", json!("r")), package("tests", "lib", json!("r"))],
            "resolve": { "nodes": [
                node("app", vec![dep("own", json!(null)), dep("derive", json!(null)), dep("cc", json!("build")), dep("tests", json!("dev"))]),
                node("own", vec![dep("z", json!(null))]), node("z", vec![dep("a", json!(null))]), node("a", vec![dep("z", json!(null))]),
                node("derive", vec![dep("syn", json!(null))]), node("syn", vec![]), node("cc", vec![]), node("tests", vec![])] }
        });
        let names: Vec<_> = crates(&meta, "app").unwrap().iter().map(|p| text(p, "name")).collect();
        assert_eq!(names, ["a", "z"]);
        assert!(crates(&meta, "missing").is_err());
    }

    #[test]
    fn identical_texts_are_printed_once() {
        let dir = std::env::temp_dir().join(format!("xtask-notices-{}", std::process::id()));
        for (name, license) in [("a", "Some  text\r\nhere"), ("b", "Some text here\n"), ("c", "Other")] {
            std::fs::create_dir_all(dir.join(name)).unwrap();
            std::fs::write(dir.join(name).join("LICENSE"), license).unwrap();
        }
        let package = |n: &str| json!({ "name": n, "manifest_path": dir.join(n).join("Cargo.toml") });
        let all = [package("a"), package("b"), package("c")];
        let texts = license_texts(&all.iter().collect::<Vec<_>>()).unwrap();
        assert_eq!(texts, [("Some  text\nhere".to_string(), BTreeSet::from(["a", "b"])), ("Other".to_string(), BTreeSet::from(["c"]))]);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
