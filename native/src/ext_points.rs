//! What installed extensions add to the editor, read from tm-ext's `ext:contributions` answer: commands and their
//! keys, menu entries, languages with their grammars, snippets and colour themes.
use crate::monarch::Monarch;
use crate::theme::{contrast, Theme};
use crate::udl::{self, Udl};
use serde_json::{json, Value};
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Command {
    pub id: String,
    /// "Token Minimizer: Copy Minimized for AI"
    pub title: String,
    pub in_palette: bool,
    /// GPUI key strings that are free, in the order they were given.
    pub keys: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snippet {
    pub language: String,
    pub prefix: String,
    pub body: String,
    pub description: String,
}

#[derive(Clone, Debug)]
pub struct ColorTheme {
    pub id: String,
    pub label: String,
    pub extension: String,
    pub theme: Theme,
}

#[derive(Default)]
pub struct Contributions {
    pub commands: Vec<Command>,
    /// Commands of the editor's right-button menu, by group.
    pub editor_menu: Vec<(String, String)>,
    pub languages: Vec<Arc<Udl>>,
    pub snippets: Vec<Snippet>,
    pub themes: Vec<ColorTheme>,
    pub has_code: bool,
    /// What could not be used, for the extension log.
    pub problems: Vec<String>,
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from).collect()
}

/// "Ctrl+K Ctrl+M" as GPUI writes it. Ctrl means ⌘ on macOS, as everywhere in TextMason.
pub fn key(keys: &str, mac: bool) -> Option<String> {
    let stroke = |s: &str| {
        // the last plus of "Ctrl++" is the key itself
        let (mods, last) = match s.strip_suffix("++") {
            Some(m) => (m, "+"),
            None => s.rsplit_once('+').unwrap_or(("", s)),
        };
        let mut out: Vec<&str> = vec![];
        for m in mods.split('+').filter(|m| !m.is_empty()) {
            out.push(match m.to_ascii_lowercase().as_str() {
                "ctrl" | "cmdorctrl" | "commandorcontrol" => if mac { "cmd" } else { "ctrl" },
                "cmd" | "meta" | "win" | "command" => if mac { "cmd" } else { "win" },
                "alt" | "option" => "alt",
                "shift" => "shift",
                _ => return None,
            });
        }
        let key = match last.to_ascii_lowercase().as_str() {
            "" => return None,
            "arrowup" | "up" => "up".to_string(),
            "arrowdown" | "down" => "down".into(),
            "arrowleft" | "left" => "left".into(),
            "arrowright" | "right" => "right".into(),
            "esc" => "escape".into(),
            "del" => "delete".into(),
            "return" => "enter".into(),
            k => k.to_string(),
        };
        let order = ["ctrl", "alt", "shift", "cmd", "win"];
        let mut mods: Vec<&str> = order.into_iter().filter(|m| out.contains(m)).collect();
        mods.push(&key);
        Some(mods.join("-"))
    };
    keys.split_whitespace().map(stroke).collect::<Option<Vec<_>>>().filter(|s| !s.is_empty()).map(|s| s.join(" "))
}

