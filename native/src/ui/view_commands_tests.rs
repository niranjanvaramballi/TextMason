use super::super::testkit::{click, fill, open, setup, setup_with, status, text, typed, wait_until};
use super::*;
use crate::look::{LineNumbers, Whitespace};
use gpui::{point, px, Modifiers, MouseButton, ScrollDelta, ScrollEvent, TestAppContext};

fn long() -> String {
    (0..300).map(|i| format!("    line {i}\n")).collect()
}

#[gpui::test]
fn two_groups_with_their_own_tabs_carets_and_scrolling(cx: &mut TestAppContext) {
    let (wb, cx, _) = setup(cx, "native-split");
    typed(cx, &wb, "other");
    typed(cx, &wb, &long());
    cx.simulate_keystrokes("ctrl-\\");
    cx.run_until_parked();
    wb.read_with(cx, |w, _| {
        assert_eq!((w.state.groups.list.len(), w.state.groups.focused), (2, 1));
        let (a, b) = (w.other_layout.as_ref().unwrap().bounds, w.layout.as_ref().unwrap().bounds);
        assert!(a.right() <= b.left() && a.top() == b.top(), "side by side");
    });
    cx.simulate_keystrokes("ctrl-end");
    cx.simulate_input("end");
    cx.run_until_parked();
    wb.read_with(cx, |w, _| {
        assert!(w.layout.as_ref().unwrap().lines[0].line > 200 && w.other_layout.as_ref().unwrap().lines[0].line == 0, "each group scrolls for itself");
        assert_eq!(w.state.docs.len(), 2, "one document in two views");
    });

    // a click works in the group it is in
    let at = wb.read_with(cx, |w, _| {
        let l = w.other_layout.as_ref().unwrap();
        point(l.text_left + l.char_width * 2.2, l.bounds.top() + l.line_height * 1.5)
    });
    cx.simulate_click(at, Modifiers::default());
    cx.simulate_input("#");
    wb.read_with(cx, |w, _| assert_eq!(w.state.groups.focused, 0));
    assert_eq!(text(cx, &wb).lines().nth(1), Some("  #  line 1"));
    cx.simulate_keystrokes("ctrl-k ctrl-right");
    wb.read_with(cx, |w, _| assert_eq!(w.state.groups.focused, 1));

    // the wheel turns the group under the pointer, and with synchronized scrolling both
    cx.simulate_keystrokes("ctrl-k y");
    let tops = |cx: &mut gpui::VisualTestContext| wb.read_with(cx, |w, _| (w.other_layout.as_ref().unwrap().scroll_top, w.layout.as_ref().unwrap().scroll_top));
    let before = tops(cx);
    cx.simulate_event(ScrollEvent { position: at, delta: ScrollDelta::Lines(point(0., -5.)), ..Default::default() });
    cx.run_until_parked();
    let after = tops(cx);
    assert!(after.0 > before.0 && ((after.1 - before.1) - (after.0 - before.0)).abs() < 0.01 || after.1 >= 270., "{before:?} {after:?}");
    assert_eq!(status(cx, &wb), "Synchronized scrolling on");

    // tabs: closing one of two keeps the document, stacking puts the groups on top of each other
    wb.update(cx, |w, cx| w.toggle_split_orientation(cx));
    cx.run_until_parked();
    wb.read_with(cx, |w, _| assert!(w.other_layout.as_ref().unwrap().bounds.bottom() <= w.layout.as_ref().unwrap().bounds.top()));
    cx.simulate_keystrokes("ctrl-w");
    cx.run_until_parked();
    wb.read_with(cx, |w, _| assert_eq!((w.state.docs.len(), w.state.groups.list.len(), w.other_layout.is_none()), (2, 1, true)));
    wb.update(cx, |w, cx| w.move_to_other_group(cx));
    cx.run_until_parked();
    wb.read_with(cx, |w, _| assert_eq!(w.state.groups.list.iter().map(|g| g.tabs.len()).collect::<Vec<_>>(), [1, 1]));
    click(cx, "tab-0-Untitled-1");
    wb.read_with(cx, |w, _| assert_eq!((w.state.groups.focused, w.state.doc().unwrap().doc.title()), (0, "Untitled-1".to_string())));
}

