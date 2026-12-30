//! Extension manifests (package.json): validation, activation events, workspace globs and merging of contributions.
//! Pure logic; `host/core/extManifest.mjs` is the JavaScript twin the extension host itself imports.
use crate::semver::{parse_range, parse_semver, satisfies};
use regex::Regex;
use serde::Serialize;
use serde_json::{Map, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::LazyLock;

pub const PERMISSIONS: [(&str, &str); 5] = [
    ("workspace.read", "Read files in the open workspace folder through the TextMason API"),
    ("workspace.write", "Create and change files in the open workspace folder through the TextMason API"),
    ("process.spawn", "Start other programs (child processes)"),
    ("network", "Connect to the network"),
    ("clipboard", "Read and write the clipboard through the TextMason API"),
];

pub fn permission_description(id: &str) -> Option<&'static str> {
    PERMISSIONS.iter().find(|(p, _)| *p == id).map(|(_, d)| *d)
}

/// `[{id, description}]` as the UI shows permissions.
pub fn permission_list(ids: &[String]) -> Value {
    Value::Array(
        ids.iter()
            .map(|p| serde_json::json!({ "id": p, "description": permission_description(p) }))
            .collect(),
    )
}

/// Built-in commands any extension may run or attach to a status bar item: they only change the open document
/// or the view, never files, processes or settings.
pub const BUILTIN_COMMAND_ALLOWLIST: &[&str] = &[
    "edit.undo", "edit.redo", "edit.selectAll", "actions.find", "nav.gotoLine",
    "editor.action.commentLine", "editor.action.blockComment", "editor.action.formatDocument", "editor.action.triggerSuggest",
    "editor.action.indentLines", "editor.action.outdentLines",
    "text.upper", "text.lower", "text.title", "text.sortAsc", "text.sortDesc", "text.trimTrailing",
    "workbench.commandPalette", "view.explorer", "view.search", "view.outline", "view.extensions",
];

const SETTING_TYPES: [&str; 5] = ["string", "number", "boolean", "array", "object"];
const GRAMMAR_FORMATS: [&str; 2] = ["monarch", "udl"];
const MENU_LOCATIONS: [&str; 2] = ["editor/context", "commandPalette"];

pub fn builtin_command(command: &str) -> bool {
    BUILTIN_COMMAND_ALLOWLIST.contains(&command)
}

fn re(p: &str) -> Regex {
    Regex::new(p).expect("static pattern")
}
pub(crate) static NAME: LazyLock<Regex> = LazyLock::new(|| re(r"^[a-z0-9][a-z0-9-]*$"));
static COMMAND_ID: LazyLock<Regex> = LazyLock::new(|| re(r"^[A-Za-z0-9_-]+(\.[A-Za-z0-9_-]+)+$"));
static LANG_ID: LazyLock<Regex> = LazyLock::new(|| re(r"^[A-Za-z0-9_.+-]+$"));
static LANG_EXT: LazyLock<Regex> = LazyLock::new(|| re(r"^\.[^\\/]+$"));
static THEME_ID: LazyLock<Regex> = LazyLock::new(|| re(r"^[A-Za-z0-9_-]+$"));
static ACTIVATION: LazyLock<Regex> =
    LazyLock::new(|| re(r"^(onStartup|onCommand:[A-Za-z0-9_.-]+|onLanguage:[A-Za-z0-9_.+-]+|workspaceContains:[^\n]+)$"));

pub fn is_activation_event(e: &str) -> bool {
    ACTIVATION.is_match(e)
}

pub fn workspace_globs(events: &[String]) -> Vec<String> {
    events.iter().filter_map(|e| e.strip_prefix("workspaceContains:")).map(String::from).collect()
}

/// Glob (`*`, `**`, `?`, `{a,b}`) to an anchored regular expression; `None` for globs that do not compile (unbalanced braces).
pub fn glob_to_regex(glob: &str, nocase: bool) -> Option<Regex> {
    let c: Vec<char> = glob.chars().collect();
    let mut re = String::from(if nocase { "(?i)^" } else { "^" });
    let mut in_brace = false;
    let mut i = 0;
    while i < c.len() {
        match c[i] {
            '*' if c.get(i + 1) == Some(&'*') => {
                i += 1;
                if c.get(i + 1) == Some(&'/') {
                    i += 1;
                    re.push_str("(?:.*/)?");
                } else {
                    re.push_str(".*");
                }
            }
            '*' => re.push_str("[^/]*"),
            '?' => re.push_str("[^/]"),
            '{' => {
                in_brace = true;
                re.push_str("(?:");
            }
            '}' if in_brace => {
                in_brace = false;
                re.push(')');
            }
            ',' if in_brace => re.push('|'),
            ch => {
                if ".+^$()|[]\\{}".contains(ch) {
                    re.push('\\');
                }
                re.push(ch);
            }
        }
        i += 1;
    }
    re.push('$');
    Regex::new(&re).ok()
}

