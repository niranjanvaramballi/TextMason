//! The settings screen's view-model: the catalog of common settings with their controls, search, input checking and
//! merging. Settings are the same `settings.json` keys the web UI uses; everything not listed here stays reachable
//! through "Open settings.json".
use serde_json::{json, Map, Value};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Control {
    Toggle,
    /// Inclusive range.
    Number(f64, f64),
    Text,
    /// Names separated by commas, stored as a JSON list.
    List,
    /// Column numbers separated by commas.
    Columns,
    Choice(&'static [(&'static str, &'static str)]),
}

#[derive(Debug, PartialEq)]
pub struct Setting {
    pub key: &'static str,
    pub group: &'static str,
    pub title: &'static str,
    pub help: &'static str,
    pub control: Control,
    /// Whether this native app acts on the setting. The others are stored for the web UI, which shares the file.
    pub native: bool,
}

const THEMES: &[(&str, &str)] = &[("textmason-dark", "Dark"), ("textmason-light", "Light"), ("auto", "Follow OS")];
const ENCODINGS: &[(&str, &str)] = &[
    ("windows1252", "Windows 1252"),
    ("utf8", "UTF-8"),
    ("iso88591", "ISO 8859-1"),
    ("iso885915", "ISO 8859-15"),
    ("shiftjis", "Shift JIS"),
    ("gbk", "GBK"),
    ("big5", "Big5"),
    ("euckr", "EUC-KR"),
    ("windows1251", "Windows 1251"),
];
const EOL: &[(&str, &str)] = &[("auto", "OS default"), ("CRLF", "CRLF"), ("LF", "LF")];

macro_rules! settings {
    ($( $group:literal { $( $native:literal $key:literal $title:literal $help:literal $control:expr; )* } )*) => {
        &[$($( Setting { key: $key, group: $group, title: $title, help: $help, control: $control, native: $native } ),*),*]
    };
}

pub const SETTINGS: &[Setting] = settings! {
    "Appearance" {
        true "workbench.theme" "Theme" "Colours of the whole window." Control::Choice(THEMES);
        true "editor.fontSize" "Font size" "Editor text size in pixels." Control::Number(6.0, 72.0);
        false "editor.fontFamily" "Font family" "Editor fonts, in order of preference." Control::Text;
        false "editor.fontLigatures" "Font ligatures" "" Control::Toggle;
    }
    "Editor" {
        true "editor.tabSize" "Tab size" "Columns per indentation level." Control::Number(1.0, 16.0);
        true "editor.insertSpaces" "Insert spaces for Tab" "" Control::Toggle;
        true "editor.wordWrap" "Word wrap" "" Control::Choice(&[("off", "Off"), ("on", "On"), ("wordWrapColumn", "At column"), ("bounded", "Bounded")]);
        true "editor.wordWrapColumn" "Wrap column" "For \"At column\" and \"Bounded\"." Control::Number(1.0, 10_000.0);
        true "editor.lineNumbers" "Line numbers" "" Control::Choice(&[("on", "On"), ("off", "Off"), ("relative", "Relative")]);
        true "editor.renderWhitespace" "Show whitespace" "" Control::Choice(&[("none", "None"), ("selection", "In selection"), ("boundary", "Boundary"), ("trailing", "Trailing"), ("all", "All")]);
        true "editor.minimap" "Document map (minimap)" "" Control::Toggle;
        true "editor.guides.indentation" "Indent guides" "" Control::Toggle;
        true "breadcrumbs.enabled" "Breadcrumbs" "The path of the file and the symbols around the caret above the text." Control::Toggle;
        true "editor.rulers" "Column rulers" "Columns separated by commas, such as 80, 120." Control::Columns;
        true "editor.showEol" "Show end of line" "" Control::Toggle;
        false "editor.stickyScroll" "Sticky scroll" "" Control::Toggle;
    }
    "Files" {
        true "files.eol" "Default line ending" "For new files and files without a line break." Control::Choice(EOL);
        true "files.fallbackEncoding" "Fallback encoding" "Used to read files that are not Unicode." Control::Choice(ENCODINGS);
        true "files.largeFileThresholdMB" "Large file threshold (MB)" "" Control::Number(1.0, 4096.0);
        true "files.exclude" "Excluded names" "Left out of search and Go to File; separate with commas." Control::List;
        true "files.autoSave" "Auto save" "" Control::Choice(&[("off", "Off"), ("afterDelay", "After delay"), ("onFocusChange", "On focus change")]);
        true "files.autoSaveDelay" "Auto save delay" "Milliseconds after the last change." Control::Number(100.0, 3_600_000.0);
        true "files.defaultEncoding" "Default encoding" "For new files." Control::Choice(&[("utf8", "UTF-8"), ("utf8bom", "UTF-8 with BOM"), ("utf16le", "UTF-16 LE"), ("utf16be", "UTF-16 BE"), ("windows1252", "Windows 1252"), ("iso88591", "ISO 8859-1")]);
        true "window.restoreSession" "Restore session" "Open tabs, folder and unsaved text come back at the next start; closing the app then never asks to save." Control::Toggle;
        true "files.trimTrailingWhitespace" "Trim trailing whitespace on save" "" Control::Toggle;
        true "files.insertFinalNewline" "Insert final newline on save" "" Control::Toggle;
    }
    "Search" {
        true "search.useGitignore" "Honour .gitignore" "Find in Files and Go to File skip ignored files." Control::Toggle;
        true "search.includeHidden" "Search hidden files" "" Control::Toggle;
        true "search.maxResults" "Maximum results" "" Control::Number(1.0, 1_000_000.0);
    }
    "Spelling" {
        true "spell.enabled" "Spell check" "Marks unknown words in text files and in comments and strings of code." Control::Toggle;
    }
    "Terminal" {
        true "terminal.shell" "Shell" "Path of the shell for new terminals; empty uses the system default." Control::Text;
        true "terminal.cwd" "Start folder" "Empty starts in the open folder." Control::Text;
        true "terminal.scrollback" "Scrollback lines" "For new terminals." Control::Number(0.0, 1_000_000.0);
    }
    "Git" {
        true "git.path" "Git executable" "Empty finds Git by itself." Control::Text;
        true "git.pullRebase" "Rebase when pulling" "" Control::Toggle;
    }
    "Debugging" {
        true "debug.pythonPath" "Python" "Interpreter that has debugpy." Control::Text;
        true "debug.jsDebugPath" "JavaScript debugger" "Folder of the vscode-js-debug standalone server." Control::Text;
        true "debug.nodePath" "Node.js for debugging" "" Control::Text;
        true "debug.dlvPath" "Delve (Go)" "" Control::Text;
        true "debug.lldbDapPath" "lldb-dap" "" Control::Text;
        true "debug.gdbPath" "GDB" "" Control::Text;
        true "debug.netcoredbgPath" "netcoredbg" "" Control::Text;
    }
    "AI Assistant" {
        true "ai.enabled" "Enable the AI assistant" "Messages are sent to Anthropic only when you press Send." Control::Toggle;
        true "ai.maxTokens" "Max reply length (tokens)" "" Control::Number(1.0, 128_000.0);
    }
    "Extensions" {
        true "extensions.marketplaceUrl" "Marketplace index" "https:// address of the index; empty uses the default." Control::Text;
        true "node.path" "Node.js" "Runs extensions that contain code; empty searches PATH." Control::Text;
    }
};

pub fn find(key: &str) -> Option<&'static Setting> {
    SETTINGS.iter().find(|s| s.key == key)
}

