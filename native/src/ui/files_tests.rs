use super::super::testkit::{answer, caret, open, setup, setup_with, text, wait_for, wait_until};
use super::*;
use crate::host::NativeHost;
use gpui::{Entity, Focusable, TestAppContext, VisualTestContext};

/// Another start of the app with the same user data.
fn next_start<'a>(cx: &'a mut TestAppContext, dir: &Path, args: &[&str]) -> (Entity<Workbench>, &'a mut VisualTestContext) {
    let (host, events) = NativeHost::with_user_data(dir.join("ud"));
    let services = Services::new(host).unwrap();
    let (wb, vcx) = cx.add_window_view(|_, cx| Workbench::new(services, events, cx));
    vcx.update(|window, cx| window.focus(&wb.focus_handle(cx), cx));
    start(vcx, &wb, args);
    (wb, vcx)
}

fn start(cx: &mut VisualTestContext, wb: &Entity<Workbench>, args: &[&str]) {
    let args = args.iter().map(|a| a.to_string()).collect();
    wb.update(cx, |w, cx| w.start(args, cx));
    wait_until(cx, wb, "started", |w| w.ed.files.keeping);
}

fn titles(cx: &mut VisualTestContext, wb: &Entity<Workbench>) -> Vec<Vec<String>> {
    wb.read_with(cx, |w, _| w.state.groups.list.iter().map(|g| g.tabs.iter().map(|t| w.state.docs[w.state.index_of(*t).unwrap()].doc.title()).collect()).collect())
}

fn status(cx: &mut VisualTestContext, wb: &Entity<Workbench>) -> String {
    wb.read_with(cx, |w, _| w.state.status.clone().map_or(String::new(), |s| s.0))
}

#[gpui::test]
fn the_session_comes_back_with_unsaved_text_and_carets(cx: &mut TestAppContext) {
    let (wb, vcx, dir) = setup(cx, "native-session");
    let root = dir.join("proj");
    std::fs::create_dir_all(&root).unwrap();
    let (a, b) = (root.join("a.txt"), root.join("b.txt"));
    std::fs::write(&a, "one\ntwo\nthree").unwrap();
    std::fs::write(&b, "bbb").unwrap();
    start(vcx, &wb, &[&root.to_string_lossy(), &a.to_string_lossy()]);
    wait_until(vcx, &wb, "folder open", |w| w.state.explorer.root.is_some());
    vcx.simulate_keystrokes("down down end");
    open(vcx, &wb, &b);
    vcx.simulate_input("X");
    vcx.simulate_keystrokes("ctrl-n");
    vcx.simulate_input("draft");
    vcx.simulate_keystrokes("ctrl-n");
    assert!(vcx.simulate_close(), "closing does not ask: the text is kept");
    assert_eq!(std::fs::read_to_string(&b).unwrap(), "bbb");

    let (wb, vcx) = next_start(cx, &dir, &[]);
    wait_until(vcx, &wb, "folder back", |w| w.state.explorer.root.is_some());
    assert_eq!(titles(vcx, &wb), [["a.txt", "b.txt", "Untitled-1"]], "an empty document is not kept");
    let docs = wb.read_with(vcx, |w, _| w.state.docs.iter().map(|d| (d.doc.model.text(), d.doc.is_dirty())).collect::<Vec<_>>());
    assert_eq!(docs, [("one\ntwo\nthree".to_string(), false), ("Xbbb".to_string(), true), ("draft".to_string(), true)]);
    wb.update(vcx, |w, _| w.state.activate(0));
    assert_eq!(caret(vcx, &wb), (2, 5));
    // the taken over text is journaled by its new window
    assert!(vcx.simulate_close());
    let (wb, vcx) = next_start(cx, &dir, &[]);
    assert_eq!(titles(vcx, &wb), [["a.txt", "b.txt", "Untitled-1"]]);
    assert_eq!(status(vcx, &wb), "");
}

