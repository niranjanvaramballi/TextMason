//! JSON stores in `<userData>/User` and the hot-exit journal in `<userData>/HotExit` (port of src/main/stores.mjs).
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

pub const SETTINGS_VERSION: u64 = 1;

pub const STORE_NAMES: [&str; 12] = [
    "settings", "keybindings", "session", "recent", "clips", "macros", "spelling", "debug", "tools", "snippets", "history", "languages",
];

pub fn default_settings() -> Value {
    json!({
        "$version": SETTINGS_VERSION,
        "workbench.theme": "textmason-dark",
        "workbench.sideBar.visible": true, "workbench.panel.visible": false, "workbench.statusBar.visible": true,
        "editor.fontFamily": "'Cascadia Code', Consolas, 'JetBrains Mono', Menlo, monospace", "editor.fontSize": 14, "editor.fontLigatures": false, "editor.lineHeight": 0,
        "editor.tabSize": 4, "editor.insertSpaces": true, "editor.wordWrap": "off", "editor.wordWrapColumn": 100,
        "editor.lineNumbers": "on", "editor.minimap": true, "editor.renderWhitespace": "selection", "editor.showEol": false,
        "editor.rulers": [], "editor.cursorStyle": "line", "editor.cursorBlinking": "blink", "editor.stickyScroll": true,
        "editor.autoIndentOnPaste": false, "editor.autoClosingBrackets": "languageDefined", "editor.matchTags": true,
        "editor.bracketPairColorization": true, "editor.folding": true, "editor.guides.indentation": true,
        "editor.accessibilitySupport": "auto", "editor.smoothScrolling": false, "editor.links": true,
        "files.fallbackEncoding": "windows1252", "files.defaultEncoding": "utf8", "files.eol": "auto",
        "files.largeFileThresholdMB": 32, "files.heavyFeaturesOffMB": 10, "files.autoSave": "off", "files.autoSaveDelay": 1000,
        "files.autoReloadClean": true, "files.trimTrailingWhitespace": false, "files.insertFinalNewline": false,
        "files.recentLimit": 20, "files.exclude": [".git", "node_modules", ".svn", ".hg", "__pycache__", ".idea", ".vs"],
        "search.useGitignore": true, "search.maxResults": 20000, "search.includeHidden": true, "breadcrumbs.enabled": true, "spell.enabled": true,
        "files.documentClasses": [
            { "name": "Makefile", "patterns": ["Makefile", "*.mk"], "insertSpaces": false, "tabSize": 8 },
            { "name": "Python", "patterns": ["*.py", "*.pyw"], "insertSpaces": true, "tabSize": 4 },
            { "name": "YAML", "patterns": ["*.yml", "*.yaml"], "insertSpaces": true, "tabSize": 2 },
            { "name": "Windows batch", "patterns": ["*.bat", "*.cmd"], "eol": "CRLF" }
        ],
        "diff.inline": false, "diff.ignoreWhitespace": false, "diff.ignoreCase": false, "diff.ignoreBlank": false, "diff.ignoreEol": true, "diff.collapse": false, "diff.context": 3, "diff.view": "editor", "diff.granularity": "word",
        "merge.autoMergeNonConflicting": true, "merge.ignoreWhitespace": false,
        "git.path": "", "git.pullRebase": false,
        "java.navigation.enabled": true, "java.index.exclude": ["target", "build", "out", "bin", ".gradle"],
        "terminal.shell.windows": "cmd.exe", "terminal.shell.osx": "", "terminal.shell.linux": "",
        "terminal.shell": "", "terminal.shellArgs": [], "terminal.cwd": "", "terminal.env": {}, "terminal.fontSize": 0, "terminal.scrollback": 5000,
        "tools.outputPattern": "", "window.restoreSession": true, "window.alwaysOnTop": false,
        "debug.pythonPath": "", "debug.jsDebugPath": "", "debug.nodePath": "", "debug.dlvPath": "", "debug.lldbDapPath": "", "debug.gdbPath": "", "debug.netcoredbgPath": "", "debug.javaDebugPort": 0,
        "lsp.enabled": true, "lsp.servers": {}, "lsp.log": "info",
    })
}

