//! Keyboard routing for the Find in Files, Go to File and Run and Debug text fields. They reuse the single-line field
//! editing of the find bar; Enter turns into an [`Act`] the view carries out (it needs the async services).
use crate::debug::DebugField;
use crate::editor::{EditorModel, Motion};
use crate::search::SearchField;
use crate::state::{field_edit, EditCmd, Focus, Outcome, State};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    StartSearch,
    /// Open the file chosen in Go to File (`quick_open.chosen()`).
    OpenChosen,
    AddWatch,
    Evaluate,
    AddFunctionBreakpoint,
}

const SEARCH_ORDER: [SearchField; 4] = [SearchField::Query, SearchField::Replace, SearchField::Include, SearchField::Exclude];

impl State {
    pub(crate) fn feature_field(&self) -> Option<&EditorModel> {
        match self.focus {
            Focus::Search(f) => Some(self.search.field(f)),
            Focus::QuickOpen => Some(&self.quick_open.query),
            Focus::Debug(f) => Some(self.debug.field(f)),
            _ => None,
        }
    }

    pub(crate) fn feature_field_mut(&mut self) -> Option<&mut EditorModel> {
        match self.focus {
            Focus::Search(f) => Some(self.search.field_mut(f)),
            Focus::QuickOpen => Some(&mut self.quick_open.query),
            Focus::Debug(f) => Some(self.debug.field_mut(f)),
            _ => None,
        }
    }

    pub(crate) fn edit_feature_field(&mut self, cmd: EditCmd) -> Outcome {
        let act = |a| Outcome::Act(a);
        match (self.focus, cmd) {
            (Focus::QuickOpen, EditCmd::Move(Motion::Up, _)) => self.quick_open.move_selection(false),
            (Focus::QuickOpen, EditCmd::Move(Motion::Down, _)) => self.quick_open.move_selection(true),
            (Focus::QuickOpen, EditCmd::Enter | EditCmd::ShiftEnter) => {
                let chosen = self.quick_open.chosen().is_some();
                self.close_quick_open();
                return if chosen { act(Act::OpenChosen) } else { Outcome::Done };
            }
            (Focus::QuickOpen, EditCmd::Escape) => self.close_quick_open(),
            (Focus::Search(_), EditCmd::Enter | EditCmd::ShiftEnter) => return act(Act::StartSearch),
            (Focus::Search(f), EditCmd::Tab | EditCmd::Outdent) => {
                let i = SEARCH_ORDER.iter().position(|x| *x == f).unwrap_or(0);
                let next = if cmd == EditCmd::Tab { (i + 1) % 4 } else { (i + 3) % 4 };
                self.focus = Focus::Search(SEARCH_ORDER[next]);
            }
            (Focus::Debug(f), EditCmd::Enter | EditCmd::ShiftEnter) => {
                return act(match f {
                    DebugField::Watch => Act::AddWatch,
                    DebugField::Repl => Act::Evaluate,
                    DebugField::FunctionBreakpoint => Act::AddFunctionBreakpoint,
                })
            }
            (Focus::Search(_) | Focus::Debug(_), EditCmd::Escape) => self.focus = Focus::Editor,
            (_, other) => {
                if let Some(m) = self.feature_field_mut() {
                    field_edit(m, other);
                }
                if self.focus == Focus::QuickOpen {
                    self.quick_open.refilter();
                }
            }
        }
        Outcome::Done
    }

    pub fn open_quick_open(&mut self) {
        let root = self.explorer.root.clone();
        let docs = self.docs.iter().filter_map(|d| d.doc.path.as_ref()).map(|p| p.to_string_lossy().into_owned()).collect();
        self.palette.open = false;
        self.quick_open.show(root, docs);
        self.focus = Focus::QuickOpen;
    }

    pub fn close_quick_open(&mut self) {
        self.quick_open.close();
        self.focus = Focus::Editor;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::Document;
    use std::path::PathBuf;

    #[test]
    fn search_fields_take_text_cycle_with_tab_and_enter_starts_the_search() {
        let mut s = State::new(vec![]);
        s.focus = Focus::Search(SearchField::Query);
        s.type_text("needle\n");
        assert_eq!(s.search.query.text(), "needle");
        assert_eq!(s.edit(EditCmd::Tab), Outcome::Done);
        assert_eq!(s.focus, Focus::Search(SearchField::Replace));
        s.paste("pin");
        s.edit(EditCmd::Backspace);
        assert_eq!(s.search.replacement.text(), "pi");
        s.edit(EditCmd::Outdent);
        s.edit(EditCmd::Outdent);
        assert_eq!(s.focus, Focus::Search(SearchField::Exclude));
        assert_eq!(s.edit(EditCmd::Enter), Outcome::Act(Act::StartSearch));
        assert!(s.copy_text().is_some());
        s.edit(EditCmd::Escape);
        assert_eq!(s.focus, Focus::Editor);
    }

    #[test]
    fn go_to_file_filters_moves_and_opens_the_choice() {
        let mut s = State::new(vec![]);
        s.add(Document::open(PathBuf::from("/r/open.rs"), "", "utf8".into(), false, "LF"));
        s.explorer.root = Some("/r".into());
        s.open_quick_open();
        assert_eq!((s.focus, s.quick_open.loading), (Focus::QuickOpen, true));
        s.quick_open.set_files(vec!["/r/a/main.rs".into(), "/r/b/lib.rs".into()], false);
        s.type_text("lib");
        assert_eq!(s.quick_open.chosen().as_deref(), Some("/r/b/lib.rs"));
        s.edit(EditCmd::Backspace);
        s.edit(EditCmd::Backspace);
        s.edit(EditCmd::Backspace);
        s.edit(EditCmd::Move(Motion::Down, false));
        s.edit(EditCmd::Move(Motion::Up, false));
        s.edit(EditCmd::Move(Motion::Down, false));
        assert_eq!(s.quick_open.chosen().as_deref(), Some("/r/a/main.rs"));
        assert_eq!(s.edit(EditCmd::Enter), Outcome::Act(Act::OpenChosen));
        assert_eq!((s.focus, s.quick_open.open), (Focus::Editor, false));
        assert_eq!(s.quick_open.chosen().as_deref(), Some("/r/a/main.rs"), "the choice is kept for the view");
        s.open_quick_open();
        s.type_text("zzz");
        assert_eq!(s.edit(EditCmd::Enter), Outcome::Done);
        s.open_quick_open();
        s.edit(EditCmd::Escape);
        assert!(!s.quick_open.open);
    }

    #[test]
    fn debug_fields_turn_enter_into_actions() {
        let mut s = State::new(vec![]);
        for (f, a) in [(DebugField::Watch, Act::AddWatch), (DebugField::Repl, Act::Evaluate), (DebugField::FunctionBreakpoint, Act::AddFunctionBreakpoint)] {
            s.focus = Focus::Debug(f);
            s.type_text("x");
            assert_eq!(s.edit(EditCmd::Enter), Outcome::Act(a));
            assert_eq!(s.debug.field(f).text(), "x");
        }
        s.edit(EditCmd::Escape);
        assert_eq!(s.focus, Focus::Editor);
        assert!(s.feature_field().is_none());
    }
}
