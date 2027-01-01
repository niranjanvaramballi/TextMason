use super::super::testkit::{answer, click, open, setup, status, text, wait_until};
use super::*;
use gpui::{Entity, Modifiers, MouseButton, TestAppContext, VisualTestContext};

/// Files a.txt … d.txt in tabs, d.txt in front.
fn four<'a>(cx: &'a mut TestAppContext, name: &str) -> (Entity<Workbench>, &'a mut VisualTestContext, PathBuf) {
    let (wb, cx, dir) = setup(cx, name);
    for n in ["a", "b", "c", "d"] {
        let p = dir.join(format!("{n}.txt"));
        std::fs::write(&p, n).unwrap();
        open(cx, &wb, &p);
    }
    (wb, cx, dir)
}

fn tabs(cx: &mut VisualTestContext, wb: &Entity<Workbench>, group: usize) -> String {
    cx.run_until_parked();
    wb.read_with(cx, |w, _| {
        let title = |id: &u64| w.state.docs[w.state.index_of(*id).unwrap()].doc.title();
        w.state.groups.list.get(group).map_or(String::new(), |g| g.tabs.iter().map(title).collect::<Vec<_>>().join(" "))
    })
}

fn menu(cx: &mut VisualTestContext, tab: &'static str) {
    cx.run_until_parked();
    let at = cx.debug_bounds(tab).unwrap_or_else(|| panic!("{tab} is not on screen")).center();
    cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::default());
    cx.simulate_mouse_up(at, MouseButton::Right, Modifiers::default());
    cx.run_until_parked();
}

fn choose(cx: &mut VisualTestContext, tab: &'static str, item: &'static str) {
    menu(cx, tab);
    click(cx, item);
}

fn clipboard(cx: &mut VisualTestContext) -> String {
    cx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default()
}

#[gpui::test]
fn closing_from_the_menu_is_about_the_clicked_tab(cx: &mut TestAppContext) {
    let (wb, cx, _) = four(cx, "native-tab-close");
    choose(cx, "tab-0-b.txt", "menu-Close to the Right");
    assert_eq!(tabs(cx, &wb, 0), "a.txt b.txt");
    choose(cx, "tab-0-a.txt", "menu-Close");
    assert_eq!(tabs(cx, &wb, 0), "b.txt");
    cx.simulate_keystrokes("ctrl-shift-t ctrl-shift-t");
    wait_until(cx, &wb, "two are back", |w| w.state.docs.len() == 3);
    choose(cx, "tab-0-b.txt", "menu-Close Others");
    assert_eq!(tabs(cx, &wb, 0), "b.txt");
    choose(cx, "tab-0-b.txt", "menu-Close All");
    assert_eq!(tabs(cx, &wb, 0), "");
}

#[gpui::test]
fn unsaved_changes_are_asked_about_and_a_cancel_stops_the_rest(cx: &mut TestAppContext) {
    let (wb, cx, dir) = four(cx, "native-tab-unsaved");
    open(cx, &wb, &dir.join("b.txt"));
    cx.simulate_input("new ");
    choose(cx, "tab-0-a.txt", "menu-Close Saved");
    assert_eq!((tabs(cx, &wb, 0).as_str(), text(cx, &wb).as_str()), ("b.txt", "new b"));
    open(cx, &wb, &dir.join("a.txt"));
    open(cx, &wb, &dir.join("c.txt"));
    let order = tabs(cx, &wb, 0);
    assert_eq!(order, "b.txt a.txt c.txt");
    choose(cx, "tab-0-a.txt", "menu-Close Others");
    assert!(answer(cx, "Cancel").contains("b.txt"));
    assert_eq!(tabs(cx, &wb, 0), order);
    choose(cx, "tab-0-b.txt", "menu-Close");
    answer(cx, "Save");
    wait_until(cx, &wb, "closed", |w| w.state.docs.len() == 2);
    assert_eq!(std::fs::read_to_string(dir.join("b.txt")).unwrap(), "new b");
}

#[gpui::test]
fn paths_groups_and_the_rest(cx: &mut TestAppContext) {
    let (wb, cx, dir) = four(cx, "native-tab-paths");
    let folder = dir.join("sub");
    std::fs::create_dir_all(&folder).unwrap();
    let file = folder.join("e.txt");
    std::fs::write(&file, "e").unwrap();
    open(cx, &wb, &file);
    let root = dir.clone();
    wb.update(cx, |w, cx| w.open_folder(root, cx));
    wait_until(cx, &wb, "folder", |w| w.state.explorer.root.is_some());
    open(cx, &wb, &dir.join("a.txt"));

    menu(cx, "tab-0-e.txt");
    let all = wb.read_with(cx, |w, _| w.menu_labels().join("|"));
    assert_eq!(all, "Close|Close Others|Close to the Right|Close Saved|Close All|Clone to Other Group|Move to Other Group|Copy Full Path|Copy Relative Path|Copy File Name|Reveal in File Manager|Open Containing Folder as Workspace|Compare with Saved|Toggle Read-Only");
    cx.simulate_keystrokes("escape");
    assert!(cx.debug_bounds("menu-Close").is_none());
    choose(cx, "tab-0-e.txt", "menu-Copy Full Path");
    assert_eq!(clipboard(cx), file.to_string_lossy());
    choose(cx, "tab-0-e.txt", "menu-Copy Relative Path");
    assert_eq!(PathBuf::from(clipboard(cx)), Path::new("sub").join("e.txt"));
    choose(cx, "tab-0-e.txt", "menu-Copy File Name");
    assert_eq!((clipboard(cx).as_str(), text(cx, &wb).as_str()), ("e.txt", "a"), "copying does not change tabs");

    choose(cx, "tab-0-e.txt", "menu-Move to Other Group");
    assert_eq!((tabs(cx, &wb, 0).as_str(), tabs(cx, &wb, 1).as_str()), ("a.txt b.txt c.txt d.txt", "e.txt"));
    choose(cx, "tab-0-c.txt", "menu-Clone to Other Group");
    assert_eq!(tabs(cx, &wb, 1), "e.txt c.txt");
    // a document that the other group shows too only loses this tab, unsaved or not
    cx.simulate_input("x");
    choose(cx, "tab-1-e.txt", "menu-Close Others");
    assert_eq!((tabs(cx, &wb, 0).as_str(), tabs(cx, &wb, 1).as_str()), ("a.txt b.txt c.txt d.txt", "e.txt"));
    assert!(!cx.has_pending_prompt());

    choose(cx, "tab-0-b.txt", "menu-Toggle Read-Only");
    assert_eq!(status(cx, &wb), "b.txt is read-only");
    std::fs::remove_file(&file).unwrap();
    choose(cx, "tab-1-e.txt", "menu-Reveal in File Manager");
    assert!(status(cx, &wb).ends_with("is not on disk any more"));
    choose(cx, "tab-1-e.txt", "menu-Open Containing Folder as Workspace");
    wait_until(cx, &wb, "the folder of the file", |w| w.state.explorer.root.as_deref() == Some(&*folder.to_string_lossy()));

    // a document without a file has no path to offer
    cx.simulate_keystrokes("ctrl-n");
    cx.run_until_parked();
    let title: &'static str = wb.read_with(cx, |w, _| format!("tab-{}-{}", w.state.groups.focused, w.state.doc().unwrap().doc.title())).leak();
    menu(cx, title);
    wb.read_with(cx, |w, _| assert!(!w.menu_labels().iter().any(|l| l.contains("Path") || l.contains("Folder") || l.contains("Reveal"))));
}
