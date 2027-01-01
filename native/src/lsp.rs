//! What the editor needs from language servers, without drawing or I/O: language ids, reading the server's answers
//! (diagnostics, completions, hover text, locations), filtering the completion list, and expanding snippets.
use crate::document::{Diagnostic, Severity};
use crate::editor::EditorModel;
use crate::workspace::fuzzy_score;
use serde_json::Value;
use std::ops::Range;
use std::path::PathBuf;

/// The language id tm-lsp's server list uses, by file name.
pub fn language_id(path: &str) -> &'static str {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path).to_ascii_lowercase();
    match name.rsplit_once('.').map_or(name.as_str(), |(_, e)| e) {
        "rs" => "rust",
        "ts" | "tsx" | "mts" | "cts" => "typescript",
        "js" | "jsx" | "mjs" | "cjs" => "javascript",
        "py" | "pyw" | "pyi" => "python",
        "java" => "java",
        "go" => "go",
        "c" => "c",
        "h" | "cc" | "cpp" | "cxx" | "hpp" | "hh" => "cpp",
        "cs" => "csharp",
        "json" | "jsonc" | "code-workspace" => "json",
        "html" | "htm" => "html",
        "css" => "css",
        "scss" => "scss",
        "less" => "less",
        "yml" | "yaml" => "yaml",
        "sh" | "bash" | "zsh" => "shell",
        "php" => "php",
        "lua" => "lua",
        "rb" => "ruby",
        "kt" | "kts" => "kotlin",
        "swift" => "swift",
        "md" | "markdown" => "markdown",
        "xml" | "svg" => "xml",
        "sql" => "sql",
        "dockerfile" => "dockerfile",
        _ => "plaintext",
    }
}

fn position(m: &EditorModel, v: &Value) -> Option<usize> {
    Some(m.pos_from_utf16(v["line"].as_u64()? as usize, v["character"].as_u64()? as usize))
}

fn range(m: &EditorModel, v: &Value) -> Option<Range<usize>> {
    let (a, b) = (position(m, &v["start"])?, position(m, &v["end"])?);
    Some(a.min(b)..a.max(b))
}

pub fn parse_diagnostics(list: &Value, m: &EditorModel) -> Vec<Diagnostic> {
    let mut out: Vec<Diagnostic> = list
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|d| {
            let code = match &d["code"] {
                Value::String(s) => s.clone(),
                Value::Number(n) => n.to_string(),
                _ => String::new(),
            };
            Some(Diagnostic {
                range: range(m, &d["range"])?,
                severity: match d["severity"].as_u64() {
                    Some(2) => Severity::Warning,
                    Some(3) => Severity::Info,
                    Some(4) => Severity::Hint,
                    _ => Severity::Error,
                },
                message: d["message"].as_str()?.to_string(),
                source: [d["source"].as_str().unwrap_or_default(), &code].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" "),
            })
        })
        .collect();
    // the most serious one is drawn last, on top
    out.sort_by_key(|d| std::cmp::Reverse(d.severity));
    out
}

// ---- locations

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Location {
    pub path: PathBuf,
    pub line: usize,
    pub col16: usize,
}

/// `Location`, `Location[]` or `LocationLink[]`; targets that are not files are left out.
pub fn parse_locations(v: &Value, platform: &str) -> Vec<Location> {
    let one = std::slice::from_ref(v);
    v.as_array()
        .map_or(one, Vec::as_slice)
        .iter()
        .filter_map(|l| {
            let link = l["targetUri"].as_str();
            let r = if link.is_some() { if l["targetSelectionRange"].is_object() { &l["targetSelectionRange"] } else { &l["targetRange"] } } else { &l["range"] };
            let path = tm_lsp::uri_to_path(link.or(l["uri"].as_str())?, platform)?;
            Some(Location { path: path.into(), line: r["start"]["line"].as_u64()? as usize, col16: r["start"]["character"].as_u64()? as usize })
        })
        .collect()
}

