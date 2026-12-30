//! Per-file settings that come from the file's name: `.editorconfig` and the document classes of the settings.
use regex::Regex;
use serde_json::Value;
use std::collections::BTreeMap;

pub type Props = BTreeMap<String, String>;

#[derive(Debug, Default, PartialEq)]
pub struct EditorConfig {
    pub root: bool,
    pub sections: Vec<(String, Props)>,
}

pub fn parse_editorconfig(text: &str) -> EditorConfig {
    let mut out = EditorConfig::default();
    for raw in text.lines() {
        let line = raw.split(['#', ';']).next().unwrap_or("").trim();
        if let Some(glob) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')).filter(|g| !g.is_empty()) {
            out.sections.push((glob.to_string(), Props::new()));
            continue;
        }
        let Some((k, v)) = line.split_once('=').map(|(k, v)| (k.trim().to_lowercase(), v.trim().to_lowercase())).filter(|(k, _)| !k.is_empty()) else { continue };
        match out.sections.last_mut() {
            Some((_, props)) => {
                props.insert(k, v);
            }
            None if k == "root" => out.root = v == "true",
            None => {}
        }
    }
    out
}

fn quoted(c: char) -> String {
    regex::escape(c.encode_utf8(&mut [0; 4]))
}

pub fn editorconfig_glob(glob: &str) -> Option<Regex> {
    let g: Vec<char> = if glob.contains('/') { glob.strip_prefix('/').unwrap_or(glob).chars().collect() } else { format!("**/{glob}").chars().collect() };
    let mut re = String::from("^(?:");
    let (mut i, mut depth) = (0, 0);
    let until = |from: usize, c: char| g[from..].iter().position(|x| *x == c).map(|p| from + p);
    while i < g.len() {
        match g[i] {
            '*' if g.get(i + 1) == Some(&'*') => {
                re.push_str(".*");
                i += 1;
            }
            '*' => re.push_str("[^/]*"),
            '?' => re.push_str("[^/]"),
            '{' => {
                let body: String = until(i, '}').map_or(String::new(), |e| g[i + 1..e].iter().collect());
                let range = body.split_once("..").and_then(|(a, b)| Some((a.parse::<i64>().ok()?, b.parse::<i64>().ok()?)));
                match range {
                    Some((a, b)) if a.abs_diff(b) <= 1000 => {
                        let nums: Vec<String> = (a.min(b)..=a.max(b)).map(|n| n.to_string()).collect();
                        re.push_str(&format!("(?:{})", nums.join("|")));
                        i += body.chars().count() + 1;
                    }
                    _ => {
                        re.push_str("(?:");
                        depth += 1;
                    }
                }
            }
            '}' if depth > 0 => {
                re.push(')');
                depth -= 1;
            }
            ',' if depth > 0 => re.push('|'),
            '[' => match until(i, ']') {
                Some(end) => {
                    let set: String = g[i + 1..end].iter().collect();
                    let (not, set) = set.strip_prefix('!').map_or(("", set.as_str()), |s| ("^", s));
                    re.push_str(&format!("[{not}{}]", set.replace('\\', "\\\\").replace('[', "\\[").replace('^', "\\^")));
                    i = end;
                }
                None => re.push_str("\\["),
            },
            c => re.push_str(&quoted(c)),
        }
        i += 1;
    }
    re.push_str(&")".repeat(depth));
    re.push_str(")$");
    Regex::new(&re.replacen("^(?:.*/", "^(?:(?:.*/)?", 1)).ok()
}

/// What the `.editorconfig` files say about a file. `configs` holds (folder, text), the file's own folder first.
pub fn resolve_editorconfig(file: &str, configs: &[(String, String)]) -> Props {
    let norm = file.replace('\\', "/");
    let mut chain = vec![];
    for (dir, text) in configs {
        let parsed = parse_editorconfig(text);
        let root = parsed.root;
        chain.push((dir.replace('\\', "/").trim_end_matches('/').to_string(), parsed));
        if root {
            break;
        }
    }
    let mut out = Props::new();
    // the nearest folder has the last word
    for (dir, parsed) in chain.iter().rev() {
        let inside = norm.strip_prefix(dir.as_str()).and_then(|r| r.strip_prefix('/'));
        let rel = inside.unwrap_or_else(|| norm.rsplit('/').next().unwrap_or(&norm));
        for (glob, props) in &parsed.sections {
            if editorconfig_glob(glob).is_some_and(|re| re.is_match(rel)) {
                out.extend(props.clone());
            }
        }
    }
    out
}

// ---- document classes

/// `*` within a name, `**` across folders, `?` one character, `{a,b}` alternatives.
fn class_glob(g: &str) -> String {
    let g: Vec<char> = g.chars().collect();
    let (mut out, mut depth, mut i) = (String::new(), 0, 0);
    while i < g.len() {
        match g[i] {
            '*' if g.get(i + 1) == Some(&'*') => {
                let folder = g.get(i + 2) == Some(&'/');
                out.push_str(if folder { "(?:.*/)?" } else { ".*" });
                i += if folder { 2 } else { 1 };
            }
            '*' => out.push_str("[^/]*"),
            '?' => out.push_str("[^/]"),
            '{' => {
                out.push_str("(?:");
                depth += 1;
            }
            '}' if depth > 0 => {
                out.push(')');
                depth -= 1;
            }
            ',' if depth > 0 => out.push('|'),
            c => out.push_str(&quoted(c)),
        }
        i += 1;
    }
    out + &")".repeat(depth)
}

