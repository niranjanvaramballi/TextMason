use super::super::testkit::{setup, text, typed, wait_until};
use gpui::TestAppContext;

#[gpui::test]
fn the_help_menu(cx: &mut TestAppContext) {
    let (wb, cx, _) = setup(cx, "native-help");
    wb.update(cx, |w, cx| w.show_keyboard_reference(cx));
    let t = text(cx, &wb);
    assert!(t.lines().any(|l| l.starts_with("Ctrl+S ") && l.ends_with("File: Save")) && t.lines().any(|l| l.starts_with("Ctrl+K Ctrl+T ")), "{t}");
    cx.simulate_input("x");
    assert_eq!(text(cx, &wb), t, "it can be read but not changed");
    wb.update(cx, |w, cx| w.show_keyboard_reference(cx));
    wb.read_with(cx, |w, _| assert_eq!(w.state.docs.len(), 1, "shown again in the same tab"));
    wb.update(cx, |w, cx| w.show_third_party_notices(cx));
    assert!(text(cx, &wb).len() > 100_000);
    wb.update(cx, |w, cx| w.show_about(cx));
    let dialog = wb.read_with(cx, |w, _| w.features.dialog.clone());
    dialog.read_with(cx, |d, _| assert!(d.form().unwrap().detail[0].starts_with("TextMason ")));
}

#[gpui::test]
fn printing_writes_a_page_for_the_browser(cx: &mut TestAppContext) {
    let (wb, cx, dir) = setup(cx, "native-print");
    typed(cx, &wb, "a < b");
    wb.update(cx, |w, cx| w.print(cx));
    wait_until(cx, &wb, "told", |w| w.state.status.as_ref().is_some_and(|s| s.0.contains("web browser")));
    assert!(std::fs::read_to_string(dir.join("ud").join("Print").join("print.html")).unwrap().contains("a &lt; b"));
}
