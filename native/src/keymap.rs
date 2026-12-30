//! Keyboard shortcuts the user changed: the `keybindings` store, a list of `{ "key": "Ctrl+Shift+X", "command": id }`
//! where "-id" takes a default key away. Keys are written as people read them ("Ctrl" is Cmd on macOS, "MacCtrl" the
//! Control key there) and translated to GPUI's spelling.
use crate::ui::actions::{key_for_platform, table};
use serde_json::{json, Value};

/// Whether this system uses the Mac keys (Cmd). Automated tests press the PC keys on every system; the Mac table has
/// its own tests, which also run everywhere.
pub const MAC: bool = cfg!(target_os = "macos") && !cfg!(any(test, feature = "test-support"));

/// Characters typed with Shift on a US keyboard, which some systems report instead of the key.
const SHIFTED: [(char, char); 21] = [
    ('[', '{'), (']', '}'), ('\\', '|'), (';', ':'), ('\'', '"'), (',', '<'), ('.', '>'), ('/', '?'), ('`', '~'), ('-', '_'), ('=', '+'),
    ('1', '!'), ('2', '@'), ('3', '#'), ('4', '$'), ('5', '%'), ('6', '^'), ('7', '&'), ('8', '*'), ('9', '('), ('0', ')'),
];

fn base_of(c: char) -> Option<char> {
    SHIFTED.iter().find(|(_, s)| *s == c).map(|(b, _)| *b)
}

/// "Ctrl+K Ctrl+S" as "ctrl-k ctrl-s"; `None` when it is not a key.
pub fn to_gpui(key: &str, mac: bool) -> Option<String> {
    let strokes: Option<Vec<String>> = key
        .split_whitespace()
        .map(|stroke| {
            // the key itself can be "+"
            let (mods, k) = match stroke.strip_suffix("++") {
                Some(m) => (m, "+"),
                None => stroke.rsplit_once('+').unwrap_or(("", stroke)),
            };
            let mut parts = [false; 4];
            for m in mods.split('+').filter(|m| !m.is_empty()) {
                let at = match m.to_ascii_lowercase().as_str() {
                    "ctrl" | "cmdorctrl" | "control" | "cmd" if mac => 3,
                    "ctrl" | "cmdorctrl" | "control" | "macctrl" => 0,
                    "alt" | "option" => 1,
                    "shift" => 2,
                    "meta" | "super" | "win" | "cmd" => 3,
                    _ => return None,
                };
                parts[at] = true;
            }
            let k = match k.to_lowercase().as_str() {
                "" => return None,
                "arrowleft" => "left".into(),
                "arrowright" => "right".into(),
                "arrowup" => "up".into(),
                "arrowdown" => "down".into(),
                "esc" => "escape".into(),
                other => other.to_string(),
            };
            let names = ["ctrl", "alt", "shift", if mac { "cmd" } else { "super" }];
            Some(names.iter().zip(parts).filter(|(_, on)| *on).map(|(n, _)| format!("{n}-")).collect::<String>() + &k)
        })
        .collect();
    strokes.filter(|s| !s.is_empty()).map(|s| s.join(" "))
}

/// "ctrl-k ctrl-s" as "Ctrl+K Ctrl+S".
pub fn from_gpui(key: &str, mac: bool) -> String {
    let stroke = |s: &str| {
        let (mods, k) = match s.strip_suffix("--") {
            Some(m) => (m, "-"),
            None => s.rsplit_once('-').filter(|(_, k)| !k.is_empty()).unwrap_or(("", s)),
        };
        let has = |m: &str| mods.split('-').any(|x| x == m);
        let (mut shift, mut k) = (has("shift"), k.to_string());
        if let Some(b) = k.chars().next().filter(|_| k.chars().count() == 1).and_then(base_of) {
            (shift, k) = (true, b.to_string());
        }
        let ctrl = has(if mac { "cmd" } else { "ctrl" });
        let k = if k.chars().count() == 1 { k.to_uppercase() } else { k[..1].to_uppercase() + &k[1..] };
        let mut out = String::new();
        for (on, name) in [(ctrl, "Ctrl+"), (mac && has("ctrl"), "MacCtrl+"), (!mac && has("super"), "Meta+"), (shift, "Shift+"), (has("alt"), "Alt+")] {
            out.push_str(if on { name } else { "" });
        }
        out + &k
    };
    key.split(' ').map(stroke).collect::<Vec<_>>().join(" ")
}

