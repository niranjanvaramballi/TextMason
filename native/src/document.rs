//! An open file: the editor model plus what the file service told us about the bytes on disk (encoding, BOM, line
//! ending) so saving writes them back the same way.
use crate::editor::EditorModel;
use crate::syntax::{Language, Syntax};
use serde_json::{json, Value};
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
        let mut d = Self { path, model: EditorModel::new(text), syntax: None, language, encoding, bom, eol, untitled };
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

    /// Feed the model's edits to the parser; call after every editing command.
    pub fn sync_syntax(&mut self) {
        let edits = self.model.take_byte_edits();
        if let Some(s) = self.syntax.as_mut() {
            s.edit(&edits, self.model.rope());
        }
    }

    pub fn title(&self) -> String {
        match &self.path {
            Some(p) => p.file_name().map_or_else(|| p.to_string_lossy().into_owned(), |n| n.to_string_lossy().into_owned()),
            None => format!("Untitled-{}", self.untitled),
        }
    }

    pub fn is_dirty(&self) -> bool {
        self.model.is_dirty()
    }

    /// Arguments for `fs:write` to `path`: same encoding, BOM and line ending as when the file was read.
    pub fn write_args(&self, path: &Path, on_unrepresentable: Option<&str>) -> Vec<Value> {
        let mut opts = json!({ "encoding": self.encoding, "eol": self.eol, "bom": self.bom });
        if let Some(u) = on_unrepresentable {
            opts["onUnrepresentable"] = json!(u);
        }
        vec![json!(path.to_string_lossy()), json!(self.model.text()), opts]
    }

    /// Record a successful save (the service may have switched the encoding to UTF-8 on request).
    pub fn saved_as(&mut self, path: PathBuf, answer: &Value, version: u64) {
        if let Some(e) = answer["encoding"].as_str() {
            self.encoding = e.to_string();
        }
        if self.path.as_deref() != Some(&path) {
            self.path = Some(path.clone());
            self.set_language(Language::from_path(&path.to_string_lossy()));
        }
        self.model.mark_saved_version(version);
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
        let a = d.write_args(Path::new("/t/a.py"), Some("utf8"));
        assert_eq!(a[1], json!("x"));
        assert_eq!(a[2]["onUnrepresentable"], json!("utf8"));
        assert_eq!(a[2]["bom"], json!(false));
        let v = d.model.version();
        d.saved_as(PathBuf::from("/t/a.py"), &json!({"ok": true, "encoding": "utf8"}), v);
        assert!(!d.is_dirty());
        assert_eq!(d.language, Language::Python);
        assert_eq!(d.title(), "a.py");
        d.saved_as(PathBuf::from("/t/a.py"), &json!({"ok": true}), v);
        assert!(d.write_args(Path::new("/t/a.py"), None)[2].get("onUnrepresentable").is_none());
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
