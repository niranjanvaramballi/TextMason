//! Dialog forms as plain data: what a dialog asks and what the user answered. The AI key, the Remote sites, the
//! extension permission confirmation and every small question use the same [`Form`], drawn by `ui::dialog_view`.
//! [`Form`] and [`Answers`] have no `Debug`: they can carry passwords, which must never reach a log.
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Input {
    Text,
    /// Several lines: Shift+Enter starts a new one.
    Area,
    /// Drawn as dots; cannot be copied out of the field.
    Secret,
    Check,
    /// One of [`Field::options`].
    Choice,
}

#[derive(Clone)]
pub struct Field {
    pub id: &'static str,
    pub label: String,
    pub hint: String,
    pub placeholder: String,
    pub input: Input,
    /// The text, "true"/"false" for a check box, or the chosen option's value.
    pub value: String,
    /// (value, label)
    pub options: Vec<(String, String)>,
}

#[derive(Clone, Default)]
pub struct Form {
    pub title: String,
    /// Paragraphs above the fields.
    pub detail: Vec<String>,
    /// Shown in the error colour under the detail.
    pub warning: String,
    pub fields: Vec<Field>,
    pub ok: String,
}

impl Form {
    pub fn new(title: impl Into<String>, ok: impl Into<String>) -> Self {
        Self { title: title.into(), ok: ok.into(), ..Self::default() }
    }

    pub fn detail(mut self, text: impl Into<String>) -> Self {
        let text = text.into();
        if !text.is_empty() {
            self.detail.push(text);
        }
        self
    }

    pub fn warning(mut self, text: impl Into<String>) -> Self {
        self.warning = text.into();
        self
    }

    fn field(mut self, id: &'static str, label: impl Into<String>, input: Input, value: String, options: Vec<(String, String)>) -> Self {
        self.fields.push(Field { id, label: label.into(), hint: String::new(), placeholder: String::new(), input, value, options });
        self
    }

    pub fn text(self, id: &'static str, label: impl Into<String>, value: impl Into<String>) -> Self {
        self.field(id, label, Input::Text, value.into(), vec![])
    }

    pub fn area(self, id: &'static str, label: impl Into<String>, value: impl Into<String>) -> Self {
        self.field(id, label, Input::Area, value.into(), vec![]).hint("Shift+Enter starts a new line")
    }

    /// Always starts empty: a saved secret is never read back into the UI.
    pub fn secret(self, id: &'static str, label: impl Into<String>) -> Self {
        self.field(id, label, Input::Secret, String::new(), vec![])
    }

    pub fn check(self, id: &'static str, label: impl Into<String>, on: bool) -> Self {
        self.field(id, label, Input::Check, on.to_string(), vec![])
    }

    /// An unknown `value` selects the first option.
    pub fn choice(self, id: &'static str, label: impl Into<String>, value: &str, options: Vec<(String, String)>) -> Self {
        let value = options.iter().find(|(v, _)| v == value).or(options.first()).map(|(v, _)| v.clone()).unwrap_or_default();
        self.field(id, label, Input::Choice, value, options)
    }

    /// Placeholder of the field added last.
    pub fn placeholder(mut self, text: impl Into<String>) -> Self {
        if let Some(f) = self.fields.last_mut() {
            f.placeholder = text.into();
        }
        self
    }

    /// Explanation under the field added last.
    pub fn hint(mut self, text: impl Into<String>) -> Self {
        if let Some(f) = self.fields.last_mut() {
            f.hint = text.into();
        }
        self
    }

    pub fn answers(&self) -> Answers {
        Answers(self.fields.iter().map(|f| (f.id, f.value.clone())).collect())
    }
}