/// First workspace-relative path (forward slashes) matching any glob.
pub fn match_workspace(globs: &[String], rel_paths: &[String], nocase: bool) -> Option<String> {
    let res: Vec<Regex> = globs.iter().filter_map(|g| glob_to_regex(g, nocase)).collect();
    rel_paths.iter().find(|p| res.iter().any(|r| r.is_match(p))).cloned()
}

// ---------------------------------------------------------------- manifest

#[derive(Clone, Debug, Serialize)]
pub struct Command {
    pub id: String,
    pub title: String,
    pub category: String,
}
#[derive(Clone, Debug, Serialize)]
pub struct MenuItem {
    pub command: String,
    pub group: String,
    pub hidden: bool,
}
#[derive(Clone, Debug, Serialize)]
pub struct Keybinding {
    pub command: String,
    pub key: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mac: Option<String>,
}
#[derive(Clone, Debug, Serialize)]
pub struct Language {
    pub id: String,
    pub extensions: Vec<String>,
    pub aliases: Vec<String>,
    pub filenames: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub configuration: Option<String>,
}
#[derive(Clone, Debug, Serialize)]
pub struct Grammar {
    pub language: String,
    pub format: String,
    pub path: String,
}
#[derive(Clone, Debug, Serialize)]
pub struct Snippet {
    pub language: String,
    pub path: String,
}
#[derive(Clone, Debug, Serialize)]
pub struct Theme {
    pub id: String,
    pub label: String,
    pub path: String,
}
#[derive(Clone, Debug, Serialize)]
pub struct Setting {
    pub key: String,
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default: Option<Value>,
    pub description: String,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Contributes {
    pub commands: Vec<Command>,
    pub menus: BTreeMap<String, Vec<MenuItem>>,
    pub keybindings: Vec<Keybinding>,
    pub languages: Vec<Language>,
    pub grammars: Vec<Grammar>,
    pub snippets: Vec<Snippet>,
    pub themes: Vec<Theme>,
    pub settings: Vec<Setting>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Manifest {
    pub id: String,
    pub name: String,
    pub publisher: String,
    pub version: String,
    pub display_name: String,
    pub description: String,
    pub main: Option<String>,
    pub engine: String,
    pub activation_events: Vec<String>,
    pub permissions: Vec<String>,
    pub contributes: Contributes,
}

pub struct Validation {
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
    pub manifest: Option<Manifest>,
}

/// How JavaScript would print a value in a template string (`undefined` for a missing one).
pub fn show(v: Option<&Value>) -> String {
    match v {
        None => "undefined".into(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(a)) => a.iter().map(|x| show(Some(x))).collect::<Vec<_>>().join(","),
        Some(Value::Object(_)) => "[object Object]".into(),
        Some(other) => other.to_string(),
    }
}

fn get<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    v.as_object().and_then(|o| o.get(key))
}
fn non_empty(v: Option<&Value>) -> Option<&str> {
    v.and_then(Value::as_str).filter(|s| !s.is_empty())
}
fn rel_path_ok(v: &Value) -> bool {
    let Some(p) = v.as_str().filter(|s| !s.is_empty()) else { return false };
    let drive = p.len() >= 2 && p.as_bytes()[0].is_ascii_alphabetic() && p.as_bytes()[1] == b':';
    !(p.starts_with('/') || p.starts_with('\\') || drive || p.split(['/', '\\']).any(|x| x == ".."))
}
fn type_of(v: &Value) -> &'static str {
    match v {
        Value::Array(_) => "array",
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Object(_) => "object",
    }
}
fn string_list(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array).map(|a| a.iter().filter_map(|x| x.as_str().filter(|s| !s.is_empty()).map(String::from)).collect()).unwrap_or_default()
}