#[gpui::test]
fn without_the_session_setting_nothing_comes_back(cx: &mut TestAppContext) {
    let (wb, vcx, dir) = setup_with(cx, "native-session-off", r#"{"lsp.enabled": false, "window.restoreSession": false}"#);
    let a = dir.join("a.txt");
    std::fs::write(&a, "one").unwrap();
    start(vcx, &wb, &[&format!("{}:1:3", a.to_string_lossy())]);
    assert_eq!(caret(vcx, &wb), (0, 2), "a position on the command line");
    vcx.simulate_input("X");
    assert!(!vcx.simulate_close());
    assert!(answer(vcx, "Don't Save").contains("a.txt"));
    wait_for(vcx, "closed", |cx| cx.windows().is_empty());
    let (wb, vcx) = next_start(cx, &dir, &[]);
    assert_eq!(titles(vcx, &wb), [Vec::<String>::new()]);
}

#[gpui::test]
fn the_bottom_panel_comes_back_as_it_was(cx: &mut TestAppContext) {
    // with or without the files of the session
    let (wb, vcx, dir) = setup_with(cx, "native-panel-kept", r#"{"lsp.enabled": false, "window.restoreSession": false}"#);
    start(vcx, &wb, &[]);
    let shown = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        cx.debug_bounds("terminal-panel").map(|b| f32::from(b.size.height))
    };
    let console = |cx: &mut VisualTestContext, wb: &Entity<Workbench>| wb.read_with(cx, |w, _| w.state.debug.console_open);
    assert_eq!((shown(vcx), console(vcx, &wb)), (None, false));
    vcx.simulate_keystrokes("ctrl-`");
    let usual = shown(vcx).unwrap();
    let edge = vcx.debug_bounds("terminal-edge").unwrap().center();
    let to = gpui::point(edge.x, edge.y - gpui::px(60.));
    vcx.simulate_mouse_down(edge, gpui::MouseButton::Left, Default::default());
    vcx.simulate_mouse_move(to, gpui::MouseButton::Left, Default::default());
    vcx.simulate_mouse_up(to, gpui::MouseButton::Left, Default::default());
    assert_eq!(shown(vcx), Some(usual + 60.));
    assert!(vcx.simulate_close());

    let (wb, vcx) = next_start(cx, &dir, &[]);
    assert_eq!((shown(vcx), console(vcx, &wb)), (Some(usual + 60.), false));
    wait_until(vcx, &wb, "started", |w| w.ed.files.keeping);
    wait_for(vcx, "a shell in it", |cx| wb.read_with(cx, |w, cx| !w.terminal.read(cx).panel.tabs.is_empty()));
    vcx.simulate_keystrokes("ctrl-n");
    vcx.simulate_input("typed");
    assert_eq!(text(vcx, &wb), "typed", "the keyboard is in the editor");
    vcx.simulate_keystrokes("ctrl-z ctrl-j ctrl-shift-y");
    assert_eq!((shown(vcx), console(vcx, &wb)), (None, true));
    assert!(vcx.simulate_close());
    let (wb, vcx) = next_start(cx, &dir, &[]);
    assert_eq!((shown(vcx), console(vcx, &wb)), (None, true));
    vcx.simulate_keystrokes("ctrl-`");
    assert_eq!(shown(vcx), Some(usual + 60.), "the height is kept while it is hidden");
}

#[gpui::test]
fn closing_reopening_and_recent_files(cx: &mut TestAppContext) {
    let (wb, cx, dir) = setup(cx, "native-reopen");
    let files: Vec<PathBuf> = ["a.txt", "b.txt", "c.txt"].iter().map(|n| dir.join(n)).collect();
    for f in &files {
        std::fs::write(f, "x").unwrap();
        open(cx, &wb, f);
    }
    cx.run_until_parked();
    wb.update(cx, |w, _| w.state.activate(1));
    cx.simulate_keystrokes("ctrl-w");
    cx.run_until_parked();
    assert_eq!(titles(cx, &wb), [["a.txt", "c.txt"]]);
    cx.simulate_keystrokes("ctrl-shift-t");
    wait_until(cx, &wb, "reopened", |w| w.state.docs.len() == 3);
    cx.simulate_input("changed");
    wb.update(cx, |w, _| w.state.activate(0));
    wb.update(cx, |w, cx| w.close_many(true, cx));
    answer(cx, "Cancel");
    wait_until(cx, &wb, "stopped at the question", |w| w.state.docs.len() >= 2);
    cx.simulate_keystrokes("ctrl-k ctrl-w");
    answer(cx, "Don't Save");
    wait_until(cx, &wb, "all closed", |w| w.state.docs.is_empty());
    cx.run_until_parked();

    let recent = wb.read_with(cx, |w, _| w.ed.files.recent["files"].clone());
    assert_eq!(recent.as_array().unwrap().len(), 3);
    wb.update(cx, |w, cx| w.open_recent(cx));
    cx.run_until_parked();
    cx.simulate_input("a.t");
    cx.simulate_keystrokes("enter");
    wait_until(cx, &wb, "recent file open", |w| w.state.doc().is_some_and(|d| d.doc.title() == "a.txt"));
    wait_for(cx, "recent list saved", |_| std::fs::read_to_string(dir.join("ud").join("User").join("recent.json")).is_ok_and(|t| t.contains("b.txt")));
    wb.update(cx, |w, cx| w.clear_recent(cx));
    wb.read_with(cx, |w, _| assert_eq!(w.ed.files.recent, json!({ "files": [], "folders": [] })));
}

#[gpui::test]
fn save_all_revert_and_read_only(cx: &mut TestAppContext) {
    let (wb, cx, dir) = setup(cx, "native-save-all");
    let (a, b) = (dir.join("a.txt"), dir.join("b.txt"));
    for f in [&a, &b] {
        std::fs::write(f, "old").unwrap();
        open(cx, &wb, f);
        cx.simulate_input("new ");
    }
    cx.simulate_keystrokes("ctrl-k s");
    wait_until(cx, &wb, "all saved", |w| w.state.docs.iter().all(|d| !d.doc.is_dirty()));
    assert_eq!((std::fs::read_to_string(&a).unwrap(), std::fs::read_to_string(&b).unwrap()), ("new old".into(), "new old".into()));
    cx.simulate_input("oops");
    wb.update(cx, |w, cx| w.revert(cx));
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    wait_until(cx, &wb, "reverted", |w| !w.state.doc().unwrap().doc.is_dirty());
    assert_eq!(text(cx, &wb), "new old");
    wb.update(cx, |w, cx| w.toggle_read_only(cx));
    cx.simulate_input("no");
    cx.run_until_parked();
    assert_eq!((text(cx, &wb), status(cx, &wb)), ("new old".into(), "b.txt is read-only".into()));
    wb.update(cx, |w, cx| w.toggle_read_only(cx));
    cx.simulate_input("yes ");
    assert!(text(cx, &wb).contains("yes"));
}

#[gpui::test]
fn auto_save_after_a_delay(cx: &mut TestAppContext) {
    let (wb, cx, dir) = setup_with(cx, "native-autosave", r#"{"lsp.enabled": false, "files.autoSave": "afterDelay", "files.autoSaveDelay": 500}"#);
    let a = dir.join("a.txt");
    std::fs::write(&a, "one").unwrap();
    open(cx, &wb, &a);
    cx.simulate_input("X");
    wait_for(cx, "saved by itself", |_| std::fs::read_to_string(&a).is_ok_and(|t| t == "Xone"));
    wait_until(cx, &wb, "clean", |w| !w.state.doc().unwrap().doc.is_dirty());
}

#[gpui::test]
fn templates_properties_and_formats(cx: &mut TestAppContext) {
    let (wb, cx, dir) = setup(cx, "native-template");
    let templates = wb.read_with(cx, |w, _| w.services.call_blocking("fs:templates", vec![]).unwrap());
    std::fs::write(Path::new(templates["dir"].as_str().unwrap()).join("hello.py"), "def hi():\n  pass\n").unwrap();
    cx.simulate_keystrokes("ctrl-k n");
    wait_until(cx, &wb, "templates listed", |_| true);
    wait_for(cx, "list shown", |cx| wb.read_with(cx, |w, cx| w.tools.pick.read(cx).is_open()));
    cx.simulate_input("hello");
    cx.simulate_keystrokes("enter");
    wait_until(cx, &wb, "document made", |w| w.state.doc().is_some());
    wb.read_with(cx, |w, _| {
        let d = &w.state.doc().unwrap().doc;
        assert_eq!((d.model.text().as_str(), d.mode.id.as_str(), d.is_dirty()), ("def hi():\n  pass\n", "python", true));
    });
    wb.update(cx, |w, cx| w.file_properties(cx));
    wait_for(cx, "properties shown", |cx| wb.read_with(cx, |w, cx| w.features.dialog.read(cx).form().is_some_and(|f| f.detail.iter().any(|d| d == "Language: Python"))));
    cx.simulate_keystrokes("escape");
    wb.update(cx, |w, cx| w.change_eol(cx));
    cx.run_until_parked();
    cx.simulate_input("mac");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    let eol = wb.read_with(cx, |w, _| w.state.doc().unwrap().doc.eol);
    assert!(eol == "CR" || eol == "LF", "{eol}");
    wb.update(cx, |w, cx| w.set_indent("to-tabs", 0, cx));
    assert_eq!(text(cx, &wb), "def hi():\n  pass\n", "less than one level stays");
    wb.update(cx, |w, cx| w.set_indent("spaces", 2, cx));
    wb.update(cx, |w, cx| w.set_indent("to-tabs", 0, cx));
    assert_eq!(text(cx, &wb), "def hi():\n\tpass\n");
    wb.read_with(cx, |w, _| assert!(!w.state.doc().unwrap().doc.model.insert_spaces));
    wb.update(cx, |w, cx| w.set_indent("to-spaces", 0, cx));
    assert_eq!(text(cx, &wb), "def hi():\n  pass\n");
    assert!(dir.exists());
}

#[gpui::test]
fn files_get_their_rules(cx: &mut TestAppContext) {
    let (wb, cx, dir) = setup(cx, "native-file-rules");
    std::fs::write(dir.join(".editorconfig"), "root = true\n[*.c]\nindent_style = tab\nindent_size = 3\ntrim_trailing_whitespace = true").unwrap();
    let (c, mk) = (dir.join("x.c"), dir.join("Makefile"));
    std::fs::write(&c, "int main() {\n  return 0;  \n}").unwrap();
    std::fs::write(&mk, "all:\n").unwrap();
    let indent = |cx: &mut VisualTestContext| wb.read_with(cx, |w, _| (w.state.doc().unwrap().doc.model.insert_spaces, w.state.doc().unwrap().doc.model.tab_size));
    open(cx, &wb, &c);
    assert_eq!(indent(cx), (false, 3));
    cx.simulate_input("x");
    cx.simulate_keystrokes("ctrl-s");
    wait_until(cx, &wb, "saved", |w| !w.state.doc().unwrap().doc.is_dirty());
    assert_eq!(std::fs::read_to_string(&c).unwrap(), "xint main() {\n  return 0;\n}");
    open(cx, &wb, &mk);
    assert_eq!(indent(cx), (false, 8), "the Makefile class of the default settings");
}

#[test]
fn positions_on_the_command_line() {
    let s = |a: &str| split_position(a, |p| p == "odd:7");
    assert_eq!(s("a.rs:12:5"), ("a.rs".into(), Some((12, 5))));
    assert_eq!(s("a.rs:12"), ("a.rs".into(), Some((12, 1))));
    assert_eq!((s("odd:7").1, s("C:3").1, s("notes:todo").1, s("a.rs:0").1), (None, None, None, None));
    assert_eq!(s(r"C:\a\b.txt:3"), (r"C:\a\b.txt".into(), Some((3, 1))));
}

#[test]
fn recent_lists_and_numbers() {
    let l = push_recent(&json!(["/a", "/b", "/c"]), "/b", 3);
    assert_eq!(l, json!(["/b", "/a", "/c"]));
    assert_eq!(push_recent(&Value::Null, "/x", 0), json!(["/x"]));
    assert_eq!([group_digits(7), group_digits(1234), group_digits(1234567)], ["7", "1,234", "1,234,567"]);
}

#[test]
fn views_in_the_session_file() {
    let m = EditorModel::new("a😀b\nsecond\nthird");
    let v = view_json(&m, &[Selection::new(2, 3), Selection::caret(8)], &DisplayMap::default(), 1.0);
    assert_eq!(v["cursorState"][0]["position"], json!({ "lineNumber": 1, "column": 5 }));
    assert_eq!(read_view(&m, &v), (vec![Selection::new(2, 3), Selection::caret(8)], 1));
    assert_eq!(read_view(&m, &Value::Null), (vec![], 0));
}

#[gpui::test]
fn large_files_and_own_shortcuts_come_back_too(cx: &mut TestAppContext) {
    let (wb, vcx, dir) = setup_with(cx, "native-session-large", r#"{"lsp.enabled": false, "files.largeFileThresholdMB": 1}"#);
    let big = dir.join("big.log");
    std::fs::write(&big, "some line of text\n".repeat(70_000)).unwrap();
    wb.read_with(vcx, |w, _| w.services.call_blocking("store:set", vec![json!("keybindings"), json!([{ "key": "Ctrl+Alt+K", "command": "text.upper" }])]).unwrap());
    start(vcx, &wb, &[&big.to_string_lossy()]);
    let shown = |w: &Workbench| w.front::<super::super::large_view::LargeView>().is_some();
    wb.read_with(vcx, |w, _| assert!(shown(w) && w.state.docs.is_empty()));
    assert!(vcx.simulate_close());
    let (wb, vcx) = next_start(cx, &dir, &[]);
    wb.read_with(vcx, |w, _| assert!(shown(w)));
    vcx.simulate_keystrokes("ctrl-n");
    vcx.simulate_input("abc");
    vcx.simulate_keystrokes("ctrl-alt-k");
    assert_eq!(text(vcx, &wb), "ABC");
}