fn default_tools() -> Value {
    json!([
        { "id": "python", "name": "Run Python file", "command": "python \"$(FilePath)\"", "cwd": "$(FileDir)", "action": "output", "saveFirst": true },
        { "id": "node", "name": "Run Node.js file", "command": "node \"$(FilePath)\"", "cwd": "$(FileDir)", "action": "output", "saveFirst": true },
        { "id": "javac", "name": "Compile Java file", "command": "javac \"$(FileName)\"", "cwd": "$(FileDir)", "action": "output", "saveFirst": true },
        { "id": "sortfilter", "name": "Filter selection through sort", "command": "sort", "cwd": "$(FileDir)", "action": "filter", "saveFirst": false },
    ])
}

fn sample_udl() -> Value {
    json!({
        "id": "textmasonini", "name": "TextMason Sample (INI-like)", "extensions": [".kini"],
        "caseInsensitive": true, "lineComment": ";", "strings": ["\""],
        "keywords": { "keyword": ["section", "end", "include"], "constant": ["true", "false", "on", "off"] },
        "operators": ["="], "numbers": { "hexPrefix": "0x", "suffixes": ["k", "m"] }, "folding": [["section", "end"]],
    })
}

pub fn defaults(name: &str) -> Result<Value, String> {
    Ok(match name {
        "settings" => default_settings(),
        "keybindings" => json!([]),
        "session" => json!({ "documents": [], "groups": [], "folder": null, "layout": {} }),
        "recent" => json!({ "files": [], "folders": [] }),
        "clips" => json!({ "groups": [
            { "name": "HTML", "clips": [
                { "name": "Bold", "text": "<b>$SEL$</b>" },
                { "name": "Link", "text": "<a href=\"$CARET$\">$SEL$</a>" },
                { "name": "Div with class", "text": "<div class=\"$CARET$\">\n  $SEL$\n</div>" },
                { "name": "HTML5 skeleton", "text": "<!doctype html>\n<html lang=\"en\">\n<head>\n  <meta charset=\"utf-8\">\n  <title>$CARET$</title>\n</head>\n<body>\n</body>\n</html>\n" },
            ] },
            { "name": "General", "clips": [
                { "name": "Quote selection", "text": "\"$SEL$\"" },
                { "name": "TODO comment", "text": "// TODO: $CARET$" },
                { "name": "Separator", "text": format!("// {}", "-".repeat(60)) },
            ] },
        ] }),
        "macros" => json!({ "macros": [] }),
        "spelling" => json!({ "words": [] }),
        "debug" => json!({ "breakpoints": {}, "functionBreakpoints": [], "exceptionFilters": null, "watches": [], "lastConfig": "" }),
        "tools" => json!({ "tools": default_tools() }),
        "snippets" => json!({ "snippets": [
            { "language": "java", "prefix": "psvm", "body": "public static void main(String[] args) {\n\t$0\n}", "description": "main method" },
            { "language": "java", "prefix": "sout", "body": "System.out.println($0);", "description": "print line" },
            { "language": "javascript", "prefix": "log", "body": "console.log($0);", "description": "console.log" },
            { "language": "python", "prefix": "ifmain", "body": "if __name__ == '__main__':\n    ${1:main()}", "description": "main guard" },
        ] }),
        "history" => json!({ "find": [], "replace": [], "include": [], "folder": [] }),
        "languages" => json!({ "languages": [sample_udl()] }),
        _ => return Err(format!("unknown store {name}")),
    })
}

/// JSON with comments and trailing commas; comments and commas are only removed outside strings.
pub fn strip_json_comments(s: &str) -> String {
    let c: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    let mut in_str = false;
    let mut i = 0;
    while i < c.len() {
        let ch = c[i];
        if in_str {
            out.push(ch);
            if ch == '\\' {
                i += 1;
                if let Some(&n) = c.get(i) {
                    out.push(n);
                }
            } else if ch == '"' {
                in_str = false;
            }
        } else if ch == '"' {
            in_str = true;
            out.push(ch);
        } else if ch == '/' && c.get(i + 1) == Some(&'/') {
            while i < c.len() && c[i] != '\n' {
                i += 1;
            }
            out.push('\n');
        } else if ch == '/' && c.get(i + 1) == Some(&'*') {
            i += 2;
            while i < c.len() && !(c[i] == '*' && c.get(i + 1) == Some(&'/')) {
                i += 1;
            }
            i += 1;
        } else if ch == ',' && {
            let mut j = i + 1;
            while j < c.len() && c[j].is_whitespace() {
                j += 1;
            }
            matches!(c.get(j), Some('}') | Some(']'))
        } {
            // trailing comma: dropped
        } else {
            out.push(ch);
        }
        i += 1;
    }
    out
}

