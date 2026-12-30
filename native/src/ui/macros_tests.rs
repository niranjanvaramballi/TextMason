use super::super::testkit::{caret, click, fill, pick, setup, status, text, typed};
use super::*;
use gpui::TestAppContext;

#[gpui::test]
fn record_play_and_undo_as_one_step(cx: &mut TestAppContext) {
    let (wb, cx, _) = setup(cx, "native-macro");
    typed(cx, &wb, "a\nb\nc\nd");
    cx.simulate_keystrokes("ctrl-shift-r");
    cx.simulate_input("- ");
    cx.simulate_keystrokes("end");
    cx.simulate_input(";");
    // a command in the middle, by its key
    cx.simulate_keystrokes("shift-home ctrl-shift-u down home ctrl-shift-r");
    assert_eq!(text(cx, &wb), "- A;\nb\nc\nd");
    wb.read_with(cx, |w, _| {
        let steps: Vec<String> = w.ed.macros.last.iter().map(Step::describe).collect();
        assert_eq!(w.ed.macros.last.len(), 7, "{steps:?}");
        assert!(!w.ed.macros.recorder.on);
    });
    cx.simulate_keystrokes("ctrl-shift-m");
    assert_eq!((text(cx, &wb).as_str(), caret(cx, &wb)), ("- A;\n- B;\nc\nd", (2, 0)));
    cx.simulate_keystrokes("ctrl-k ctrl-shift-m");
    assert_eq!(text(cx, &wb), "- A;\n- B;\n- C;\n- D;");
    cx.simulate_keystrokes("ctrl-z");
    assert_eq!(text(cx, &wb), "- A;\n- B;\nc\nd", "however often it played, it is one step back");

    wb.update(cx, |w, cx| w.play_several(cx));
    fill(cx, &wb, &[("value", "2")]);
    assert_eq!(text(cx, &wb), "- A;\n- B;\n- C;\n- D;");
    assert_eq!(status(cx, &wb), "Macro played 2 time(s)");
}

#[gpui::test]
fn once_per_selected_line(cx: &mut TestAppContext) {
    let (wb, cx, _) = setup(cx, "native-macro-lines");
    typed(cx, &wb, "a\nb\nc");
    wb.update(cx, |w, _| w.ed.macros.last = vec![Step::Type("x\ny".into())]);
    cx.simulate_keystrokes("shift-down shift-down");
    wb.update_in(cx, |w, win, cx| w.play_last(Times::Count(1), true, win, cx));
    assert_eq!(text(cx, &wb), "x\nya\nx\nyb\nc");
    cx.simulate_keystrokes("ctrl-z");
    assert_eq!(text(cx, &wb), "a\nb\nc");
}

#[gpui::test]
fn saved_macros_in_the_side_bar_and_on_a_key(cx: &mut TestAppContext) {
    let (wb, cx, _) = setup(cx, "native-macro-saved");
    typed(cx, &wb, "");
    wb.update(cx, |w, cx| {
        w.save_macro(cx);
        assert_eq!(w.state.status.as_ref().unwrap().0, "Record a macro first.");
        w.ed.macros.last = vec![Step::Type("hi".into())];
        w.save_macro(cx);
        w.show_macros(cx);
    });
    fill(cx, &wb, &[("value", "Say Hi!")]);
    click(cx, "saved-macro-0");
    assert_eq!(text(cx, &wb), "hi");
    wb.update(cx, |w, cx| w.run_saved_macro(cx));
    pick(cx, &wb, "say");
    assert_eq!(text(cx, &wb), "hihi");

    // a shortcut of its own, and no more once the macro is gone
    wb.update(cx, |w, cx| {
        let list = json!([{ "key": "Ctrl+Alt+9", "command": "macro.run.say-hi-" }]);
        w.services.call_blocking("store:set", vec![json!("keybindings"), list]).unwrap();
        w.load_shortcuts(cx);
    });
    cx.simulate_keystrokes("ctrl-alt-9");
    assert_eq!(text(cx, &wb), "hihihi");
    wb.update(cx, |w, cx| {
        let m = w.saved_macros().remove(0);
        w.macro_menu(m, cx);
    });
    pick(cx, &wb, "Delete");
    wb.read_with(cx, |w, _| assert!(w.saved_macros().is_empty()));
    cx.simulate_keystrokes("ctrl-alt-9");
    assert_eq!(status(cx, &wb), "This macro does not exist any more");
}

#[gpui::test]
fn every_recorded_command_can_be_run_again(cx: &mut TestAppContext) {
    let (wb, cx, _) = setup(cx, "native-macro-ids");
    typed(cx, &wb, "b\na");
    wb.update_in(cx, |w, win, cx| {
        assert!(w.run_command("text.sortAsc", win, cx));
        assert!(!w.run_command("no.such.command", win, cx) && !w.run_command("macro.run.nope", win, cx));
    });
    assert_eq!(text(cx, &wb), "a\nb");
}