/// Validates a parsed package.json. `errors` non-empty means "do not install" and there is no manifest;
/// otherwise the manifest is normalised (all contribution lists present, implied onCommand events added).
pub fn validate_manifest(pkg: &Value, app_version: Option<&str>) -> Validation {
    let mut errors: Vec<String> = vec![];
    let mut warnings: Vec<String> = vec![];
    let Some(obj) = pkg.as_object() else {
        return Validation { errors: vec!["package.json must contain a JSON object".into()], warnings, manifest: None };
    };
    let name = obj.get("name").and_then(Value::as_str).unwrap_or("");
    let publisher = obj.get("publisher").and_then(Value::as_str).unwrap_or("");
    if !NAME.is_match(name) {
        errors.push("name must be lower-case letters, digits and dashes".into());
    }
    if !NAME.is_match(publisher) {
        errors.push("publisher must be lower-case letters, digits and dashes".into());
    }
    // surrounding blanks would end up in the install folder's name
    let version = obj.get("version").and_then(Value::as_str).filter(|v| v.trim() == *v && parse_semver(v).is_some());
    if version.is_none() {
        errors.push("version must be a semantic version such as 1.0.0".into());
    }
    for key in ["displayName", "description"] {
        if obj.get(key).is_some_and(|v| !v.is_string()) {
            errors.push(format!("{key} must be a string"));
        }
    }
    if obj.get("main").is_some_and(|m| !rel_path_ok(m)) {
        errors.push("main must be a relative path inside the extension".into());
    }
    let range = non_empty(get(pkg, "engines").and_then(|e| e.get("textmason")));
    match range {
        Some(r) if parse_range(r).is_some() => {
            if let Some(app) = app_version {
                if !satisfies(app, r) {
                    errors.push(format!("requires TextMason {r} (this is {app})"));
                }
            }
        }
        _ => errors.push("engines.textmason must be a version range such as ^0.1.0".into()),
    }

    let events_v = obj.get("activationEvents").filter(|v| !v.is_null());
    let events: Vec<String> = match events_v {
        None => vec![],
        Some(Value::Array(a)) => {
            for e in a {
                if !e.as_str().is_some_and(is_activation_event) {
                    errors.push(format!("unknown activation event: {}", show(Some(e))));
                }
            }
            a.iter().filter_map(|e| e.as_str().filter(|s| is_activation_event(s)).map(String::from)).collect()
        }
        Some(_) => {
            errors.push("activationEvents must be an array".into());
            vec![]
        }
    };
    let events_len = match events_v {
        Some(Value::Array(a)) => a.len(),
        Some(Value::String(s)) => s.len(),
        _ => 0,
    };
    let mut permissions: Vec<String> = vec![];
    match obj.get("permissions").filter(|v| !v.is_null()) {
        None => {}
        Some(Value::Array(a)) => {
            for p in a {
                match p.as_str().filter(|s| permission_description(s).is_some()) {
                    Some(s) => {
                        if !permissions.iter().any(|x| x == s) {
                            permissions.push(s.to_string());
                        }
                    }
                    None => errors.push(format!("unknown permission: {}", show(Some(p)))),
                }
            }
        }
        Some(_) => errors.push("permissions must be an array".into()),
    }

    let empty = Value::Object(Map::new());
    let c = match obj.get("contributes").filter(|v| !v.is_null()) {
        None => &empty,
        Some(v) if v.is_object() => v,
        Some(_) => {
            errors.push("contributes must be an object".into());
            &empty
        }
    };
    let mut list = |key: &str| -> Vec<Value> {
        match get(c, key).filter(|v| !v.is_null()) {
            None => vec![],
            Some(Value::Array(a)) => a.clone(),
            Some(_) => {
                errors.push(format!("contributes.{key} must be an array"));
                vec![]
            }
        }
    };
    let (raw_commands, raw_keys, raw_langs, raw_grammars, raw_snippets, raw_themes, raw_settings) =
        (list("commands"), list("keybindings"), list("languages"), list("grammars"), list("snippets"), list("themes"), list("settings"));

    let mut commands = vec![];
    for (i, x) in raw_commands.iter().enumerate() {
        match (non_empty(get(x, "id")).filter(|id| COMMAND_ID.is_match(id)), non_empty(get(x, "title"))) {
            (None, _) => errors.push(format!("contributes.commands[{i}].id must be a dotted identifier such as publisher.doThing")),
            (_, None) => errors.push(format!("contributes.commands[{i}].title is required")),
            (Some(id), Some(title)) => commands.push(Command {
                id: id.into(),
                title: title.into(),
                category: get(x, "category").and_then(Value::as_str).unwrap_or("").into(),
            }),
        }
    }
    let command_ids: HashSet<&str> = commands.iter().map(|c| c.id.as_str()).collect();

    let mut menus: BTreeMap<String, Vec<MenuItem>> = BTreeMap::new();
    match obj.get("contributes").and_then(|c| c.get("menus")).filter(|v| !v.is_null()) {
        None => {}
        Some(Value::Object(m)) => {
            for (loc, items) in m {
                if !MENU_LOCATIONS.contains(&loc.as_str()) {
                    warnings.push(format!("menu location {loc} is not supported"));
                    continue;
                }
                let Some(items) = items.as_array() else {
                    errors.push(format!("contributes.menus.{loc} must be an array"));
                    continue;
                };
                let mut out = vec![];
                for m in items {
                    match get(m, "command").and_then(Value::as_str).filter(|c| command_ids.contains(c)) {
                        Some(command) => out.push(MenuItem {
                            command: command.into(),
                            group: get(m, "group").and_then(Value::as_str).unwrap_or("extensions").into(),
                            hidden: get(m, "hidden") == Some(&Value::Bool(true)),
                        }),
                        None => errors.push(format!("menu item in {loc} refers to undeclared command {}", show(get(m, "command")))),
                    }
                }
                menus.insert(loc.clone(), out);
            }
        }
        Some(_) => errors.push("contributes.menus must be an object".into()),
    }

    let mut keybindings = vec![];
    for (i, k) in raw_keys.iter().enumerate() {
        match (non_empty(get(k, "key")), get(k, "command").and_then(Value::as_str).filter(|c| command_ids.contains(c))) {
            (Some(key), Some(command)) => keybindings.push(Keybinding {
                command: command.into(),
                key: key.into(),
                mac: non_empty(get(k, "mac")).map(String::from),
            }),
            _ => errors.push(format!("contributes.keybindings[{i}] needs a key and a declared command")),
        }
    }

    let mut languages = vec![];
    for (i, l) in raw_langs.iter().enumerate() {
        let Some(id) = non_empty(get(l, "id")).filter(|id| LANG_ID.is_match(id)) else {
            errors.push(format!("contributes.languages[{i}].id is invalid"));
            continue;
        };
        if let Some(ext) = get(l, "extensions") {
            let ok = ext.as_array().is_some_and(|a| a.iter().all(|e| e.as_str().is_some_and(|s| LANG_EXT.is_match(s))));
            if !ok {
                errors.push(format!("contributes.languages[{i}].extensions must look like [\".ext\"]"));
                continue;
            }
        }
        if get(l, "configuration").is_some_and(|c| !rel_path_ok(c)) {
            errors.push(format!("contributes.languages[{i}].configuration must be a relative path"));
            continue;
        }
        languages.push(Language {
            id: id.into(),
            extensions: string_list(get(l, "extensions")),
            aliases: string_list(get(l, "aliases")),
            filenames: string_list(get(l, "filenames")),
            configuration: get(l, "configuration").and_then(Value::as_str).map(String::from),
        });
    }

    let mut grammars = vec![];
    for (i, g) in raw_grammars.iter().enumerate() {
        let format = get(g, "format").and_then(Value::as_str).filter(|f| GRAMMAR_FORMATS.contains(f));
        match (non_empty(get(g, "language")), format, get(g, "path").filter(|p| rel_path_ok(p))) {
            (Some(language), Some(format), Some(path)) => grammars.push(Grammar {
                language: language.into(),
                format: format.into(),
                path: path.as_str().unwrap_or_default().into(),
            }),
            _ => errors.push(format!("contributes.grammars[{i}] needs language, format ({}) and a relative path", GRAMMAR_FORMATS.join(" | "))),
        }
    }

    let mut snippets = vec![];
    for (i, s) in raw_snippets.iter().enumerate() {
        match (non_empty(get(s, "language")), get(s, "path").filter(|p| rel_path_ok(p))) {
            (Some(language), Some(path)) => snippets.push(Snippet { language: language.into(), path: path.as_str().unwrap_or_default().into() }),
            _ => errors.push(format!("contributes.snippets[{i}] needs language and a relative path")),
        }
    }

    let mut themes = vec![];
    for (i, t) in raw_themes.iter().enumerate() {
        match (non_empty(get(t, "id")).filter(|id| THEME_ID.is_match(id)), get(t, "path").filter(|p| rel_path_ok(p))) {
            (Some(id), Some(path)) => themes.push(Theme {
                id: id.into(),
                label: non_empty(get(t, "label")).unwrap_or(id).into(),
                path: path.as_str().unwrap_or_default().into(),
            }),
            _ => errors.push(format!("contributes.themes[{i}] needs an id (letters, digits, dashes) and a relative path")),
        }
    }

    let mut settings = vec![];
    for (i, s) in raw_settings.iter().enumerate() {
        let Some(key) = non_empty(get(s, "key")).filter(|k| COMMAND_ID.is_match(k)) else {
            let shown = if name.is_empty() { "myext" } else { name };
            errors.push(format!("contributes.settings[{i}].key must be dotted, e.g. {shown}.option"));
            continue;
        };
        let Some(kind) = get(s, "type").and_then(Value::as_str).filter(|t| SETTING_TYPES.contains(t)) else {
            errors.push(format!("contributes.settings[{i}].type must be one of {}", SETTING_TYPES.join(", ")));
            continue;
        };
        let default = get(s, "default");
        if default.is_some_and(|d| type_of(d) != kind) {
            errors.push(format!("contributes.settings[{i}].default must be a {kind}"));
            continue;
        }
        settings.push(Setting {
            key: key.into(),
            kind: kind.into(),
            default: default.cloned(),
            description: get(s, "description").and_then(Value::as_str).unwrap_or("").into(),
        });
    }

    let main = obj.get("main").and_then(Value::as_str).filter(|m| !m.is_empty());
    let mut activation_events = events.clone();
    if main.is_some() {
        for cmd in &commands {
            let e = format!("onCommand:{}", cmd.id);
            if !activation_events.contains(&e) {
                activation_events.push(e);
            }
        }
    }
    if main.is_some() && activation_events.is_empty() {
        warnings.push("main is set but no activation event will ever run it".into());
    }
    if main.is_none() && events_len > 0 {
        warnings.push("activationEvents are ignored without main".into());
    }

    if !errors.is_empty() {
        return Validation { errors, warnings, manifest: None };
    }
    let text = |k: &str| obj.get(k).and_then(Value::as_str).filter(|s| !s.is_empty());
    let manifest = Manifest {
        id: format!("{publisher}.{name}"),
        name: name.into(),
        publisher: publisher.into(),
        version: version.unwrap_or_default().into(),
        display_name: text("displayName").unwrap_or(name).into(),
        description: text("description").unwrap_or("").into(),
        main: main.map(String::from),
        engine: range.unwrap_or_default().into(),
        activation_events: if main.is_some() { activation_events } else { vec![] },
        permissions,
        contributes: Contributes { commands, menus, keybindings, languages, grammars, snippets, themes, settings },
    };
    Validation { errors, warnings, manifest: Some(manifest) }
}

