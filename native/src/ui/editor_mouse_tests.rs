use super::super::testkit::{caret, setup, setup_with, text};
use super::*;
use crate::document::Document;
use gpui::{point, Entity, Modifiers, TestAppContext, VisualTestContext};
use std::path::PathBuf;

fn show(cx: &mut VisualTestContext, wb: &Entity<Workbench>, text: &str) {
    wb.update(cx, |w, cx| {
        let mut d = Document::open(PathBuf::from("/virtual/a.rs"), text, "utf8".into(), false, "LF");
        super::super::workbench::apply_settings(&w.services, &mut d);
        w.state.add(d);
        cx.notify();
    });
    cx.run_until_parked();
}

/// The middle of a character on a screen row of the window.
fn spot(cx: &mut VisualTestContext, wb: &Entity<Workbench>, row: usize, col: f32) -> Point<Pixels> {
    wb.read_with(cx, |w, _| {
        let l = w.layout.as_ref().expect("editor painted");
        point(l.text_left + l.char_width * col, l.bounds.top() + l.line_height * (row as f32 + 0.5))
    })
}

/// Text of the painted rows.
fn rows(cx: &mut VisualTestContext, wb: &Entity<Workbench>) -> Vec<(usize, usize)> {
    cx.run_until_parked();
    wb.read_with(cx, |w, _| w.layout.as_ref().unwrap().lines.iter().map(|l| (l.line, l.from)).collect())
}

#[gpui::test]
fn alt_z_wraps_and_clicks_land_on_the_wrapped_text(cx: &mut TestAppContext) {
    let (wb, cx, _) = setup(cx, "native-wrap");
    let long = "word ".repeat(200);
    show(cx, &wb, &format!("{long}\nsecond"));
    assert_eq!(rows(cx, &wb), [(0, 0), (1, 0)]);
    cx.simulate_keystrokes("alt-z");
    let r = rows(cx, &wb);
    assert!(r.len() > 3 && r[1].0 == 0 && r[1].1 > 0, "{r:?}");
    assert_eq!(r[1].1 % 5, 0, "rows break between words");
    let at = spot(cx, &wb, 1, 7.1);
    cx.simulate_click(at, Modifiers::default());
    assert_eq!(caret(cx, &wb), (0, r[1].1 + 7));
    cx.simulate_keystrokes("up");
    assert_eq!(caret(cx, &wb), (0, 7));
    cx.simulate_keystrokes("down down home");
    assert_eq!(caret(cx, &wb), (0, r[2].1));
    cx.simulate_keystrokes("left");
    assert_eq!(caret(cx, &wb), (0, r[2].1 - 1));
    // far right of a wrapped row is still that row
    let at = spot(cx, &wb, 1, 500.0);
    cx.simulate_click(at, Modifiers::default());
    assert_eq!(caret(cx, &wb), (0, r[2].1 - 1));
    let (from, to) = (spot(cx, &wb, 0, 2.1), spot(cx, &wb, 2, 3.1));
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::default());
    wb.read_with(cx, |w, _| assert_eq!(w.state.doc().unwrap().doc.model.primary().range(), 2..r[2].1 + 3));
    cx.simulate_keystrokes("alt-z");
    assert_eq!(rows(cx, &wb), [(0, 0), (1, 0)]);
}

