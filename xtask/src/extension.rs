//! Packages an extension for the marketplace and builds its index entry. See docs/marketplace/README.md.
use crate::{option, Result};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::io::{Cursor, Read, Write};
use std::path::Path;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, DateTime, System, ZipArchive, ZipWriter};

const USAGE: &str = "cargo xtask extension <ext.zip> --download <https url> [--homepage <url>] [--icon <url>] [--index <index.json>]
cargo xtask extension --pack <folder> --out <ext.zip> --download <https url> [...]";
const MAX_BYTES: u64 = 100 << 20;
const SKIP: [&str; 4] = [".git", "node_modules", ".DS_Store", "Thumbs.db"];

/// The files of a folder by name, without those that do not belong in a package.
fn collect(dir: &Path, prefix: &str, files: &mut Vec<(String, Vec<u8>)>) -> Result<()> {
    let fail = |e: std::io::Error| format!("{}: {e}", dir.display());
    let mut entries = std::fs::read_dir(dir).map_err(fail)?.collect::<std::io::Result<Vec<_>>>().map_err(fail)?;
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let name = e.file_name().into_string().map_err(|n| format!("not a Unicode file name: {n:?}"))?;
        if SKIP.contains(&name.as_str()) {
            continue;
        }
        let (path, name, kind) = (e.path(), format!("{prefix}{name}"), e.file_type().map_err(fail)?);
        if kind.is_symlink() {
            return Err(format!("symbolic links cannot be packaged: {name}"));
        } else if kind.is_dir() {
            collect(&path, &format!("{name}/"), files)?;
        } else if kind.is_file() {
            files.push((name, std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?));
        }
    }
    Ok(())
}

/// A zip that depends only on the names and contents: no times, no attributes, the same system everywhere.
fn zip_files(files: &[(String, Vec<u8>)]) -> Result<Vec<u8>> {
    let options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .compression_level(Some(9))
        .last_modified_time(DateTime::default())
        .system(System::Unix);
    let mut zip = ZipWriter::new(Cursor::new(vec![]));
    for (name, data) in files {
        zip.start_file(name, options).map_err(|e| format!("{name}: {e}"))?;
        zip.write_all(data).map_err(|e| format!("{name}: {e}"))?;
    }
    Ok(zip.finish().map_err(|e| e.to_string())?.into_inner())
}

fn pack(dir: &Path) -> Result<Vec<u8>> {
    let mut files = vec![];
    collect(dir, "", &mut files)?;
    if !files.iter().any(|(name, _)| name == "package.json") {
        return Err(format!("{} has no package.json", dir.display()));
    }
    zip_files(&files)
}

/// package.json from the archive root or from its single top-level folder (the layouts TextMason accepts).
fn manifest(zip: &[u8]) -> Result<Value> {
    let mut zip = ZipArchive::new(Cursor::new(zip)).map_err(|e| format!("not a zip archive: {e}"))?;
    let names = zip.file_names().map(|n| n.map(|n| n.replace('\\', "/"))).collect::<zip::result::ZipResult<Vec<_>>>().map_err(|e| e.to_string())?;
    let top = names.first().and_then(|n| n.split('/').next()).unwrap_or_default();
    let single = names.iter().all(|n| n.split('/').next() == Some(top));
    let inner = format!("{top}/package.json");
    let at = names.iter().position(|n| n == "package.json").or_else(|| names.iter().position(|n| single && *n == inner));
    let at = at.ok_or("package.json not found at the archive root or in its single top-level folder")?;
    let mut text = String::new();
    let file = zip.by_index(at).map_err(|e| format!("package.json: {e}"))?;
    file.take(MAX_BYTES).read_to_string(&mut text).map_err(|e| format!("package.json: {e}"))?;
    serde_json::from_str(&text).map_err(|e| format!("package.json: {e}"))
}

fn https(link: &str, what: &str) -> Result<String> {
    let url = url::Url::parse(link).map_err(|_| format!("{what} is not a valid URL: {link}"))?;
    if url.scheme() == "https" { Ok(link.into()) } else { Err(format!("{what} must be an https:// link: {link}")) }
}