// ---- completion

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub label: String,
    /// Directly behind the name, such as the parameters.
    pub signature: String,
    pub detail: String,
    /// The server was asked for the detail it left out.
    pub described: bool,
    pub kind: &'static str,
    /// What to insert, and whether it is a snippet.
    pub text: String,
    pub snippet: bool,
    filter: String,
    sort: String,
    /// Characters replaced before and after the caret, as it was when the list was requested; `None`: the word.
    replace: Option<(usize, usize)>,
    /// Edits elsewhere, such as the import the item needs.
    pub additional: Vec<Value>,
    pub raw: Value,
}

const KINDS: [&str; 25] = [
    "text", "method", "function", "constructor", "field", "variable", "class", "interface", "module", "property", "unit", "value", "enum", "keyword", "snippet", "color", "file", "reference", "folder",
    "enum member", "constant", "struct", "event", "operator", "type parameter",
];

/// The open completion list of one document.
#[derive(Clone, Debug, PartialEq)]
pub struct Completion {
    pub doc: u64,
    pub items: Vec<Item>,
    /// Items that match what is typed, best first.
    pub shown: Vec<usize>,
    pub selected: usize,
    /// Start of the word being completed, and the caret when the list was requested.
    pub word_start: usize,
    asked_at: usize,
    /// The server left items out; typing on asks again.
    pub incomplete: bool,
}

/// What accepting an item does to the text.
#[derive(Clone, Debug, PartialEq)]
pub struct Insertion {
    pub before: usize,
    pub after: usize,
    pub text: String,
    /// Selected afterwards, relative to the start of `text`.
    pub select: Range<usize>,
    /// The tab stops of a snippet in the order Tab visits them; `$0` is the last.
    pub stops: Vec<Range<usize>>,
}

impl Completion {
    /// A server's answer (or null) together with items from other sources, which never use the server's defaults.
    pub fn with(doc: u64, answer: &Value, more: &Value, m: &EditorModel, asked_at: usize) -> Option<Self> {
        let extra = Self::new(doc, more, m, asked_at);
        let Some(mut c) = Self::new(doc, answer, m, asked_at) else { return extra };
        c.items.extend(extra.into_iter().flat_map(|e| e.items));
        c.refilter(m).then_some(c)
    }

    /// `asked_at` is the caret the list was requested for; `m` may have changed since.
    pub fn new(doc: u64, answer: &Value, m: &EditorModel, asked_at: usize) -> Option<Self> {
        let list = answer.as_array().or_else(|| answer["items"].as_array())?;
        let defaults = &answer["itemDefaults"];
        let span = |e: &Value| -> Option<(usize, usize)> {
            // with an insert and a replace range the text after the caret stays
            let r = range(m, if e["insert"].is_object() { &e["insert"] } else if e["range"].is_object() { &e["range"] } else { e })?;
            Some((asked_at.saturating_sub(r.start), r.end.saturating_sub(asked_at)))
        };
        let items = list
            .iter()
            .filter_map(|it| {
                let label = it["label"].as_str()?.to_string();
                let own = &it["textEdit"];
                let (replace, given) = if own.is_object() {
                    (span(own), own["newText"].as_str())
                } else if defaults["editRange"].is_object() {
                    // such a list carries the text in textEditText (LSP 3.17)
                    (span(&defaults["editRange"]), it["textEditText"].as_str())
                } else {
                    (None, None)
                };
                Some(Item {
                    signature: it["labelDetails"]["detail"].as_str().unwrap_or_default().to_string(),
                    detail: first_line(it["labelDetails"]["description"].as_str().or(it["detail"].as_str())),
                    described: false,
                    kind: it["kind"].as_u64().and_then(|k| KINDS.get((k as usize).checked_sub(1)?)).copied().unwrap_or(""),
                    text: given.or(it["insertText"].as_str()).unwrap_or(&label).to_string(),
                    snippet: it["insertTextFormat"].as_u64().or(defaults["insertTextFormat"].as_u64()) == Some(2),
                    filter: it["filterText"].as_str().unwrap_or(&label).to_string(),
                    sort: it["sortText"].as_str().unwrap_or(&label).to_string(),
                    replace,
                    additional: it["additionalTextEdits"].as_array().cloned().unwrap_or_default(),
                    raw: it.clone(),
                    label,
                })
            })
            .collect();
        let word_start = m.word_at(asked_at).start.min(asked_at);
        let mut c = Self { doc, items, shown: vec![], selected: 0, word_start, asked_at, incomplete: answer["isIncomplete"] == true };
        c.refilter(m).then_some(c)
    }

