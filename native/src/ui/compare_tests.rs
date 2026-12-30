//! Headless tests of the Compare commands with real files.
use super::super::testkit::{open, setup, text, wait_for, wait_until};
use super::*;
use gpui::{ClipboardItem, Entity, TestAppContext, VisualTestContext};

fn front(cx: &mut VisualTestContext, wb: &Entity<Workbench>) -> Entity<DiffPane> {
    wb.read_with(cx, |w, _| w.front::<DiffPane>()).expect("a comparison is in front")
}

fn numbers(cx: &mut VisualTestContext, wb: &Entity<Workbench>) -> (usize, usize, usize, Option<usize>) {
    front(cx, wb).read_with(cx, |p, _| (p.stats.added, p.stats.deleted, p.stats.modified, p.current))
}

pub fn choose(cx: &mut VisualTestContext, wb: &Entity<Workbench>, label: &str) {
    wait_for(cx, label, |cx| wb.read_with(cx, |w, cx| w.tools.pick.read(cx).labels().iter().any(|l| l.contains(label))));
    let pick = wb.read_with(cx, |w, _| w.tools.pick.clone());
    pick.update(cx, |p, cx| {
        p.set_text(label, cx);
        p.finish(true, cx);
    });
    cx.run_until_parked();
}

#[gpui::test]
fn compare_with_saved_follows_the_document(cx: &mut TestAppContext) {
    let (wb, cx, dir) = setup(cx, "native-compare-saved");
    let f = dir.join("a.rs");
    std::fs::write(&f, "fn a() {}\r\nfn b() {}\r\nfn c() {}\r\n").unwrap();
    open(cx, &wb, &f);
    cx.simulate_input("// new\n");
    cx.simulate_keystrokes("ctrl-k d");
    wait_until(cx, &wb, "comparison", |w| w.front::<DiffPane>().is_some());
    assert_eq!(numbers(cx, &wb), (1, 0, 0, Some(0)));
    cx.run_until_parked();

    // the keyboard belongs to the comparison: typing does not reach the document behind it
    cx.simulate_input("zzz");
    cx.simulate_keystrokes("backspace down delete");
    assert!(text(cx, &wb).starts_with("// new\nfn a"), "{}", text(cx, &wb));

    // Enter goes to the difference in the document; an edit there shows when the comparison is back in front
    cx.simulate_keystrokes("enter");
    wait_until(cx, &wb, "document in front", |w| w.pane_in_front().is_none());
    cx.run_until_parked();
    cx.simulate_keystrokes("ctrl-end");
    cx.simulate_input("fn d() {}");
    let id = wb.read_with(cx, |w, _| w.panes_of::<DiffPane>()[0].0);
    wb.update(cx, |w, cx| w.show_pane(id, cx));
    cx.run_until_parked();
    assert_eq!(numbers(cx, &wb).0, 2);
    cx.simulate_keystrokes("f7 f7");
    assert_eq!(numbers(cx, &wb).3, Some(0), "F7 goes round");
    cx.simulate_keystrokes("shift-f7");
    assert_eq!(numbers(cx, &wb).3, Some(1));

    // the command palette works from the comparison, and the keyboard comes back
    cx.simulate_keystrokes("ctrl-shift-p");
    cx.run_until_parked();
    cx.simulate_input("compare: next diff");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(numbers(cx, &wb).3, Some(0));
    cx.simulate_keystrokes("ctrl-w");
    cx.run_until_parked();
    wb.read_with(cx, |w, _| assert!(w.tools.panes.open.is_empty() && w.state.docs.len() == 1));
    cx.simulate_input("!");
    assert!(text(cx, &wb).ends_with("fn d() {}!"), "the editor has the keyboard again");
}

#[gpui::test]
fn options_are_kept_and_the_report_is_saved(cx: &mut TestAppContext) {
    let (wb, cx, dir) = setup(cx, "native-compare-options");
    let (a, b) = (dir.join("a.txt"), dir.join("b.txt"));
    std::fs::write(&a, "one\nTWO\nthree  x\n\nend\n").unwrap();
    std::fs::write(&b, "one\ntwo\nthree x\nend\n").unwrap();
    open(cx, &wb, &a);
    open(cx, &wb, &b);
    cx.simulate_keystrokes("ctrl-k c");
    choose(cx, &wb, "a.txt");
    choose(cx, &wb, "b.txt");
    wait_until(cx, &wb, "comparison", |w| w.front::<DiffPane>().is_some());
    assert_eq!(front(cx, &wb).read_with(cx, |p, _| p.differences()), 1);
    for id in ["diff-ws", "diff-case", "diff-blank"] {
        cx.run_until_parked();
        let at = cx.debug_bounds(id).unwrap().center();
        cx.simulate_click(at, gpui::Modifiers::default());
    }
    assert_eq!(front(cx, &wb).read_with(cx, |p, _| p.differences()), 0);
    wait_until(cx, &wb, "settings saved", |w| tm_files::settings(w.services.host())["diff.ignoreBlank"] == true);
    let at = cx.debug_bounds("diff-case").unwrap().center();
    cx.simulate_click(at, gpui::Modifiers::default());
    let at = cx.debug_bounds("diff-inline").unwrap().center();
    cx.simulate_click(at, gpui::Modifiers::default());
    cx.run_until_parked();
    assert_eq!(numbers(cx, &wb), (0, 0, 1, None));

    let out = dir.join("report.html");
    let at = cx.debug_bounds("diff-export").unwrap().center();
    cx.simulate_click(at, gpui::Modifiers::default());
    cx.run_until_parked();
    let to = out.clone();
    cx.simulate_new_path_selection(move |_| Some(to));
    wait_for(cx, "report", |_| out.exists());
    wait_until(cx, &wb, "told", |w| w.state.status.as_ref().is_some_and(|s| s.0.contains("report.html")));
    assert!(std::fs::read_to_string(&out).unwrap().contains("<del>TWO</del>"));
}

