//! An open file: the editor model plus what the file service told us about the bytes on disk (encoding, BOM, line
//! ending) so saving writes them back the same way.
use crate::editor::{CommentStyle, DisplayMap, EditorModel, LineEdit, TextChange};
use crate::editor::{map_line, Selection};
use crate::file_rules::{detect_indentation, rules_for, Rules};
use crate::languages::{self, Mode};
use crate::syntax::{Language, Syntax, MAX_PARSE_BYTES};
use crate::udl::{LineSyntax, Udl};
use crate::view::WrapMode;
use serde_json::{json, Value};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub struct Document {
    pub path: Option<PathBuf>,
    pub model: EditorModel,
    pub syntax: Option<Syntax>,
    pub language: Language,
    pub encoding: String,
    pub bom: bool,
    pub eol: &'static str,
    pub untitled: usize,
    /// False when the bytes on disk did not decode cleanly: saving would change them, so the first save asks.
    pub lossless: bool,
    /// The text is read-only because of its file, and not because the user said so: the file is marked read-only, or it
    /// did not decode cleanly.
    pub locked: bool,
    /// Modification time and size when the file was last read or written, to notice changes by other programs.
    pub disk: Option<DiskSig>,
    /// Screen rows: word wrap and folded regions.
    pub view: DisplayMap,
    pub wrap_setting: WrapMode,
    /// `files.trimTrailingWhitespace` and `files.insertFinalNewline`.
    pub trim_on_save: bool,
    pub newline_on_save: bool,
    /// Alt+Z on this document.
    pub wrap_toggled: Option<bool>,
    /// Edits not yet applied to line-based marks outside the document (breakpoints).
    pub line_edits: Vec<LineEdit>,
    /// Edits not yet sent to the language server, kept only while one has the document open.
    pub lsp_changes: Option<Vec<TextChange>>,
    /// Problems the language server reported, as character ranges that move with the text until the next report.
    pub diagnostics: Vec<Diagnostic>,
    /// The language mode, and whether the user picked it instead of the file name.
    pub mode: Mode,
    pub mode_chosen: bool,
    /// Highlighting of languages without a grammar.
    pub line_syntax: Option<LineSyntax>,
    /// Bookmarked lines, ascending.
    pub bookmarks: Vec<usize>,
    /// Where the text changed last.
    pub last_edit: Option<usize>,
    /// Follow the end of the file as it grows.
    pub tail: bool,
    /// Title of a document that has no file, such as a tool's output.
    pub name: Option<String>,
    /// Shows something of the app's own (keyboard reference, notices): not part of the session, never unsaved.
    pub scratch: bool,
    /// Indentation picked for this document: (spaces, size).
    pub indent_chosen: Option<(bool, usize)>,
    /// Indentation found in the text when it was opened; a size of 0 leaves it to the settings.
    indent_found: Option<(bool, usize)>,
    /// Settings that `.editorconfig` and the document classes make for this file.
    pub rules: Rules,
    /// Carets, scrolling and folds in the other editor group, while it shows this document too.
    pub parked: Option<ParkedView>,
    /// Words that are not in the dictionary.
    pub misspelled: Vec<Range<usize>>,
    /// Tab stops of the snippet being filled in, in order, and the current one.
    pub stops: Option<(Vec<Range<usize>>, usize)>,
}

/// How a document is shown in the group that does not have the keyboard.
#[derive(Default)]
pub struct ParkedView {
    pub sels: Vec<Selection>,
    pub primary: usize,
    pub view: DisplayMap,
    pub scroll_top: f32,
    pub scroll_left: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Error,
    Warning,
    Info,
    Hint,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    pub range: Range<usize>,
    pub severity: Severity,
    pub message: String,
    /// "rustc E0308": where the message comes from.
    pub source: String,
}

/// (modification time in ms, size in bytes) as the file service reports them.
pub type DiskSig = (f64, u64);

