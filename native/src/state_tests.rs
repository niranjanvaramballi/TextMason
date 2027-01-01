use super::*;
use std::path::PathBuf;

fn state() -> State {
    State::new(vec!["File: Save", "File: Open Folder", "View: Toggle Theme", "Find: Replace"])
}

fn with_doc(text: &str) -> State {
    let mut s = state();
    s.add(Document::open(PathBuf::from("/w/a.rs"), text, "utf8".into(), false, "LF"));
    s
}

fn text(s: &State) -> String {
    s.doc().unwrap().doc.model.text()
}

#[test]
fn typing_goes_to_the_focused_field() {
    let mut s = with_doc("");
    s.type_text("fn");
    assert_eq!(text(&s), "fn");
    s.open_palette();
    s.type_text("the\nme");
    assert_eq!(s.palette.query.text(), "theme");
    assert_eq!(s.palette.items, vec![2]);
    assert_eq!(text(&s), "fn");
    assert_eq!(s.edit(EditCmd::Enter), Outcome::RunCommand(2));
    assert!(!s.palette.open);
    assert_eq!(s.focus, Focus::Editor);
}

#[test]
fn palette_navigation_wraps_and_escape_closes() {
    let mut s = state();
    s.open_palette();
    assert_eq!(s.palette.items.len(), 4);
    s.edit(EditCmd::Move(Motion::Up, false));
    assert_eq!(s.palette.selected, 3);
    s.edit(EditCmd::Move(Motion::Down, false));
    assert_eq!(s.palette.selected, 0);
    s.type_text("zzz");
    assert!(s.palette.items.is_empty());
    s.edit(EditCmd::Move(Motion::Down, false));
    assert_eq!(s.edit(EditCmd::Enter), Outcome::Done);
    s.open_palette();
    s.type_text("ab");
    s.edit(EditCmd::Backspace);
    s.edit(EditCmd::Move(Motion::Left, false));
    s.edit(EditCmd::SelectAll);
    s.edit(EditCmd::Delete);
    assert_eq!(s.palette.query.text(), "");
    s.edit(EditCmd::Escape);
    assert!(!s.palette.open);
    assert_eq!(s.command_title(1), "File: Open Folder");
    assert_eq!(s.command_title(99), "");
}

#[test]
fn editor_commands_edit_and_sync_syntax() {
    let mut s = with_doc("fn a() {}");
    s.edit(EditCmd::Move(Motion::LineEnd, false));
    s.edit(EditCmd::Enter);
    s.type_text("x");
    assert_eq!(text(&s), "fn a() {}\nx");
    for c in [EditCmd::Backspace, EditCmd::Undo, EditCmd::Redo, EditCmd::Tab, EditCmd::Outdent, EditCmd::SelectAll, EditCmd::Delete] {
        s.edit(c);
    }
    assert_eq!(text(&s), "");
    s.edit(EditCmd::Undo);
    s.edit(EditCmd::Move(Motion::DocStart, false));
    s.edit(EditCmd::SelectNextOccurrence);
    s.edit(EditCmd::SelectAllOccurrences);
    s.edit(EditCmd::AddCaretBelow);
    s.edit(EditCmd::AddCaretAbove);
    assert!(s.doc().unwrap().doc.model.selections().len() > 1);
    s.edit(EditCmd::Escape);
    assert_eq!(s.doc().unwrap().doc.model.selections().len(), 1);
    s.edit(EditCmd::DeleteWordRight);
    s.edit(EditCmd::DeleteWordLeft);
    s.edit(EditCmd::DeleteLine);
    s.edit(EditCmd::Move(Motion::PageDown(0), true));
    s.edit(EditCmd::Move(Motion::PageUp(0), false));
    let d = &s.doc().unwrap().doc;
    assert!(d.syntax.as_ref().unwrap().has_tree());
    assert!(d.is_dirty());
}