#[gpui::test]
fn settings_that_change_how_text_is_drawn(cx: &mut TestAppContext) {
    let (wb, cx, _) = setup_with(cx, "native-look", r#"{"lsp.enabled": false, "editor.minimap": false}"#);
    typed(cx, &wb, &long());
    let toggles: [(&str, fn(&mut Workbench, &mut Context<Workbench>), fn(&crate::look::Look) -> bool); 4] = [
        ("editor.renderWhitespace", |w, cx| w.toggle_view_setting("editor.renderWhitespace", json!("all"), json!("none"), cx), |l| l.whitespace == Whitespace::All),
        ("editor.lineNumbers", |w, cx| w.toggle_view_setting("editor.lineNumbers", json!("on"), json!("off"), cx), |l| l.line_numbers == LineNumbers::Off),
        ("editor.minimap", |w, cx| w.toggle_view_setting("editor.minimap", json!(true), json!(false), cx), |l| l.minimap),
        ("editor.showEol", |w, cx| w.toggle_view_setting("editor.showEol", json!(true), json!(false), cx), |l| l.eol),
    ];
    let left = wb.read_with(cx, |w, _| w.layout.as_ref().unwrap().text_left);
    for (key, toggle, on) in toggles {
        wb.update(cx, toggle);
        wait_until(cx, &wb, key, |w| on(&w.state.look));
        // the change reaches the file and stays after the settings are read back
        wait_until(cx, &wb, "saved", |w| tm_files::settings(w.services.host())[key] == w.ed.settings[key]);
    }
    wb.update(cx, |w, cx| w.set_rulers(cx));
    fill(cx, &wb, &[("columns", "80, 120")]);
    wait_until(cx, &wb, "rulers", |w| w.state.look.rulers == [80, 120]);
    cx.run_until_parked();
    wb.read_with(cx, |w, _| {
        let l = w.layout.as_ref().unwrap();
        assert!(l.text_left < left, "no room is kept for hidden line numbers");
        assert_eq!(l.map.as_ref().unwrap().first, 0);
    });

    // a press on the document map scrolls there
    let at = wb.read_with(cx, |w, _| w.layout.as_ref().unwrap().map.as_ref().unwrap().bounds.origin + point(px(20.), px(400.)));
    cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::default());
    cx.run_until_parked();
    wb.read_with(cx, |w, _| assert!(w.state.doc().unwrap().scroll_top > 100.0));

    wb.update(cx, |w, cx| w.toggle_view_setting("workbench.statusBar.visible", json!(false), json!(true), cx));
    wait_until(cx, &wb, "status bar hidden", |w| !w.state.look.status_bar);
}

#[gpui::test]
fn zoom_panels_and_statistics(cx: &mut TestAppContext) {
    let (wb, cx, _) = setup(cx, "native-zoom");
    typed(cx, &wb, "one two\n\nthree");
    let height = |cx: &mut gpui::VisualTestContext| wb.read_with(cx, |w, _| f32::from(w.layout.as_ref().unwrap().line_height));
    let normal = height(cx);
    cx.simulate_keystrokes("ctrl-= ctrl-=");
    assert!(height(cx) > normal);
    cx.simulate_keystrokes("ctrl-- ctrl-- ctrl--");
    assert!(height(cx) < normal);
    let at = wb.read_with(cx, |w, _| w.layout.as_ref().unwrap().bounds.center());
    // Cmd on macOS, Ctrl elsewhere
    let modifiers = cx.update(|_, cx| Modifiers::secondary_key(cx));
    cx.simulate_event(ScrollEvent { position: at, delta: ScrollDelta::Lines(point(0., 1.)), modifiers, ..Default::default() });
    cx.run_until_parked();
    wb.read_with(cx, |w, _| assert_eq!(w.state.look.zoom, 0));
    cx.simulate_keystrokes("ctrl-= ctrl-0");
    assert_eq!(height(cx), normal);

    let open = |cx: &mut gpui::VisualTestContext| wb.read_with(cx, |w, _| (w.tools.results.open, w.state.debug.console_open));
    wb.update(cx, |w, _| {
        w.tools.results.start("x");
        w.state.debug.console_open = true;
    });
    cx.simulate_keystrokes("ctrl-j");
    assert_eq!(open(cx), (false, false));
    cx.simulate_keystrokes("ctrl-j");
    assert_eq!(open(cx), (true, true));

    cx.simulate_keystrokes("ctrl-k i");
    cx.run_until_parked();
    let dialog = wb.read_with(cx, |w, _| w.features.dialog.clone());
    dialog.read_with(cx, |d, _| {
        let lines = &d.form().unwrap().detail;
        assert!(["Characters: 14", "Words: 3", "Lines: 3", "Non-blank lines: 2"].iter().all(|l| lines.iter().any(|x| x == l)), "{lines:?}");
    });
}

#[gpui::test]
fn follow_mode_stays_at_the_end(cx: &mut TestAppContext) {
    let (wb, cx, dir) = setup(cx, "native-tail");
    let file = dir.join("a.log");
    std::fs::write(&file, long()).unwrap();
    open(cx, &wb, &file);
    wb.update(cx, |w, cx| w.toggle_tail(cx));
    let top = wb.read_with(cx, |w, _| w.state.doc().unwrap().scroll_top);
    assert!(top > 200.0);
    std::fs::write(&file, long() + &long()).unwrap();
    wb.update(cx, |w, cx| w.changed_on_disk(file.clone(), true, cx));
    wait_until(cx, &wb, "new lines shown", |w| w.state.doc().unwrap().scroll_top > 500.0);
    wb.update(cx, |w, cx| w.toggle_tail(cx));
    assert_eq!(status(cx, &wb), "Follow mode off");
}
