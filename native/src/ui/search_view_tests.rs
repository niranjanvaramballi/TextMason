//! Headless UI tests for Find in Files, Go to File and breakpoints, against the real file and search services.
use super::super::actions;
use super::super::workbench::Workbench;
use crate::host::NativeHost;
use crate::services::Services;
use crate::state::{Focus, SideView};
use gpui::{point, px, AppContext, Entity, Focusable, Modifiers, TestAppContext, VisualTestContext};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::time::Duration;

fn setup(cx: &mut TestAppContext) -> (Entity<Workbench>, &mut VisualTestContext, PathBuf, Services) {
    cx.executor().allow_parking();
    let dir = tm_core::testing::temp_dir("native-search-ui");
    let (host, events) = NativeHost::with_user_data(dir.join("ud"));
    let services = Services::new(host).unwrap();
    let svc = services.clone();
    cx.update(|cx| {
        let keys = actions::key_bindings(false, cx);
        cx.bind_keys(keys);
    });
    let (wb, vcx) = cx.add_window_view(|_, cx| Workbench::new(svc, events, cx));
    vcx.update(|window, cx| window.focus(&wb.focus_handle(cx), cx));
    (wb, vcx, dir, services)
}

fn wait_until(cx: &mut VisualTestContext, wb: &Entity<Workbench>, what: &str, f: impl Fn(&Workbench) -> bool) {
    for _ in 0..1000 {
        cx.run_until_parked();
        if wb.read_with(cx, |w, _| f(w)) {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let (status, summary) = wb.read_with(cx, |w, _| (w.state.status.clone(), w.state.search.summary.clone()));
    panic!("{what}: not reached (status {status:?}, search {summary:?})");
}

fn write(root: &Path, rel: &str, data: &[u8]) -> PathBuf {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(&p, data).unwrap();
    p
}

fn open_folder(wb: &Entity<Workbench>, cx: &mut VisualTestContext, root: &Path) {
    let r = root.to_path_buf();
    wb.update(cx, |w, cx| w.open_folder(r, cx));
    wait_until(cx, wb, "folder listed", |w| w.state.explorer.root.is_some() && !w.state.explorer.rows().is_empty());
}

#[gpui::test]
fn find_in_files_streams_results_opens_a_hit_and_replaces_across_files(cx: &mut TestAppContext) {
    let (wb, cx, dir, _) = setup(cx);
    let root = dir.join("proj");
    let crlf = write(&root, "a.txt", b"foo bar\r\nfoo\r\n");
    let latin = write(&root, "latin.txt", b"caf\xe9 foo\r\n");
    let open = write(&root, "src/b.rs", b"let foo = 1;\n");
    write(&root, "notes.md", b"nothing here\n");
    write(&root, "skip/c.txt", b"foo\n");
    open_folder(&wb, cx, &root);
    wb.update(cx, |w, cx| w.open_path(open.clone(), cx));
    wait_until(cx, &wb, "b.rs open", |w| w.state.doc().is_some());

    cx.simulate_keystrokes("ctrl-shift-f");
    wb.read_with(cx, |w, _| assert_eq!((w.state.side_view, w.state.sidebar, w.state.focus), (SideView::Search, true, Focus::Search(crate::search::SearchField::Query))));
    cx.simulate_input("foo");
    cx.simulate_keystrokes("tab tab tab");
    cx.simulate_input("skip/**");
    cx.simulate_keystrokes("enter");
    wait_until(cx, &wb, "search done", |w| w.state.search.running.is_none() && !w.state.search.pending && w.state.search.files.len() == 3);
    wb.read_with(cx, |w, _| {
        let s = &w.state.search;
        assert_eq!(s.total, 4);
        assert_eq!(s.summary.as_deref(), Some("4 results in 3 files"));
        assert_eq!(s.rows().len(), 7);
        let a = s.files.iter().find(|f| f.path.ends_with("a.txt")).unwrap();
        assert_eq!(a.hits[1].parts(), (String::new(), "foo".to_string(), String::new()));
    });

    // a hit opens its file with the match selected
    let latin_path = latin.clone();
    wb.update(cx, |w, cx| w.open_at(latin_path, 0, 5, 3, cx));
    wait_until(cx, &wb, "hit opened", |w| w.state.doc().is_some_and(|d| d.doc.path.as_deref() == Some(latin.as_path())));
    wb.read_with(cx, |w, _| {
        let m = &w.state.doc().unwrap().doc.model;
        assert_eq!(m.slice(m.primary().range()), "foo");
    });
    let n = wb.read_with(cx, |w, _| w.state.docs.len());
    wb.update(cx, |w, cx| {
        w.state.close(n - 1);
        cx.notify();
    });

    // Replace All: asks first; the open buffer changes as one undo step, closed files keep encoding and line endings
    wb.update(cx, |w, cx| {
        w.state.focus = Focus::Search(crate::search::SearchField::Replace);
        cx.notify();
    });
    cx.simulate_input("qux");
    cx.dispatch_action(actions::ReplaceAllInFiles);
    cx.run_until_parked();
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Replace All");
    wait_until(cx, &wb, "replaced", |w| w.state.search.summary.as_deref().is_some_and(|s| s.starts_with("Replaced in")));
    wb.read_with(cx, |w, _| assert_eq!(w.state.search.summary.as_deref(), Some("Replaced in 3 files")));
    assert_eq!(std::fs::read(&crlf).unwrap(), b"qux bar\r\nqux\r\n");
    assert_eq!(std::fs::read(&latin).unwrap(), b"caf\xe9 qux\r\n");
    assert_eq!(std::fs::read(&open).unwrap(), b"let foo = 1;\n", "the open file is changed in the editor, not on disk");
    assert_eq!(std::fs::read(root.join("skip/c.txt")).unwrap(), b"foo\n");
    wb.update(cx, |w, cx| {
        let i = w.state.find_open_path(&open).unwrap();
        w.state.activate(i);
        cx.notify();
    });
    wb.read_with(cx, |w, _| {
        let d = &w.state.doc().unwrap().doc;
        assert_eq!((d.model.text().as_str(), d.is_dirty()), ("let qux = 1;\n", true));
    });
    cx.simulate_keystrokes("ctrl-z");
    wb.read_with(cx, |w, _| assert_eq!(w.state.doc().unwrap().doc.model.text(), "let foo = 1;\n"));

    // nothing to replace without results; Escape gives the keyboard back to the editor
    cx.dispatch_action(actions::ReplaceAllInFiles);
    wb.read_with(cx, |w, _| assert!(w.state.status.as_ref().is_some_and(|s| s.0.starts_with("Nothing to replace"))));
    wb.update(cx, |w, cx| {
        w.state.focus = Focus::Search(crate::search::SearchField::Query);
        cx.notify();
    });
    cx.simulate_keystrokes("escape");
    wb.read_with(cx, |w, _| assert_eq!(w.state.focus, Focus::Editor));
}

#[gpui::test]
fn search_errors_cancel_and_the_no_folder_case(cx: &mut TestAppContext) {
    let (wb, cx, dir, _) = setup(cx);
    cx.simulate_keystrokes("ctrl-shift-h");
    wb.read_with(cx, |w, _| assert_eq!(w.state.focus, Focus::Search(crate::search::SearchField::Replace)));
    wb.update(cx, |w, cx| {
        w.state.search.query = crate::editor::EditorModel::new("x");
        w.start_search(cx);
    });
    wb.read_with(cx, |w, _| assert!(w.state.search.error.as_deref().is_some_and(|e| e.contains("Open a folder"))));
    let root = dir.join("p");
    for i in 0..200 {
        write(&root, &format!("f{i}.txt"), b"x\n");
    }
    open_folder(&wb, cx, &root);
    wb.update(cx, |w, cx| {
        w.state.search.query = crate::editor::EditorModel::new("(");
        w.state.search.opts.regex = true;
        w.start_search(cx);
    });
    wait_until(cx, &wb, "regex error", |w| w.state.search.error.is_some());
    wb.update(cx, |w, cx| {
        w.state.search.query = crate::editor::EditorModel::new("x");
        w.state.search.opts.regex = false;
        w.start_search(cx);
        w.cancel_search(cx);
    });
    wait_until(cx, &wb, "search finished", |w| w.state.search.running.is_none() && !w.state.search.pending);
    wb.update(cx, |w, cx| w.start_search(cx));
    cx.dispatch_action(actions::ReplaceAllInFiles);
    wb.read_with(cx, |w, _| assert!(w.state.status.as_ref().is_some_and(|s| s.0.starts_with("Wait for the search"))));
    wait_until(cx, &wb, "search done", |w| w.state.search.summary.as_deref() == Some("200 results in 200 files"));
    // the results list is virtualised: drawing it shapes only the visible rows
    cx.run_until_parked();
    wb.update(cx, |w, cx| {
        w.state.search.toggle_collapsed(0);
        cx.notify();
    });
    cx.run_until_parked();
    cx.dispatch_action(actions::CancelSearch);
}

#[gpui::test]
fn go_to_file_lists_the_folder_without_ignored_files_and_opens_the_choice(cx: &mut TestAppContext) {
    let (wb, cx, dir, _) = setup(cx);
    cx.simulate_keystrokes("ctrl-p");
    cx.run_until_parked();
    wb.read_with(cx, |w, _| assert!(w.state.quick_open.open && !w.state.quick_open.loading && w.state.quick_open.items.is_empty()));
    cx.simulate_keystrokes("escape");
    let root = dir.join("q");
    write(&root, "src/main.rs", b"fn main() {}\n");
    write(&root, "src/lib.rs", b"");
    write(&root, "target/debug/main.rs", b"");
    write(&root, ".gitignore", b"target/\n");
    open_folder(&wb, cx, &root);
    cx.simulate_keystrokes("ctrl-p");
    wait_until(cx, &wb, "files listed", |w| !w.state.quick_open.loading);
    wb.read_with(cx, |w, _| {
        let mut rels: Vec<String> = w.state.quick_open.items.iter().map(|&i| w.state.quick_open.rel(i)).collect();
        rels.sort();
        assert_eq!(rels, [".gitignore", "src/lib.rs", "src/main.rs"]);
    });
    cx.simulate_input("mainrs");
    cx.run_until_parked();
    cx.simulate_keystrokes("down up enter");
    wait_until(cx, &wb, "file opened", |w| w.state.doc().is_some_and(|d| d.doc.path.as_deref() == Some(root.join("src/main.rs").as_path())));
    wb.read_with(cx, |w, _| assert!(!w.state.quick_open.open && w.state.focus == Focus::Editor));
}

#[gpui::test]
fn breakpoints_toggle_from_f9_and_the_gutter_persist_and_paint(cx: &mut TestAppContext) {
    let (wb, cx, dir, svc) = setup(cx);
    let file = write(&dir, "prog.py", b"a = 1\nb = 2\nc = 3\nd = 4\n");
    let key = file.to_string_lossy().into_owned();
    wb.update(cx, |w, cx| w.open_path(file.clone(), cx));
    wait_until(cx, &wb, "open", |w| w.state.doc().is_some());
    cx.simulate_keystrokes("down f9");
    wb.read_with(cx, |w, _| assert_eq!(w.state.debug.breakpoints.of(&key).iter().map(|b| b.line).collect::<Vec<_>>(), [2]));
    cx.run_until_parked();
    let (bounds, lh, text_left) = wb.read_with(cx, |w, _| {
        let l = w.layout.as_ref().expect("editor painted");
        (l.bounds, l.line_height, l.text_left)
    });
    // a click left of the text, on the fourth line
    cx.simulate_click(point(bounds.left() + px(4.), bounds.top() + lh * 3.5), Modifiers::default());
    wb.read_with(cx, |w, _| assert_eq!(w.state.debug.breakpoints.of(&key).iter().map(|b| b.line).collect::<Vec<_>>(), [2, 4]));
    cx.simulate_click(point(text_left + px(20.), bounds.top() + lh * 0.5), Modifiers::default());
    wb.read_with(cx, |w, _| assert_eq!(w.state.debug.breakpoints.count(), 2, "a click in the text moves the caret only"));
    cx.simulate_keystrokes("f9");
    wb.read_with(cx, |w, _| assert_eq!(w.state.debug.breakpoints.of(&key).iter().map(|b| b.line).collect::<Vec<_>>(), [1, 2, 4]));
    for _ in 0..500 {
        cx.run_until_parked();
        let stored = svc.call_blocking("store:get", vec![json!("debug")]).unwrap();
        if stored["breakpoints"][&key].as_array().is_some_and(|l| l.len() == 3) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let stored = svc.call_blocking("store:get", vec![json!("debug")]).unwrap();
    assert_eq!(stored["breakpoints"][&key], json!([{"line": 1, "enabled": true}, {"line": 2, "enabled": true}, {"line": 4, "enabled": true}]));

    // a new window reads them back; the Run and Debug view and the console draw without a session
    let (_, events) = NativeHost::with_user_data(dir.join("ud"));
    let again = cx.update(|_, cx| cx.new(|cx| Workbench::new(svc.clone(), events, cx)));
    again.read_with(cx, |w, _| assert_eq!(w.state.debug.breakpoints.count(), 3));
    wb.update(cx, |w, cx| w.show_debug(cx));
    wb.read_with(cx, |w, _| assert_eq!((w.state.side_view, w.state.sidebar), (SideView::Debug, true)));
    cx.simulate_keystrokes("ctrl-shift-y");
    cx.run_until_parked();
    wb.read_with(cx, |w, _| assert!(w.state.debug.console_open));
    wb.update(cx, |w, cx| w.debug_evaluate(cx));
    wb.update(cx, |w, cx| {
        w.state.debug.repl_input = crate::editor::EditorModel::new("1 + 1");
        w.debug_evaluate(cx);
    });
    wb.read_with(cx, |w, _| assert_eq!(w.state.debug.console.lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(), ["> 1 + 1", "No debug session is running."]));
    wb.update(cx, |w, cx| w.switch_side_view(SideView::Debug, cx));
    wb.read_with(cx, |w, _| assert!(!w.state.sidebar, "a second click on the active view hides the side bar"));
    // untitled documents cannot hold breakpoints
    cx.simulate_keystrokes("ctrl-n f9");
    wb.read_with(cx, |w, _| assert!(w.state.status.as_ref().is_some_and(|s| s.0.contains("Save the file"))));
}