#[test]
fn clipboard_follows_focus() {
    let mut s = with_doc("one\ntwo");
    assert_eq!(s.copy_text().as_deref(), Some("one\n"));
    assert_eq!(s.cut().as_deref(), Some("one\n"));
    assert_eq!(text(&s), "two");
    s.paste("A\n");
    assert_eq!(text(&s), "A\ntwo");
    s.open_find(false);
    s.paste("tw\no");
    assert_eq!(s.find.query.text(), "two");
    s.edit(EditCmd::SelectAll);
    assert_eq!(s.copy_text().as_deref(), Some("two"));
    assert_eq!(s.cut().as_deref(), Some("two"));
    assert_eq!(s.find.query.text(), "");
    let mut empty = state();
    assert_eq!(empty.copy_text(), None);
    assert_eq!(empty.cut(), None);
    empty.type_text("x");
    empty.edit(EditCmd::Backspace);
}

#[test]
fn find_bar_highlights_steps_and_replaces() {
    let mut s = with_doc("cat dog cat\ncat");
    s.open_find(false);
    assert_eq!(s.focus, Focus::Find);
    s.type_text("cat");
    assert_eq!(s.find.matches, vec![0..3, 8..11, 12..15]);
    assert_eq!(s.match_label(), "1 of 3");
    s.edit(EditCmd::Enter);
    assert_eq!(s.match_label(), "2 of 3");
    s.edit(EditCmd::ShiftEnter);
    assert_eq!(s.match_label(), "1 of 3");
    s.toggle_option(FindToggle::Regex);
    s.edit(EditCmd::SelectAll);
    s.type_text("(");
    assert!(s.match_label().starts_with("Invalid"));
    s.edit(EditCmd::Enter);
    assert!(s.status.as_ref().unwrap().1);
    s.edit(EditCmd::Backspace);
    assert_eq!(s.match_label(), "");
    s.toggle_option(FindToggle::Regex);
    s.toggle_option(FindToggle::Case);
    s.toggle_option(FindToggle::Word);
    s.type_text("dog");
    assert_eq!(s.find.matches.len(), 1);
    s.type_text("x");
    assert_eq!(s.match_label(), "No results");
    s.edit(EditCmd::Enter);
    assert_eq!(s.status.as_ref().unwrap().0, "No results");
    s.edit(EditCmd::Escape);
    assert!(!s.find.open && s.find.matches.is_empty());
}

#[test]
fn replace_one_and_all() {
    let mut s = with_doc("a1 a2 a3");
    s.open_find(true);
    assert_eq!(s.focus, Focus::Find);
    s.type_text("a");
    s.edit(EditCmd::Tab);
    assert_eq!(s.focus, Focus::Replace);
    s.type_text("b");
    s.edit(EditCmd::Enter);
    assert_eq!(text(&s), "b1 a2 a3");
    s.edit(EditCmd::Outdent);
    assert_eq!(s.focus, Focus::Find);
    s.replace_all();
    assert_eq!(text(&s), "b1 b2 b3");
    assert_eq!(s.status.as_ref().unwrap().0, "Replaced 2 occurrences");
    s.find.query = EditorModel::new("b1");
    s.replace_all();
    assert_eq!(s.status.as_ref().unwrap().0, "Replaced 1 occurrence");
    s.find.opts.regex = true;
    s.find.query = EditorModel::new("(");
    s.replace_all();
    assert!(s.status.as_ref().unwrap().1);
    s.edit(EditCmd::Escape);
    assert_eq!(s.focus, Focus::Editor);
}

#[test]
fn find_is_seeded_from_the_selection() {
    let mut s = with_doc("alpha beta alpha");
    s.edit(EditCmd::SelectNextOccurrence);
    s.open_find(true);
    assert_eq!(s.find.query.text(), "alpha");
    assert_eq!(s.focus, Focus::Replace);
    assert_eq!(s.find.matches.len(), 2);
    s.focus = Focus::Editor;
    s.type_text("x");
    assert_eq!(s.find.matches.len(), 1);
    s.edit(EditCmd::Escape);
    assert!(!s.find.open);
}