/// The signature in an `fs:read`, `fs:write`, `fs:stat` or `fs:changed` answer; `None` when the file does not exist.
pub fn disk_sig(v: &Value) -> Option<DiskSig> {
    if v["exists"].as_bool() == Some(false) {
        return None;
    }
    Some((v["mtime"].as_f64()?, v["size"].as_u64()?))
}

/// Answers the user gave to the file service's questions while saving.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WriteChoice {
    /// What to do with characters the encoding cannot store: `utf8` or `replace`.
    pub on_unrepresentable: Option<&'static str>,
    pub clear_readonly: bool,
}

/// What `fs:read` answered, reduced to what the editor can show.
#[derive(Debug, PartialEq)]
pub enum ReadOutcome {
    Text { text: String, encoding: String, bom: bool, eol: &'static str },
    /// Over the large-file threshold: read again with `force` (the editor renders only visible lines).
    Large,
    Binary,
    /// Long text comes in pieces fetched with `fs:readChunk`.
    Chunked { id: String, count: usize, encoding: String, bom: bool, eol: &'static str },
}

fn eol_of(v: &Value) -> &'static str {
    match v["eol"].as_str() {
        Some("CRLF") => "CRLF",
        Some("CR") => "CR",
        _ => "LF",
    }
}

pub fn parse_read(v: &Value) -> Result<ReadOutcome, String> {
    if v["large"].as_bool() == Some(true) {
        return Ok(ReadOutcome::Large);
    }
    if v["binary"].as_bool() == Some(true) {
        return Ok(ReadOutcome::Binary);
    }
    let encoding = v["encoding"].as_str().unwrap_or("utf8").to_string();
    let bom = v["bom"].as_bool().unwrap_or(false);
    let eol = eol_of(v);
    if let Some(t) = v["text"].as_str() {
        return Ok(ReadOutcome::Text { text: t.to_string(), encoding, bom, eol });
    }
    if let (Some(id), Some(count)) = (v["chunked"]["id"].as_str(), v["chunked"]["count"].as_u64()) {
        return Ok(ReadOutcome::Chunked { id: id.to_string(), count: count as usize, encoding, bom, eol });
    }
    Err("The file service returned no text".into())
}

impl Document {
    pub fn untitled(n: usize) -> Self {
        Self::build(None, "", "utf8".into(), false, if cfg!(windows) { "CRLF" } else { "LF" }, n)
    }

    pub fn open(path: PathBuf, text: &str, encoding: String, bom: bool, eol: &'static str) -> Self {
        Self::build(Some(path), text, encoding, bom, eol, 0)
    }

    fn build(path: Option<PathBuf>, text: &str, encoding: String, bom: bool, eol: &'static str, untitled: usize) -> Self {
        let mut d = Self {
            path, model: EditorModel::new(text), syntax: None, language: Language::PlainText, encoding, bom, eol, untitled, lossless: true, locked: false, disk: None, view: DisplayMap::default(), wrap_setting: WrapMode::Off,
            trim_on_save: false, newline_on_save: false, wrap_toggled: None, line_edits: vec![], lsp_changes: None, diagnostics: vec![], mode: languages::plain_text(), mode_chosen: false, line_syntax: None,
            bookmarks: vec![], last_edit: None, tail: false, name: None, scratch: false, indent_chosen: None, indent_found: None, rules: Rules::default(), parked: None, misspelled: vec![], stops: None,
        };
        d.detect_mode(&[]);
        d.indent_found = detect_indentation(d.model.rope().lines().map(|l| l.to_string().into()));
        d
    }

