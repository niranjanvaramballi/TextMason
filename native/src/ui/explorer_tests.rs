use super::super::testkit::{answer, open, setup, text, wait_until};
use super::*;
use gpui::{point, Entity, Modifiers, MouseUpEvent, TestAppContext, VisualTestContext};

fn project<'a>(cx: &'a mut TestAppContext, name: &str) -> (Entity<Workbench>, &'a mut VisualTestContext, PathBuf) {
    let (wb, cx, dir) = setup(cx, name);
    let root = dir.join("proj");
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(root.join("src").join("lib.rs"), "fn a() {}\n").unwrap();
    std::fs::write(root.join("notes.txt"), "hi").unwrap();
    let r = root.clone();
    wb.update(cx, |w, cx| w.open_folder(r, cx));
    wait_until(cx, &wb, "folder listed", |w| w.state.explorer.rows().len() == 2);
    (wb, cx, root)
}

fn names(w: &Workbench) -> Vec<String> {
    w.state.explorer.rows().into_iter().map(|r| r.entry.name).collect()
}

fn right_click(cx: &mut VisualTestContext, selector: &'static str) {
    let at = cx.debug_bounds(selector).expect("row drawn").center();
    cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::default());
    cx.simulate_event(MouseUpEvent { button: MouseButton::Right, position: at, modifiers: Modifiers::default(), click_count: 1 });
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    cx.run_until_parked();
    let at = cx.debug_bounds(selector).unwrap_or_else(|| panic!("{selector} is not drawn")).center();
    cx.simulate_click(at, Modifiers::default());
}

#[gpui::test]
fn files_and_folders_are_created_where_the_selection_is(cx: &mut TestAppContext) {
    let (wb, cx, root) = project(cx, "native-ex-new");
    right_click(cx, "explorer-row-0");
    click(cx, "menu-new-file");
    wb.read_with(cx, |w, _| assert!(w.explorer_ui.menu.is_none() && w.state.focus == Focus::Prompt));
    cx.simulate_input("a/b");
    cx.simulate_keystrokes("enter");
    wb.read_with(cx, |w, _| assert_eq!(w.state.prompt.as_ref().unwrap().error.as_deref(), Some("A name cannot contain /")));
    cx.simulate_keystrokes("ctrl-a");
    cx.simulate_input("lib.rs");
    cx.simulate_keystrokes("enter");
    wait_until(cx, &wb, "existing name refused", |w| w.state.prompt.as_ref().is_some_and(|p| p.error.as_deref() == Some("\"lib.rs\" already exists")));
    assert_eq!(std::fs::read_to_string(root.join("src").join("lib.rs")).unwrap(), "fn a() {}\n");
    cx.simulate_keystrokes("ctrl-a");
    cx.simulate_input("new.py");
    cx.simulate_keystrokes("enter");
    let made = root.join("src").join("new.py");
    wait_until(cx, &wb, "new file open", |w| w.state.doc().is_some_and(|d| d.doc.path.as_deref() == Some(made.as_path())));
    wait_until(cx, &wb, "tree shows it", |w| names(w) == ["src", "lib.rs", "new.py", "notes.txt"]);
    assert!(made.is_file());

    wb.update(cx, |w, cx| {
        w.state.explorer.selected = None;
        w.new_entry(true, None, cx);
    });
    cx.simulate_input("docs");
    cx.simulate_keystrokes("enter");
    wait_until(cx, &wb, "folder shown", |w| names(w).contains(&"docs".to_string()) && w.state.prompt.is_none());
    assert!(root.join("docs").is_dir());
}

#[gpui::test]
fn renaming_moves_open_documents_and_breakpoints(cx: &mut TestAppContext) {
    let (wb, cx, root) = project(cx, "native-ex-rename");
    let old = root.join("src").join("lib.rs");
    open(cx, &wb, &old);
    cx.simulate_input("//x\n");
    cx.simulate_keystrokes("f9");
    click(cx, "explorer-row-0");
    wait_until(cx, &wb, "src expanded", |w| names(w).len() == 3);
    cx.simulate_keystrokes("f2");
    wb.read_with(cx, |w, _| assert_eq!(w.state.prompt.as_ref().unwrap().query.text(), "src"));
    cx.simulate_input("source");
    cx.simulate_keystrokes("enter");
    let new = root.join("source").join("lib.rs");
    wait_until(cx, &wb, "document follows", |w| w.state.doc().unwrap().doc.path.as_deref() == Some(new.as_path()));
    wait_until(cx, &wb, "tree follows", |w| names(w) == ["source", "lib.rs", "notes.txt"]);
    wb.read_with(cx, |w, _| {
        assert_eq!(w.state.debug.breakpoints.of(&new.to_string_lossy()).len(), 1);
        assert!(w.state.debug.breakpoints.of(&old.to_string_lossy()).is_empty());
        assert!(w.state.doc().unwrap().doc.is_dirty());
    });
    wb.update(cx, |w, _| w.state.focus = Focus::Editor);
    cx.simulate_keystrokes("ctrl-s");
    wait_until(cx, &wb, "saved at the new place", |w| !w.state.doc().unwrap().doc.is_dirty());
    assert!(std::fs::read_to_string(&new).unwrap().starts_with("//x\n"));
    assert!(!old.exists());
}