/// The spellings under which GPUI can report a key: "ctrl-shift-[" is "ctrl-{" on some systems.
pub fn spellings(key: &str) -> Vec<String> {
    let shifted: Vec<String> = key
        .split(' ')
        .map(|s| {
            let last = s.chars().next_back().unwrap_or(' ');
            match SHIFTED.iter().find(|(b, _)| *b == last).filter(|_| s.contains("shift-")) {
                Some((_, up)) => format!("{}{up}", s[..s.len() - last.len_utf8()].replacen("shift-", "", 1)),
                None => s.to_string(),
            }
        })
        .collect();
    let other = shifted.join(" ");
    if other == key { vec![key.to_string()] } else { vec![key.to_string(), other] }
}

fn same(a: &str, b: &str, mac: bool) -> bool {
    from_gpui(a, mac) == from_gpui(b, mac)
}

/// The keys of every command in table order, with the user's changes.
pub fn effective(overrides: &Value, mac: bool) -> Vec<(&'static str, Vec<String>)> {
    let mut out: Vec<(&'static str, Vec<String>)> = table().into_iter().map(|(t, keys, _)| (t, keys.iter().filter_map(|k| key_for_platform(k, mac)).collect())).collect();
    for o in overrides.as_array().into_iter().flatten() {
        let (Some(key), Some(command)) = (o["key"].as_str().and_then(|k| to_gpui(k, mac)), o["command"].as_str()) else { continue };
        if let Some(t) = command.strip_prefix('-').and_then(crate::menu::title_of) {
            out.iter_mut().filter(|(x, _)| *x == t).for_each(|(_, keys)| keys.retain(|k| !same(k, &key, mac)));
            continue;
        }
        let Some(t) = crate::menu::title_of(command) else { continue };
        // the key now means only this command
        out.iter_mut().for_each(|(_, keys)| keys.retain(|k| !same(k, &key, mac)));
        out.iter_mut().filter(|(x, _)| *x == t).for_each(|(_, keys)| keys.insert(0, key.clone()));
    }
    out
}

/// Keys of saved macros: (key, id).
pub fn macro_keys(overrides: &Value, mac: bool) -> Vec<(String, String)> {
    overrides.as_array().into_iter().flatten().filter_map(|o| Some((to_gpui(o["key"].as_str()?, mac)?, o["command"].as_str()?.to_string()))).filter(|(_, c)| c.starts_with("macro.run.")).collect()
}

/// The list with `key` for a command, in place of the keys it has now.
pub fn with_change(overrides: &Value, id: &str, now: &[String], key: &str, mac: bool) -> Value {
    let mut list = overrides.as_array().cloned().unwrap_or_default();
    list.extend(now.iter().map(|k| json!({ "key": from_gpui(k, mac), "command": format!("-{id}") })));
    list.push(json!({ "key": key, "command": id }));
    Value::Array(list)
}

/// The commands that share a key: (key, first, second).
pub fn conflicts(keys: &[(&'static str, Vec<String>)], mac: bool) -> Vec<(String, &'static str, &'static str)> {
    let mut seen: Vec<(String, &'static str)> = vec![];
    let mut out = vec![];
    for (t, list) in keys.iter().filter(|(t, _)| !t.is_empty()) {
        for k in list {
            let k = from_gpui(k, mac);
            match seen.iter().find(|(x, first)| *x == k && first != t) {
                Some((_, first)) => out.push((k, *first, *t)),
                None => seen.push((k, t)),
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_translate_both_ways() {
        for (js, pc, mac) in [("Ctrl+K Ctrl+S", "ctrl-k ctrl-s", "cmd-k cmd-s"), ("Ctrl+Shift+Alt+X", "ctrl-alt-shift-x", "alt-shift-cmd-x"), ("F2", "f2", "f2"), ("Ctrl+-", "ctrl--", "cmd--"), ("Ctrl+PageDown", "ctrl-pagedown", "cmd-pagedown")] {
            assert_eq!((to_gpui(js, false).as_deref(), to_gpui(js, true).as_deref()), (Some(pc), Some(mac)), "{js}");
        }
        assert_eq!(to_gpui("Ctrl++", false).as_deref(), Some("ctrl-+"));
        assert_eq!((to_gpui("Hyper+X", false), to_gpui("", false), to_gpui("Ctrl+", false)), (None, None, None));
        assert_eq!([from_gpui("ctrl-k ctrl-s", false), from_gpui("ctrl-{", false), from_gpui("cmd-ctrl-shift-a", true), from_gpui("ctrl--", false), from_gpui("pagedown", false)], ["Ctrl+K Ctrl+S", "Ctrl+Shift+[", "Ctrl+MacCtrl+Shift+A", "Ctrl+-", "Pagedown"]);
        assert_eq!(spellings("ctrl-shift-["), ["ctrl-shift-[", "ctrl-{"]);
        assert_eq!(spellings("ctrl-shift-a"), ["ctrl-shift-a"]);
    }

    fn keys_of(o: &Value, title: &str) -> Vec<String> {
        effective(o, false).into_iter().find(|(t, _)| *t == title).unwrap().1
    }

    #[test]
    fn changes_take_keys_over() {
        assert_eq!(keys_of(&json!([]), "File: Save"), ["ctrl-s"]);
        let o = json!([{ "key": "Ctrl+S", "command": "text.upper" }, { "key": "Ctrl+Alt+S", "command": "file.save" }, { "key": "?", "command": "nope" }, 5]);
        assert_eq!((keys_of(&o, "Case: UPPERCASE")[0].as_str(), keys_of(&o, "File: Save")), ("ctrl-s", vec!["ctrl-alt-s".to_string()]));
        assert!(keys_of(&json!([{ "key": "Ctrl+S", "command": "-file.save" }]), "File: Save").is_empty());
        let changed = with_change(&json!([]), "file.save", &["ctrl-s".into()], "Ctrl+Shift+9", false);
        assert_eq!(keys_of(&changed, "File: Save"), ["ctrl-shift-9"]);
        assert_eq!(macro_keys(&json!([{ "key": "Ctrl+9", "command": "macro.run.x" }]), false), [("ctrl-9".to_string(), "macro.run.x".to_string())]);
    }

    #[test]
    fn mac_keys_and_changes_to_them() {
        let keys = |o: &Value, title: &str| effective(o, true).into_iter().find(|(t, _)| *t == title).unwrap().1;
        for (title, key) in [("File: Save", "cmd-s"), ("File: New File", "cmd-n"), ("Edit: Undo", "cmd-z"), ("Find: Replace", "cmd-alt-f"), ("Go: Go to End of File", "cmd-down")] {
            assert_eq!(keys(&json!([]), title)[0], key, "{title}");
        }
        // "Ctrl" in the shared file means Cmd here, and the Control key has a name of its own
        let o = json!([{ "key": "Ctrl+S", "command": "text.upper" }, { "key": "MacCtrl+S", "command": "file.save" }]);
        assert_eq!((keys(&o, "Case: UPPERCASE")[0].as_str(), keys(&o, "File: Save")), ("cmd-s", vec!["ctrl-s".to_string()]));
    }

    #[test]
    fn default_keys_are_shared_only_on_purpose() {
        for mac in [false, true] {
            let c = conflicts(&effective(&json!([]), mac), mac);
            // F2 renames a symbol, else the selected file in the explorer, else it goes to the next bookmark
            assert!(c.iter().all(|(k, _, _)| k == "F2"), "{c:?}");
        }
        assert_eq!(conflicts(&[("a", vec!["x".into()]), ("b", vec!["x".into(), "y".into()])], false), [("X".to_string(), "a", "b")]);
    }
}
