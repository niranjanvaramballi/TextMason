use super::super::testkit::{caret, fill, setup, status, text, typed};
use super::*;
use crate::editor::Selection;
use gpui::{Entity, TestAppContext, VisualTestContext};

fn select(cx: &mut VisualTestContext, wb: &Entity<Workbench>, ranges: &[(usize, usize)]) {
    wb.update(cx, |w, _| w.state.doc_mut().unwrap().doc.model.set_selections(ranges.iter().map(|(a, b)| Selection::new(*a, *b)).collect(), 0));
}

fn op(cx: &mut VisualTestContext, wb: &Entity<Workbench>, op: TextOp) -> String {
    wb.update(cx, |w, cx| w.text_op(op, cx));
    text(cx, wb)
}

#[gpui::test]
fn case_changes_take_the_word_the_selections_or_nothing(cx: &mut TestAppContext) {
    let (wb, cx, _) = setup(cx, "native-text-case");
    typed(cx, &wb, "héllo big world");
    cx.simulate_keystrokes("ctrl-shift-u");
    assert_eq!(text(cx, &wb), "HÉLLO big world");
    select(cx, &wb, &[(6, 9), (10, 15)]);
    assert_eq!(op(cx, &wb, TextOp::Title), "HÉLLO Big World");
    cx.simulate_keystrokes("ctrl-z");
    assert_eq!(text(cx, &wb), "HÉLLO big world", "one undo step for all selections");
    select(cx, &wb, &[(3, 3)]);
    assert_eq!(op(cx, &wb, TextOp::Sentence), "HÉLLO big world", "a whole sentence is never guessed");
    cx.simulate_keystrokes("ctrl-u");
    assert_eq!(text(cx, &wb), "héllo big world");
}

#[gpui::test]
fn line_commands_work_on_the_selected_lines_or_all(cx: &mut TestAppContext) {
    let (wb, cx, _) = setup(cx, "native-text-lines");
    typed(cx, &wb, "c\nb\na\nb");
    assert_eq!(op(cx, &wb, TextOp::SortAscending), "a\nb\nb\nc");
    assert_eq!(op(cx, &wb, TextOp::RemoveDuplicates), "a\nb\nc");
    // part of two lines stands for both
    select(cx, &wb, &[(1, 3)]);
    assert_eq!(op(cx, &wb, TextOp::Reverse), "b\na\nc");
    cx.simulate_keystrokes("ctrl-z ctrl-z ctrl-z");
    assert_eq!(text(cx, &wb), "c\nb\na\nb");
    let mut lines: Vec<String> = op(cx, &wb, TextOp::Shuffle).lines().map(String::from).collect();
    lines.sort();
    assert_eq!(lines, ["a", "b", "b", "c"]);

    typed(cx, &wb, "a  \n\n\tb \nc");
    assert_eq!(op(cx, &wb, TextOp::TrimTrailing), "a\n\n\tb\nc");
    assert_eq!(op(cx, &wb, TextOp::TabsToSpaces), "a\n\n    b\nc");
    assert_eq!(op(cx, &wb, TextOp::SpacesToTabs), "a\n\n\tb\nc");
    assert_eq!(op(cx, &wb, TextOp::DeleteBlankLines), "a\n\tb\nc");
    cx.simulate_keystrokes("ctrl-home ctrl-shift-j");
    assert_eq!(text(cx, &wb).lines().count(), 2);
    cx.simulate_keystrokes("ctrl-home ctrl-enter");
    cx.simulate_input("new");
    assert_eq!(text(cx, &wb).lines().nth(1), Some("new"));
}