/// The trash of the machine is not touched: the question is answered with Cancel, and what follows a successful move
/// is checked on its own.
#[gpui::test]
fn deleting_asks_first_and_keeps_unsaved_text(cx: &mut TestAppContext) {
    let (wb, cx, root) = project(cx, "native-ex-trash");
    let notes = root.join("notes.txt");
    open(cx, &wb, &notes);
    wb.update(cx, |w, cx| {
        w.state.explorer.selected = Some(notes.to_string_lossy().into_owned());
        w.focus_explorer(cx);
    });
    cx.simulate_keystrokes("delete");
    assert_eq!(answer(cx, "Cancel"), "Delete notes.txt?");
    assert!(notes.exists());
    let src = root.join("src").join("lib.rs");
    open(cx, &wb, &src);
    cx.simulate_input("z");
    wb.update(cx, |w, cx| w.documents_deleted(&root.to_string_lossy(), cx));
    wb.read_with(cx, |w, _| assert_eq!(w.state.docs.iter().map(|d| d.doc.title()).collect::<Vec<_>>(), ["lib.rs"], "the unsaved one stays"));
}

#[gpui::test]
fn the_tree_and_open_files_follow_changes_made_outside(cx: &mut TestAppContext) {
    let (wb, cx, root) = project(cx, "native-ex-poll");
    let notes = root.join("notes.txt");
    open(cx, &wb, &notes);
    std::fs::write(root.join("outside.txt"), "x").unwrap();
    wait_until(cx, &wb, "outside file listed", |w| names(w).contains(&"outside.txt".to_string()));
    std::fs::remove_dir_all(root.join("src")).unwrap();
    std::fs::write(&notes, "changed outside, and longer").unwrap();
    wb.update(cx, |w, cx| {
        w.refresh_explorer(cx);
        w.check_open_files(cx);
    });
    wait_until(cx, &wb, "gone folder leaves the tree", |w| names(w) == ["notes.txt", "outside.txt"]);
    wait_until(cx, &wb, "text reloaded", |w| w.state.doc().unwrap().doc.model.text() == "changed outside, and longer");
    cx.simulate_input("mine ");
    std::fs::write(&notes, "changed once more").unwrap();
    wb.update(cx, |w, cx| w.check_open_files(cx));
    wait_until(cx, &wb, "conflict reported", |w| w.state.status.as_ref().is_some_and(|s| s.0.contains("unsaved edits are kept")));
    assert!(text(cx, &wb).starts_with("mine "));
}

#[gpui::test]
fn the_tree_works_from_the_keyboard_and_its_menu_copies_paths(cx: &mut TestAppContext) {
    let (wb, cx, root) = project(cx, "native-ex-keys");
    cx.simulate_keystrokes("ctrl-shift-e");
    wb.read_with(cx, |w, _| assert_eq!(w.state.explorer.selected_row().unwrap().entry.name, "src"));
    cx.simulate_keystrokes("right");
    wait_until(cx, &wb, "opened", |w| names(w).len() == 3);
    cx.simulate_keystrokes("right");
    wb.read_with(cx, |w, _| assert_eq!(w.state.explorer.selected_row().unwrap().entry.name, "lib.rs"));
    cx.simulate_input("typed text goes nowhere");
    cx.simulate_keystrokes("left left");
    wb.read_with(cx, |w, _| assert_eq!(names(w), ["src", "notes.txt"]));
    cx.simulate_keystrokes("down enter");
    wait_until(cx, &wb, "file opened with Enter", |w| w.state.doc().is_some() && w.state.focus == Focus::Editor);
    assert_eq!(text(cx, &wb), "hi");

    right_click(cx, "explorer-row-1");
    click(cx, "menu-copy-relative");
    assert_eq!(cx.read_from_clipboard().and_then(|c| c.text()).as_deref(), Some("notes.txt"));
    right_click(cx, "explorer-row-1");
    click(cx, "menu-copy-path");
    assert_eq!(cx.read_from_clipboard().and_then(|c| c.text()), Some(root.join("notes.txt").to_string_lossy().into_owned()));
    right_click(cx, "explorer-row-1");
    cx.simulate_click(point(px(700.), px(400.)), Modifiers::default());
    wb.read_with(cx, |w, _| assert!(w.explorer_ui.menu.is_none(), "a click elsewhere closes the menu"));
}