    /// Indentation, wrapping and clean-up: what the user picked for this document, then the rules for its file, what the
    /// text itself uses, and the general settings.
    pub fn apply_rules(&mut self, s: &Value) {
        let name = self.path.as_ref().map_or_else(|| self.title(), |p| p.to_string_lossy().into_owned());
        self.rules = rules_for(&name, self.path.is_some(), s);
        let r = &self.rules;
        let general = s["editor.tabSize"].as_u64().filter(|n| (1..=16).contains(n)).unwrap_or(4) as usize;
        let found = self.indent_found.map(|(spaces, n)| (spaces, if n == 0 { general } else { n }));
        let (spaces, size) = found.unwrap_or((s["editor.insertSpaces"].as_bool().unwrap_or(true), general));
        let (spaces, size) = (r.insert_spaces.unwrap_or(spaces), r.tab_size.unwrap_or(size));
        (self.model.insert_spaces, self.model.tab_size) = self.indent_chosen.unwrap_or((spaces, size));
        self.trim_on_save = r.trim_trailing.unwrap_or(s["files.trimTrailingWhitespace"] == true);
        self.newline_on_save = r.final_newline.unwrap_or(s["files.insertFinalNewline"] == true);
        self.wrap_setting = match &r.word_wrap {
            Some(w) => WrapMode::from_settings(&json!({ "editor.wordWrap": w, "editor.wordWrapColumn": s["editor.wordWrapColumn"] })),
            None => WrapMode::from_settings(s),
        };
    }

    /// Take the language from the file's name and first line, unless the user picked one.
    pub fn detect_mode(&mut self, user: &[Arc<Udl>]) {
        if self.mode_chosen {
            return;
        }
        let first: String = self.model.rope().line(0).chars().take(300).filter(|c| *c != '\n').collect();
        let mode = match (&self.path, &self.name) {
            (Some(p), _) => languages::detect(&p.to_string_lossy(), &first, user),
            (None, Some(n)) => languages::detect(n, "", user),
            _ => return,
        };
        if mode != self.mode {
            self.set_mode(mode);
        }
    }

    pub fn set_mode(&mut self, mode: Mode) {
        self.language = mode.grammar;
        self.syntax = Syntax::new(mode.grammar);
        if let Some(s) = self.syntax.as_mut() {
            s.parse(self.model.rope());
        }
        self.line_syntax = mode.custom.as_ref().filter(|_| self.model.rope().len_bytes() <= MAX_PARSE_BYTES).map(|u| LineSyntax::new(u.0.clone()));
        self.mode = mode;
        self.model.take_byte_edits();
    }

    /// Is this byte of the text inside a comment or a string?
    pub fn is_literal(&self, byte: usize) -> bool {
        self.syntax.as_ref().is_some_and(|s| s.is_literal(byte)) || self.line_syntax.as_ref().is_some_and(|s| s.is_literal(self.model.rope(), byte))
    }

    /// Is the word at this byte a keyword of the language?
    pub fn is_keyword(&self, byte: usize) -> bool {
        let rope = self.model.rope();
        let (line, keyword) = (rope.byte_to_line(byte), crate::syntax::Token::Keyword);
        let at = byte - rope.line_to_byte(line);
        let parsed = self.syntax.as_ref().is_some_and(|s| s.highlight_bytes(rope, byte..byte + 1).iter().any(|(_, t)| *t == keyword));
        parsed || self.line_syntax.as_ref().is_some_and(|s| s.highlight(rope, line).iter().any(|(r, t)| r.contains(&at) && *t == keyword))
    }

    /// Is this byte in a block of code in Markdown?
    pub fn in_code_block(&self, byte: usize) -> bool {
        self.syntax.as_ref().is_some_and(|s| s.in_code_block(byte))
    }