#[gpui::test]
fn the_wrap_setting_applies_and_big_files_paint_only_what_is_visible(cx: &mut TestAppContext) {
    let (wb, cx, _) = setup_with(cx, "native-wrap-big", r#"{"editor.wordWrap": "wordWrapColumn", "editor.wordWrapColumn": 40}"#);
    show(cx, &wb, &"let some_name = another_name(with, some, arguments); // and a comment\n".repeat(50_000));
    let r = rows(cx, &wb);
    assert_eq!(r[1].0, 0, "wrapped at column 40: {r:?}");
    wb.read_with(cx, |w, _| assert!(r.len() <= w.state.viewport_lines + 2));
    cx.simulate_keystrokes("ctrl-end");
    let r = rows(cx, &wb);
    assert_eq!(r.last().unwrap().0, 50_000);
    assert_eq!(caret(cx, &wb), (50_000, 0));
    cx.simulate_keystrokes("pageup");
    assert!(caret(cx, &wb).0 > 49_900);
}

#[gpui::test]
fn folds_open_and_close_with_the_mouse_and_the_keyboard(cx: &mut TestAppContext) {
    let (wb, cx, _) = setup(cx, "native-fold");
    show(cx, &wb, "fn a() {\n    one();\n    two();\n}\nfn b() {}\n");
    let arrow = spot(cx, &wb, 0, -1.0);
    cx.simulate_click(arrow, Modifiers::default());
    assert_eq!(rows(cx, &wb).iter().map(|r| r.0).collect::<Vec<_>>(), [0, 3, 4, 5]);
    let below = spot(cx, &wb, 2, 3.1);
    cx.simulate_click(below, Modifiers::default());
    assert_eq!(caret(cx, &wb), (4, 3), "clicks count rows, not lines");
    let mark = wb.read_with(cx, |w, _| w.layout.as_ref().unwrap().fold_marks[0].1.center());
    cx.simulate_click(mark, Modifiers::default());
    assert_eq!(rows(cx, &wb).len(), 6);
    cx.simulate_keystrokes("ctrl-k ctrl-0");
    assert_eq!(rows(cx, &wb).len(), 4);
    cx.simulate_keystrokes("ctrl-k ctrl-j");
    assert_eq!(rows(cx, &wb).len(), 6);
    cx.simulate_keystrokes("ctrl-home ctrl-shift-[");
    assert_eq!(rows(cx, &wb).len(), 4);
    cx.simulate_keystrokes("ctrl-shift-]");
    assert_eq!(rows(cx, &wb).len(), 6);
    // left of the arrows is still the place for breakpoints, and a line without a region has no arrow to hit
    let gutter = spot(cx, &wb, 1, -1.0);
    cx.simulate_click(gutter, Modifiers::default());
    wb.read_with(cx, |w, _| assert_eq!(w.state.debug.breakpoints.of("/virtual/a.rs").iter().map(|b| b.line).collect::<Vec<_>>(), [2]));
    cx.simulate_keystrokes("ctrl-home enter");
    wb.read_with(cx, |w, _| assert_eq!(w.state.debug.breakpoints.of("/virtual/a.rs")[0].line, 3, "moved down with its line"));
}

#[gpui::test]
fn dragging_past_the_edge_scrolls_along(cx: &mut TestAppContext) {
    let (wb, cx, _) = setup(cx, "native-drag");
    show(cx, &wb, &"some text\n".repeat(500));
    let start = spot(cx, &wb, 1, 2.1);
    let below = wb.read_with(cx, |w, _| {
        let b = w.layout.as_ref().unwrap().bounds;
        point(b.left() + px(120.), b.bottom() + px(30.))
    });
    cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_move(below, MouseButton::Left, Modifiers::default());
    let first = caret(cx, &wb).0;
    for _ in 0..40 {
        cx.executor().advance_clock(TICK);
        cx.run_until_parked();
    }
    let (line, top) = (caret(cx, &wb).0, wb.read_with(cx, |w, _| w.state.doc().unwrap().scroll_top));
    assert!(line > first + 20 && top > 20.0, "from line {first} to {line}, scrolled to {top}");
    wb.read_with(cx, |w, _| assert_eq!(w.state.doc().unwrap().doc.model.primary().anchor, 12, "the start of the selection stays"));
    cx.simulate_mouse_up(below, MouseButton::Left, Modifiers::default());
    cx.executor().advance_clock(TICK * 10);
    cx.run_until_parked();
    assert_eq!(caret(cx, &wb).0, line, "it stops with the button");
}

#[gpui::test]
fn line_commands_have_their_keys(cx: &mut TestAppContext) {
    let (wb, cx, _) = setup(cx, "native-line-keys");
    show(cx, &wb, "a(b)\nc");
    cx.simulate_keystrokes("alt-down");
    assert_eq!(text(cx, &wb), "c\na(b)");
    cx.simulate_keystrokes("alt-up shift-alt-down");
    assert_eq!(text(cx, &wb), "a(b)\na(b)\nc");
    cx.simulate_keystrokes("ctrl-/");
    assert_eq!(text(cx, &wb), "a(b)\n// a(b)\nc");
    cx.simulate_keystrokes("ctrl-/ home right ctrl-shift-\\");
    assert_eq!(caret(cx, &wb), (1, 3));
    cx.simulate_keystrokes("ctrl-z shift-alt-up");
    assert_eq!(text(cx, &wb), "a(b)\n// a(b)\n// a(b)\nc");
}

#[test]
fn speed() {
    assert_eq!((scroll_speed(0.0), scroll_speed(1.0), scroll_speed(100.0)), (0.0, 1.0, 8.0));
}