/// Read the contributions. `taken` are the keys TextMason itself uses: an extension never replaces one.
pub fn read(v: &Value, taken: &[String], mac: bool) -> Contributions {
    let list = |v: &Value| v.as_array().cloned().unwrap_or_default();
    let mut out = Contributions { has_code: v["hasCode"] == true, problems: strings(&v["conflicts"]), ..Default::default() };
    let hidden: Vec<String> = list(&v["menus"]["commandPalette"]).iter().filter(|m| m["hidden"] == true).filter_map(|m| m["command"].as_str().map(String::from)).collect();
    let mut used = taken.to_vec();
    for c in list(&v["commands"]) {
        let (Some(id), Some(title)) = (c["id"].as_str(), c["title"].as_str()) else { continue };
        let mut keys = vec![];
        for k in list(&v["keybindings"]).iter().filter(|k| k["command"] == id) {
            let text = k["mac"].as_str().filter(|_| mac).or(k["key"].as_str()).unwrap_or_default();
            match key(text, mac) {
                Some(k) if !used.contains(&k) => {
                    used.push(k.clone());
                    keys.push(k);
                }
                Some(_) => out.problems.push(format!("{}: key {text} is already in use", k["extension"].as_str().unwrap_or("?"))),
                None => out.problems.push(format!("{}: key {text} is not understood", k["extension"].as_str().unwrap_or("?"))),
            }
        }
        out.commands.push(Command { id: id.into(), title: format!("{}: {title}", c["category"].as_str().filter(|c| !c.is_empty()).unwrap_or("Extension")), in_palette: !hidden.iter().any(|h| h == id), keys });
    }
    out.editor_menu = list(&v["menus"]["editor/context"]).iter().filter_map(|m| Some((m["group"].as_str().unwrap_or("extensions").to_string(), m["command"].as_str()?.to_string()))).filter(|(_, c)| out.commands.iter().any(|x| x.id == *c)).collect();
    out.editor_menu.sort_by(|a, b| a.0.cmp(&b.0));
    for l in list(&v["languages"]) {
        let grammar = list(&v["grammars"]).into_iter().find(|g| g["language"] == l["id"]);
        match language(&l, grammar.as_ref()) {
            Ok(u) => out.languages.push(Arc::new(u)),
            Err(e) => out.problems.push(format!("{}: language {}: {e}", l["extension"].as_str().unwrap_or("?"), l["id"].as_str().unwrap_or("?"))),
        }
    }
    for s in list(&v["snippets"]) {
        let language = s["language"].as_str().unwrap_or_default().to_string();
        out.snippets.extend(snippets(&language, &s["data"]));
    }
    for t in list(&v["themes"]) {
        let Some(id) = t["id"].as_str() else { continue };
        out.themes.push(ColorTheme { id: id.into(), label: t["label"].as_str().unwrap_or(id).into(), extension: t["extension"].as_str().unwrap_or_default().into(), theme: theme(&t["data"]) });
    }
    out
}

/// A contributed language: file names from the manifest, comments from its configuration, colours from its grammar.
fn language(l: &Value, grammar: Option<&Value>) -> Result<Udl, String> {
    let id = l["id"].as_str().ok_or("has no id")?;
    let name = l["aliases"][0].as_str().unwrap_or(id);
    let comments = &l["configuration"]["comments"];
    let mut def = json!({ "id": id, "name": name });
    let mut monarch = None;
    match grammar.map(|g| (g["format"].as_str(), &g["data"])) {
        Some((Some("monarch"), data)) => monarch = Some(Arc::new(Monarch::new(data)?)),
        Some((_, data)) => {
            def = data.clone();
            def["id"] = json!(id);
            def["name"] = json!(name);
        }
        None => {}
    }
    let mut u = udl::parse(&def)?;
    u.monarch = monarch;
    // file names count as extensions: both are compared with the end of the name
    u.extensions.extend(strings(&l["extensions"]));
    u.extensions.extend(strings(&l["filenames"]));
    u.extensions.dedup();
    let line = comments["lineComment"].as_str().or(comments["lineComment"]["comment"].as_str());
    u.line_comment = u.line_comment.take().or(line.map(String::from));
    if let (None, [a, b]) = (&u.block_comment, strings(&comments["blockComment"]).as_slice()) {
        u.block_comment = Some((a.clone(), b.clone()));
    }
    Ok(u)
}

/// VS Code's snippet files: an object by name, or a list.
pub fn snippets(language: &str, data: &Value) -> Vec<Snippet> {
    let named: Vec<(String, &Value)> = match data {
        Value::Array(a) => a.iter().map(|s| (s["name"].as_str().unwrap_or("Snippet").to_string(), s)).collect(),
        Value::Object(o) => o.iter().map(|(k, s)| (k.clone(), s)).collect(),
        _ => vec![],
    };
    named
        .into_iter()
        .filter_map(|(name, s)| {
            let body = if s["body"].is_array() { strings(&s["body"]).join("\n") } else { s["body"].as_str()?.to_string() };
            // several prefixes: one entry each would crowd the list, the first one is the main one
            let prefix = s["prefix"].as_str().or(s["prefix"][0].as_str()).filter(|p| !p.is_empty())?;
            Some(Snippet { language: language.into(), prefix: prefix.into(), body, description: s["description"].as_str().unwrap_or(&name).into() })
        })
        .collect()
}

fn color(v: &Value) -> Option<u32> {
    let h = v.as_str()?.trim_start_matches('#');
    // an alpha channel is dropped: these colours are painted solid
    let six = if h.len() == 3 || h.len() == 4 { h.chars().take(3).flat_map(|c| [c, c]).collect() } else { h.get(..6)?.to_string() };
    u32::from_str_radix(&six, 16).ok()
}