/// Settings and defaults that the store does not list (services treat a missing key like this).
fn implied_default(key: &str) -> Value {
    match key {
        "ai.enabled" => json!(true),
        "ai.maxTokens" => json!(8192),
        _ => json!(""),
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Page {
    #[default]
    Settings,
    Shortcuts,
}

#[derive(Default)]
pub struct SettingsModel {
    pub open: bool,
    pub page: Page,
    pub values: Value,
    pub defaults: Value,
    /// Why the last typed value of a setting was refused.
    pub errors: Map<String, Value>,
}

impl SettingsModel {
    /// Every word of the query must appear in the title, key, group or help text.
    pub fn matching(query: &str) -> Vec<(&'static str, Vec<&'static Setting>)> {
        let mut out: Vec<(&'static str, Vec<&'static Setting>)> = vec![];
        for s in SETTINGS {
            if !contains_words(&format!("{} {} {} {}", s.title, s.key, s.group, s.help), query) {
                continue;
            }
            match out.last_mut() {
                Some((g, v)) if *g == s.group => v.push(s),
                _ => out.push((s.group, vec![s])),
            }
        }
        out
    }

    pub fn default_of(&self, key: &str) -> Value {
        self.defaults.get(key).cloned().unwrap_or_else(|| implied_default(key))
    }

    pub fn value(&self, key: &str) -> Value {
        self.values.get(key).filter(|v| !v.is_null()).cloned().unwrap_or_else(|| self.default_of(key))
    }

    pub fn is_modified(&self, key: &str) -> bool {
        self.value(key) != self.default_of(key)
    }

    /// The value as the text field or the choice row shows it.
    pub fn shown(&self, key: &str) -> String {
        display(&self.value(key))
    }
}

pub fn contains_words(text: &str, query: &str) -> bool {
    let text = text.to_lowercase();
    query.to_lowercase().split_whitespace().all(|w| text.contains(w))
}

pub fn display(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().map(display).collect::<Vec<_>>().join(", "),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// Typed text to the setting's JSON value.
pub fn parse(control: Control, text: &str) -> Result<Value, String> {
    let text = text.trim();
    match control {
        Control::Text => Ok(json!(text)),
        Control::List => Ok(json!(text.split(',').map(str::trim).filter(|s| !s.is_empty()).collect::<Vec<_>>())),
        Control::Columns => Ok(json!(crate::look::parse_rulers(text))),
        Control::Toggle => Ok(json!(text == "true")),
        Control::Choice(options) => options.iter().find(|(v, _)| *v == text).map(|(v, _)| json!(v)).ok_or_else(|| "Choose one of the listed values".into()),
        Control::Number(min, max) => {
            let n: f64 = text.parse().map_err(|_| "Enter a number".to_string())?;
            if !(min..=max).contains(&n) {
                return Err(format!("Enter a number from {min} to {max}"));
            }
            // whole numbers stay integers in the file, as the services expect
            Ok(if n.fract() == 0.0 { json!(n as i64) } else { json!(n) })
        }
    }
}

/// The settings with a patch applied; a `null` in the patch removes the key, which brings its default back.
pub fn merged(current: &Value, patch: &Map<String, Value>) -> Value {
    let mut out = current.as_object().cloned().unwrap_or_default();
    for (k, v) in patch {
        if v.is_null() {
            out.remove(k);
        } else {
            out.insert(k.clone(), v.clone());
        }
    }
    Value::Object(out)
}

/// The edited text of settings.json as settings, or why it cannot be used.
pub fn parse_file(text: &str) -> Result<Value, String> {
    let v: Value = serde_json::from_str(&tm_files::strip_json_comments(text)).map_err(|e| format!("settings.json is not valid JSON ({e}); the changes are not applied"))?;
    if v.is_object() { Ok(v) } else { Err("settings.json must contain a JSON object; the changes are not applied".into()) }
}

/// The line ending `files.eol` gives new files; `None` keeps the system's own.
pub fn new_file_eol(settings: &Value) -> Option<&'static str> {
    ["CRLF", "LF"].into_iter().find(|e| settings["files.eol"] == *e)
}

/// Whether `workbench.theme` asks for the dark palette, given what the OS uses.
pub fn wants_dark(theme: &str, os_dark: bool) -> bool {
    if theme == "auto" { os_dark } else { crate::theme::Theme::by_name(theme).dark }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(values: Value) -> SettingsModel {
        SettingsModel { values, defaults: tm_files::default_settings(), ..Default::default() }
    }

    #[test]
    fn the_catalog_is_consistent_with_the_stored_defaults() {
        let m = model(tm_files::default_settings());
        let mut keys: Vec<_> = SETTINGS.iter().map(|s| s.key).collect();
        for s in SETTINGS {
            assert!(parse(s.control, &m.shown(s.key)).is_ok(), "the default of {} must be a valid value", s.key);
            assert_eq!(parse(s.control, &m.shown(s.key)).unwrap(), m.value(s.key), "{}", s.key);
            assert!(!m.is_modified(s.key));
        }
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), SETTINGS.len());
        assert!(find("editor.tabSize").is_some() && find("nope").is_none());
    }

    #[test]
    fn no_secret_is_a_setting() {
        assert!(SETTINGS.iter().all(|s| !s.key.to_lowercase().contains("key") && !s.key.to_lowercase().contains("password")));
    }

    #[test]
    fn search_matches_every_word_and_keeps_groups() {
        assert_eq!(SettingsModel::matching("").iter().map(|(_, v)| v.len()).sum::<usize>(), SETTINGS.len());
        let r = SettingsModel::matching("tab SIZE");
        assert_eq!((r.len(), r[0].0, r[0].1[0].key), (1, "Editor", "editor.tabSize"));
        assert!(SettingsModel::matching("zzz").is_empty());
        assert!(SettingsModel::matching("terminal").iter().any(|(g, v)| *g == "Terminal" && v.len() == 3));
    }

    #[test]
    fn typed_values_are_checked() {
        let n = Control::Number(1.0, 16.0);
        assert_eq!(parse(n, " 2 ").unwrap(), json!(2));
        assert_eq!(parse(n, "2.5").unwrap(), json!(2.5));
        assert_eq!(parse(n, "0").unwrap_err(), "Enter a number from 1 to 16");
        assert_eq!(parse(n, "x").unwrap_err(), "Enter a number");
        assert!(parse(n, "NaN").is_err());
        assert_eq!(parse(Control::List, "a, b,,c ").unwrap(), json!(["a", "b", "c"]));
        assert_eq!(parse(Control::Choice(EOL), "LF").unwrap(), json!("LF"));
        assert!(parse(Control::Choice(EOL), "CR").is_err());
        assert_eq!(parse(Control::Toggle, "true").unwrap(), json!(true));
    }

    #[test]
    fn patches_merge_and_null_resets() {
        let cur = json!({ "a": 1, "b": 2 });
        let patch = json!({ "a": null, "c": 3 });
        assert_eq!(merged(&cur, patch.as_object().unwrap()), json!({ "b": 2, "c": 3 }));
        let m = model(json!({ "editor.tabSize": 2, "ai.enabled": false, "ai.maxTokens": null }));
        assert!(m.is_modified("editor.tabSize") && m.is_modified("ai.enabled") && !m.is_modified("ai.maxTokens"));
        assert_eq!(m.shown("ai.maxTokens"), "8192");
        assert_eq!(m.shown("node.path"), "");
    }

    #[test]
    fn the_edited_file_is_checked() {
        assert_eq!(parse_file("{ // tabs\n \"editor.tabSize\": 2, }").unwrap(), json!({ "editor.tabSize": 2 }));
        assert!(parse_file("{").unwrap_err().contains("not valid JSON"));
        assert!(parse_file("[]").unwrap_err().contains("JSON object"));
    }

    #[test]
    fn line_ending_of_new_files() {
        assert_eq!([json!({ "files.eol": "LF" }), json!({ "files.eol": "CRLF" }), json!({ "files.eol": "auto" }), json!({})].map(|s| new_file_eol(&s)), [Some("LF"), Some("CRLF"), None, None]);
    }

    #[test]
    fn theme_names() {
        assert!(wants_dark("auto", true) && !wants_dark("auto", false));
        assert!(wants_dark("textmason-dark", false) && !wants_dark("textmason-light", true));
    }
}
