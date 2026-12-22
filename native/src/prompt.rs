//! The one-line question box at the top of the window: a name to type (new file, rename) or a list to choose from
//! (encodings). Plain state; the workbench draws it and acts on the answer.
use crate::editor::{EditorModel, Motion, Selection};
use crate::state::{field_edit, EditCmd, Focus, Outcome, State};
use crate::workspace;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PromptKind {
    /// Create a file or folder inside this folder.
    NewFile(String),
    NewFolder(String),
    Rename(String),
    ReopenWithEncoding,
    SaveWithEncoding,
}

pub struct PromptState {
    pub kind: PromptKind,
    pub title: String,
    pub query: EditorModel,
    /// (label, value) choices; empty when the answer is typed freely.
    pub items: Vec<(String, String)>,
    pub shown: Vec<usize>,
    pub selected: usize,
    pub error: Option<String>,
}

impl PromptState {
    pub fn text(kind: PromptKind, title: impl Into<String>, initial: &str) -> Self {
        Self { kind, title: title.into(), query: EditorModel::new(initial), items: vec![], shown: vec![], selected: 0, error: None }
    }

    pub fn list(kind: PromptKind, title: impl Into<String>, items: Vec<(String, String)>) -> Self {
        Self { shown: (0..items.len()).collect(), items, ..Self::text(kind, title, "") }
    }

    /// The typed text, or the value of the highlighted choice.
    pub fn answer(&self) -> Option<String> {
        if self.items.is_empty() {
            return Some(self.query.text().trim().to_string());
        }
        self.shown.get(self.selected).map(|&i| self.items[i].1.clone())
    }

    pub fn refilter(&mut self) {
        let labels: Vec<&str> = self.items.iter().map(|(l, _)| l.as_str()).collect();
        self.shown = workspace::filter(&labels, &self.query.text());
        self.selected = 0;
        self.error = None;
    }
}

/// Is `name` usable for one new file or folder? The rules are Windows' everywhere it matters, so a project made on one
/// system opens on the others; `windows` adds the ones only Windows enforces.
pub fn check_name(name: &str, windows: bool) -> Result<(), String> {
    if name.is_empty() {
        return Err("Type a name".into());
    }
    if name == "." || name == ".." {
        return Err(format!("\"{name}\" is not a file name"));
    }
    if let Some(c) = name.chars().find(|c| matches!(c, '/' | '\\') || c.is_control()) {
        return Err(if c.is_control() { "A name cannot contain control characters".into() } else { format!("A name cannot contain {c}") });
    }
    if windows {
        if let Some(c) = name.chars().find(|c| r#"<>:"|?*"#.contains(*c)) {
            return Err(format!("A name cannot contain {c} on Windows"));
        }
        if name.ends_with(['.', ' ']) {
            return Err("A name cannot end with a dot or a space on Windows".into());
        }
        let stem = name.split('.').next().unwrap_or(name).to_ascii_uppercase();
        let numbered = |p: &str| stem.strip_prefix(p).is_some_and(|n| n.len() == 1 && n.as_bytes()[0].is_ascii_digit() && n != "0");
        if ["CON", "PRN", "AUX", "NUL"].contains(&stem.as_str()) || numbered("COM") || numbered("LPT") {
            return Err(format!("{stem} is a reserved name on Windows"));
        }
    }
    Ok(())
}

impl State {
    pub fn open_prompt(&mut self, mut p: PromptState) {
        self.palette.open = false;
        if matches!(p.kind, PromptKind::Rename(_)) {
            // like file managers: the name is selected, its extension is not
            let t = p.query.text();
            let end = t.rfind('.').filter(|i| *i > 0).map_or(t.chars().count(), |i| t[..i].chars().count());
            p.query.set_selections(vec![Selection::new(0, end)], 0);
        }
        self.prompt = Some(p);
        self.focus = Focus::Prompt;
    }

    pub fn close_prompt(&mut self) {
        self.prompt = None;
        self.focus = Focus::Editor;
    }

    pub(crate) fn edit_prompt(&mut self, cmd: EditCmd) -> Outcome {
        let Some(p) = self.prompt.as_mut() else { return Outcome::Done };
        let n = p.shown.len().max(1);
        match cmd {
            EditCmd::Move(Motion::Up, _) => p.selected = (p.selected + n - 1) % n,
            EditCmd::Move(Motion::Down, _) => p.selected = (p.selected + 1) % n,
            EditCmd::Enter | EditCmd::ShiftEnter => return Outcome::Prompt,
            EditCmd::Escape => self.close_prompt(),
            other => {
                field_edit(&mut p.query, other);
                if !matches!(other, EditCmd::Move(..)) {
                    p.refilter();
                }
            }
        }
        Outcome::Done
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        for ok in ["a.txt", ".gitignore", "naïve file", "a'b"] {
            assert!(check_name(ok, true).is_ok(), "{ok}");
        }
        for bad in ["", ".", "..", "a/b", "a\\b", "a\nb"] {
            assert!(check_name(bad, false).is_err(), "{bad:?}");
        }
        for windows_only in ["a:b", "what?", "end.", "end ", "con", "NUL.txt", "com1", "LPT9.log"] {
            assert!(check_name(windows_only, true).is_err(), "{windows_only}");
            assert!(check_name(windows_only, false).is_ok(), "{windows_only}");
        }
        assert!(check_name("com0", true).is_ok() && check_name("console", true).is_ok());
    }

    #[test]
    fn typing_a_name_and_choosing_from_a_list() {
        let mut s = State::new(vec![]);
        s.open_prompt(PromptState::text(PromptKind::Rename("/w/old.tar.gz".into()), "Rename", "old.tar.gz"));
        assert_eq!(s.focus, Focus::Prompt);
        s.type_text("new");
        assert_eq!(s.prompt.as_ref().unwrap().answer().as_deref(), Some("new.gz"));
        assert_eq!(s.edit(EditCmd::Enter), Outcome::Prompt);
        s.edit(EditCmd::Escape);
        assert!(s.prompt.is_none() && s.focus == Focus::Editor);
        assert_eq!(s.edit_prompt(EditCmd::Enter), Outcome::Done);

        let items = vec![("UTF-8".to_string(), "utf8".to_string()), ("Western (Windows 1252)".to_string(), "windows1252".to_string())];
        s.open_prompt(PromptState::list(PromptKind::ReopenWithEncoding, "Encoding", items));
        s.edit(EditCmd::Move(Motion::Down, false));
        assert_eq!(s.prompt.as_ref().unwrap().answer().as_deref(), Some("windows1252"));
        s.edit(EditCmd::Move(Motion::Down, false));
        assert_eq!(s.prompt.as_ref().unwrap().answer().as_deref(), Some("utf8"));
        s.type_text("west");
        assert_eq!(s.prompt.as_ref().unwrap().answer().as_deref(), Some("windows1252"));
        s.type_text("zzz");
        assert_eq!(s.prompt.as_ref().unwrap().answer(), None);
        s.edit(EditCmd::Move(Motion::Up, false));
        s.edit(EditCmd::Backspace);
    }
}
