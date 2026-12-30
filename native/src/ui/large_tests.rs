use super::super::testkit::{setup_with, wait_for, wait_until};
use super::*;
use gpui::TestAppContext;

#[gpui::test]
fn a_big_file_opens_in_the_viewer(cx: &mut TestAppContext) {
    let (wb, cx, dir) = setup_with(cx, "native-large", r#"{"lsp.enabled": false, "files.largeFileThresholdMB": 1}"#);
    let file = dir.join("big.log");
    let text: String = (1..=60_000).map(|i| format!("line {i} with\tsome text to fill it\n")).collect();
    std::fs::write(&file, &text).unwrap();
    assert!(text.len() > 1 << 20);
    wb.update(cx, |w, cx| w.open_path(file.clone(), cx));
    wait_for(cx, "viewer open", |cx| wb.read_with(cx, |w, _| w.front::<LargeView>().is_some()));
    let view = wb.read_with(cx, |w, _| w.front::<LargeView>().unwrap());
    wait_for(cx, "lines counted", |cx| view.read_with(cx, |v, _| v.indexed && !v.lines.is_empty()));
    view.read_with(cx, |v, _| {
        assert_eq!((v.total, v.lines[&1].as_str()), (60_001, "line 1 with    some text to fill it"));
        assert!(v.lines.len() < 1000, "only a window of the file is loaded");
    });
    wb.read_with(cx, |w, _| assert!(w.state.docs.is_empty()));
    cx.run_until_parked();
    cx.simulate_keystrokes("ctrl-end");
    wait_for(cx, "end shown", |cx| view.read_with(cx, |v, _| v.lines.contains_key(&60_000)));
    cx.simulate_keystrokes("up pageup ctrl-home down");
    view.read_with(cx, |v, _| assert_eq!((v.current, v.top), (2, 1)));

    cx.simulate_keystrokes("ctrl-g");
    cx.run_until_parked();
    cx.simulate_input("31234");
    cx.simulate_keystrokes("enter");
    wait_for(cx, "line shown", |cx| view.read_with(cx, |v, _| v.current == 31_234 && v.lines.contains_key(&31_234)));

    view.update(cx, |v, cx| v.start_search("LINE 599".into(), cx));
    wait_until(cx, &wb, "hits listed", |w| w.tools.results.title.starts_with("111 hit(s)"));
    view.read_with(cx, |v, _| assert_eq!(v.current, 599));
    let to = wb.read_with(cx, |w, _| w.tools.results.rows[1].target.clone().unwrap());
    wb.update(cx, |w, cx| w.open_at(to.path, to.line, to.col16, to.len16, cx));
    cx.run_until_parked();
    view.read_with(cx, |v, _| assert_eq!(v.current, 5990));

    wb.update(cx, |w, cx| w.open_large_as_text(file.clone(), cx));
    wait_until(cx, &wb, "opened as text", |w| w.state.doc().is_some_and(|d| d.doc.model.line_count() == 60_001));
    assert!(wb.read_with(cx, |w, _| w.panes_of::<LargeView>().is_empty()));
}

#[gpui::test]
fn a_missing_file_says_so(cx: &mut TestAppContext) {
    let (wb, cx, dir) = setup_with(cx, "native-large-missing", r#"{"lsp.enabled": false}"#);
    wb.update(cx, |w, cx| w.open_large(dir.join("gone.log"), None, cx));
    let view = wb.read_with(cx, |w, _| w.front::<LargeView>().unwrap());
    wait_for(cx, "error shown", |cx| view.read_with(cx, |v, _| v.error.is_some()));
}
