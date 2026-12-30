use super::super::testkit::{click, setup, text, typed, wait_until};
use super::*;
use gpui::TestAppContext;

#[gpui::test]
fn menus_open_run_commands_and_close(cx: &mut TestAppContext) {
    let (wb, cx, dir) = setup(cx, "native-menu-bar");
    typed(cx, &wb, "abc");
    click(cx, "menu-bar-Edit");
    assert!(cx.debug_bounds("menu-row-Case").is_some());
    let at = cx.debug_bounds("menu-row-Case").unwrap().center();
    cx.simulate_mouse_move(at, None, gpui::Modifiers::default());
    cx.run_until_parked();
    click(cx, "menu-row-UPPERCASE");
    assert_eq!(text(cx, &wb), "ABC");
    wb.read_with(cx, |w, _| assert!(w.ed.menu.open.is_empty()));

    // with the keyboard: Text, down to the first command
    click(cx, "menu-bar-Edit");
    cx.simulate_keystrokes("right right right right down escape");
    wb.read_with(cx, |w, _| assert!(w.ed.menu.open.is_empty()));
    assert_eq!(text(cx, &wb), "ABC", "keys go to the menu, not to the text");
    click(cx, "menu-bar-File");
    cx.simulate_keystrokes("down enter");
    wait_until(cx, &wb, "new file", |w| w.state.docs.len() == 2);

    // recent files are in a menu of their own
    let file = dir.join("seen.txt");
    std::fs::write(&file, "x").unwrap();
    super::super::testkit::open(cx, &wb, &file);
    cx.simulate_keystrokes("ctrl-w");
    click(cx, "menu-bar-File");
    let at = cx.debug_bounds("menu-row-Open Recent").unwrap().center();
    cx.simulate_mouse_move(at, None, gpui::Modifiers::default());
    cx.run_until_parked();
    let row: &'static str = Box::leak(format!("menu-row-{}", file.display()).into_boxed_str());
    click(cx, row);
    wait_until(cx, &wb, "opened again", |w| w.state.doc().is_some_and(|d| d.doc.title() == "seen.txt"));

    // every menu fits in the window
    for i in 0..MENUS.len() {
        wb.update(cx, |w, cx| w.open_menu(vec![i], cx));
        cx.run_until_parked();
    }
    wb.update(cx, |w, cx| w.close_menus(cx));
}

#[test]
fn the_system_menu_has_the_same_commands() {
    let menus = system_menus();
    assert_eq!(menus.len(), MENUS.len() + 1);
    assert!(menus.iter().all(|m| m.items.len() > 2), "{:?}", menus.iter().map(|m| (m.name.clone(), m.items.len())).collect::<Vec<_>>());
}
