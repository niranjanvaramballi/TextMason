//! Headless UI tests on GPUI's test platform: real key bindings, real actions, real painting of the editor element,
//! and the real file service for open and save.
use super::*;
use crate::host::NativeHost;
use gpui::{point, Entity, Modifiers, TestAppContext, VisualTestContext};
use std::time::Duration;

fn setup(cx: &mut TestAppContext) -> (Entity<Workbench>, &mut VisualTestContext, PathBuf) {
    // the file service answers on its own tokio threads; the test executor must be allowed to wait for them
    cx.executor().allow_parking();
    let dir = tm_core::testing::temp_dir("native-ui");
    // a language server that happens to be installed must not take part
    std::fs::create_dir_all(dir.join("ud").join("User")).unwrap();
    std::fs::write(dir.join("ud").join("User").join("settings.json"), r#"{"lsp.enabled": false}"#).unwrap();
    let (host, events) = NativeHost::with_user_data(dir.join("ud"));
    let services = Services::new(host).unwrap();
    cx.update(|cx| {
        let keys = actions::key_bindings(false, cx);
        cx.bind_keys(keys);
    });
    let (wb, vcx) = cx.add_window_view(|_, cx| Workbench::new(services, events, cx));
    vcx.update(|window, cx| window.focus(&wb.focus_handle(cx), cx));
    (wb, vcx, dir)
}

/// Poll until `f` holds (async file-service work finishes on other threads); fails after a generous timeout.
fn wait_until(cx: &mut VisualTestContext, wb: &Entity<Workbench>, f: impl Fn(&Workbench) -> bool) {
    for _ in 0..1000 {
        cx.run_until_parked();
        if wb.read_with(cx, |w, _| f(w)) {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let status = wb.read_with(cx, |w, _| w.state.status.clone());
    panic!("condition not reached (status: {status:?})");
}

fn text(wb: &Entity<Workbench>, cx: &mut VisualTestContext) -> String {
    wb.read_with(cx, |w, _| w.state.doc().map(|d| d.doc.model.text()).unwrap_or_default())
}

#[gpui::test]
fn typing_editing_keys_undo_and_clipboard(cx: &mut TestAppContext) {
    let (wb, cx, _) = setup(cx);
    cx.simulate_keystrokes("ctrl-n");
    cx.simulate_input("hello");
    cx.simulate_keystrokes("enter");
    cx.simulate_input("world");
    assert_eq!(text(&wb, cx), "hello\nworld");
    cx.simulate_keystrokes("ctrl-z");
    assert_eq!(text(&wb, cx), "hello\n");
    cx.simulate_keystrokes("ctrl-shift-z");
    assert_eq!(text(&wb, cx), "hello\nworld");
    cx.simulate_keystrokes("shift-left shift-left ctrl-c");
    assert_eq!(cx.read_from_clipboard().and_then(|c| c.text()).as_deref(), Some("ld"));
    cx.simulate_keystrokes("ctrl-x");
    assert_eq!(text(&wb, cx), "hello\nwor");
    cx.simulate_keystrokes("ctrl-home ctrl-v");
    assert_eq!(text(&wb, cx), "ldhello\nwor");
    cx.simulate_keystrokes("ctrl-shift-k backspace ctrl-a delete");
    assert_eq!(text(&wb, cx), "");
    wb.read_with(cx, |w, _| assert!(w.state.doc().unwrap().doc.is_dirty()));
}

#[gpui::test]
fn command_palette_filters_and_runs_a_command(cx: &mut TestAppContext) {
    let (wb, cx, _) = setup(cx);
    wb.read_with(cx, |w, _| assert!(w.state.theme.dark));
    cx.simulate_keystrokes("ctrl-shift-p");
    wb.read_with(cx, |w, _| assert!(w.state.palette.open));
    cx.simulate_input("toggle light");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    wb.read_with(cx, |w, _| {
        assert!(!w.state.palette.open);
        assert!(!w.state.theme.dark);
    });
    cx.simulate_keystrokes("f1 escape");
    wb.read_with(cx, |w, _| assert!(!w.state.palette.open));
}

#[gpui::test]
fn multiple_cursors_and_find_replace_from_the_keyboard(cx: &mut TestAppContext) {
    let (wb, cx, _) = setup(cx);
    cx.simulate_keystrokes("ctrl-n");
    cx.simulate_input("foo foo foo");
    cx.simulate_keystrokes("home ctrl-d ctrl-d ctrl-d");
    cx.simulate_input("bar");
    assert_eq!(text(&wb, cx), "bar bar bar");
    cx.simulate_keystrokes("escape ctrl-h");
    cx.simulate_input("bar");
    cx.simulate_keystrokes("tab");
    cx.simulate_input("z");
    cx.simulate_keystrokes("enter");
    assert_eq!(text(&wb, cx), "z bar bar");
    cx.simulate_keystrokes("ctrl-alt-enter");
    assert_eq!(text(&wb, cx), "z z z");
    cx.simulate_keystrokes("escape");
    wb.read_with(cx, |w, _| assert!(!w.state.find.open));
    cx.simulate_keystrokes("ctrl-alt-up");
    // Alt+C is the column editor unless the find bar has the keyboard
    cx.simulate_keystrokes("ctrl-f alt-c alt-w alt-r");
    wb.read_with(cx, |w, _| assert_eq!(w.state.find.opts, crate::editor::FindOptions { case_sensitive: true, whole_word: true, regex: true }));
}

#[gpui::test]
fn opens_edits_and_saves_through_the_file_service(cx: &mut TestAppContext) {
    let (wb, cx, dir) = setup(cx);
    let file = dir.join("notes.py");
    std::fs::write(&file, "x = 1\r\ny = 2\r\n").unwrap();
    wb.update(cx, |w, cx| w.open_path(file.clone(), cx));
    wait_until(cx, &wb, |w| w.state.doc().is_some());
    wb.read_with(cx, |w, _| {
        let d = &w.state.doc().unwrap().doc;
        assert_eq!((d.eol, d.language, d.model.text().as_str()), ("CRLF", crate::syntax::Language::Python, "x = 1\ny = 2\n"));
    });
    cx.simulate_keystrokes("ctrl-end");
    cx.simulate_input("z = 3");
    cx.simulate_keystrokes("ctrl-s");
    wait_until(cx, &wb, |w| !w.state.doc().unwrap().doc.is_dirty());
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "x = 1\r\ny = 2\r\nz = 3");
    wb.update(cx, |w, cx| w.open_path(file.clone(), cx));
    wb.read_with(cx, |w, _| assert_eq!(w.state.docs.len(), 1, "an open file is focused, not opened twice"));
    std::fs::write(dir.join("bin.dat"), [0x7fu8, b'E', b'L', b'F', 2, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0]).unwrap();
    wb.update(cx, |w, cx| w.open_path(dir.join("bin.dat"), cx));
    // ---- (ui::hex_pane)
    wait_until(cx, &wb, |w| w.front::<super::super::hex_pane::HexPane>().is_some());
    wb.read_with(cx, |w, _| assert_eq!(w.state.docs.len(), 1));
}

#[gpui::test]
fn closing_a_modified_tab_asks_first(cx: &mut TestAppContext) {
    let (wb, cx, _) = setup(cx);
    cx.simulate_keystrokes("ctrl-n");
    cx.simulate_input("draft");
    cx.simulate_keystrokes("ctrl-w");
    cx.run_until_parked();
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    wb.read_with(cx, |w, _| assert_eq!(w.state.docs.len(), 1));
    cx.simulate_keystrokes("ctrl-w");
    cx.run_until_parked();
    cx.simulate_prompt_answer("Don't Save");
    cx.run_until_parked();
    wb.read_with(cx, |w, _| assert!(w.state.docs.is_empty()));
    cx.simulate_keystrokes("ctrl-n ctrl-w");
    wb.read_with(cx, |w, _| assert!(w.state.docs.is_empty(), "an unmodified tab closes without asking"));
}

#[gpui::test]
fn untitled_documents_save_as_a_chosen_path(cx: &mut TestAppContext) {
    let (wb, cx, dir) = setup(cx);
    cx.simulate_keystrokes("ctrl-n");
    cx.simulate_input("fn main() {}");
    cx.simulate_keystrokes("ctrl-s");
    cx.run_until_parked();
    let target = dir.join("main.rs");
    let chosen = target.clone();
    cx.simulate_new_path_selection(move |_| Some(chosen));
    wait_until(cx, &wb, |w| w.state.doc().unwrap().doc.path.is_some() && !w.state.doc().unwrap().doc.is_dirty());
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "fn main() {}");
    wb.read_with(cx, |w, _| assert_eq!(w.state.doc().unwrap().doc.language, crate::syntax::Language::Rust));
}

#[gpui::test]
fn explorer_lists_and_expands_folders(cx: &mut TestAppContext) {
    let (wb, cx, dir) = setup(cx);
    let root = dir.join("proj");
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(root.join("src").join("lib.rs"), "").unwrap();
    std::fs::write(root.join("README.md"), "# hi").unwrap();
    wb.update(cx, |w, cx| w.open_folder(root.clone(), cx));
    wait_until(cx, &wb, |w| w.state.explorer.rows().len() == 2);
    let src = root.join("src").to_string_lossy().into_owned();
    wb.update(cx, |w, cx| w.toggle_dir(src.clone(), cx));
    wait_until(cx, &wb, |w| w.state.explorer.rows().len() == 3);
    wb.read_with(cx, |w, _| assert_eq!(w.state.explorer.rows()[1].entry.name, "lib.rs"));
    wb.update(cx, |w, cx| w.open_folder(root.join("missing"), cx));
    wait_until(cx, &wb, |w| w.state.status.as_ref().is_some_and(|s| s.1));
}

#[gpui::test]
fn the_editor_paints_only_visible_lines_and_maps_clicks(cx: &mut TestAppContext) {
    let (wb, cx, _) = setup(cx);
    let big = "let a = 1;\n".repeat(100_000);
    wb.update(cx, |w, cx| {
        w.state.add(Document::open(PathBuf::from("/virtual/big.rs"), &big, "utf8".into(), false, "LF"));
        cx.notify();
    });
    cx.run_until_parked();
    let (laid, viewport, bounds, lh) = wb.read_with(cx, |w, _| {
        let l = w.layout.as_ref().expect("editor painted");
        (l.lines.len(), w.state.viewport_lines, l.bounds, l.line_height)
    });
    assert!(viewport > 5, "viewport measured: {viewport}");
    assert!(laid <= viewport + 3, "only visible lines are shaped: {laid} for {viewport}");
    let click = point(bounds.left() + px(200.), bounds.top() + lh * 2.5);
    cx.simulate_click(click, Modifiers::default());
    wb.read_with(cx, |w, _| {
        let m = &w.state.doc().unwrap().doc.model;
        assert_eq!(m.line_col(m.primary().head).0, 2);
    });
    cx.simulate_keystrokes("pagedown pagedown");
    cx.run_until_parked();
    wb.read_with(cx, |w, _| {
        let d = w.state.doc().unwrap();
        assert!(d.scroll_top > 0.0);
        assert!(w.layout.as_ref().unwrap().lines.first().unwrap().line > 0);
    });
}