/// Field values by id. Missing ids read as empty / unticked.
pub struct Answers(pub HashMap<&'static str, String>);

impl Answers {
    pub fn text(&self, id: &str) -> &str {
        self.0.get(id).map_or("", String::as_str)
    }
    pub fn trimmed(&self, id: &str) -> String {
        self.text(id).trim().to_string()
    }
    pub fn checked(&self, id: &str) -> bool {
        self.text(id) == "true"
    }
}

/// The option before or after `value`, wrapping around.
pub fn step_choice(options: &[(String, String)], value: &str, forward: bool) -> String {
    let n = options.len();
    if n == 0 {
        return value.to_string();
    }
    let i = options.iter().position(|(v, _)| v == value).unwrap_or(0);
    options[if forward { (i + 1) % n } else { (i + n - 1) % n }].0.clone()
}

/// Soft-wrap positions for a text box in a fixed-width font: character ranges of at most `cols` characters, broken
/// after a space where the row has one, and at every line break. A trailing line break yields a last empty row.
pub fn wrap_rows(text: &[char], cols: usize) -> Vec<std::ops::Range<usize>> {
    let cols = cols.max(1);
    let mut rows = vec![];
    let mut start = 0;
    let mut i = 0;
    while i < text.len() {
        if text[i] == '\n' {
            rows.push(start..i);
            start = i + 1;
        } else if i - start == cols {
            let cut = text[start..i].iter().rposition(|c| *c == ' ').map_or(i, |p| start + p + 1);
            rows.push(start..cut);
            start = cut;
            continue;
        }
        i += 1;
    }
    rows.push(start..text.len());
    rows
}

/// The part of a one-line text to draw so that the caret stays in a field `cols` characters wide.
pub fn visible_slice(len: usize, caret: usize, cols: usize) -> std::ops::Range<usize> {
    let cols = cols.max(1);
    if len < cols {
        return 0..len;
    }
    let start = (caret + 1).saturating_sub(cols);
    start..(start + cols).min(len)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opts(v: &[&str]) -> Vec<(String, String)> {
        v.iter().map(|s| (s.to_string(), s.to_uppercase())).collect()
    }

    #[test]
    fn a_form_collects_its_fields() {
        let f = Form::new("Connect", "OK")
            .detail("")
            .detail("Why")
            .warning("Careful")
            .text("host", "Host", " h ")
            .placeholder("example.com")
            .secret("pw", "Password")
            .hint("Asked when needed")
            .check("save", "Save", true)
            .choice("kind", "Protocol", "nope", opts(&["sftp", "ftp"]));
        assert_eq!((f.detail.len(), f.warning.as_str()), (1, "Careful"));
        assert_eq!(f.fields[0].placeholder, "example.com");
        assert_eq!((f.fields[1].hint.as_str(), f.fields[1].value.as_str()), ("Asked when needed", ""));
        let a = f.answers();
        assert_eq!((a.trimmed("host").as_str(), a.checked("save"), a.text("kind"), a.text("missing")), ("h", true, "sftp", ""));
        assert!(Form::new("t", "o").hint("ignored").placeholder("ignored").fields.is_empty());
    }

    #[test]
    fn choices_step_and_wrap() {
        let o = opts(&["a", "b", "c"]);
        assert_eq!(step_choice(&o, "a", true), "b");
        assert_eq!(step_choice(&o, "c", true), "a");
        assert_eq!(step_choice(&o, "a", false), "c");
        assert_eq!(step_choice(&[], "x", true), "x");
    }

    #[test]
    fn text_wraps_at_spaces_and_line_breaks() {
        let rows = |s: &str, n| {
            let c: Vec<char> = s.chars().collect();
            wrap_rows(&c, n).into_iter().map(|r| c[r].iter().collect::<String>()).collect::<Vec<_>>()
        };
        assert_eq!(rows("", 5), [""]);
        assert_eq!(rows("hello world", 8), ["hello ", "world"]);
        assert_eq!(rows("abcdefghij", 4), ["abcd", "efgh", "ij"]);
        assert_eq!(rows("ab\ncd\n", 4), ["ab", "cd", ""]);
        assert_eq!(rows("abcd\nef", 4), ["abcd", "ef"]);
        assert_eq!(rows("xy", 0), ["x", "y"]);
    }

    #[test]
    fn long_single_line_text_follows_the_caret() {
        assert_eq!(visible_slice(3, 1, 10), 0..3);
        assert_eq!(visible_slice(50, 50, 10), 41..50);
        assert_eq!(visible_slice(50, 0, 10), 0..10);
        assert_eq!(visible_slice(50, 20, 10), 11..21);
    }
}