fn migrate_settings(v: Value) -> Value {
    let mut out = default_settings().as_object().cloned().unwrap_or_default();
    if let Value::Object(m) = v {
        out.extend(m);
    }
    out.insert("$version".into(), json!(SETTINGS_VERSION));
    Value::Object(out)
}

type Cache = HashMap<PathBuf, HashMap<String, Value>>;

fn cache() -> &'static Mutex<Cache> {
    static C: OnceLock<Mutex<Cache>> = OnceLock::new();
    C.get_or_init(Default::default)
}

fn check(name: &str) -> Result<(), String> {
    if STORE_NAMES.contains(&name) { Ok(()) } else { Err(format!("unknown store {name}")) }
}

fn file_of(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("{name}.json"))
}

/// Cached read; a missing or corrupt file yields the defaults (the file itself is left alone).
pub fn get(dir: &Path, name: &str) -> Result<Value, String> {
    check(name)?;
    let mut c = cache().lock().unwrap_or_else(|e| e.into_inner());
    let per_dir = c.entry(dir.to_path_buf()).or_default();
    if let Some(v) = per_dir.get(name) {
        return Ok(v.clone());
    }
    let parsed = std::fs::read_to_string(file_of(dir, name)).ok().and_then(|t| serde_json::from_str::<Value>(&strip_json_comments(&t)).ok());
    let mut v = match parsed {
        Some(v) => v,
        None => defaults(name)?,
    };
    if name == "settings" {
        v = migrate_settings(v);
    }
    per_dir.insert(name.to_string(), v.clone());
    Ok(v)
}

/// Write through a temp file and rename so a crash never leaves half a store.
pub fn set(dir: &Path, name: &str, value: Value) -> Result<Value, String> {
    check(name)?;
    let value = if name == "settings" { migrate_settings(value) } else { value };
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let f = file_of(dir, name);
    let tmp = dir.join(format!("{name}.json.tmp"));
    let text = serde_json::to_string_pretty(&value).map_err(|e| e.to_string())?;
    write_synced(&tmp, text.as_bytes()).and_then(|_| std::fs::rename(&tmp, &f)).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        e.to_string()
    })?;
    cache().lock().unwrap_or_else(|e| e.into_inner()).entry(dir.to_path_buf()).or_default().insert(name.to_string(), value.clone());
    Ok(value)
}

fn write_synced(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut f = std::fs::File::create(path)?;
    f.write_all(bytes)?;
    f.sync_all()
}

/// Everything except the session as one JSON object (settings backup).
pub fn export_all(dir: &Path) -> Result<Value, String> {
    let mut o = Map::new();
    o.insert("textmasonBackup".into(), json!(1));
    o.insert("created".into(), json!(iso_now()));
    for n in STORE_NAMES.iter().filter(|n| **n != "session") {
        o.insert((*n).into(), get(dir, n)?);
    }
    Ok(Value::Object(o))
}

pub fn import_all(dir: &Path, o: &Value) -> Result<(), String> {
    if o.get("textmasonBackup") != Some(&json!(1)) {
        return Err("Not a TextMason backup file".into());
    }
    for n in STORE_NAMES.iter().filter(|n| **n != "session") {
        if let Some(v) = o.get(*n) {
            set(dir, n, v.clone())?;
        }
    }
    Ok(())
}

/// `new Date().toISOString()` without a date crate.
pub fn iso_now() -> String {
    let ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64);
    iso_from_ms(ms)
}

pub fn iso_from_ms(ms: i64) -> String {
    let days = ms.div_euclid(86_400_000);
    let rem = ms.rem_euclid(86_400_000);
    // civil-from-days (Howard Hinnant's algorithm)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{:03}Z", rem / 3_600_000, rem / 60_000 % 60, rem / 1000 % 60, rem % 1000)
}