#[gpui::test]
fn a_file_is_read_and_written_in_a_chosen_encoding(cx: &mut TestAppContext) {
    let (wb, cx, root) = project(cx, "native-ex-enc");
    let file = root.join("koi.txt");
    std::fs::write(&file, [0xf0, 0xf2, 0xe9]).unwrap(); // "ПРИ" in KOI8-R
    open(cx, &wb, &file);
    wb.update(cx, |w, cx| w.pick_encoding(false, cx));
    cx.simulate_input("koi8");
    cx.simulate_keystrokes("enter");
    wait_until(cx, &wb, "decoded as chosen", |w| w.state.doc().unwrap().doc.model.text() == "ПРИ");
    wb.update(cx, |w, cx| w.pick_encoding(true, cx));
    cx.simulate_input("utf-16 le");
    cx.simulate_keystrokes("enter");
    wait_until(cx, &wb, "saved", |w| w.state.status.as_ref().is_some_and(|s| s.0 == "Saved koi.txt"));
    assert_eq!(std::fs::read(&file).unwrap(), [0xff, 0xfe, 0x1f, 0x04, 0x20, 0x04, 0x18, 0x04]);

    cx.simulate_input("x");
    wb.update(cx, |w, cx| w.pick_encoding(false, cx));
    cx.simulate_keystrokes("enter");
    answer(cx, "Cancel");
    assert_eq!(text(cx, &wb), "xПРИ");
}

#[gpui::test]
fn excluded_names_are_hidden_and_one_row_is_lit(cx: &mut TestAppContext) {
    let (wb, cx, root) = project(cx, "native-ex-hidden");
    std::fs::create_dir_all(root.join(".git")).unwrap();
    std::fs::write(root.join("data.bin"), [0u8, 1, 2, 0, 255]).unwrap();
    wb.update(cx, |w, cx| w.refresh_explorer(cx));
    wait_until(cx, &wb, "new file listed", |w| names(w) == ["src", "data.bin", "notes.txt"]);
    open(cx, &wb, &root.join("notes.txt"));
    let (bin, before) = (root.join("data.bin"), wb.read_with(cx, |w, cx| w.file_in_front(cx)));
    assert_eq!(before, Some(root.join("notes.txt")));
    wb.update(cx, |w, cx| w.open_path(bin.clone(), cx));
    wait_until(cx, &wb, "hex view", |w| w.pane_in_front().is_some());
    wb.read_with(cx, |w, cx| {
        assert_eq!(w.file_in_front(cx), Some(bin.clone()));
        let (rows, notes, bin) = (w.state.explorer.rows(), root.join("notes.txt"), bin.to_string_lossy().into_owned());
        let notes = notes.to_string_lossy();
        assert_eq!(lit_row(&rows, Some(&notes), Some(&bin), false), Some(bin.as_str()));
        assert_eq!(lit_row(&rows, Some(&notes), Some(&bin), true), Some(&*notes));
        assert_eq!(lit_row(&rows, Some(&notes), Some("/elsewhere"), false), Some(&*notes));
    });
    // window title and status bar are about the hex view, not about the text behind it
    cx.run_until_parked();
    assert!(cx.debug_bounds("status-pane").is_some());
    wb.read_with(cx, |w, _| assert!(w.title().starts_with("data.bin [hex]"), "{}", w.title()));

    wb.update(cx, |w, _| w.save_settings(json!({ "files.exclude": ["src"] })));
    wait_until(cx, &wb, "the setting is followed", |w| names(w) == [".git", "data.bin", "notes.txt"]);
}

#[gpui::test]
fn the_side_bar_is_dragged_wider_and_stays_so(cx: &mut TestAppContext) {
    let (wb, cx, _) = project(cx, "native-side-width");
    cx.run_until_parked();
    let edge = cx.debug_bounds("sidebar-edge").unwrap().center();
    let to = point(edge.x + px(100.), edge.y);
    cx.simulate_mouse_down(edge, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::default());
    cx.run_until_parked();
    assert!((cx.debug_bounds("sidebar-edge").unwrap().center().x - to.x).abs() <= px(3.));
    let svc = wb.read_with(cx, |w, _| w.services.clone());
    let saved = || tm_files::settings(svc.host())["workbench.sideBar.width"].as_f64();
    wait_until(cx, &wb, "width saved", |_| saved().is_some_and(|w| (w - 338.).abs() <= 3.));
    // far to the left it stops at the narrowest
    let edge = cx.debug_bounds("sidebar-edge").unwrap().center();
    cx.simulate_mouse_down(edge, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_move(point(px(5.), edge.y), MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_up(point(px(5.), edge.y), MouseButton::Left, Modifiers::default());
    wb.read_with(cx, |w, _| assert_eq!(w.side_width, Some(160.)));
}
