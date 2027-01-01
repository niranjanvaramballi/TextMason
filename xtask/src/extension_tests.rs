use super::*;
use crate::root;
use std::path::PathBuf;

fn sample(name: &str) -> PathBuf {
    root().join("docs/examples/extensions").join(name)
}

fn links() -> Links {
    Links { download: Some("https://example.com/x.zip".into()), homepage: Some("https://example.com".into()), icon: None }
}

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("xtask-extension-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn files(list: &[(&str, &str)]) -> Vec<u8> {
    zip_files(&list.iter().map(|(n, d)| (n.to_string(), d.as_bytes().to_vec())).collect::<Vec<_>>()).unwrap()
}

fn json_file(path: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

fn cli(args: &[&str]) -> Result<()> {
    run(args.iter().map(|a| a.to_string()).collect())
}

/// The error of a result that must be one.
fn error<T>(r: Result<T>) -> String {
    r.err().expect("an error")
}

#[test]
fn packing_is_reproducible_and_keeps_only_the_files_of_the_extension() {
    let dir = temp("pack");
    assert!(error(pack(&dir)).contains("no package.json"));
    assert!(pack(&dir.join("missing")).is_err());
    for f in ["package.json", "b.js", "a/z.js", "node_modules/x/index.js", ".git/HEAD", "a/.DS_Store"] {
        std::fs::create_dir_all(dir.join(f).parent().unwrap()).unwrap();
        std::fs::write(dir.join(f), "{}").unwrap();
    }
    let first = pack(&dir).unwrap();
    std::fs::File::options().write(true).open(dir.join("b.js")).unwrap().set_modified(std::time::UNIX_EPOCH).unwrap();
    assert_eq!(first, pack(&dir).unwrap(), "file times do not matter");
    let zip = ZipArchive::new(Cursor::new(&first)).unwrap();
    assert_eq!(zip.file_names().map(|n| n.unwrap().into_owned()).collect::<Vec<_>>(), ["a/z.js", "b.js", "package.json"]);
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("/etc/hosts", dir.join("a/link")).unwrap();
        assert!(error(pack(&dir)).contains("symbolic links cannot be packaged: a/link"));
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn entry_reads_the_manifest_and_insists_on_https() {
    let zip = pack(&sample("toml-language")).unwrap();
    let icon = |i: &str| Links { icon: Some(i.into()), ..links() };
    let e = entry(&zip, &icon("https://example.com/i.png")).unwrap();
    assert_eq!((&e["id"], &e["name"]), (&json!("textmason-samples.toml-language"), &json!("TOML Language")));
    assert_eq!((&e["engines"], &e["permissions"]), (&json!({ "textmason": ">=0.1.0 <1" }), &json!([])));
    assert_eq!((&e["size"], &e["icon"]), (&json!(zip.len()), &json!("https://example.com/i.png")));
    assert!(error(entry(&zip, &Links { download: Some("http://example.com/x.zip".into()), ..links() })).contains("--download must be an https"));
    assert!(error(entry(&zip, &Links { homepage: None, ..links() })).contains("--homepage"));
    assert!(error(entry(&zip, &icon("nope"))).contains("--icon is not a valid URL"));
    assert!(error(entry(b"not a zip at all, just some bytes here", &links())).contains("not a zip"));
    assert!(error(entry(&vec![0; MAX_BYTES as usize + 1], &links())).contains("100 MB"));
    assert!(error(entry(&files(&[("package.json", r#"{"name":"n","publisher":"p"}"#)]), &links())).contains("no version"));
    assert!(error(entry(&files(&[("package.json", r#"{"name":"n","publisher":"p","version":"1.0.0"}"#)]), &links())).contains("no engines.textmason"));
}

#[test]
fn the_manifest_is_at_the_root_or_in_the_only_folder() {
    let package = r#"{"name":"n"}"#;
    assert_eq!(manifest(&files(&[("ext/package.json", package), ("ext/a.js", "x")])).unwrap()["name"], "n");
    assert!(error(manifest(&files(&[("a/package.json", package), ("b/x", package)]))).contains("package.json not found"));
    let mut odd = files(&[("package.json", package)]);
    let central = odd.windows(4).position(|w| w == b"PK\x01\x02").unwrap();
    (odd[8], odd[central + 10]) = (99, 99); // the compression method, in both headers
    assert!(manifest(&odd).is_err());
}

#[test]
fn upsert_replaces_by_id_and_sorts() {
    let ids = |v: &Value| v["extensions"].as_array().unwrap().iter().map(|e| format!("{} {}", e["id"].as_str().unwrap(), e["version"])).collect::<Vec<_>>();
    let index = upsert(&json!({ "schema": 1, "extensions": [{ "id": "b.x", "version": 1 }, { "id": "c.x", "version": 1 }] }), json!({ "id": "b.x", "version": 2 }));
    assert_eq!(ids(&index), ["b.x 2", "c.x 1"]);
    assert_eq!(ids(&upsert(&Value::Null, json!({ "id": "a.a", "version": 1 }))), ["a.a 1"]);
    assert_eq!(ids(&upsert(&index, json!({ "id": "a.z", "version": 1 }))), ["a.z 1", "b.x 2", "c.x 1"]);
}

#[test]
fn the_command_packs_and_writes_the_index() {
    let dir = temp("cli");
    let path = |f: &str| dir.join(f).to_string_lossy().into_owned();
    let (folder, out, index, again) = (sample("word-count-plus").to_string_lossy().into_owned(), path("new/w.zip"), path("index.json"), path("again.json"));
    let urls = ["--download", "https://example.com/x.zip", "--homepage", "https://example.com"];
    cli(&[&["--pack", &folder, "--out", &out, "--index", &index], &urls[..]].concat()).unwrap();
    cli(&[&[out.as_str(), "--index", &again], &urls[..]].concat()).unwrap();
    assert_eq!(json_file(Path::new(&index)), json_file(Path::new(&again)));
    assert_eq!(json_file(Path::new(&index))["extensions"][0], entry(&std::fs::read(&out).unwrap(), &links()).unwrap());
    assert!(error(cli(&[&out, "--download"])).contains("needs a value"));
    assert!(error(cli(&[&out, "--download", "--index", &index])).contains("needs a value"));
    assert!(error(cli(&["--pack", &folder])).contains("--out"));
    assert!(error(cli(&[])).contains("cargo xtask extension") && cli(&[&out, "--typo", "x"]).is_err());
    std::fs::remove_dir_all(dir).unwrap();
}

/// What `v` breaks of a JSON Schema. Knows only the keywords of index.schema.json and panics on others.
fn violations(schema: &Value, root: &Value, v: &Value, at: &str) -> Vec<String> {
    let mut bad = vec![];
    for (key, rule) in schema.as_object().unwrap() {
        let length = v.as_str().map(|s| s.chars().count() as u64);
        let ok = match key.as_str() {
            "$schema" | "$id" | "$defs" | "title" | "description" => true,
            "type" => match rule.as_str().unwrap() {
                "object" => v.is_object(),
                "array" => v.is_array(),
                "string" => v.is_string(),
                "integer" => v.is_u64() || v.is_i64(),
                other => panic!("type {other}"),
            },
            "const" => v == rule,
            "enum" => rule.as_array().unwrap().contains(v),
            "required" => rule.as_array().unwrap().iter().all(|k| v.get(k.as_str().unwrap()).is_some()),
            "pattern" => v.as_str().is_none_or(|s| regex::Regex::new(rule.as_str().unwrap()).unwrap().is_match(s)),
            "minLength" => length.is_none_or(|n| n >= rule.as_u64().unwrap()),
            "minimum" => v.as_f64().is_none_or(|n| n >= rule.as_f64().unwrap()),
            "maximum" => v.as_f64().is_none_or(|n| n <= rule.as_f64().unwrap()),
            "uniqueItems" => v.as_array().is_none_or(|a| a.iter().enumerate().all(|(i, x)| !a[..i].contains(x))),
            "$ref" => {
                bad.extend(violations(root.pointer(&rule.as_str().unwrap()[1..]).unwrap(), root, v, at));
                true
            }
            "properties" => {
                let present = rule.as_object().unwrap().iter().filter_map(|(k, s)| Some((k, s, v.get(k)?)));
                bad.extend(present.flat_map(|(k, s, v)| violations(s, root, v, &format!("{at}/{k}"))));
                true
            }
            "items" => {
                bad.extend(v.as_array().into_iter().flatten().enumerate().flat_map(|(i, v)| violations(rule, root, v, &format!("{at}/{i}"))));
                true
            }
            other => panic!("unknown keyword {other}"),
        };
        if !ok {
            bad.push(format!("{at}: {key}"));
        }
    }
    bad
}

/// The example index, its packages, the samples they are made from and the schema agree.
#[test]
fn the_published_example_is_consistent() {
    let market = root().join("docs/marketplace");
    let index = json_file(&market.join("index.example.json"));
    let list = index["extensions"].as_array().unwrap();
    assert_eq!(list.len(), std::fs::read_dir(market.join("dist")).unwrap().count());
    for e in list {
        let text = |key: &str| e[key].as_str().unwrap().to_string();
        let zip = std::fs::read(market.join("dist").join(text("download").rsplit('/').next().unwrap())).unwrap();
        let links = Links { download: Some(text("download")), homepage: Some(text("homepage")), icon: None };
        assert_eq!(*e, entry(&zip, &links).unwrap());
        assert!(zip == pack(&sample(text("id").split_once('.').unwrap().1)).unwrap(), "{} is not up to date with the sample", text("id"));
    }
    let schema = json_file(&market.join("index.schema.json"));
    assert_eq!(violations(&schema, &schema, &index, ""), [""; 0]);
    let mut bad = index.clone();
    bad["extensions"][0]["download"] = "http://example.com/x.zip".into();
    bad["extensions"][1]["size"] = 0.into();
    bad["extensions"][1].as_object_mut().unwrap().remove("homepage");
    let mut found = violations(&schema, &schema, &bad, "");
    found.sort();
    assert_eq!(found, ["/extensions/0/download: pattern", "/extensions/1/size: minimum", "/extensions/1: required"]);
}