    /// Follow the typed text. False when the caret left the word or nothing matches: the list closes.
    pub fn refilter(&mut self, m: &EditorModel) -> bool {
        let caret = m.primary().head;
        if caret < self.word_start || !m.primary().is_empty() || m.word_at(caret).start < self.word_start.min(caret) {
            return false;
        }
        let typed = m.slice(self.word_start..caret);
        if typed.chars().any(|c| !c.is_alphanumeric() && c != '_') {
            return false;
        }
        let mut scored: Vec<(i32, usize)> = self.items.iter().enumerate().filter_map(|(i, it)| Some((fuzzy_score(&typed, it.filter.trim_start_matches(|c: char| !c.is_alphanumeric() && c != '_'))?, i))).collect();
        // text typed in full comes first, whatever the server thinks; otherwise closeness, then the server's order
        let rank = |i: usize| (!self.items[i].filter.starts_with(&typed), &self.items[i].sort);
        scored.sort_by(|a, b| if typed.is_empty() { self.items[a.1].sort.cmp(&self.items[b.1].sort) } else { rank(a.1).0.cmp(&rank(b.1).0).then(b.0.cmp(&a.0)).then(rank(a.1).1.cmp(rank(b.1).1)) });
        self.shown = scored.into_iter().map(|(_, i)| i).collect();
        self.selected = if typed.is_empty() { self.shown.iter().position(|i| self.items[*i].raw["preselect"] == true).unwrap_or(0) } else { 0 };
        !self.shown.is_empty()
    }

    pub fn step(&mut self, by: isize) {
        let n = self.shown.len().max(1) as isize;
        self.selected = (self.selected as isize + by).rem_euclid(n) as usize;
    }

    /// The chosen item when it has no detail and nobody asked for it yet; from now on it counts as asked for.
    pub fn undescribed(&mut self) -> Option<(usize, Value)> {
        let i = *self.shown.get(self.selected)?;
        let it = self.items.get_mut(i).filter(|it| it.detail.is_empty() && !it.described && it.raw["textmason"] != true)?;
        it.described = true;
        Some((i, it.raw.clone()))
    }

    /// The server's answer about the item `i`, if it is still the one that was asked about.
    pub fn describe(&mut self, i: usize, raw: &Value, full: &Value) {
        if let Some(it) = self.items.get_mut(i).filter(|it| it.raw == *raw) {
            it.detail = first_line(full["detail"].as_str());
        }
    }

    pub fn chosen(&self) -> Option<&Item> {
        self.items.get(*self.shown.get(self.selected)?)
    }

    pub fn insertion(&self, m: &EditorModel) -> Option<Insertion> {
        let it = self.chosen()?;
        let caret = m.primary().head;
        let (before, after) = match it.replace {
            // what was typed since the request belongs to the replaced text
            Some((b, a)) => (b + caret.saturating_sub(self.asked_at), a),
            None => (caret - self.word_start, 0),
        };
        let line = m.line(m.line_col(caret).0);
        let indent: String = line.chars().take_while(|c| *c == ' ' || *c == '\t').collect();
        let text = it.text.replace("\r\n", "\n").replace('\n', &format!("\n{indent}"));
        let (text, select, stops) = if it.snippet {
            let (t, stops) = expand_stops(&text);
            let n = t.chars().count();
            (t, stops.first().cloned().unwrap_or(n..n), stops)
        } else {
            let n = text.chars().count();
            (text, n..n, vec![])
        };
        Some(Insertion { before, after, text, select, stops })
    }
}