    /// Feed the model's edits to the parser and to everything kept per line; call after every editing command.
    pub fn sync_syntax(&mut self) {
        let edits = self.model.take_byte_edits();
        if let Some(s) = self.syntax.as_mut() {
            s.edit(&edits, self.model.rope());
        }
        let changes = self.model.take_changes();
        if changes.is_empty() {
            return;
        }
        // a check of the whole text is out of date as soon as it changes
        self.diagnostics.retain(|d| d.source != "validate");
        for c in &changes {
            self.last_edit = Some(c.range.start);
            let new = c.text.chars().count();
            let shift = |p: usize| if p >= c.range.end { p - c.range.len() + new } else { p.min(c.range.start) };
            // text typed at the end of a problem is not part of it
            let moved = |r: &Range<usize>| shift(r.start)..if r.end == c.range.end && c.range.is_empty() { r.end } else { shift(r.end) };
            self.diagnostics.iter_mut().for_each(|d| d.range = moved(&d.range));
            // a word being edited is looked up again; until then it is not marked
            self.misspelled.retain_mut(|r| {
                let touched = c.range.start <= r.end && c.range.end >= r.start;
                *r = moved(r);
                !touched
            });
            if let Some((stops, at)) = self.stops.as_mut() {
                for (i, r) in stops.iter_mut().enumerate() {
                    // what is typed at the current stop belongs to it, also at its very end
                    let inside = i == *at && c.range.start >= r.start && c.range.end <= r.end;
                    *r = if inside { r.start..r.end - c.range.len() + new } else { shift(r.start)..shift(r.end) };
                }
            }
            if let Some(p) = self.parked.as_mut() {
                p.sels.iter_mut().for_each(|s| *s = Selection::new(shift(s.anchor), shift(s.head)));
            }
        }
        let lines: Vec<LineEdit> = changes.iter().map(LineEdit::from).collect();
        self.view.edited(&lines, self.model.rope());
        if let Some(p) = self.parked.as_mut() {
            p.view.edited(&lines, self.model.rope());
        }
        if let Some(s) = &self.line_syntax {
            s.changed(lines.iter().map(|e| e.start).min().unwrap_or(0));
        }
        if !self.bookmarks.is_empty() {
            for e in &lines {
                self.bookmarks = self.bookmarks.iter().filter_map(|b| map_line(*b, e)).collect();
            }
            self.bookmarks.dedup();
        }
        if self.path.is_some() {
            self.line_edits.extend(lines.into_iter().filter(|e| e.old_end != e.new_end || e.start != e.old_end));
        }
        if let Some(pending) = self.lsp_changes.as_mut() {
            pending.extend(changes);
        }
    }

    pub fn title(&self) -> String {
        match &self.path {
            Some(p) => p.file_name().map_or_else(|| p.to_string_lossy().into_owned(), |n| n.to_string_lossy().into_owned()),
            None => self.name.clone().unwrap_or_else(|| format!("Untitled-{}", self.untitled)),
        }
    }

    pub fn comment_style(&self) -> Option<CommentStyle> {
        // the table by file name knows more languages than can be highlighted
        let by_name = || CommentStyle::for_file(&self.path.as_ref()?.to_string_lossy());
        let own = || match languages::comments(&self.mode) {
            (Some(line), _) => Some(CommentStyle { open: line.into(), close: "".into() }),
            (None, Some((open, close))) => Some(CommentStyle { open: open.into(), close: close.into() }),
            _ => None,
        };
        if self.mode_chosen || self.mode.custom.is_some() { own().or_else(by_name) } else { by_name().or_else(own) }
    }

    /// The marks around a block comment.
    pub fn block_comment(&self) -> Option<(String, String)> {
        languages::comments(&self.mode).1
    }

    pub fn is_dirty(&self) -> bool {
        !self.scratch && self.model.is_dirty()
    }

    /// Clean the text up as the settings ask, as one undoable step.
    pub fn prepare_save(&mut self) {
        self.model.tidy(self.trim_on_save, self.newline_on_save);
        self.sync_syntax();
    }

    /// Arguments for `fs:write` to `path`: same encoding, BOM and line ending as when the file was read.
    pub fn write_args(&self, path: &Path, choice: WriteChoice) -> Vec<Value> {
        let mut opts = json!({ "encoding": self.encoding, "eol": self.eol, "bom": self.bom });
        if let Some(u) = choice.on_unrepresentable {
            opts["onUnrepresentable"] = json!(u);
        }
        if choice.clear_readonly {
            opts["clearReadonly"] = json!(true);
        }
        vec![json!(path.to_string_lossy()), json!(self.model.text()), opts]
    }

