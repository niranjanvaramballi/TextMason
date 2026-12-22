use super::*;
use crate::state::{EditCmd, Focus};
use serde_json::json;
use std::path::PathBuf;

const SRC: &str = "fn a() {\n    if x {\n        y\n    }\n}\nfn b() {\n    z\n}\nend";

fn state(text: &str) -> State {
    let mut s = State::new(vec![]);
    s.add(Document::open(PathBuf::from("/w/a.rs"), text, "utf8".into(), false, "LF"));
    s
}

fn at(s: &State) -> (usize, usize) {
    let m = &s.doc().unwrap().doc.model;
    m.line_col(m.primary().head)
}

fn go(s: &mut State, line: usize, col: usize) {
    let m = &mut s.doc_mut().unwrap().doc.model;
    let p = m.pos(line, col);
    m.set_caret(p);
}

fn folded(s: &State) -> Vec<usize> {
    s.doc().unwrap().doc.view.folds().iter().map(|f| f.start).collect()
}

fn mv(s: &mut State, m: Motion) {
    s.edit(EditCmd::Move(m, false));
}

#[test]
fn wrap_settings() {
    let mode = |v: Value| WrapMode::from_settings(&v);
    assert_eq!(mode(json!({})), WrapMode::Off);
    assert_eq!(mode(json!({"editor.wordWrap": "on"})).columns(70), Some(70));
    assert_eq!(mode(json!({"editor.wordWrap": "wordWrapColumn"})).columns(70), Some(100));
    let b = mode(json!({"editor.wordWrap": "bounded", "editor.wordWrapColumn": 40}));
    assert_eq!((b.columns(70), b.columns(30), WrapMode::Off.columns(9)), (Some(40), Some(30), None));
}

#[test]
fn font_sizes() {
    let size = |v: Value| font_size(&json!({ "editor.fontSize": v }));
    assert_eq!((size(json!(18)), size(json!(0)), size(json!("big")), font_size(&json!({}))), (18.0, 14.0, 14.0, 14.0));
    assert_eq!((line_height(14.0), line_height(6.0), line_height(21.0)), (20.0, 9.0, 30.0));
}

#[test]
fn toggling_wrap_overrides_the_setting_and_keeps_the_place() {
    let mut s = state(&vec!["word ".repeat(20).trim_end(); 50].join("\n"));
    s.set_viewport(10, 25);
    s.doc_mut().unwrap().scroll_top = 20.5;
    s.toggle_wrap();
    let d = s.doc().unwrap();
    assert_eq!((d.doc.view.wrap(), d.doc.view.rows_of(0)), (Some(25), 4));
    assert!(d.scroll_top < 1.0, "the caret on the first line is shown");
    s.doc_mut().unwrap().scroll_top = 80.5;
    s.set_viewport(10, 50);
    assert_eq!(s.doc().unwrap().scroll_top, 40.5, "line 20 is still at the top after the window got wider");
    s.scroll_by(1e6, 5.0);
    assert_eq!((s.doc().unwrap().scroll_top, s.doc().unwrap().scroll_left), (95.0, 0.0));
    s.toggle_wrap();
    assert!(s.doc().unwrap().doc.view.is_identity());
    s.doc_mut().unwrap().doc.wrap_setting = WrapMode::Column(30);
    s.set_viewport(10, 50);
    assert!(s.doc().unwrap().doc.view.is_identity(), "switched off by hand");
    s.toggle_wrap();
    assert_eq!(s.doc().unwrap().doc.view.wrap(), Some(30));
    State::new(vec![]).toggle_wrap();
}

#[test]
fn folding_from_the_keyboard() {
    let mut s = state(SRC);
    go(&mut s, 2, 3);
    s.fold(FoldCmd::Fold);
    assert_eq!((folded(&s), at(&s)), (vec![1], (1, 10)), "the caret stays visible");
    s.fold(FoldCmd::Fold);
    assert_eq!((folded(&s), at(&s)), (vec![0, 1], (0, 8)), "again folds the region around it");
    s.fold(FoldCmd::Unfold);
    assert_eq!(folded(&s), [1]);
    s.fold(FoldCmd::UnfoldAll);
    assert!(folded(&s).is_empty());
    s.fold(FoldCmd::FoldAll);
    assert_eq!(folded(&s), [0, 1, 5]);
    s.fold(FoldCmd::Toggle);
    assert_eq!(folded(&s), [1, 5]);
    assert!(s.toggle_fold_at(5) && s.toggle_fold_at(5) && !s.toggle_fold_at(8));
    assert_eq!(folded(&s), [1, 5]);
}