#[gpui::test]
fn clipboard_and_selections(cx: &mut TestAppContext) {
    let (wb, cx, dir) = setup(cx, "native-compare-selections");
    let f = dir.join("a.txt");
    std::fs::write(&f, "x 1\nx 2\n").unwrap();
    open(cx, &wb, &f);
    cx.write_to_clipboard(ClipboardItem::new_string("x 1\nx 3\n".into()));
    wb.update(cx, |w, cx| w.compare_with_clipboard(cx));
    assert_eq!(numbers(cx, &wb), (0, 0, 1, Some(0)));
    cx.run_until_parked();
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    wb.update(cx, |w, cx| w.compare_selections(cx));
    wb.read_with(cx, |w, _| assert!(w.state.status.as_ref().unwrap().1));
    cx.simulate_keystrokes("shift-end");
    wb.update(cx, |w, cx| w.compare_selections(cx));
    wb.read_with(cx, |w, _| assert!(w.front::<DiffPane>().is_none() && w.state.status.as_ref().unwrap().0.starts_with("First selection remembered")));
    cx.simulate_keystrokes("down home shift-end");
    wb.update(cx, |w, cx| w.compare_selections(cx));
    front(cx, &wb).read_with(cx, |p, _| assert_eq!((p.left.text.as_str(), p.right.text.as_str(), p.title.as_str()), ("x 1", "x 2", "a.txt:1-1 ↔ a.txt:2-2")));
}

#[gpui::test]
fn folders_and_binary_files(cx: &mut TestAppContext) {
    let (wb, cx, dir) = setup(cx, "native-compare-folders");
    let (l, r) = (dir.join("l"), dir.join("r"));
    for (p, text) in [(l.join("sub/m.txt"), "a\nb\n"), (r.join("sub/m.txt"), "a\nc\n"), (l.join("only.txt"), "x"), (l.join("same.txt"), "s"), (r.join("same.txt"), "s")] {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
    std::fs::write(l.join("z.bin"), [0u8, 1, 2, 3]).unwrap();
    std::fs::write(r.join("z.bin"), [0u8, 9, 2]).unwrap();
    let pair = (l.clone(), r.clone());
    wb.update(cx, |w, cx| w.compare_folders(Some(pair), cx));
    wait_until(cx, &wb, "folder comparison", |w| w.front::<ChangesPane>().is_some());
    let list = wb.read_with(cx, |w, _| w.front::<ChangesPane>()).unwrap();
    let shown = |cx: &mut VisualTestContext| list.read_with(cx, |c, _| c.shown().iter().map(|e| (e.label.clone(), e.status.clone())).collect::<Vec<_>>());
    let e = |a: &str, b: &str| (a.to_string(), b.to_string());
    assert_eq!(shown(cx), [e("only.txt", "leftOnly"), e("sub/m.txt", "modified"), e("z.bin", "modified")]);
    list.read_with(cx, |c, _| assert_eq!(c.subtitle, "2 modified · 1 only left · 0 only right · 1 identical"));
    cx.run_until_parked();
    let at = cx.debug_bounds("changes-same").unwrap().center();
    cx.simulate_click(at, gpui::Modifiers::default());
    assert_eq!(shown(cx).len(), 4);
    cx.simulate_click(at, gpui::Modifiers::default());
    cx.run_until_parked();

    cx.simulate_keystrokes("down enter");
    wait_until(cx, &wb, "text comparison", |w| w.front::<DiffPane>().is_some());
    assert_eq!(numbers(cx, &wb), (0, 0, 1, Some(0)));
    cx.run_until_parked();
    cx.simulate_keystrokes("escape");
    let id = wb.read_with(cx, |w, _| w.panes_of::<ChangesPane>()[0].0);
    wb.update(cx, |w, cx| w.show_pane(id, cx));
    cx.run_until_parked();
    cx.simulate_keystrokes("end enter");
    wait_until(cx, &wb, "byte comparison", |w| w.front::<BinaryPane>().is_some());
    let bin = wb.read_with(cx, |w, _| w.front::<BinaryPane>()).unwrap();
    bin.read_with(cx, |b, _| {
        assert_eq!(b.diffs, [(1, 1, 9)]);
        assert_eq!(b.summary, "1 differing byte(s) in the common range; sizes differ by 1 B.");
    });
}