// ---------------------------------------------------------------- merging

#[derive(Clone, Debug, Serialize)]
pub struct ConfigRef {
    pub extension: String,
    pub path: String,
}
#[derive(Clone, Debug, Serialize)]
pub struct MergedLanguage {
    pub id: String,
    pub extensions: Vec<String>,
    pub aliases: Vec<String>,
    pub filenames: Vec<String>,
    pub configuration: Option<ConfigRef>,
    pub extension: String,
}

#[derive(Debug, Default)]
pub struct Merged {
    pub commands: Vec<Value>,
    pub menus: BTreeMap<String, Vec<Value>>,
    pub keybindings: Vec<Value>,
    pub languages: Vec<MergedLanguage>,
    pub grammars: Vec<Value>,
    pub snippets: Vec<Value>,
    pub themes: Vec<Value>,
    pub settings: Vec<Value>,
    pub conflicts: Vec<String>,
}

fn with_extension<T: Serialize>(item: &T, ext: &str) -> Value {
    let mut v = serde_json::to_value(item).unwrap_or(Value::Null);
    if let Some(o) = v.as_object_mut() {
        o.insert("extension".into(), Value::String(ext.into()));
    }
    v
}

fn union(into: &mut Vec<String>, more: &[String]) {
    for m in more {
        if !into.contains(m) {
            into.push(m.clone());
        }
    }
}

