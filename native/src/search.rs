//! Find in Files view-model: the query fields, the streamed results from `search:start` / `search:event`, the row list
//! the virtualised view draws, and the text work for Replace All. Plain Rust; the GPUI view is `ui::search_view`.
use crate::editor::find::{replacements, FindOptions};
use crate::editor::model::normalize_eol;
use crate::editor::EditorModel;
use ropey::Rope;
use serde_json::{json, Value};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchField {
    Query,
    Replace,
    Include,
    Exclude,
}

/// One match as the search service reports it: 1-based line, UTF-16 column and length, and the line's text (a window
/// of it for very long lines) with the match at UTF-16 offset `offset`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    pub line: usize,
    pub column: usize,
    pub length: usize,
    pub text: String,
    pub offset: usize,
}

/// Characters shown in front of a match: all of them up to the first number, otherwise the last ones.
const MAX_BEFORE: usize = 24;
const KEPT_BEFORE: usize = 16;

impl Hit {
    fn parse(v: &Value) -> Option<Hit> {
        let n = |k: &str| v[k].as_u64().map(|x| x as usize);
        Some(Hit { line: n("line")?, column: n("column")?, length: n("length").unwrap_or(0), text: v["text"].as_str()?.to_string(), offset: n("offsetInText").unwrap_or(0) })
    }

    /// The line split around the match (before, match, after) for display: without leading whitespace, and beginning
    /// near the match so that it is in sight in a narrow side bar.
    pub fn parts(&self) -> (String, String, String) {
        let units: Vec<u16> = self.text.encode_utf16().collect();
        let a = self.offset.min(units.len());
        let b = (self.offset + self.length).min(units.len());
        let s = |r: &[u16]| String::from_utf16_lossy(r);
        let mut before = s(&units[..a]).trim_start().to_string();
        let n = before.chars().count();
        if n > MAX_BEFORE {
            before = std::iter::once('…').chain(before.chars().skip(n - KEPT_BEFORE)).collect();
        }
        (before, s(&units[a..b]), s(&units[b..]))
    }
}

pub struct FileHits {
    pub path: String,
    pub hits: Vec<Hit>,
    pub collapsed: bool,
}

/// A row of the results list: a file header or one match (file index, match index).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchRow {
    File(usize),
    Hit(usize, usize),
}

#[derive(Default)]
pub struct SearchState {
    pub query: EditorModel,
    pub replacement: EditorModel,
    pub include: EditorModel,
    pub exclude: EditorModel,
    pub opts: FindOptions,
    /// Id of the search in flight (events of other ids are stale).
    pub running: Option<u64>,
    /// `search:start` was sent and has not answered yet; events that overtake its answer wait in `early`.
    pub pending: bool,
    /// Cancel was pressed before `search:start` answered: the id is cancelled as soon as it is known.
    pub cancel_pending: bool,
    early: Vec<Value>,
    pub files: Vec<FileHits>,
    pub total: usize,
    pub summary: Option<String>,
    pub error: Option<String>,
    /// Bumped by every new search, so answers to an older `search:start` are ignored.
    pub generation: u64,
}

/// Globs typed as `*.rs, src/**` (commas or semicolons).
pub fn split_globs(s: &str) -> Vec<String> {
    s.split([',', ';']).map(str::trim).filter(|g| !g.is_empty()).map(String::from).collect()
}

impl SearchState {
    pub fn field(&self, f: SearchField) -> &EditorModel {
        match f {
            SearchField::Query => &self.query,
            SearchField::Replace => &self.replacement,
            SearchField::Include => &self.include,
            SearchField::Exclude => &self.exclude,
        }
    }

    pub fn field_mut(&mut self, f: SearchField) -> &mut EditorModel {
        match f {
            SearchField::Query => &mut self.query,
            SearchField::Replace => &mut self.replacement,
            SearchField::Include => &mut self.include,
            SearchField::Exclude => &mut self.exclude,
        }
    }

    /// Arguments for `search:start` in `root`; None when there is nothing to search for.
    pub fn start_args(&self, root: &str) -> Option<Value> {
        let q = self.query.text();
        (!q.is_empty()).then(|| {
            json!({
                "query": q,
                "isRegex": self.opts.regex,
                "matchCase": self.opts.case_sensitive,
                "wholeWord": self.opts.whole_word,
                "folders": [root],
                "include": split_globs(&self.include.text()),
                "excludeGlobs": split_globs(&self.exclude.text()),
            })
        })
    }