    /// Record a successful save (the service may have switched the encoding to UTF-8 on request).
    pub fn saved_as(&mut self, path: PathBuf, answer: &Value, version: u64) {
        if let Some(e) = answer["encoding"].as_str() {
            self.encoding = e.to_string();
        }
        self.disk = disk_sig(answer);
        self.lossless = true;
        self.unlock();
        if self.path.as_deref() != Some(&path) {
            self.path = Some(path);
            self.name = None;
            self.detect_mode(&[]);
        }
        self.model.mark_saved_version(version);
    }

    /// Protect the text of a file that is read-only on disk or did not decode cleanly.
    pub fn lock_for(&mut self, file_read_only: bool) {
        self.locked = file_read_only || !self.lossless;
        self.model.read_only |= self.locked;
    }

    /// The user wants to edit it anyway, or the reason is gone.
    pub fn unlock(&mut self) {
        if std::mem::take(&mut self.locked) {
            self.model.read_only = false;
        }
    }

    /// Take over the text and format the file was just read with, as one undoable step.
    pub fn reloaded(&mut self, fresh: Document) {
        self.unlock();
        let by_user = std::mem::take(&mut self.model.read_only);
        self.model.replace_all_text(&fresh.model.text());
        self.locked = fresh.locked;
        self.model.read_only = by_user || fresh.locked;
        self.model.mark_saved();
        (self.encoding, self.bom, self.eol, self.disk, self.lossless) = (fresh.encoding, fresh.bom, fresh.eol, fresh.disk, fresh.lossless);
        self.sync_syntax();
    }

    /// The file was renamed or moved; its bytes and the unsaved edits are the same.
    pub fn moved_to(&mut self, path: PathBuf) {
        self.path = Some(path);
        self.detect_mode(&[]);
    }

    /// The encoding the next save uses (an id of [`ENCODINGS`]). UTF-16 files need a byte order mark to be recognised.
    pub fn set_encoding(&mut self, id: &str) {
        self.encoding = if id == "utf8bom" { "utf8" } else { id }.to_string();
        self.bom = matches!(id, "utf8bom" | "utf16le" | "utf16be");
        self.lossless = true;
        self.unlock();
    }

