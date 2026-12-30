//! Headless tests of the merge view with real files.
use super::super::compare_view::tests::choose;
use super::super::testkit::{open, setup, text, wait_for, wait_until};
use super::*;
use gpui::{Modifiers, TestAppContext, VisualTestContext};

fn front(cx: &mut VisualTestContext, wb: &Entity<Workbench>) -> Entity<MergePane> {
    wb.read_with(cx, |w, _| w.front::<MergePane>()).expect("a merge is in front")
}

fn click(cx: &mut VisualTestContext, id: &'static str) {
    cx.run_until_parked();
    let at = cx.debug_bounds(id).unwrap_or_else(|| panic!("{id} is not on screen")).center();
    cx.simulate_click(at, Modifiers::default());
    cx.run_until_parked();
}

fn status(cx: &mut VisualTestContext, wb: &Entity<Workbench>) -> String {
    wb.read_with(cx, |w, _| w.state.status.clone().map(|s| s.0).unwrap_or_default())
}

#[gpui::test]
fn three_files_with_a_conflict(cx: &mut TestAppContext) {
    let (wb, cx, dir) = setup(cx, "native-merge-three");
    let f = |n: &str| dir.join(n);
    std::fs::write(f("base.txt"), "1\n2\n3\n4\n5\n").unwrap();
    std::fs::write(f("left.txt"), "1\nL\n3\n4\n5l\n").unwrap();
    std::fs::write(f("right.txt"), "1\nR\n3\n4\n5\n").unwrap();
    for n in ["base.txt", "left.txt", "right.txt"] {
        open(cx, &wb, &f(n));
    }
    wb.update(cx, |w, cx| w.merge_files(true, cx));
    for n in ["base.txt", "left.txt", "right.txt"] {
        choose(cx, &wb, n);
    }
    wait_until(cx, &wb, "merge", |w| w.front::<MergePane>().is_some());
    let p = front(cx, &wb);
    p.read_with(cx, |p, _| assert_eq!((p.session.conflicts(), p.session.unresolved(), p.current), (vec![1], 1, Some(1))));

    click(cx, "merge-save");
    wait_for(cx, "refused", |cx| status(cx, &wb).contains("1 unresolved conflict(s)"));
    click(cx, "merge-both");
    click(cx, "merge-undo");
    p.read_with(cx, |p, _| assert_eq!(p.session.unresolved(), 1));
    // write the block by hand
    click(cx, "merge-prev-conflict");
    click(cx, "merge-edit");
    let dialog = wb.read_with(cx, |w, _| w.features.dialog.clone());
    wait_for(cx, "dialog", |cx| dialog.read_with(cx, |d, _| d.is_open()));
    dialog.update(cx, |d, cx| {
        assert!(d.form().unwrap().fields[0].value.contains("<<<<<<< left.txt"));
        d.set("text", "both\nhands", cx);
        d.finish(true, cx);
    });
    cx.run_until_parked();
    p.read_with(cx, |p, _| assert_eq!(p.session.result("\n"), "1\nboth\nhands\n3\n4\n5l\n"));
    click(cx, "merge-preview");
    wb.read_with(cx, |w, cx| {
        let d = w.front::<super::super::diff_pane::DiffPane>().unwrap();
        assert_eq!((d.read(cx).left.name.as_str(), d.read(cx).stats.changes), ("Left", 1));
    });
    let id = wb.read_with(cx, |w, _| w.panes_of::<MergePane>()[0].0);
    wb.update(cx, |w, cx| w.show_pane(id, cx));

    // closing asks while the decisions are not saved
    wb.update(cx, |w, cx| w.close_pane(id, cx));
    wait_for(cx, "question", |cx| dialog.read_with(cx, |d, _| d.is_open()));
    dialog.update(cx, |d, cx| d.finish(false, cx));
    click(cx, "merge-save");
    let out = f("out.txt");
    let to = out.clone();
    cx.simulate_new_path_selection(move |_| Some(to));
    wait_for(cx, "saved", |cx| status(cx, &wb).starts_with("Merged result saved"));
    assert_eq!(std::fs::read_to_string(&out).unwrap(), "1\nboth\nhands\n3\n4\n5l\n");
    wb.update(cx, |w, cx| w.close_pane(id, cx));
    wb.read_with(cx, |w, _| assert!(w.panes_of::<MergePane>().is_empty(), "nothing to ask after saving"));
}

#[gpui::test]
fn conflict_markers_of_a_document(cx: &mut TestAppContext) {
    let (wb, cx, dir) = setup(cx, "native-merge-markers");
    let f = dir.join("c.txt");
    let marked = "x\r\n<<<<<<< HEAD\r\nmine\r\n=======\r\ntheirs\r\n>>>>>>> topic\r\ny\r\n";
    std::fs::write(&f, marked).unwrap();
    open(cx, &wb, &f);
    wb.update(cx, |w, cx| w.merge_resolve_markers(cx));
    let p = front(cx, &wb);
    p.read_with(cx, |p, _| assert_eq!((p.session.three_way, p.session.labels.clone()), (false, ("HEAD".into(), "topic".into()))));
    cx.run_until_parked();
    cx.simulate_keystrokes("right");
    click(cx, "merge-save");
    wait_for(cx, "saved", |cx| status(cx, &wb).starts_with("Merged result saved"));
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "x\r\ntheirs\r\ny\r\n", "line endings are kept");
    wb.read_with(cx, |w, _| assert!(!w.state.doc().unwrap().doc.is_dirty()));

    // without the merge view
    wb.update(cx, |w, cx| {
        let d = w.state.doc_mut().unwrap();
        d.doc.model.replace_all_text(&marked.replace("\r\n", "\n"));
        w.merge_strip_markers(cx);
    });
    choose(cx, &wb, "Keep both");
    assert_eq!(text(cx, &wb), "x\nmine\ntheirs\ny\n");
    wb.update(cx, |w, cx| w.merge_strip_markers(cx));
    assert_eq!(status(cx, &wb), "No conflict markers found in this document.");
}