fn first_line(s: Option<&str>) -> String {
    s.unwrap_or_default().lines().next().unwrap_or_default().to_string()
}

/// Snippet text without its marks, and what to select: the first tab stop, or the end.
pub fn expand_snippet(s: &str) -> (String, Range<usize>) {
    let (text, stops) = expand_stops(s);
    let end = text.chars().count();
    (text, stops.into_iter().next().unwrap_or(end..end))
}

/// Snippet text without its marks, and its tab stops in the order Tab visits them.
pub fn expand_stops(s: &str) -> (String, Vec<Range<usize>>) {
    let chars: Vec<char> = s.chars().collect();
    let (mut out, mut stops) = (vec![], vec![]);
    expand(&chars, 0, false, &mut out, &mut stops);
    // a number used twice is one stop: the first place in the text
    stops.sort_by_key(|(n, r): &(u32, Range<usize>)| (*n == 0, *n, r.start));
    stops.dedup_by_key(|(n, _)| *n);
    // $0 is where the caret ends up, by default behind everything
    if stops.last().is_some_and(|(n, _)| *n > 0) {
        stops.push((0, out.len()..out.len()));
    }
    (out.into_iter().collect(), stops.into_iter().map(|s| s.1).collect())
}

/// Copies `c` from `i` on; inside a placeholder up to its closing brace. Returns the next index.
fn expand(c: &[char], mut i: usize, nested: bool, out: &mut Vec<char>, stops: &mut Vec<(u32, Range<usize>)>) -> usize {
    while i < c.len() {
        match c[i] {
            '\\' if i + 1 < c.len() && "$}\\".contains(c[i + 1]) => {
                out.push(c[i + 1]);
                i += 2;
            }
            '}' if nested => return i + 1,
            '$' => {
                let braced = c.get(i + 1) == Some(&'{');
                let from = i + 1 + usize::from(braced);
                let digits = c[from.min(c.len())..].iter().take_while(|d| d.is_ascii_digit()).count();
                let name = c[from.min(c.len())..].iter().take_while(|d| d.is_ascii_alphanumeric() || **d == '_').count();
                if name == 0 {
                    out.push('$');
                    i += 1;
                    continue;
                }
                let number: Option<u32> = (digits > 0).then(|| c[from..from + digits].iter().collect::<String>().parse().unwrap_or(u32::MAX));
                let start = out.len();
                i = from + if number.is_some() { digits } else { name };
                if braced {
                    match c.get(i) {
                        Some(':') => i = expand(c, i + 1, true, out, stops),
                        Some('|') => {
                            // a choice: its first value
                            let end = c[i + 1..].iter().position(|x| *x == '|').map_or(c.len(), |p| i + 1 + p);
                            out.extend(c[i + 1..end].iter().take_while(|x| **x != ','));
                            i = (end + 2).min(c.len());
                        }
                        // a transform or the end: nothing to show for it
                        _ => i = c[i..].iter().position(|x| *x == '}').map_or(c.len(), |p| i + p + 1),
                    }
                }
                if let Some(n) = number {
                    stops.push((n, start..out.len()));
                }
            }
            x => {
                out.push(x);
                i += 1;
            }
        }
    }
    i
}

/// Text edits of an answer as character ranges, in the order they appear in the text.
pub fn parse_edits(list: &[Value], m: &EditorModel) -> Vec<(Range<usize>, String)> {
    let mut out: Vec<_> = list.iter().filter_map(|e| Some((range(m, &e["range"])?, e["newText"].as_str()?.to_string()))).collect();
    out.sort_by_key(|(r, _)| (r.start, r.end));
    out
}

#[cfg(test)]
#[path = "lsp_tests.rs"]
mod tests;