#[test]
fn tabs_open_activate_cycle_and_close() {
    let mut s = state();
    s.new_untitled();
    s.new_untitled();
    s.add(Document::open(PathBuf::from("/w/a.rs"), "", "utf8".into(), false, "LF"));
    s.add(Document::open(PathBuf::from("/w/a.rs"), "dup", "utf8".into(), false, "LF"));
    assert_eq!(s.docs.len(), 3);
    assert_eq!(s.find_open_path(std::path::Path::new("/w/a.rs")), Some(2));
    assert_eq!(s.docs[1].doc.title(), "Untitled-2");
    assert_eq!(s.index_of(s.docs[1].id), Some(1));
    assert_eq!(s.index_of(999), None);
    s.cycle_tab(true);
    assert_eq!(s.active, Some(0));
    s.cycle_tab(false);
    assert_eq!(s.active, Some(2));
    s.activate(9);
    assert_eq!(s.active, Some(2));
    s.close(2);
    assert_eq!(s.active, Some(1));
    s.close(9);
    s.close(0);
    s.close(0);
    assert_eq!((s.active, s.docs.len()), (None, 0));
    s.cycle_tab(true);
    s.reveal_caret();
    s.scroll_by(3.0, 1.0);
}

#[test]
fn scrolling_reveals_the_caret_and_clamps() {
    let mut s = with_doc(&"x\n".repeat(100));
    s.viewport_lines = 10;
    s.viewport_cols = 20;
    s.edit(EditCmd::Move(Motion::PageDown(0), false));
    assert_eq!(s.doc().unwrap().doc.model.line_col(s.doc().unwrap().doc.model.primary().head).0, 9);
    assert_eq!(s.doc().unwrap().scroll_top, 1.0);
    s.edit(EditCmd::Move(Motion::DocEnd, false));
    assert_eq!(s.doc().unwrap().scroll_top, 92.0);
    s.edit(EditCmd::Move(Motion::DocStart, false));
    assert_eq!(s.doc().unwrap().scroll_top, 0.0);
    s.scroll_by(-5.0, -3.0);
    assert_eq!((s.doc().unwrap().scroll_top, s.doc().unwrap().scroll_left), (0.0, 0.0));
    s.scroll_by(1000.0, 0.0);
    assert_eq!(s.doc().unwrap().scroll_top, 96.0);
    s.type_text(&"y".repeat(40));
    assert_eq!(s.doc().unwrap().scroll_left, 28.0);
    s.edit(EditCmd::Move(Motion::LineStart, false));
    assert_eq!(s.doc().unwrap().scroll_left, 0.0);
}

#[test]
fn status_messages() {
    let mut s = state();
    s.set_status("Saved", false);
    assert_eq!(s.status, Some(("Saved".to_string(), false)));
    s.open_find(false);
    assert_eq!(s.match_label(), "");
}

#[test]
fn input_target_follows_focus() {
    let mut s = with_doc("abc");
    assert_eq!(s.target().unwrap().text(), "abc");
    s.target_mut().unwrap().set_caret(1);
    s.open_palette();
    s.type_text("q");
    assert_eq!(s.target().unwrap().text(), "q");
    s.target_mut().unwrap().select_all();
    s.close_palette();
    assert_eq!(s.target().unwrap().primary().head, 1);
    let mut e = state();
    assert!(e.target().is_none() && e.target_mut().is_none());
}

#[test]
fn new_commands_keep_an_open_palette_filled() {
    let mut s = State::new(vec!["Beta"]);
    s.open_palette();
    s.type_text("al");
    assert!(s.palette.items.is_empty());
    s.set_command_titles(vec!["Beta".into(), "Alpha".into()]);
    assert_eq!(s.palette.items, [1], "what was typed still counts");
    s.close_palette();
    s.set_command_titles(vec!["Alpha".into()]);
    assert!(s.palette.items.is_empty());
}
