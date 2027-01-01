use super::super::testkit::{setup, typed};
use super::*;
use gpui::{Entity, TestAppContext, VisualTestContext};

fn marked(cx: &mut VisualTestContext, wb: &Entity<Workbench>) -> Vec<usize> {
    cx.run_until_parked();
    wb.read_with(cx, |w, _| w.marked_occurrences().into_iter().map(|r| r.start).collect())
}

#[gpui::test]
fn the_word_at_the_caret_is_marked_wherever_it_stands_alone(cx: &mut TestAppContext) {
    let (wb, cx, _) = setup(cx, "native-occurrences");
    typed(cx, &wb, "é foo food\nfoo, a_foo Foo foo");
    assert_eq!(marked(cx, &wb), [0]);
    cx.simulate_keystrokes("right right right");
    assert_eq!(marked(cx, &wb), [2, 11, 26]);
    // still on the word at its end, and with exactly the word selected
    cx.simulate_keystrokes("right right");
    assert_eq!(marked(cx, &wb), [2, 11, 26]);
    cx.simulate_keystrokes("shift-left shift-left shift-left");
    assert_eq!(marked(cx, &wb), [2, 11, 26]);
    cx.simulate_keystrokes("shift-left");
    assert_eq!(marked(cx, &wb), [0usize; 0], "another selection");
    cx.simulate_keystrokes("ctrl-end");
    cx.simulate_input("d");
    assert_eq!(marked(cx, &wb), [6, 26], "the text as it is now");
    cx.simulate_keystrokes("ctrl-alt-up");
    assert_eq!(marked(cx, &wb), [0usize; 0], "several carets");
}

#[gpui::test]
fn keywords_are_not_marked(cx: &mut TestAppContext) {
    let (wb, cx, dir) = setup(cx, "native-occurrences-keyword");
    let file = dir.join("a.rs");
    std::fs::write(&file, "fn one() {}\nfn two() { one() }\n").unwrap();
    super::super::testkit::open(cx, &wb, &file);
    assert_eq!(marked(cx, &wb), [0usize; 0], "fn");
    cx.simulate_keystrokes("right right right");
    assert_eq!(marked(cx, &wb), [3, 23], "a name");
}