/// The first class with a pattern for this file. A pattern without a slash is about the file's name, one with a slash
/// about the end of its path.
pub fn match_class<'a>(file: &str, classes: &'a Value, ignore_case: bool) -> Option<&'a Value> {
    let norm = file.replace('\\', "/");
    let base = norm.rsplit('/').next().unwrap_or(&norm);
    let flag = if ignore_case { "(?i)" } else { "" };
    let hit = |p: &str| {
        let (src, on) = if p.contains('/') { (format!("{flag}(?:^|/){}$", class_glob(p.strip_prefix('/').unwrap_or(p))), norm.as_str()) } else { (format!("{flag}^{}$", class_glob(p)), base) };
        Regex::new(&src).is_ok_and(|re| re.is_match(on))
    };
    classes.as_array()?.iter().find(|c| c["patterns"].as_array().into_iter().flatten().filter_map(Value::as_str).any(hit))
}

/// Settings for one file; `None` leaves the general setting alone.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Rules {
    pub tab_size: Option<usize>,
    pub insert_spaces: Option<bool>,
    pub word_wrap: Option<String>,
    pub trim_trailing: Option<bool>,
    pub final_newline: Option<bool>,
    /// For new files only.
    pub eol: Option<&'static str>,
    pub encoding: Option<String>,
}

fn size(n: u64) -> Option<usize> {
    (1..=16).contains(&n).then_some(n as usize)
}

/// The valid entries of a class.
pub fn class_rules(c: &Value) -> Rules {
    Rules {
        tab_size: c["tabSize"].as_u64().and_then(size),
        insert_spaces: c["insertSpaces"].as_bool(),
        word_wrap: c["wordWrap"].as_str().filter(|w| ["off", "on", "wordWrapColumn", "bounded"].contains(w)).map(String::from),
        trim_trailing: c["trimTrailingWhitespace"].as_bool(),
        final_newline: None,
        eol: ["LF", "CRLF"].into_iter().find(|e| c["eol"] == *e),
        encoding: c["encoding"].as_str().filter(|e| !e.is_empty()).map(String::from),
    }
}

/// `.editorconfig` wins over the document class.
pub fn combine(class: Rules, ec: &Props) -> Rules {
    let get = |k: &str| ec.get(k).map(String::as_str);
    let number = |k: &str| get(k).and_then(|v| v.parse().ok()).and_then(size);
    let flag = |k: &str| get(k).and_then(|v| v.parse::<bool>().ok());
    Rules {
        tab_size: number("tab_width").or(number("indent_size")).or(class.tab_size),
        insert_spaces: match get("indent_style") {
            Some("space") => Some(true),
            Some("tab") => Some(false),
            _ => class.insert_spaces,
        },
        // the general setting still applies where a file says "false", as before
        trim_trailing: flag("trim_trailing_whitespace").filter(|t| *t).or(class.trim_trailing),
        final_newline: flag("insert_final_newline").filter(|t| *t),
        eol: match get("end_of_line") {
            Some("lf") => Some("LF"),
            Some("crlf") => Some("CRLF"),
            Some("cr") => Some("CR"),
            _ => class.eol,
        },
        encoding: get("charset")
            .and_then(|c| match c {
                "utf-8" => Some("utf8"),
                "utf-8-bom" => Some("utf8bom"),
                "utf-16le" => Some("utf16le"),
                "utf-16be" => Some("utf16be"),
                "latin1" => Some("iso88591"),
                _ => None,
            })
            .map(String::from)
            .or(class.encoding),
        word_wrap: class.word_wrap,
    }
}

/// The rules for a file on this computer: the `.editorconfig` files in its folder and above, and the classes.
pub fn rules_for(file: &str, on_disk: bool, settings: &Value) -> Rules {
    let class = match_class(file, &settings["files.documentClasses"], !cfg!(target_os = "linux")).map(class_rules).unwrap_or_default();
    let mut configs = vec![];
    if on_disk && !file.contains("://") {
        for dir in std::path::Path::new(file).ancestors().skip(1).take(40).filter(|d| !d.as_os_str().is_empty()) {
            if let Ok(text) = std::fs::read_to_string(dir.join(".editorconfig")) {
                let root = parse_editorconfig(&text).root;
                configs.push((dir.to_string_lossy().into_owned(), text));
                if root {
                    break;
                }
            }
        }
    }
    combine(class, &if configs.is_empty() { Props::new() } else { resolve_editorconfig(file, &configs) })
}

/// The indentation a text uses, judged by its first lines: (spaces, size). `None` when there is nothing to go by.
pub fn detect_indentation<'a>(lines: impl Iterator<Item = std::borrow::Cow<'a, str>>) -> Option<(bool, usize)> {
    let (mut tabs, mut spaces, mut steps, mut last) = (0usize, 0usize, [0usize; 9], 0usize);
    for line in lines.take(10_000) {
        let indent = crate::editor::text::indent_of(&line);
        if line.trim().is_empty() {
            continue;
        }
        if indent.contains('\t') {
            tabs += 1;
            last = 0;
            continue;
        }
        spaces += usize::from(indent.len() > 1);
        let step = indent.len().abs_diff(last);
        // one column more is an aligned comment, not a level
        if (2..=8).contains(&step) {
            steps[step] += 1;
        }
        last = indent.len();
    }
    if tabs == 0 && spaces == 0 {
        return None;
    }
    if tabs > spaces {
        return Some((false, 0));
    }
    let best = [4, 2, 8, 3, 6, 5, 7].into_iter().fold(4, |b, n| if steps[n] > steps[b] { n } else { b });
    (steps[best] > 0).then_some((true, best))
}

#[cfg(test)]
#[path = "file_rules_tests.rs"]
mod tests;