/// A Monaco theme (`base`, `colors`, `rules`) on top of TextMason's dark or light one.
pub fn theme(data: &Value) -> Theme {
    let mut t = if matches!(data["base"].as_str(), Some("vs" | "hc-light")) { Theme::light() } else { Theme::dark() };
    t.name = "extension";
    let c = &data["colors"];
    let set = |names: &[&str], to: &mut [&mut u32]| {
        if let Some(x) = names.iter().find_map(|n| color(&c[*n])) {
            to.iter_mut().for_each(|slot| **slot = x);
        }
    };
    set(&["editor.background"], &mut [&mut t.bg, &mut t.tab_active_bg]);
    set(&["editor.foreground"], &mut [&mut t.fg]);
    set(&["editorLineNumber.foreground"], &mut [&mut t.gutter_fg]);
    set(&["editorLineNumber.activeForeground"], &mut [&mut t.gutter_active_fg]);
    set(&["editor.lineHighlightBackground"], &mut [&mut t.line_highlight]);
    set(&["editor.selectionBackground"], &mut [&mut t.selection]);
    set(&["editor.findMatchBackground"], &mut [&mut t.find_match]);
    set(&["editorCursor.foreground"], &mut [&mut t.cursor]);
    set(&["sideBar.background", "editorWidget.background"], &mut [&mut t.sidebar_bg, &mut t.title_bg, &mut t.activity_bg]);
    set(&["activityBar.background"], &mut [&mut t.activity_bg]);
    set(&["titleBar.activeBackground"], &mut [&mut t.title_bg]);
    set(&["tab.inactiveBackground", "editorGroupHeader.tabsBackground"], &mut [&mut t.tab_bg]);
    set(&["tab.activeBackground"], &mut [&mut t.tab_active_bg]);
    set(&["statusBar.background"], &mut [&mut t.status_bg]);
    set(&["statusBar.foreground"], &mut [&mut t.status_fg]);
    set(&["input.background"], &mut [&mut t.input_bg]);
    set(&["focusBorder"], &mut [&mut t.accent]);
    set(&["panel.border", "sideBar.border", "editorWidget.border"], &mut [&mut t.border]);
    set(&["errorForeground", "editorError.foreground"], &mut [&mut t.error]);
    for r in data["rules"].as_array().into_iter().flatten() {
        let (Some(name), Some(x)) = (r["token"].as_str(), color(&r["foreground"])) else { continue };
        use crate::syntax::Token::*;
        let s = &mut t.syntax;
        let slot = match crate::monarch::token(name) {
            // the rule without a name is the text itself
            None if name.is_empty() => &mut t.fg,
            Some(Keyword) => &mut s.keyword,
            Some(String) => &mut s.string,
            Some(Escape) => &mut s.escape,
            Some(Comment) => &mut s.comment,
            Some(Function) => &mut s.function,
            Some(Type) => &mut s.ty,
            Some(Number) => &mut s.number,
            Some(Constant) => &mut s.constant,
            Some(Property) => &mut s.property,
            Some(Operator) => &mut s.operator,
            Some(Punctuation) => &mut s.punctuation,
            Some(Tag) => &mut s.tag,
            Some(Attribute) => &mut s.attribute,
            Some(Heading) => &mut s.heading,
            Some(Link) => &mut s.link,
            None => continue,
        };
        *slot = x;
    }
    // text keeps its colour on a selection, so one that hides it (bright yellow in high contrast themes, or a colour
    // that was meant to be transparent) moves towards the background
    let strong = t.selection;
    for part in (0..10).rev() {
        if contrast(t.fg, t.selection) >= 4.5 {
            break;
        }
        t.selection = mix(strong, t.bg, part);
    }
    t
}

