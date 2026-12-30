use super::super::testkit::{caret, click, fill, open, pick, setup, status, text, typed, wait_until};
use super::*;
use crate::state::SideView;
use gpui::{Entity, TestAppContext, VisualTestContext};

fn marks(cx: &mut VisualTestContext, wb: &Entity<Workbench>) -> Vec<usize> {
    wb.read_with(cx, |w, _| w.state.doc().unwrap().doc.bookmarks.clone())
}

#[test]
fn places_people_type() {
    assert_eq!([parse_line_col("12"), parse_line_col(" 12:5 "), parse_line_col("12,0"), parse_line_col("0"), parse_line_col("x"), parse_line_col("")], [Some((12, 1)), Some((12, 5)), Some((12, 1)), None, None, None]);
}

#[gpui::test]
fn lines_symbols_and_the_way_back(cx: &mut TestAppContext) {
    let (wb, cx, dir) = setup(cx, "native-navigate");
    let (a, b) = (dir.join("a.py"), dir.join("b.py"));
    let body: String = (0..200).map(|i| format!("def f{i}():\n    pass\n")).collect();
    std::fs::write(&a, &body).unwrap();
    std::fs::write(&b, "x = 1\n").unwrap();
    open(cx, &wb, &a);
    cx.simulate_keystrokes("ctrl-g");
    fill(cx, &wb, &[("value", "101:3")]);
    assert_eq!(caret(cx, &wb), (100, 2));
    wb.read_with(cx, |w, _| assert!(w.state.doc().unwrap().scroll_top > 50.0));
    cx.simulate_keystrokes("ctrl-k o");
    pick(cx, &wb, "f150");
    assert_eq!(caret(cx, &wb).0, 300);
    open(cx, &wb, &b);
    cx.simulate_input("y");

    // back over the symbol, the line, and to the start; then forward again
    cx.simulate_keystrokes("alt-left");
    assert_eq!(caret(cx, &wb), (100, 2));
    cx.simulate_keystrokes("alt-left");
    assert_eq!(caret(cx, &wb), (0, 0));
    cx.simulate_keystrokes("alt-right");
    assert_eq!(caret(cx, &wb), (100, 2));

    cx.simulate_input("#");
    cx.simulate_keystrokes("ctrl-end ctrl-k ctrl-q");
    assert_eq!(caret(cx, &wb).0, 100);

    // the last document in use is the first one offered
    cx.simulate_keystrokes("ctrl-tab");
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    wait_until(cx, &wb, "switched", |w| w.state.doc().unwrap().doc.title() == "b.py");
}

#[gpui::test]
fn the_outline_follows_the_text(cx: &mut TestAppContext) {
    let (wb, cx, dir) = setup(cx, "native-outline");
    let a = dir.join("a.py");
    std::fs::write(&a, "class Alpha:\n    def beta(self):\n        pass\n").unwrap();
    open(cx, &wb, &a);
    cx.simulate_keystrokes("ctrl-shift-o");
    wb.read_with(cx, |w, _| assert_eq!((w.state.side_view, w.ed.outline.rows.len()), (SideView::Outline, 2)));
    click(cx, "outline-beta");
    assert_eq!(caret(cx, &wb), (1, 0));
    cx.simulate_keystrokes("ctrl-end");
    cx.simulate_input("def gamma(): pass");
    wait_until(cx, &wb, "outline follows", |w| w.ed.outline.rows.iter().any(|r| r.name == "gamma"));
    let filter = wb.read_with(cx, |w, _| w.ed.outline.filter.clone());
    filter.update(cx, |f, cx| f.set_text("GAM", cx));
    wb.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    assert!(cx.debug_bounds("outline-gamma").is_some() && cx.debug_bounds("outline-beta").is_none());
}

#[gpui::test]
fn bookmarks_and_their_lines(cx: &mut TestAppContext) {
    let (wb, cx, _) = setup(cx, "native-bookmarks");
    typed(cx, &wb, "a1\nb\na2\nb\na3");
    cx.simulate_keystrokes("ctrl-f2 down down ctrl-f2 f2");
    assert_eq!((caret(cx, &wb).0, marks(cx, &wb)), (0, vec![0, 2]));
    cx.simulate_keystrokes("shift-f2");
    assert_eq!(caret(cx, &wb).0, 2);
    cx.simulate_keystrokes("ctrl-shift-f2");
    assert!(marks(cx, &wb).is_empty());
    wb.update(cx, |w, cx| w.bookmark_matching(cx));
    fill(cx, &wb, &[("value", r"^a\d$")]);
    assert_eq!((marks(cx, &wb), status(cx, &wb)), (vec![0, 2, 4], "Bookmarked 3 lines".into()));

    // marks move with their lines
    cx.simulate_keystrokes("ctrl-home enter");
    assert_eq!(marks(cx, &wb), [1, 3, 5]);
    cx.simulate_keystrokes("ctrl-z");
    wb.update(cx, |w, cx| w.copy_bookmarked(cx));
    assert_eq!(cx.read_from_clipboard().and_then(|c| c.text()).as_deref(), Some("a1\na2\na3"));
    wb.update(cx, |w, cx| w.delete_bookmarked(true, cx));
    assert_eq!((text(cx, &wb).as_str(), marks(cx, &wb)), ("a1\na2\na3", vec![0, 1, 2]));
    wb.update(cx, |w, cx| {
        w.invert_bookmarks(cx);
        w.toggle_bookmarks(cx);
        w.cut_bookmarked(cx);
    });
    assert_eq!((text(cx, &wb).as_str(), marks(cx, &wb)), ("a2\na3", vec![]));
    cx.simulate_keystrokes("ctrl-z");
    assert_eq!(text(cx, &wb), "a1\na2\na3");
    wb.update(cx, |w, cx| w.bookmark_matching(cx));
    fill(cx, &wb, &[("value", "a(")]);
    assert!(status(cx, &wb).starts_with("Invalid regular expression"));
}
