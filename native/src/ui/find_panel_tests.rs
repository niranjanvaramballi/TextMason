use super::super::testkit::{click, fill, open, setup, status, text, typed, wait_until};
use super::*;
use gpui::{Entity, TestAppContext, VisualTestContext};

fn run(cx: &mut VisualTestContext, wb: &Entity<Workbench>, find: &str, with: &str, mode: Mode, a: FindAction) {
    wb.update(cx, |w, cx| {
        w.ed.find.open = true;
        w.ed.find.mode = mode;
        w.ed.find.find.update(cx, |f, cx| f.set_text(find, cx));
        w.ed.find.with.update(cx, |f, cx| f.set_text(with, cx));
        w.advanced_find(a, cx);
    });
    cx.run_until_parked();
}

const REGEX: Mode = Mode { match_case: true, whole_word: false, regex: true, extended: false };
const PLAIN: Mode = Mode { match_case: false, whole_word: false, regex: false, extended: false };

#[gpui::test]
fn every_mode_counts_marks_lists_and_replaces(cx: &mut TestAppContext) {
    let (wb, cx, _) = setup(cx, "native-advanced-find");
    typed(cx, &wb, "é foo Foo\nfood\tfoo");
    cx.simulate_keystrokes("ctrl-k f");
    cx.simulate_input("foo");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    wb.read_with(cx, |w, _| {
        assert!(w.tools.results.title.starts_with("4 match(es) for “foo” in 1 document(s)"), "{}", w.tools.results.title);
        assert_eq!(w.tools.results.rows.iter().filter_map(|r| r.target.as_ref()).map(|t| (t.line, t.col16, t.len16)).collect::<Vec<_>>(), [(0, 2, 3), (0, 6, 3), (1, 0, 3), (1, 5, 3)]);
    });
    run(cx, &wb, "foo", "", Mode { whole_word: true, match_case: true, ..PLAIN }, FindAction::Count);
    assert_eq!(status(cx, &wb), "2 match(es)");
    run(cx, &wb, "d\\tf", "", Mode { extended: true, ..PLAIN }, FindAction::Bookmark);
    wb.read_with(cx, |w, _| assert_eq!(w.state.doc().unwrap().doc.bookmarks, [1]));
    run(cx, &wb, "(?<=food\\t)(f)(oo)", "\\U$2\\E$1", REGEX, FindAction::Replace);
    assert_eq!(text(cx, &wb), "é foo Foo\nfood\tOOf");
    run(cx, &wb, "(", "", REGEX, FindAction::Count);
    assert!(status(cx, &wb).starts_with("Invalid regular expression"));

    // only inside the selection
    wb.update(cx, |w, _| {
        w.ed.find.in_selection = true;
        w.state.doc_mut().unwrap().doc.model.set_selections(vec![crate::editor::Selection::new(5, 9)], 0);
    });
    run(cx, &wb, "foo", "x", PLAIN, FindAction::Replace);
    assert_eq!(text(cx, &wb), "é foo x\nfood\tOOf");
}

#[gpui::test]
fn all_open_documents_with_a_preview(cx: &mut TestAppContext) {
    let (wb, cx, _) = setup(cx, "native-advanced-open");
    typed(cx, &wb, "one two");
    typed(cx, &wb, "two\ntwo");
    typed(cx, &wb, "none");
    wb.update(cx, |w, cx| w.open_advanced_find(Scope::AllOpen, cx));
    run(cx, &wb, "two", "2", PLAIN, FindAction::Preview);
    let pane = wb.read_with(cx, |w, _| w.front::<ChangesPane>().expect("preview open"));
    pane.read_with(cx, |p, _| assert_eq!((p.entries.len(), p.entries[2].detail.as_str()), (3, "2 replacement(s)")));
    let texts = |cx: &mut VisualTestContext| wb.read_with(cx, |w, _| w.state.docs.iter().map(|d| d.doc.model.text()).collect::<Vec<_>>());
    assert_eq!(texts(cx), ["one two", "two\ntwo", "none"], "nothing changes before it is applied");
    // edited since: that document is left alone
    wb.update(cx, |w, _| w.state.docs[0].doc.model.type_text("!"));
    pane.update(cx, |p, cx| p.open(0, cx));
    wait_until(cx, &wb, "applied", |w| w.state.docs[1].doc.model.text() == "2\n2");
    assert_eq!(texts(cx), ["!one two", "2\n2", "none"]);
    wait_until(cx, &wb, "told", |w| w.state.status.as_ref().is_some_and(|s| s.0.contains("Replaced in 1 document(s)") && s.0.contains("Untitled-1")));
    wb.read_with(cx, |w, _| assert!(w.panes_of::<ChangesPane>().is_empty()));

    // Up brings back what was searched for before
    run(cx, &wb, "none", "", PLAIN, FindAction::Count);
    wb.update(cx, |w, cx| w.open_advanced_find(Scope::AllOpen, cx));
    cx.run_until_parked();
    cx.simulate_keystrokes("up");
    wb.read_with(cx, |w, cx| assert_eq!((w.ed.find.find.read(cx).text(), w.ed.find.back, w.ed.find.history["find"].clone()), ("none".into(), [1, 0], json!(["none", "two"]))));
    cx.simulate_keystrokes("up");
    wb.read_with(cx, |w, cx| assert_eq!(w.ed.find.find.read(cx).text(), "two"));
    click(cx, "adv-close");
    wb.read_with(cx, |w, _| assert!(!w.ed.find.open));
}

#[gpui::test]
fn the_files_of_a_folder(cx: &mut TestAppContext) {
    let (wb, cx, dir) = setup(cx, "native-advanced-folder");
    let root = dir.join("w");
    std::fs::create_dir_all(&root).unwrap();
    for (name, text) in [("a.txt", "one\r\ntwo\r\n"), ("b.txt", "one\ntwo\n"), ("c.txt", "nothing\n")] {
        std::fs::write(root.join(name), text).unwrap();
    }
    wb.update(cx, |w, cx| w.open_folder(root.clone(), cx));
    wait_until(cx, &wb, "folder open", |w| w.state.explorer.root.is_some());
    open(cx, &wb, &root.join("b.txt"));
    wb.update(cx, |w, cx| w.open_advanced_find(Scope::Folder, cx));
    run(cx, &wb, "ONE", "", PLAIN, FindAction::Count);
    wait_until(cx, &wb, "counted", |w| w.state.search.total == 2 && w.state.search.running.is_none());
    run(cx, &wb, "two", "\\t2", Mode { extended: true, ..PLAIN }, FindAction::Preview);
    wait_until(cx, &wb, "preview", |w| w.front::<ChangesPane>().is_some());
    wb.read_with(cx, |w, cx| assert_eq!(w.front::<ChangesPane>().unwrap().read(cx).entries.len(), 3));
    assert_eq!(std::fs::read_to_string(root.join("a.txt")).unwrap(), "one\r\ntwo\r\n");
    run(cx, &wb, "two", "\\t2", Mode { extended: true, ..PLAIN }, FindAction::Replace);
    fill(cx, &wb, &[]);
    wait_until(cx, &wb, "replaced", |w| w.state.status.as_ref().is_some_and(|s| s.0 == "Replaced in 2 document(s)"));
    assert_eq!(std::fs::read_to_string(root.join("a.txt")).unwrap(), "one\r\n\t2\r\n", "the line ends stay");
    assert_eq!(text(cx, &wb), "one\n\t2\n");
    assert_eq!(std::fs::read_to_string(root.join("b.txt")).unwrap(), "one\ntwo\n", "an open file is saved by the user");
}