/// `part` tenths of `a`, the rest of `b`.
fn mix(a: u32, b: u32, part: u32) -> u32 {
    [16, 8, 0].into_iter().map(|s| (((a >> s) & 0xff) * part + ((b >> s) & 0xff) * (10 - part)) / 10 << s).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys() {
        for (k, mac, want) in [
            ("Ctrl+Alt+M", false, Some("ctrl-alt-m")),
            ("Cmd+Alt+M", true, Some("alt-cmd-m")),
            ("Ctrl+K Ctrl+Shift+X", true, Some("cmd-k shift-cmd-x")),
            ("Shift+Alt+ArrowUp", false, Some("alt-shift-up")),
            ("Ctrl++", false, Some("ctrl-+")),
            ("F5", false, Some("f5")),
            ("Hyper+X", false, None),
            ("", false, None),
        ] {
            assert_eq!(key(k, mac).as_deref(), want, "{k}");
        }
    }

    #[test]
    fn commands_keys_and_menus() {
        let v = json!({
            "hasCode": true, "conflicts": ["a: clash"],
            "commands": [{ "id": "x.run", "title": "Run", "category": "X" }, { "id": "x.hide", "title": "Hide" }],
            "keybindings": [{ "command": "x.run", "key": "Ctrl+S", "extension": "e" }, { "command": "x.run", "key": "Ctrl+Alt+9" }, { "command": "x.hide", "key": "Ctrl+Alt+9", "extension": "e" }],
            "menus": { "commandPalette": [{ "command": "x.hide", "hidden": true }], "editor/context": [{ "command": "x.run", "group": "z" }, { "command": "gone", "group": "a" }] },
        });
        let c = read(&v, &["ctrl-s".into()], false);
        assert_eq!(c.commands[0], Command { id: "x.run".into(), title: "X: Run".into(), in_palette: true, keys: vec!["ctrl-alt-9".into()] });
        assert_eq!((c.commands[1].title.as_str(), c.commands[1].in_palette, c.commands[1].keys.len()), ("Extension: Hide", false, 0));
        assert_eq!(c.editor_menu, [("z".to_string(), "x.run".to_string())]);
        assert_eq!((c.problems.len(), c.has_code), (3, true));
        assert!(read(&Value::Null, &[], true).commands.is_empty());
    }

    #[test]
    fn languages_and_snippets() {
        let v = json!({
            "languages": [
                { "id": "toml", "extensions": [".toml"], "filenames": ["Cargo.lock"], "aliases": ["TOML"], "configuration": { "comments": { "lineComment": "#", "blockComment": ["/*", "*/"] } } },
                { "id": "bad", "extensions": [".bad"], "aliases": [], "extension": "e" }, { "id": "plain", "extensions": [".pp"], "aliases": [] }, { "id": "own", "extensions": [".own"], "aliases": ["Own"] },
            ],
            "grammars": [{ "language": "toml", "format": "monarch", "data": { "tokenizer": { "root": [["x", "keyword"]] } } }, { "language": "bad", "format": "monarch", "data": {} }, { "language": "own", "format": "udl", "data": { "id": "zz", "name": "ZZ", "keywords": { "k": ["go"] }, "lineComment": "--" } }],
            "snippets": [{ "language": "toml", "data": { "Table": { "prefix": "table", "body": ["[$1]", "$0"] }, "No": { "body": "x" } } }, { "language": "own", "data": [{ "prefix": ["a", "b"], "body": "z", "description": "D" }] }],
        });
        let c = read(&v, &[], false);
        assert_eq!(c.languages.iter().map(|l| (l.id.as_str(), l.name.as_str(), l.monarch.is_some())).collect::<Vec<_>>(), [("toml", "TOML", true), ("plain", "plain", false), ("own", "Own", false)]);
        assert_eq!((c.languages[0].line_comment.as_deref(), c.languages[0].extensions.clone()), (Some("#"), vec![".toml".to_string(), "Cargo.lock".into()]));
        assert!(c.languages[2].words.contains_key("go") && c.languages[2].line_comment.as_deref() == Some("--"));
        assert!(c.problems[0].contains("language bad"));
        assert_eq!(c.snippets, [Snippet { language: "toml".into(), prefix: "table".into(), body: "[$1]\n$0".into(), description: "Table".into() }, Snippet { language: "own".into(), prefix: "a".into(), body: "z".into(), description: "D".into() }]);
    }

    #[test]
    fn themes() {
        let t = theme(&json!({ "base": "vs", "colors": { "editor.background": "#fff8e7", "focusBorder": "#abc", "editor.selectionBackground": "#ccddee44" }, "rules": [{ "token": "comment", "foreground": "008000" }, { "token": "string.escape", "foreground": "ff0000" }, { "token": "", "foreground": "101010" }, { "token": "keyword" }] }));
        assert_eq!((t.dark, t.bg, t.accent, t.selection, t.fg), (false, 0xfff8e7, 0xaabbcc, 0xccddee, 0x101010));
        assert_eq!((t.syntax.comment, t.syntax.escape, t.syntax.keyword), (0x008000, 0xff0000, Theme::light().syntax.keyword));
        assert_eq!(theme(&Value::Null).bg, Theme::dark().bg);
        let t = theme(&json!({ "base": "hc-black", "colors": { "editor.background": "#000000", "editor.foreground": "#ffffff", "editor.selectionBackground": "#f3f518" } }));
        assert!(contrast(t.fg, t.selection) >= 4.5 && contrast(t.selection, t.bg) > 1.5, "{:06x}", t.selection);
    }
}