// ---- hot-exit journal: one JSON file per dirty document

pub fn safe_id(id: &str) -> String {
    id.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' }).collect()
}

pub fn hot_write(dir: &Path, id: &str, data: &Value) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let f = dir.join(format!("{}.json", safe_id(id)));
    let tmp = dir.join(format!("{}.json.tmp", safe_id(id)));
    let text = serde_json::to_string(data).map_err(|e| e.to_string())?;
    std::fs::write(&tmp, text).and_then(|_| std::fs::rename(&tmp, &f)).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        e.to_string()
    })
}

pub fn hot_remove(dir: &Path, id: &str) {
    let _ = std::fs::remove_file(dir.join(format!("{}.json", safe_id(id))));
}

fn journal_files(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "json")).collect();
    v.sort();
    v
}

/// Corrupt entries are skipped, never fatal.
pub fn hot_list(dir: &Path) -> Vec<Value> {
    journal_files(dir).iter().filter_map(|p| serde_json::from_str(&std::fs::read_to_string(p).ok()?).ok()).collect()
}

pub fn hot_clear_except(dir: &Path, ids: &[String]) {
    let keep: Vec<String> = ids.iter().map(|i| safe_id(i)).collect();
    for p in journal_files(dir) {
        let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or_default();
        if !keep.iter().any(|k| k == stem) {
            let _ = std::fs::remove_file(&p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tm_core::testing::temp_dir;

    #[test]
    fn jsonc_strips_comments_and_trailing_commas_outside_strings_only() {
        assert_eq!(strip_json_comments(r#"{"a":"x//y"}"#), r#"{"a":"x//y"}"#);
        assert_eq!(strip_json_comments(r#"{"a":"x,}"}"#), r#"{"a":"x,}"}"#);
        assert_eq!(strip_json_comments(r#"{"a":"q\"//", // c"#), "{\"a\":\"q\\\"//\", \n");
        let v: Value = serde_json::from_str(&strip_json_comments("{ // comment\n \"files\": [\"x\",], /* b */ \"n\": 1, }")).unwrap();
        assert_eq!(v, json!({ "files": ["x"], "n": 1 }));
        assert_eq!(strip_json_comments("\"unterminated\\"), "\"unterminated\\");
    }

    #[test]
    fn defaults_cover_every_store() {
        for n in STORE_NAMES {
            assert!(defaults(n).is_ok(), "{n}");
        }
        assert_eq!(defaults("keybindings").unwrap(), json!([]));
        assert_eq!(defaults("settings").unwrap()["editor.tabSize"], 4);
        assert_eq!(defaults("tools").unwrap()["tools"].as_array().unwrap().len(), 4);
        assert_eq!(defaults("languages").unwrap()["languages"][0]["id"], "textmasonini");
        assert_eq!(defaults("clips").unwrap()["groups"][1]["clips"][2]["text"].as_str().unwrap().len(), 63);
        assert!(defaults("nope").unwrap_err().contains("unknown store"));
    }

    #[test]
    fn defaults_equal_the_table_dumped_from_the_js_original() {
        let js: Value = serde_json::from_str(include_str!("../tests/fixtures/js-defaults.json")).unwrap();
        for (name, expected) in js.as_object().unwrap() {
            assert_eq!(&defaults(name).unwrap(), expected, "{name}");
        }
        assert_eq!(js.as_object().unwrap().len(), STORE_NAMES.len());
    }

    #[test]
    fn get_set_persist_and_migrate() {
        let dir = temp_dir("stores").join("User");
        assert_eq!(get(&dir, "settings").unwrap()["editor.tabSize"], 4);
        set(&dir, "settings", json!({ "editor.tabSize": 2 })).unwrap();
        // a second process (fresh cache) sees the file, with missing keys filled from the defaults
        cache().lock().unwrap().clear();
        let s = get(&dir, "settings").unwrap();
        assert_eq!((s["editor.tabSize"].clone(), s["editor.fontSize"].clone(), s["$version"].clone()), (json!(2), json!(14), json!(1)));
        assert!(!dir.join("settings.json.tmp").exists());
        assert!(get(&dir, "nope").unwrap_err().contains("unknown store"));
        assert!(set(&dir, "nope", json!(1)).unwrap_err().contains("unknown store"));
    }

    #[test]
    fn corrupt_file_falls_back_to_defaults_and_is_left_alone() {
        let dir = temp_dir("stores-bad");
        std::fs::write(dir.join("tools.json"), "{ broken").unwrap();
        std::fs::write(dir.join("recent.json"), "{ // comment\n \"files\": [\"x\"], \"folders\": [], }").unwrap();
        assert_eq!(get(&dir, "tools").unwrap()["tools"].as_array().unwrap().len(), 4);
        assert_eq!(get(&dir, "recent").unwrap()["files"], json!(["x"]));
        assert_eq!(std::fs::read_to_string(dir.join("tools.json")).unwrap(), "{ broken");
    }

    #[test]
    fn export_import_round_trip_skips_session() {
        let a = temp_dir("exp-a");
        set(&a, "settings", json!({ "editor.tabSize": 8 })).unwrap();
        set(&a, "session", json!({ "documents": [1] })).unwrap();
        let exp = export_all(&a).unwrap();
        assert_eq!(exp["textmasonBackup"], 1);
        assert!(exp.get("session").is_none());
        assert!(exp["created"].as_str().unwrap().ends_with('Z'));
        let b = temp_dir("exp-b");
        import_all(&b, &exp).unwrap();
        assert_eq!(get(&b, "settings").unwrap()["editor.tabSize"], 8);
        assert_eq!(get(&b, "session").unwrap(), defaults("session").unwrap());
        assert!(import_all(&b, &json!({})).unwrap_err().contains("backup"));
        assert!(import_all(&b, &json!(null)).is_err());
    }

    #[test]
    fn set_reports_unwritable_folder() {
        let f = temp_dir("stores-file").join("afile");
        std::fs::write(&f, "x").unwrap();
        assert!(set(&f.join("sub"), "recent", json!({})).is_err());
    }

    #[test]
    fn iso_dates() {
        assert_eq!(iso_from_ms(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(iso_from_ms(1_709_210_096_789), "2024-02-29T12:34:56.789Z");
        assert_eq!(iso_from_ms(-1), "1969-12-31T23:59:59.999Z");
        assert_eq!(iso_now().len(), 24);
    }

    #[test]
    fn hot_exit_write_list_remove_clear() {
        let dir = temp_dir("hot").join("HotExit");
        hot_write(&dir, "doc/1", &json!({ "id": "doc/1", "text": "a" })).unwrap();
        hot_write(&dir, "doc2", &json!({ "id": "doc2", "text": "b" })).unwrap();
        std::fs::write(dir.join("bad.json"), "{").unwrap();
        std::fs::write(dir.join("notes.txt"), "ignored").unwrap();
        let ids = |d: &Path| hot_list(d).iter().map(|j| j["id"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        assert_eq!(ids(&dir), ["doc2", "doc/1"]); // file-name order: doc2.json < doc_1.json
        assert!(dir.join("doc_1.json").exists() && !dir.join("doc_1.json.tmp").exists());
        hot_clear_except(&dir, &["doc2".to_string()]);
        assert_eq!(ids(&dir), ["doc2"]);
        hot_remove(&dir, "doc2");
        hot_remove(&dir, "missing");
        assert!(hot_list(&dir).is_empty());
        assert!(hot_list(&dir.join("absent")).is_empty());
    }

    #[test]
    fn hot_clear_tolerates_entries_it_cannot_delete() {
        let dir = temp_dir("hot-dir");
        hot_write(&dir, "a", &json!({ "id": "a" })).unwrap();
        std::fs::create_dir(dir.join("dir.json")).unwrap();
        hot_clear_except(&dir, &[]);
        assert!(dir.join("dir.json").is_dir() && !dir.join("a.json").exists());
        let blocker = dir.join("file");
        std::fs::write(&blocker, "x").unwrap();
        assert!(hot_write(&blocker.join("x"), "a", &json!(1)).is_err());
    }

    #[test]
    fn safe_id_replaces_unsafe_characters() {
        assert_eq!(safe_id("a/b\\c d-é_9"), "a_b_c_d-__9");
    }
}