    /// Clear the results for a new search; returns the generation the start answer must match, and the id of the
    /// search to cancel, if one is still running.
    pub fn begin(&mut self) -> (u64, Option<u64>) {
        self.generation += 1;
        self.files.clear();
        self.early.clear();
        self.total = 0;
        self.error = None;
        self.summary = Some("Searching…".into());
        self.pending = true;
        self.cancel_pending = false;
        (self.generation, self.running.take())
    }

    /// The answer of `search:start`: the id, or the error that stopped it. Returns the id to send `search:cancel`
    /// for when Cancel was pressed while waiting.
    pub fn started(&mut self, generation: u64, answer: Result<u64, String>) -> Option<u64> {
        if generation != self.generation {
            return None;
        }
        self.pending = false;
        match answer {
            Ok(id) => {
                self.running = Some(id);
                for e in std::mem::take(&mut self.early) {
                    self.on_event(&e);
                }
                std::mem::take(&mut self.cancel_pending).then_some(id).filter(|_| self.running.is_some())
            }
            Err(e) => {
                self.summary = None;
                self.error = Some(e);
                None
            }
        }
    }

    /// Cancel: the id to send `search:cancel` for, or None when the start has not answered yet (it is cancelled then).
    pub fn cancel(&mut self) -> Option<u64> {
        if self.pending {
            self.cancel_pending = true;
        }
        self.running
    }

    /// A `search:event` payload; true when it changed what the view shows.
    pub fn on_event(&mut self, e: &Value) -> bool {
        let Some(id) = e["id"].as_u64() else { return false };
        if self.running != Some(id) {
            if self.pending && self.running.is_none() {
                self.early.push(e.clone());
            }
            return false;
        }
        match e["type"].as_str() {
            Some("batch") => {
                for r in e["results"].as_array().into_iter().flatten() {
                    let Some(path) = r["file"].as_str() else { continue };
                    let hits: Vec<Hit> = r["matches"].as_array().into_iter().flatten().filter_map(Hit::parse).collect();
                    self.total += hits.len();
                    self.files.push(FileHits { path: path.to_string(), hits, collapsed: false });
                }
                self.summary = Some(format!("Searching… {}", count_label(self.total, self.files.len())));
            }
            Some("done") => {
                self.running = None;
                let mut s = count_label(self.total, self.files.len());
                if e["truncated"] == true {
                    s.push_str(" (result limit reached)");
                }
                if e["cancelled"] == true {
                    s.push_str(" (cancelled)");
                }
                self.summary = Some(s);
            }
            Some("error") => {
                self.running = None;
                self.summary = None;
                self.error = Some(e["message"].as_str().unwrap_or("Search failed").to_string());
            }
            _ => return false,
        }
        true
    }

    pub fn rows(&self) -> Vec<SearchRow> {
        let mut out = Vec::with_capacity(self.total + self.files.len());
        for (i, f) in self.files.iter().enumerate() {
            out.push(SearchRow::File(i));
            if !f.collapsed {
                out.extend((0..f.hits.len()).map(|k| SearchRow::Hit(i, k)));
            }
        }
        out
    }

    pub fn toggle_collapsed(&mut self, file: usize) {
        if let Some(f) = self.files.get_mut(file) {
            f.collapsed = !f.collapsed;
        }
    }

    /// The confirmation text for Replace All, or None when there is nothing to replace.
    pub fn replace_prompt(&self) -> Option<String> {
        (self.total > 0).then(|| format!("Replace {} with \"{}\"?", count_label(self.total, self.files.len()), self.replacement.text()))
    }
}

/// "1 result in 1 file", "12 results in 3 files", "No results".
pub fn count_label(total: usize, files: usize) -> String {
    if total == 0 {
        return "No results".into();
    }
    let s = |n: usize, w: &str| format!("{n} {w}{}", if n == 1 { "" } else { "s" });
    format!("{} in {}", s(total, "result"), s(files, "file"))
}

/// Character column of a UTF-16 column (both 0-based) in `line`; past the end gives the line length.
pub fn char_col(line: &str, utf16: usize) -> usize {
    let mut units = 0;
    for (i, c) in line.chars().enumerate() {
        if units >= utf16 {
            return i;
        }
        units += c.len_utf16();
    }
    line.chars().count()
}

/// Every match of `query` in `text` replaced; returns the new text and how many matches there were.
pub fn replace_in_text(text: &str, query: &str, replacement: &str, opts: FindOptions) -> Result<(String, usize), String> {
    let mut rope = Rope::from_str(text);
    let reps = replacements(&rope, query, replacement, opts)?;
    for (r, with) in reps.iter().rev() {
        rope.remove(r.clone());
        rope.insert(r.start, with);
    }
    Ok((rope.to_string(), reps.len()))
}

