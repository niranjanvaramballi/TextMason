use super::super::testkit::{click, open, setup, status, typed, wait_for, wait_until};
use crate::state::SideView;
use gpui::TestAppContext;

#[gpui::test]
fn names_follow_the_caret_and_lead_to_the_explorer(cx: &mut TestAppContext) {
    let (wb, cx, dir) = setup(cx, "native-crumbs");
    let ws = dir.join("ws");
    std::fs::create_dir_all(ws.join("src").join("deep")).unwrap();
    let file = ws.join("src").join("deep").join("a.py");
    std::fs::write(&file, "x = 1\nclass C:\n    def m(self):\n        pass\n").unwrap();
    wb.update(cx, |w, cx| w.open_folder(ws.clone(), cx));
    wait_until(cx, &wb, "the folder", |w| w.state.explorer.root.is_some());
    open(cx, &wb, &file);
    let crumbs = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        wb.read_with(cx, |w, _| w.crumbs_text())
    };
    assert_eq!(crumbs(cx).unwrap(), "src›deep›a.py");
    cx.simulate_keystrokes("down down down");
    assert_eq!(crumbs(cx).unwrap(), "src›deep›a.py›C›m");

    // a new name shows up a moment after it was typed
    cx.simulate_keystrokes("ctrl-end");
    cx.simulate_input("def late(): pass");
    cx.executor().advance_clock(super::PAUSE * 2);
    assert_eq!(crumbs(cx).unwrap(), "src›deep›a.py›late");

    // folders, also closed ones, and the file are shown in the explorer
    wb.update(cx, |w, cx| w.toggle_sidebar(cx));
    click(cx, "crumb-deep");
    wait_until(cx, &wb, "the folder in the explorer", |w| w.state.explorer.selected_row().is_some_and(|r| r.entry.name == "deep" && r.expanded));
    click(cx, "crumb-a.py");
    wait_until(cx, &wb, "the file in the explorer", |w| w.state.explorer.selected_row().is_some_and(|r| r.entry.name == "a.py"));
    wb.read_with(cx, |w, _| assert!(w.state.sidebar && w.state.side_view == SideView::Explorer));
    // and a symbol opens the list of symbols
    click(cx, "crumb-late");
    wait_for(cx, "the list of symbols", |cx| wb.read_with(cx, |w, cx| w.tools.pick.read(cx).is_open()));
}

#[gpui::test]
fn without_a_file_outside_the_folder_and_switched_off(cx: &mut TestAppContext) {
    let (wb, cx, dir) = setup(cx, "native-crumbs-off");
    typed(cx, &wb, "x");
    cx.run_until_parked();
    wb.read_with(cx, |w, _| assert!(w.crumbs_text().unwrap().starts_with("Untitled")));
    let other = dir.join("other.txt");
    std::fs::write(&other, "x").unwrap();
    open(cx, &wb, &other);
    wb.update(cx, |w, cx| w.reveal_active_file(cx));
    assert!(status(cx, &wb).contains("not in the open folder"));
    cx.update(|window, cx| wb.update(cx, |w, cx| assert!(crate::ui::actions::run("View: Toggle Breadcrumbs", w, window, cx))));
    cx.run_until_parked();
    wb.read_with(cx, |w, _| assert_eq!(w.crumbs_text(), None));
}
