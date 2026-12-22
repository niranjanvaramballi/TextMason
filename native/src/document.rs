//! An open file: the editor model plus what the file service told us about the bytes on disk (encoding, BOM, line
//! ending) so saving writes them back the same way.
use crate::editor::{CommentStyle, DisplayMap, EditorModel, LineEdit, TextChange};
use crate::syntax::{Language, Syntax};
use crate::view::WrapMode;
use serde_json::{json, Value};
use std::ops::Range;
use std::path::{Path, PathBuf};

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
        let language = path.as_deref().map_or(Language::PlainText, |p| Language::from_path(&p.to_string_lossy()));
        let mut d = Self { path, model: EditorModel::new(text), syntax: None, language, encoding, bom, eol, untitled, lossless: true, disk: None, view: DisplayMap::default(), wrap_setting: WrapMode::Off, trim_on_save: false, newline_on_save: false, wrap_toggled: None, line_edits: vec![], lsp_changes: None, diagnostics: vec![] };
        d.set_language(language);
        d
    }

    pub fn set_language(&mut self, lang: Language) {
        self.language = lang;
        self.syntax = Syntax::new(lang);
        if let Some(s) = self.syntax.as_mut() {
            s.parse(self.model.rope());
        }
        self.model.take_byte_edits();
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
        if !self.diagnostics.is_empty() {
            for c in &changes {
                let new = c.text.chars().count();
                let shift = |p: usize| if p >= c.range.end { p - c.range.len() + new } else { p.min(c.range.start) };
                // text typed at the end of a problem is not part of it
                self.diagnostics.iter_mut().for_each(|d| d.range = shift(d.range.start)..if d.range.end == c.range.end && c.range.is_empty() { d.range.end } else { shift(d.range.end) });
            }
        }
        let lines: Vec<LineEdit> = changes.iter().map(LineEdit::from).collect();
        self.view.edited(&lines, self.model.rope());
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
            None => format!("Untitled-{}", self.untitled),
        }
    }

    pub fn comment_style(&self) -> Option<CommentStyle> {
        CommentStyle::for_file(&self.path.as_ref()?.to_string_lossy())
    }

    pub fn is_dirty(&self) -> bool {
        self.model.is_dirty()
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
        if self.path.as_deref() != Some(&path) {
            self.path = Some(path.clone());
            self.set_language(Language::from_path(&path.to_string_lossy()));
        }
        self.model.mark_saved_version(version);
    }

    /// Take over the text and format the file was just read with, as one undoable step.
    pub fn reloaded(&mut self, fresh: Document) {
        self.model.replace_all_text(&fresh.model.text());
        self.model.mark_saved();
        (self.encoding, self.bom, self.eol, self.disk, self.lossless) = (fresh.encoding, fresh.bom, fresh.eol, fresh.disk, fresh.lossless);
        self.sync_syntax();
    }

    /// The file was renamed or moved; its bytes and the unsaved edits are the same.
    pub fn moved_to(&mut self, path: PathBuf) {
        let language = Language::from_path(&path.to_string_lossy());
        self.path = Some(path);
        if language != self.language {
            self.set_language(language);
        }
    }

    /// The encoding the next save uses (an id of [`ENCODINGS`]). UTF-16 files need a byte order mark to be recognised.
    pub fn set_encoding(&mut self, id: &str) {
        self.encoding = if id == "utf8bom" { "utf8" } else { id }.to_string();
        self.bom = matches!(id, "utf8bom" | "utf16le" | "utf16be");
        self.lossless = true;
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