#[gpui::test]
fn encoders_formats_and_their_errors(cx: &mut TestAppContext) {
    let (wb, cx, _) = setup(cx, "native-text-encode");
    typed(cx, &wb, "é&<");
    assert_eq!(op(cx, &wb, TextOp::Base64Encode), "w6kmPA==");
    assert_eq!(op(cx, &wb, TextOp::Base64Decode), "é&<");
    assert_eq!(op(cx, &wb, TextOp::HtmlEncode), "é&amp;&lt;");
    typed(cx, &wb, r#"{"b":1,"a":[1.0]}"#);
    assert_eq!(op(cx, &wb, TextOp::JsonPretty), "{\n    \"b\": 1,\n    \"a\": [\n        1.0\n    ]\n}");
    assert_eq!(op(cx, &wb, TextOp::JsonMinify), r#"{"b":1,"a":[1.0]}"#);
    typed(cx, &wb, "{\"a\": }");
    assert_eq!(op(cx, &wb, TextOp::JsonPretty), "{\"a\": }", "text that cannot be read stays as it is");
    assert!(wb.read_with(cx, |w, _| w.state.status.as_ref().unwrap().1));

    // the check marks the place and puts the caret there; the mark goes when the text changes
    wb.update(cx, |w, cx| w.validate(true, cx));
    assert_eq!(caret(cx, &wb), (0, 6));
    wb.read_with(cx, |w, _| assert_eq!(w.state.doc().unwrap().doc.diagnostics.len(), 1));
    cx.simulate_input("1");
    wb.read_with(cx, |w, _| assert!(w.state.doc().unwrap().doc.diagnostics.is_empty()));
    wb.update(cx, |w, cx| w.validate(true, cx));
    assert_eq!(status(cx, &wb), "JSON is valid.");

    wb.update(cx, |w, cx| w.convert_to_new(true, cx));
    wb.read_with(cx, |w, _| assert_eq!((w.state.docs.len(), w.state.doc().unwrap().doc.mode.id.as_ref()), (4, "xml")));
    wb.update(cx, |w, cx| w.convert_to_new(false, cx));
    assert!(text(cx, &wb).contains("\"a\""));
}

#[gpui::test]
fn hashes_identifiers_and_times(cx: &mut TestAppContext) {
    let (wb, cx, _) = setup(cx, "native-text-hash");
    typed(cx, &wb, "abc x");
    select(cx, &wb, &[(0, 3)]);
    for (h, sum) in [(Hash::Md5, "900150983cd24fb0d6963f7d28e17f72"), (Hash::Sha1, "a9993e364706816aba3e25717850c26c9cd0d89d"), (Hash::Sha256, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")] {
        wb.update(cx, |w, cx| w.hash_to_clipboard(h, cx));
        assert_eq!(cx.read_from_clipboard().and_then(|c| c.text()).as_deref(), Some(sum));
    }
    // another identifier at every caret
    typed(cx, &wb, "\n");
    select(cx, &wb, &[(0, 0), (1, 1)]);
    wb.update(cx, |w, cx| w.insert_uuid(cx));
    let t = text(cx, &wb);
    let ids: Vec<&str> = t.lines().collect();
    assert!(ids.len() == 2 && ids[0] != ids[1] && ids.iter().all(|i| i.len() == 36), "{t}");
    typed(cx, &wb, "1000000000");
    select(cx, &wb, &[(0, 10)]);
    wb.update(cx, |w, cx| w.convert_timestamp(cx));
    assert!(text(cx, &wb).contains("2001-09-0"), "{}", text(cx, &wb));
}

#[gpui::test]
fn questions_before_a_change(cx: &mut TestAppContext) {
    let (wb, cx, _) = setup(cx, "native-text-dialogs");
    typed(cx, &wb, "b,2\na,10\nb,1");
    cx.simulate_keystrokes("ctrl-k ctrl-shift-s");
    fill(cx, &wb, &[("k1", "field"), ("p1", "2"), ("numeric", "true"), ("order", "desc")]);
    assert_eq!(text(cx, &wb), "a,10\nb,2\nb,1");

    typed(cx, &wb, "a = 1\nbbb = 2");
    cx.simulate_keystrokes("ctrl-a");
    wb.update(cx, |w, cx| w.align_lines(cx));
    fill(cx, &wb, &[("value", "=")]);
    assert_eq!(text(cx, &wb), "a   = 1\nbbb = 2");

    typed(cx, &wb, "x\ny\nz");
    cx.simulate_keystrokes("alt-c");
    fill(cx, &wb, &[("start", "9"), ("step", "1"), ("pad", "2")]);
    assert_eq!(text(cx, &wb), "09x\n10y\n11z");
    cx.simulate_keystrokes("ctrl-z");
    assert_eq!(text(cx, &wb), "x\ny\nz");

    typed(cx, &wb, "one two three");
    wb.update(cx, |w, cx| w.split_lines(cx));
    fill(cx, &wb, &[("value", "7")]);
    assert_eq!(text(cx, &wb), "one two\nthree");
    cx.simulate_keystrokes("ctrl-home ctrl-k ctrl-p");
    assert_eq!(text(cx, &wb), "one two three");
}

#[gpui::test]
fn overtype_block_mode_and_read_only(cx: &mut TestAppContext) {
    let (wb, cx, _) = setup(cx, "native-text-modes");
    typed(cx, &wb, "abc\nabc");
    cx.simulate_keystrokes("insert");
    cx.simulate_input("x");
    cx.simulate_keystrokes("insert shift-alt-b shift-right shift-down");
    cx.simulate_input("-");
    assert_eq!(text(cx, &wb), "x-c\na-c");
    cx.simulate_keystrokes("shift-alt-b");
    wb.update(cx, |w, cx| {
        assert!(!w.state.look.block_select && !w.state.look.overtype);
        w.toggle_read_only(cx);
    });
    assert_eq!(op(cx, &wb, TextOp::Upper), "x-c\na-c", "a read-only document stays as it is");
    cx.run_until_parked();
    assert!(status(cx, &wb).contains("read-only"));
}
