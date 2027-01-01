use super::testkit::{answer, caret, setup, wait_until};
use super::workbench::Workbench;
use crate::instance::{Request, Target};
use futures::channel::{mpsc, oneshot};
use gpui::{px, size, TestAppContext, VisualContext};
use tm_core::Host;

#[gpui::test]
fn a_later_start_opens_its_files_here(cx: &mut TestAppContext) {
    let (wb, cx, dir) = setup(cx, "later-start");
    let (project, file) = (dir.join("proj"), dir.join("a.txt"));
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(&file, "one\ntwo\nthree\n").unwrap();
    let window = cx.window_handle().downcast::<Workbench>().unwrap();
    let (to, requests) = mpsc::unbounded();
    cx.update(|_, cx| cx.spawn(async move |cx| super::files::take_requests(window, requests, cx).await).detach());
    let (taken, mut said) = oneshot::channel();
    to.unbounded_send(Request { targets: vec![Target { path: project.clone(), at: None }, Target { path: file.clone(), at: Some((2, 3)) }], taken }).unwrap();
    cx.run_until_parked();
    assert_eq!(said.try_recv(), Ok(Some(())), "answered before the last session is back");
    assert!(wb.read_with(cx, |w, _| w.state.doc().is_none()), "the files wait for the last session");

    wb.update(cx, |w, cx| w.start(vec![], cx));
    wait_until(cx, &wb, "opened", |w| w.state.doc().is_some_and(|d| d.doc.path.as_deref() == Some(&*file)) && w.state.explorer.root.is_some());
    assert_eq!(caret(cx, &wb), (1, 2));

    // once the window is closed nobody says yes
    assert!(cx.simulate_close());
    cx.update(|window, _| window.remove_window());
    cx.run_until_parked();
    let (taken, mut said) = oneshot::channel();
    let _ = to.unbounded_send(Request { targets: vec![], taken });
    cx.executor().run_until_parked();
    assert!(said.try_recv().is_err());
}

#[gpui::test]
fn the_place_of_the_window_is_kept(cx: &mut TestAppContext) {
    let (_, cx, dir) = setup(cx, "window-place");
    cx.simulate_resize(size(px(900.), px(650.)));
    cx.run_until_parked();
    let maximized = cx.update(|w, _| w.is_maximized());
    assert!(cx.simulate_close());
    let s = crate::win_state::load(&dir.join("ud"));
    assert!(maximized == s.maximized && (maximized || s.size == (900., 650.)), "{s:?}");
}

#[gpui::test]
fn services_can_ask_in_the_window(cx: &mut TestAppContext) {
    let (wb, cx, _) = setup(cx, "service-question");
    if cfg!(any(windows, target_os = "macos")) {
        return; // message boxes of the system there
    }
    let host = wb.read_with(cx, |w, _| w.services.host().clone());
    let waiting = std::thread::spawn(move || host.ask("Trust this folder?", "It wants to run a program", &["Trust Folder", "Cancel"]));
    assert_eq!(answer(cx, "Trust Folder"), "Trust this folder?");
    assert_eq!(waiting.join().unwrap(), 0);
}

/// Clicks on the headless platform go to its own prompts, so the keyboard answers this one.
#[cfg(not(any(windows, target_os = "macos")))]
#[gpui::test]
fn questions_answer_to_the_keyboard(cx: &mut TestAppContext) {
    let (_, cx, _) = setup(cx, "question-keys");
    cx.update(|_, cx| cx.set_prompt_builder(super::question::build));
    use gpui::PromptLevel::{Info, Warning};
    for (level, keys, expected) in [(Warning, "enter", 0), (Info, "enter", 2), (Warning, "escape", 2), (Warning, "tab enter", 1), (Info, "right enter", 0), (Warning, "shift-tab enter", 2), (Info, "a left space", 1)] {
        let mut said = cx.update(|window, cx| window.prompt(level, "Save?", Some("There are changes."), &["Save", "Don't Save", "Cancel"], cx));
        cx.run_until_parked();
        cx.simulate_keystrokes(keys);
        assert_eq!(said.try_recv(), Ok(Some(expected)), "{keys}");
    }
}