    /// Status-bar label for the encoding id used by the file service.
    pub fn encoding_label(&self) -> String {
        let base = match self.encoding.as_str() {
            "utf8" => "UTF-8".to_string(),
            "utf16le" => "UTF-16 LE".to_string(),
            "utf16be" => "UTF-16 BE".to_string(),
            other => other.to_uppercase(),
        };
        if self.bom && self.encoding == "utf8" { format!("{base} with BOM") } else { base }
    }
}

/// (label, id) of the encodings the file service knows. `utf8bom` is UTF-8 written with a byte order mark.
pub const ENCODINGS: [(&str, &str); 28] = [
    ("UTF-8", "utf8"),
    ("UTF-8 with BOM", "utf8bom"),
    ("UTF-16 LE", "utf16le"),
    ("UTF-16 BE", "utf16be"),
    ("Western (Windows 1252)", "windows1252"),
    ("Western (ISO 8859-1)", "iso88591"),
    ("Western (ISO 8859-15)", "iso885915"),
    ("Western (Mac Roman)", "macroman"),
    ("DOS (CP 437)", "cp437"),
    ("DOS (CP 850)", "cp850"),
    ("Central European (Windows 1250)", "windows1250"),
    ("Central European (ISO 8859-2)", "iso88592"),
    ("Cyrillic (Windows 1251)", "windows1251"),
    ("Cyrillic (KOI8-R)", "koi8r"),
    ("Cyrillic (ISO 8859-5)", "iso88595"),
    ("Greek (Windows 1253)", "windows1253"),
    ("Turkish (Windows 1254)", "windows1254"),
    ("Hebrew (Windows 1255)", "windows1255"),
    ("Arabic (Windows 1256)", "windows1256"),
    ("Baltic (Windows 1257)", "windows1257"),
    ("Vietnamese (Windows 1258)", "windows1258"),
    ("Thai (Windows 874)", "windows874"),
    ("Japanese (Shift JIS)", "shiftjis"),
    ("Japanese (EUC-JP)", "eucjp"),
    ("Simplified Chinese (GBK)", "gbk"),
    ("Simplified Chinese (GB 18030)", "gb18030"),
    ("Traditional Chinese (Big5)", "big5"),
    ("Korean (EUC-KR)", "euckr"),
];

#[derive(Debug, PartialEq, Eq)]
pub enum SaveAnswer {
    Saved,
    /// Characters the encoding cannot store; the UI asks whether to save as UTF-8.
    Unrepresentable(Vec<String>),
    ReadOnly,
    Failed(String),
}

pub fn parse_write(v: &Value) -> SaveAnswer {
    if v["ok"].as_bool() == Some(true) {
        return SaveAnswer::Saved;
    }
    match v["error"].as_str() {
        Some("unrepresentable") => SaveAnswer::Unrepresentable(v["chars"].as_array().map(|a| a.iter().filter_map(|c| c.as_str().map(String::from)).collect()).unwrap_or_default()),
        Some("readonly") => SaveAnswer::ReadOnly,
        Some(code) => SaveAnswer::Failed(v["message"].as_str().map_or_else(|| code.to_string(), String::from)),
        None => SaveAnswer::Failed("Save failed".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_answers() {
        assert_eq!(parse_read(&json!({"large": true})).unwrap(), ReadOutcome::Large);
        assert_eq!(parse_read(&json!({"binary": true})).unwrap(), ReadOutcome::Binary);
        assert_eq!(
            parse_read(&json!({"text": "a", "encoding": "utf16le", "bom": true, "eol": "CRLF"})).unwrap(),
            ReadOutcome::Text { text: "a".into(), encoding: "utf16le".into(), bom: true, eol: "CRLF" }
        );
        assert_eq!(
            parse_read(&json!({"chunked": {"id": "r1", "count": 3}, "eol": "CR"})).unwrap(),
            ReadOutcome::Chunked { id: "r1".into(), count: 3, encoding: "utf8".into(), bom: false, eol: "CR" }
        );
        assert!(parse_read(&json!({})).is_err());
    }

    #[test]
    fn documents_pick_language_and_title() {
        let d = Document::open(PathBuf::from("/p/main.rs"), "fn a() {}\r\n", "utf8".into(), true, "CRLF");
        assert_eq!((d.title(), d.language, d.model.text().as_str()), ("main.rs".to_string(), Language::Rust, "fn a() {}\n"));
        assert!(d.syntax.as_ref().is_some_and(|s| s.has_tree()));
        assert_eq!(d.encoding_label(), "UTF-8 with BOM");
        let u = Document::untitled(3);
        assert_eq!((u.title(), u.language), ("Untitled-3".to_string(), Language::PlainText));
        assert!(u.syntax.is_none() && !u.is_dirty());
        let mut x = Document::open(PathBuf::from("/"), "", "windows1252".into(), false, "LF");
        assert_eq!(x.title(), "/");
        assert_eq!(x.encoding_label(), "WINDOWS1252");
        x.encoding = "utf16be".into();
        assert_eq!(x.encoding_label(), "UTF-16 BE");
        x.encoding = "utf16le".into();
        assert_eq!(x.encoding_label(), "UTF-16 LE");
    }

    #[test]
    fn write_args_keep_the_file_format_and_save_updates_state() {
        let mut d = Document::untitled(1);
        d.model.type_text("x");
        d.sync_syntax();
        assert!(d.is_dirty());
        let a = d.write_args(Path::new("/t/a.py"), WriteChoice { on_unrepresentable: Some("utf8"), clear_readonly: true });
        assert_eq!(a[1], json!("x"));
        assert_eq!(a[2]["onUnrepresentable"], json!("utf8"));
        assert_eq!(a[2]["bom"], json!(false));
        assert_eq!(a[2]["clearReadonly"], json!(true));
        let v = d.model.version();
        d.saved_as(PathBuf::from("/t/a.py"), &json!({"ok": true, "encoding": "utf8"}), v);
        assert!(!d.is_dirty());
        assert_eq!(d.language, Language::Python);
        assert_eq!(d.title(), "a.py");
        d.saved_as(PathBuf::from("/t/a.py"), &json!({"ok": true, "mtime": 5.5, "size": 7}), v);
        assert_eq!(d.disk, Some((5.5, 7)));
        let plain = d.write_args(Path::new("/t/a.py"), WriteChoice::default());
        assert!(plain[2].get("onUnrepresentable").is_none() && plain[2].get("clearReadonly").is_none());
        assert_eq!(disk_sig(&json!({"exists": false, "mtime": 1.0, "size": 1})), None);
    }

    #[test]
    fn files_that_must_not_change_by_accident_are_locked() {
        let fresh = |lossless: bool, read_only: bool| {
            let mut d = Document::open(PathBuf::from("/t/a.txt"), "x", "utf8".into(), false, "LF");
            d.lossless = lossless;
            d.lock_for(read_only);
            d
        };
        let state = |d: &Document| (d.locked, d.model.read_only);
        assert_eq!([fresh(true, false), fresh(false, false), fresh(true, true)].map(|d| state(&d)), [(false, false), (true, true), (true, true)]);
        // another encoding that fits, a new encoding for the file, or a save ends it
        let mut d = fresh(false, false);
        d.reloaded(fresh(true, false));
        assert_eq!(state(&d), (false, false));
        d.reloaded(fresh(true, true));
        assert_eq!(state(&d), (true, true));
        d.set_encoding("utf8");
        assert_eq!(state(&d), (false, false));
        d.reloaded(fresh(true, true));
        d.saved_as(PathBuf::from("/t/b.txt"), &json!({ "ok": true }), 0);
        assert_eq!(state(&d), (false, false));
        // what the user made read-only stays so
        d.model.read_only = true;
        d.reloaded(fresh(true, false));
        d.saved_as(PathBuf::from("/t/b.txt"), &json!({ "ok": true }), 0);
        assert_eq!(state(&d), (false, true));
    }

    #[test]
    fn choosing_an_encoding() {
        let mut d = Document::untitled(1);
        d.set_encoding("utf8bom");
        assert_eq!((d.encoding_label().as_str(), d.bom), ("UTF-8 with BOM", true));
        d.set_encoding("utf16be");
        assert!(d.bom);
        d.set_encoding("koi8r");
        assert_eq!((d.encoding_label().as_str(), d.bom), ("KOI8R", false));
        d.moved_to(PathBuf::from("/t/b.py"));
        assert_eq!((d.title().as_str(), d.language), ("b.py", Language::Python));
    }

    #[test]
    fn write_answers() {
        assert_eq!(parse_write(&json!({"ok": true})), SaveAnswer::Saved);
        assert_eq!(parse_write(&json!({"ok": false, "error": "unrepresentable", "chars": ["€"]})), SaveAnswer::Unrepresentable(vec!["€".into()]));
        assert_eq!(parse_write(&json!({"ok": false, "error": "readonly"})), SaveAnswer::ReadOnly);
        assert_eq!(parse_write(&json!({"ok": false, "error": "EACCES", "message": "denied"})), SaveAnswer::Failed("denied".into()));
        assert_eq!(parse_write(&json!({"ok": false, "error": "EIO"})), SaveAnswer::Failed("EIO".into()));
        assert_eq!(parse_write(&json!(null)), SaveAnswer::Failed("Save failed".into()));
    }
}