/// Merges the contributions of enabled extensions. Earlier extensions win on conflicts (command ids, keys,
/// theme ids, setting keys) and every conflict is reported. Languages with the same id are merged.
pub fn merge_contributions(manifests: &[&Manifest], builtin_commands: &[&str]) -> Merged {
    let mut out = Merged::default();
    out.menus.insert("editor/context".into(), vec![]);
    out.menus.insert("commandPalette".into(), vec![]);
    let mut owner: HashMap<&str, HashMap<String, String>> = HashMap::new();
    for kind in ["command", "key", "theme", "setting"] {
        owner.insert(kind, HashMap::new());
    }
    for id in builtin_commands {
        owner.get_mut("command").map(|m| m.insert((*id).into(), "TextMason".into()));
    }
    let mut claim = |out: &mut Merged, kind: &'static str, key: String, ext: &str| -> bool {
        let map = owner.get_mut(kind).expect("kind registered above");
        if let Some(prev) = map.get(&key) {
            out.conflicts.push(format!("{ext}: {kind} \"{key}\" is already provided by {prev}"));
            return false;
        }
        map.insert(key, ext.into());
        true
    };
    for m in manifests {
        let c = &m.contributes;
        let ext = m.id.as_str();
        let mut own: HashSet<&str> = HashSet::new();
        for cmd in &c.commands {
            if claim(&mut out, "command", cmd.id.clone(), ext) {
                out.commands.push(with_extension(cmd, ext));
                own.insert(&cmd.id);
            }
        }
        for (loc, items) in &c.menus {
            for it in items.iter().filter(|it| own.contains(it.command.as_str())) {
                out.menus.entry(loc.clone()).or_default().push(with_extension(it, ext));
            }
        }
        for k in &c.keybindings {
            if own.contains(k.command.as_str()) && claim(&mut out, "key", k.key.to_lowercase(), ext) {
                out.keybindings.push(with_extension(k, ext));
            }
        }
        for l in &c.languages {
            let cfg = l.configuration.as_ref().map(|p| ConfigRef { extension: ext.into(), path: p.clone() });
            if let Some(cur) = out.languages.iter_mut().find(|x| x.id == l.id) {
                union(&mut cur.extensions, &l.extensions);
                union(&mut cur.aliases, &l.aliases);
                union(&mut cur.filenames, &l.filenames);
                if cur.configuration.is_none() {
                    cur.configuration = cfg;
                }
            } else {
                out.languages.push(MergedLanguage {
                    id: l.id.clone(),
                    extensions: l.extensions.clone(),
                    aliases: l.aliases.clone(),
                    filenames: l.filenames.clone(),
                    configuration: cfg,
                    extension: ext.into(),
                });
            }
        }
        for g in &c.grammars {
            let taken = out.grammars.iter().find(|x| x["language"] == g.language.as_str()).map(|x| show(x.get("extension")));
            match taken {
                Some(by) => out.conflicts.push(format!("{ext}: grammar for \"{}\" is already provided by {by}", g.language)),
                None => out.grammars.push(with_extension(g, ext)),
            }
        }
        out.snippets.extend(c.snippets.iter().map(|s| with_extension(s, ext)));
        for t in &c.themes {
            if claim(&mut out, "theme", t.id.clone(), ext) {
                out.themes.push(with_extension(t, ext));
            }
        }
        for s in &c.settings {
            if claim(&mut out, "setting", s.key.clone(), ext) {
                out.settings.push(with_extension(s, ext));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn base(extra: Value) -> Value {
        let mut b = json!({"name": "demo", "publisher": "acme", "version": "1.2.3", "engines": {"textmason": "^0.1.0"}});
        b.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        b
    }
    fn errs(extra: Value) -> String {
        validate_manifest(&base(extra), None).errors.join(" | ")
    }
    fn contrib_errs(c: Value) -> String {
        errs(json!({ "contributes": c }))
    }

    #[test]
    fn activation_events_and_workspace_globs() {
        for e in ["onStartup", "onCommand:a.b", "onLanguage:toml", "onLanguage:c++", "workspaceContains:**/*.toml"] {
            assert!(is_activation_event(e), "{e}");
        }
        for e in ["*", "onCommand:", "onFoo", "workspaceContains:", "onStartup\n"] {
            assert!(!is_activation_event(e), "{e}");
        }
        let ev: Vec<String> = ["onStartup", "workspaceContains:Cargo.toml", "workspaceContains:**/*.rs"].map(String::from).to_vec();
        assert_eq!(workspace_globs(&ev), ["Cargo.toml", "**/*.rs"]);
        assert!(workspace_globs(&[]).is_empty());
    }

    #[test]
    fn globs() {
        let g = |glob: &str, p: &str, nocase: bool| glob_to_regex(glob, nocase).unwrap().is_match(p);
        assert!(g("**/*.toml", "a/b/c.toml", false) && g("**/*.toml", "c.toml", false) && !g("*.toml", "a/c.toml", false));
        assert!(g("src/**", "src/x/y.js", false) && g("*.{js,ts}", "x.ts", false) && g("a?.txt", "ab.txt", false) && !g("a?.txt", "a/.txt", false));
        assert!(g("file(1).txt", "file(1).txt", false) && g("a,b}", "a,b}", false) && !g("Cargo.toml", "cargo.toml", false) && g("Cargo.toml", "cargo.toml", true));
        assert!(glob_to_regex("{unclosed", false).is_none());
        let paths: Vec<String> = ["README.md", "src/main.rs"].map(String::from).to_vec();
        assert_eq!(match_workspace(&["**/*.rs".into(), "Cargo.toml".into()], &paths, false).as_deref(), Some("src/main.rs"));
        assert_eq!(match_workspace(&["*.zig".into()], &paths, false), None);
        assert_eq!(match_workspace(&["{bad".into()], &paths, false), None);
    }

    #[test]
    fn valid_manifest_is_normalised_and_implied_activation_events_added() {
        let v = validate_manifest(
            &base(json!({
                "displayName": "Demo", "description": "d", "main": "ext.js", "activationEvents": ["onLanguage:toml"], "permissions": ["network", "network", "clipboard"],
                "contributes": {
                    "commands": [{"id": "demo.run", "title": "Run", "category": "Demo"}, {"id": "demo.other", "title": "Other"}],
                    "menus": {"editor/context": [{"command": "demo.run"}], "commandPalette": [{"command": "demo.other", "hidden": true}], "view/title": []},
                    "keybindings": [{"command": "demo.run", "key": "Ctrl+K X", "mac": "Cmd+K X"}],
                    "languages": [{"id": "toml", "extensions": [".toml"], "aliases": ["TOML", 3], "configuration": "lang.json"}],
                    "grammars": [{"language": "toml", "format": "udl", "path": "g.json"}], "snippets": [{"language": "toml", "path": "s.json"}],
                    "themes": [{"id": "dusk", "path": "t.json"}],
                    "settings": [{"key": "demo.size", "type": "number", "default": 3, "description": "Size"}, {"key": "demo.flag", "type": "boolean"}]
                }
            })),
            Some("0.1.0"),
        );
        assert!(v.errors.is_empty(), "{:?}", v.errors);
        assert_eq!(v.warnings, ["menu location view/title is not supported"]);
        let m = v.manifest.unwrap();
        assert_eq!((m.id.as_str(), m.display_name.as_str()), ("acme.demo", "Demo"));
        assert_eq!(m.permissions, ["network", "clipboard"]);
        assert_eq!(m.activation_events, ["onLanguage:toml", "onCommand:demo.run", "onCommand:demo.other"]);
        let menus = serde_json::to_value(&m.contributes.menus).unwrap();
        assert_eq!(menus, json!({"editor/context": [{"command": "demo.run", "group": "extensions", "hidden": false}], "commandPalette": [{"command": "demo.other", "group": "extensions", "hidden": true}]}));
        assert_eq!(m.contributes.commands[1].category, "");
        assert_eq!(m.contributes.languages[0].aliases, ["TOML"]);
        assert_eq!(m.contributes.themes[0].label, "dusk");
        assert_eq!(m.contributes.keybindings[0].mac.as_deref(), Some("Cmd+K X"));
        assert_eq!(m.contributes.settings[1].description, "");
        assert_eq!(serde_json::to_value(&m.contributes.settings[1]).unwrap().get("default"), None);
        let plain = validate_manifest(&base(json!({})), None).manifest.unwrap();
        assert_eq!((plain.display_name.as_str(), plain.main.clone()), ("demo", None));
        assert!(plain.contributes.commands.is_empty());
        let wire = serde_json::to_value(&m).unwrap();
        assert_eq!(wire["displayName"], "Demo");
        assert_eq!(wire["activationEvents"][1], "onCommand:demo.run");
    }

    #[test]
    fn manifest_errors_and_warnings() {
        assert_eq!(validate_manifest(&Value::Null, None).errors, ["package.json must contain a JSON object"]);
        assert!(!validate_manifest(&json!([]), None).errors.is_empty());
        let bad = validate_manifest(
            &json!({"name": "Bad Name", "publisher": "", "version": "1", "displayName": 3, "description": 4, "main": "../x.js", "engines": {"textmason": "!!"}, "activationEvents": ["*"], "permissions": ["root"]}),
            None,
        )
        .errors;
        for frag in ["name must", "publisher must", "version must", "displayName", "description", "main must", "engines.textmason", "unknown activation event: *", "unknown permission: root"] {
            assert!(bad.iter().any(|e| e.contains(frag)), "{frag}: {bad:?}");
        }
        assert_eq!(validate_manifest(&base(json!({"engines": {"textmason": "^2.0.0"}})), Some("0.1.0")).errors[0], "requires TextMason ^2.0.0 (this is 0.1.0)");
        assert!(errs(json!({"main": "/abs.js"})).contains("main"));
        assert!(errs(json!({"main": "C:\\abs.js"})).contains("main must"));
        assert!(errs(json!({"main": "a/../../b.js"})).contains("main must"));
        assert!(errs(json!({"version": " 1.0.0"})).contains("version must"));
        let both = errs(json!({"activationEvents": "onStartup", "permissions": "x"}));
        assert!(both.contains("activationEvents must be an array") && both.contains("permissions must be an array"), "{both}");
        assert!(errs(json!({"contributes": []})).contains("contributes must be an object"));
        assert!(errs(json!({"contributes": null})).is_empty());
        assert!(contrib_errs(json!({"commands": {}})).contains("contributes.commands must be an array"));
        for (c, frag) in [
            (json!({"commands": [{"id": "nodot", "title": "x"}]}), "commands[0].id"),
            (json!({"commands": [{"id": "a.b"}]}), "commands[0].title"),
            (json!({"menus": []}), "menus must be an object"),
            (json!({"menus": {"editor/context": {}}}), "menus.editor/context must be an array"),
            (json!({"menus": {"editor/context": [{"command": "a.b"}]}}), "undeclared command a.b"),
            (json!({"menus": {"editor/context": [5]}}), "undeclared command undefined"),
            (json!({"keybindings": [{"command": "a.b", "key": "Ctrl+1"}]}), "keybindings[0]"),
            (json!({"languages": [{"id": "bad id"}]}), "languages[0].id"),
            (json!({"languages": [{"id": "x", "extensions": ["x"]}]}), "extensions must look like"),
            (json!({"languages": [{"id": "x", "configuration": "../c.json"}]}), "configuration must be a relative path"),
            (json!({"grammars": [{"language": "x", "format": "tmLanguage", "path": "g"}]}), "grammars[0]"),
            (json!({"snippets": [{"language": "x"}]}), "snippets[0]"),
            (json!({"themes": [{"id": "a b", "path": "t"}]}), "themes[0]"),
            (json!({"settings": [{"key": "nodot", "type": "string"}]}), "settings[0].key must be dotted, e.g. demo.option"),
            (json!({"settings": [{"key": "a.b", "type": "date"}]}), "settings[0].type"),
            (json!({"settings": [{"key": "a.b", "type": "array", "default": {}}]}), "default must be a array"),
            (json!({"settings": [{"key": "a.b", "type": "object", "default": null}]}), "default must be a object"),
        ] {
            assert!(contrib_errs(c.clone()).contains(frag), "{c} -> {}", contrib_errs(c.clone()));
        }
        assert_eq!(validate_manifest(&base(json!({"main": "x.js"})), None).warnings, ["main is set but no activation event will ever run it"]);
        let no_main = validate_manifest(&base(json!({"activationEvents": ["onStartup"]})), None);
        assert_eq!(no_main.warnings, ["activationEvents are ignored without main"]);
        assert!(no_main.manifest.unwrap().activation_events.is_empty());
    }

    #[test]
    fn show_prints_like_javascript() {
        assert_eq!(show(None), "undefined");
        assert_eq!(show(Some(&json!([1, "a"]))), "1,a");
        assert_eq!(show(Some(&json!({}))), "[object Object]");
        assert_eq!(show(Some(&json!(null))), "null");
        assert_eq!(permission_list(&["network".into()]), json!([{"id": "network", "description": "Connect to the network"}]));
    }

    fn mk(name: &str, contributes: Value) -> Manifest {
        let mut p = base(json!({ "contributes": contributes }));
        p["name"] = json!(name);
        validate_manifest(&p, None).manifest.expect("valid")
    }

    #[test]
    fn merge_first_extension_wins_conflicts_reported_languages_merged() {
        let a = mk("a", json!({
            "commands": [{"id": "x.run", "title": "Run"}, {"id": "file.save", "title": "Clash"}],
            "menus": {"editor/context": [{"command": "x.run"}, {"command": "file.save"}]}, "keybindings": [{"command": "x.run", "key": "Ctrl+K Q"}],
            "languages": [{"id": "toml", "extensions": [".toml"], "aliases": ["TOML"]}], "grammars": [{"language": "toml", "format": "monarch", "path": "g.json"}],
            "snippets": [{"language": "toml", "path": "s.json"}], "themes": [{"id": "dusk", "path": "t.json"}], "settings": [{"key": "x.size", "type": "number", "default": 1}]
        }));
        let b = mk("b", json!({
            "commands": [{"id": "x.run", "title": "Again"}, {"id": "y.go", "title": "Go"}], "keybindings": [{"command": "y.go", "key": "ctrl+k q"}],
            "languages": [{"id": "toml", "extensions": [".tml", ".toml"], "aliases": ["Toml"], "filenames": ["Cargo.lock"], "configuration": "c.json"}, {"id": "ini2"}],
            "grammars": [{"language": "toml", "format": "udl", "path": "u.json"}], "themes": [{"id": "dusk", "path": "x.json"}], "settings": [{"key": "x.size", "type": "number"}]
        }));
        let m = merge_contributions(&[&a, &b], &["file.save"]);
        let ids: Vec<String> = m.commands.iter().map(|c| format!("{}@{}", c["id"].as_str().unwrap(), c["extension"].as_str().unwrap())).collect();
        assert_eq!(ids, ["x.run@acme.a", "y.go@acme.b"]);
        assert_eq!(m.menus["editor/context"].len(), 1);
        assert_eq!(m.keybindings.len(), 1);
        let toml = m.languages.iter().find(|l| l.id == "toml").unwrap();
        assert_eq!((toml.extensions.clone(), toml.aliases.clone(), toml.filenames.clone()), (vec![".toml".to_string(), ".tml".into()], vec!["TOML".to_string(), "Toml".into()], vec!["Cargo.lock".to_string()]));
        let cfg = toml.configuration.as_ref().unwrap();
        assert_eq!((cfg.extension.as_str(), cfg.path.as_str()), ("acme.b", "c.json"));
        assert!(m.languages.iter().find(|l| l.id == "ini2").unwrap().configuration.is_none());
        assert_eq!((m.grammars.len(), m.themes.len(), m.settings.len(), m.snippets.len()), (1, 1, 1, 1));
        assert_eq!(m.conflicts.len(), 6, "{:?}", m.conflicts);
        assert!(m.conflicts.iter().any(|c| c.contains("command \"file.save\" is already provided by TextMason")));
        assert!(m.conflicts.iter().any(|c| c.contains("grammar for \"toml\" is already provided by acme.a")));
        assert_eq!(merge_contributions(&[&b], &[]).languages.iter().find(|l| l.id == "toml").unwrap().configuration.as_ref().unwrap().path, "c.json");
    }
}