/// What Replace All does with a file that is not open in the editor, from its `fs:read` answer.
#[derive(Debug, PartialEq)]
pub enum FilePlan {
    /// `fs:write` arguments (same encoding, BOM and line ending as on disk) and the number of replacements.
    Write(Vec<Value>, usize),
    Unchanged,
    /// Binary, too large or not decodable without loss: writing it back could damage it.
    Skip,
}

pub fn plan_file(path: &str, read: &Value, query: &str, replacement: &str, opts: FindOptions) -> Result<FilePlan, String> {
    let Some(text) = read["text"].as_str().filter(|_| read["lossless"] != false) else { return Ok(FilePlan::Skip) };
    // a file with mixed line endings is edited as is; otherwise the text is matched with LF line ends (as in the
    // editor, so `$` behaves the same) and the service converts back to the file's line ending
    let mixed = read["mixedEol"] == true;
    let source = if mixed { text.to_string() } else { normalize_eol(text) };
    let (out, n) = replace_in_text(&source, query, replacement, opts)?;
    if n == 0 {
        return Ok(FilePlan::Unchanged);
    }
    let mut o = json!({ "encoding": read["encoding"].as_str().unwrap_or("utf8"), "bom": read["bom"] == true });
    if !mixed {
        o["eol"] = json!(read["eol"].as_str().unwrap_or("LF"));
    }
    Ok(FilePlan::Write(vec![json!(path), json!(out), o], n))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn batch(id: u64, files: &[(&str, usize)]) -> Value {
        let results: Vec<Value> =
            files.iter().map(|(f, n)| json!({"file": f, "matches": (0..*n).map(|i| json!({"line": i + 1, "column": 3, "length": 2, "text": "a ab", "offsetInText": 2})).collect::<Vec<_>>()})).collect();
        json!({"id": id, "type": "batch", "results": results})
    }

    #[test]
    fn hits_split_around_the_match_in_utf16() {
        let h = Hit { line: 1, column: 5, length: 2, text: "  😀x ab y".into(), offset: 6 };
        assert_eq!(h.parts(), ("😀x ".into(), "ab".into(), " y".into()));
        let past = Hit { line: 1, column: 1, length: 9, text: "ab".into(), offset: 1 };
        assert_eq!(past.parts(), ("a".into(), "b".into(), "".into()));
        let far = Hit { line: 1, column: 31, length: 3, text: format!("  {}0123456789abcdefhit!", "x".repeat(30)), offset: 48 };
        assert_eq!(far.parts(), ("…0123456789abcdef".into(), "hit".into(), "!".into()));
        assert_eq!(Hit::parse(&json!({"line": 1})), None);
        assert_eq!(Hit::parse(&json!({"line": 2, "column": 1, "text": "x"})), Some(Hit { line: 2, column: 1, length: 0, text: "x".into(), offset: 0 }));
    }

    #[test]
    fn start_arguments_follow_the_fields_and_options() {
        let mut s = SearchState::default();
        assert_eq!(s.start_args("/r"), None);
        s.query = EditorModel::new("fo.o");
        s.include = EditorModel::new("*.rs, src/** ;");
        s.exclude = EditorModel::new("target/**");
        s.opts = FindOptions { case_sensitive: true, whole_word: false, regex: true };
        assert_eq!(
            s.start_args("/r").unwrap(),
            json!({"query": "fo.o", "isRegex": true, "matchCase": true, "wholeWord": false, "folders": ["/r"], "include": ["*.rs", "src/**"], "excludeGlobs": ["target/**"]})
        );
        assert_eq!(split_globs(" ; ,"), Vec::<String>::new());
        for f in [SearchField::Query, SearchField::Replace, SearchField::Include, SearchField::Exclude] {
            s.field_mut(f).type_text("!");
            assert!(s.field(f).text().contains('!'));
        }
    }

    #[test]
    fn streamed_batches_build_rows_and_stale_events_are_ignored() {
        let mut s = SearchState::default();
        let (g, cancel) = s.begin();
        assert_eq!(cancel, None);
        // an event that arrives before the start answer is kept and replayed
        assert!(!s.on_event(&batch(7, &[("/r/a.rs", 2)])));
        s.started(g, Ok(7));
        assert_eq!((s.total, s.files.len()), (2, 1));
        assert!(s.on_event(&batch(7, &[("/r/b.rs", 1)])));
        assert_eq!(s.summary.as_deref(), Some("Searching… 3 results in 2 files"));
        assert!(!s.on_event(&batch(8, &[("/r/c.rs", 1)])), "other ids are stale");
        assert!(!s.on_event(&json!({"type": "batch"})));
        assert!(!s.on_event(&json!({"id": 7, "type": "progress"})));
        assert_eq!(s.rows(), vec![SearchRow::File(0), SearchRow::Hit(0, 0), SearchRow::Hit(0, 1), SearchRow::File(1), SearchRow::Hit(1, 0)]);
        s.toggle_collapsed(0);
        s.toggle_collapsed(9);
        assert_eq!(s.rows(), vec![SearchRow::File(0), SearchRow::File(1), SearchRow::Hit(1, 0)]);
        assert_eq!(s.running, Some(7));
        assert!(s.on_event(&json!({"id": 7, "type": "done", "truncated": true, "cancelled": true})));
        assert_eq!(s.summary.as_deref(), Some("3 results in 2 files (result limit reached) (cancelled)"));
        assert_eq!(s.running, None);
        s.replacement = EditorModel::new("z");
        assert_eq!(s.replace_prompt().as_deref(), Some("Replace 3 results in 2 files with \"z\"?"));
    }

    #[test]
    fn a_newer_search_wins_and_errors_are_reported() {
        let mut s = SearchState::default();
        let (g1, _) = s.begin();
        let (g2, _) = s.begin();
        s.started(g1, Ok(1));
        assert_eq!(s.running, None, "the older start answer is ignored");
        s.started(g2, Ok(2));
        let (g3, cancel) = s.begin();
        assert_eq!(cancel, Some(2));
        s.started(g3, Err("Bad argument 1".into()));
        assert_eq!((s.error.as_deref(), s.summary.as_deref()), (Some("Bad argument 1"), None));
        let (g4, _) = s.begin();
        assert_eq!(s.cancel(), None);
        assert_eq!(s.started(g4, Ok(4)), Some(4), "a cancel pressed while starting applies once the id is known");
        assert!(s.on_event(&json!({"id": 4, "type": "error", "message": "Invalid regular expression"})));
        assert_eq!(s.error.as_deref(), Some("Invalid regular expression"));
        assert!(!s.on_event(&json!({"id": 4, "type": "done"})), "a finished search ignores late events");
        let (g5, _) = s.begin();
        s.started(g5, Ok(5));
        assert!(s.on_event(&json!({"id": 5, "type": "done"})));
        assert_eq!(s.summary.as_deref(), Some("No results"));
        assert_eq!(s.replace_prompt(), None);
    }

    #[test]
    fn labels_and_columns() {
        assert_eq!(count_label(1, 1), "1 result in 1 file");
        assert_eq!(count_label(0, 0), "No results");
        assert_eq!(char_col("😀ab", 2), 1);
        assert_eq!(char_col("😀ab", 3), 2);
        assert_eq!(char_col("ab", 9), 2);
        assert_eq!(char_col("", 0), 0);
    }

    #[test]
    fn replacing_text_and_planning_closed_files() {
        let plain = FindOptions::default();
        assert_eq!(replace_in_text("a.b a.b", "a.b", "x", plain).unwrap(), ("x x".into(), 2));
        let re = FindOptions { regex: true, ..plain };
        assert_eq!(replace_in_text("k=1\nj=2", r"(\w)=(\d)", "$2=$1", re).unwrap(), ("1=k\n2=j".into(), 2));
        assert!(replace_in_text("x", "(", "", re).is_err());
        let read = json!({"text": "café\r\ncafé\r\n", "encoding": "windows1252", "bom": false, "eol": "CRLF", "lossless": true, "mixedEol": false});
        assert_eq!(
            plan_file("/r/a.txt", &read, "é", "e", plain).unwrap(),
            FilePlan::Write(vec![json!("/r/a.txt"), json!("cafe\ncafe\n"), json!({"encoding": "windows1252", "bom": false, "eol": "CRLF"})], 2)
        );
        let mixed = json!({"text": "a\r\nb\na", "encoding": "utf16le", "bom": true, "eol": "CRLF", "lossless": true, "mixedEol": true});
        assert_eq!(plan_file("/m", &mixed, "a", "c", plain).unwrap(), FilePlan::Write(vec![json!("/m"), json!("c\r\nb\nc"), json!({"encoding": "utf16le", "bom": true})], 2));
        assert_eq!(plan_file("/m", &mixed, "zz", "c", plain).unwrap(), FilePlan::Unchanged);
        assert_eq!(plan_file("/b", &json!({"binary": true}), "a", "b", plain).unwrap(), FilePlan::Skip);
        assert_eq!(plan_file("/l", &json!({"text": "a", "lossless": false}), "a", "b", plain).unwrap(), FilePlan::Skip);
        assert!(plan_file("/e", &json!({"text": "a"}), "(", "b", re).is_err());
    }
}