#[test]
fn carets_step_over_folds_and_open_them_when_needed() {
    let mut s = state(SRC);
    s.toggle_fold_at(0);
    mv(&mut s, Motion::Down);
    assert_eq!(at(&s), (4, 0));
    mv(&mut s, Motion::Left);
    assert_eq!(at(&s), (0, 8), "to the end of the folded line");
    mv(&mut s, Motion::Right);
    assert_eq!(at(&s), (4, 0));
    mv(&mut s, Motion::Up);
    assert_eq!(at(&s), (0, 0));
    s.edit(EditCmd::Move(Motion::LineEnd, false));
    s.edit(EditCmd::Move(Motion::Right, true));
    let p = s.doc().unwrap().doc.model.primary();
    assert_eq!((p.anchor, at(&s)), (8, (4, 0)), "a selection covers the hidden text");
    assert_eq!(folded(&s), [0]);

    mv(&mut s, Motion::DocStart);
    s.edit(EditCmd::Move(Motion::LineEnd, false));
    s.edit(EditCmd::Enter);
    assert!(folded(&s).is_empty(), "typing a new line into the region opens it");
    s.edit(EditCmd::Undo);
    s.toggle_fold_at(0);
    s.open_find(false);
    s.type_text("y");
    assert!(folded(&s).is_empty(), "a search result inside is shown");
    assert_eq!(s.focus, Focus::Find);
}

#[test]
fn undo_inside_a_fold_shows_what_changed() {
    let mut s = state(SRC);
    go(&mut s, 2, 8);
    s.type_text("new");
    mv(&mut s, Motion::DocStart);
    s.toggle_fold_at(0);
    s.edit(EditCmd::Undo);
    assert!(folded(&s).is_empty());
    assert_eq!(at(&s), (2, 8));
}

#[test]
fn breakpoints_move_with_their_lines() {
    let mut s = state("one\n  two\nthree\nfour\nfive");
    let lines = |s: &State| s.debug.breakpoints.of("/w/a.rs").iter().map(|b| b.line).collect::<Vec<_>>();
    for l in [2, 4] {
        s.debug.breakpoints.toggle("/w/a.rs", l);
    }
    go(&mut s, 0, 3);
    s.edit(EditCmd::Enter);
    assert_eq!(lines(&s), [3, 5]);
    go(&mut s, 2, 2);
    s.edit(EditCmd::Enter);
    assert_eq!(lines(&s), [4, 6], "Enter before the text of a line pushes it down with its breakpoint");
    s.edit(EditCmd::Move(Motion::LineEnd, false));
    s.edit(EditCmd::Enter);
    assert_eq!(lines(&s), [4, 7], "Enter after it does not");
    s.edit(EditCmd::Undo);
    s.edit(EditCmd::Undo);
    s.edit(EditCmd::Undo);
    assert_eq!(lines(&s), [2, 4]);
    s.type_text("abc");
    assert_eq!(lines(&s), [2, 4]);
    go(&mut s, 1, 0);
    s.edit(EditCmd::DeleteLine);
    assert_eq!(lines(&s), [3], "a deleted line takes its breakpoint along");
    assert!(s.moved_breakpoints.contains("/w/a.rs"));
    assert!(s.sync_breakpoints().is_empty());
}

#[test]
fn a_reload_keeps_marks_on_unchanged_lines() {
    let mut s = state(SRC);
    s.debug.breakpoints.toggle("/w/a.rs", 7);
    s.toggle_fold_at(5);
    let fresh = Document::open(PathBuf::from("/w/a.rs"), &format!("// new\n{SRC}\n"), "utf8".into(), false, "LF");
    s.docs[0].doc.reloaded(fresh);
    s.sync_breakpoints();
    assert_eq!(s.debug.breakpoints.of("/w/a.rs")[0].line, 8);
    assert_eq!(folded(&s), [6]);
}

#[test]
fn centering_counts_rows() {
    let mut s = state(&"a\n".repeat(100));
    s.doc_mut().unwrap().center_line(50, 10);
    assert_eq!(s.doc().unwrap().scroll_top, 45.0);
}