#[derive(Default)]
struct Links {
    download: Option<String>,
    homepage: Option<String>,
    icon: Option<String>,
}

fn entry(zip: &[u8], links: &Links) -> Result<Value> {
    if zip.len() as u64 > MAX_BYTES {
        return Err("the package is larger than 100 MB".into());
    }
    let package = manifest(zip)?;
    let text = |v: &Value| v.as_str().filter(|s| !s.is_empty()).map(String::from);
    let need = |key: &str| text(&package[key]).ok_or(format!("package.json has no {key}"));
    let (name, publisher, version) = (need("name")?, need("publisher")?, need("version")?);
    let engine = package["engines"]["textmason"].as_str().ok_or("package.json has no engines.textmason")?;
    let homepage = links.homepage.clone().or_else(|| text(&package["homepage"])).or_else(|| text(&package["repository"]["url"]));
    let mut entry = json!({
        "id": format!("{publisher}.{name}"),
        "name": text(&package["displayName"]).unwrap_or(name),
        "publisher": publisher,
        "description": text(&package["description"]).unwrap_or_default(),
        "version": version,
        "engines": { "textmason": engine },
        "permissions": package["permissions"].as_array().cloned().unwrap_or_default(),
        "download": https(links.download.as_deref().unwrap_or_default(), "--download")?,
        "sha256": Sha256::digest(zip).iter().map(|b| format!("{b:02x}")).collect::<String>(),
        "size": zip.len(),
        "homepage": https(&homepage.unwrap_or_default(), "--homepage (or \"homepage\" in package.json)")?,
    });
    if let Some(icon) = &links.icon {
        entry["icon"] = https(icon, "--icon")?.into();
    }
    Ok(entry)
}

/// Adds the entry, or replaces the one with its id. The list stays sorted by id, so that pull requests are easy to read.
fn upsert(index: &Value, entry: Value) -> Value {
    let id = |e: &Value| e["id"].as_str().unwrap_or_default().to_string();
    let mut list = index["extensions"].as_array().cloned().unwrap_or_default();
    list.retain(|e| e["id"] != entry["id"]);
    list.push(entry);
    list.sort_by_key(id);
    json!({ "schema": 1, "extensions": list })
}

pub fn run(mut args: Vec<String>) -> Result<()> {
    let mut take = |name: &str| option(&mut args, name);
    let (folder, out, index) = (take("--pack")?, take("--out")?, take("--index")?);
    let links = Links { download: take("--download")?, homepage: take("--homepage")?, icon: take("--icon")? };
    let zip = match (folder, args.as_slice()) {
        (Some(folder), []) => {
            let out = out.ok_or("--pack needs --out <file.zip>")?;
            let zip = pack(Path::new(&folder))?;
            let parent = Path::new(&out).parent().unwrap_or(Path::new(""));
            std::fs::create_dir_all(parent).and_then(|()| std::fs::write(&out, &zip)).map_err(|e| format!("{out}: {e}"))?;
            eprintln!("packaged {folder} -> {out} ({} bytes)", zip.len());
            zip
        }
        (None, [zip]) if out.is_none() && !zip.starts_with("--") => std::fs::read(zip).map_err(|e| format!("{zip}: {e}"))?,
        _ => return Err(USAGE.into()),
    };
    let entry = entry(&zip, &links)?;
    let pretty = |v: &Value| serde_json::to_string_pretty(v).map_err(|e| e.to_string());
    let Some(index) = index else {
        println!("{}", pretty(&entry)?);
        return Ok(());
    };
    let current = match std::fs::read(&index) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| format!("{index}: {e}"))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Value::Null,
        Err(e) => return Err(format!("{index}: {e}")),
    };
    let done = format!("{} {} written to {index}", entry["id"].as_str().unwrap_or_default(), entry["version"].as_str().unwrap_or_default());
    std::fs::write(&index, pretty(&upsert(&current, entry))? + "\n").map_err(|e| format!("{index}: {e}"))?;
    eprintln!("{done}");
    Ok(())
}

#[cfg(test)]
#[path = "extension_tests.rs"]
mod tests;
