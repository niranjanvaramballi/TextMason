use super::super::testkit::{answer, open, setup, setup_with, status, text, wait_for, wait_until};
use super::*;
use gpui::{TestAppContext, VisualTestContext};
use std::path::Path;

fn read(p: &Path) -> String {
    std::fs::read_to_string(p).unwrap()
}

fn set_readonly(p: &Path, on: bool) {
    let mut perms = std::fs::metadata(p).unwrap().permissions();
    #[allow(clippy::permissions_set_readonly_false)]
    perms.set_readonly(on);
    std::fs::set_permissions(p, perms).unwrap();
}

fn journals(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir.join("ud").join("HotExit")).map(|d| d.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.ends_with(".json")).collect()).unwrap_or_default()
}

fn windows(cx: &mut VisualTestContext) -> usize {
    cx.windows().len()
}

#[gpui::test]
fn closing_the_window_with_unsaved_changes_asks_first(cx: &mut TestAppContext) {
    let (wb, cx, dir) = setup(cx, "native-close");
    let file = dir.join("a.txt");
    std::fs::write(&file, "one").unwrap();
    open(cx, &wb, &file);
    cx.simulate_input("X");
    assert!(!cx.simulate_close(), "the window stays while the question is open");
    assert!(!cx.simulate_close(), "a second click on the close button does not ask twice");
    assert_eq!(answer(cx, "Cancel"), "Do you want to save the changes you made to a.txt?");
    assert_eq!(windows(cx), 1);
    assert!(!cx.has_pending_prompt());
    assert_eq!(read(&file), "one");

    assert!(!cx.simulate_close());
    answer(cx, "Save");
    wait_for(cx, "window closed", |cx| windows(cx) == 0);
    assert_eq!(read(&file), "Xone");
    assert!(journals(&dir).is_empty());
}

#[gpui::test]
fn quitting_without_saving_discards_only_when_told_to(cx: &mut TestAppContext) {
    let (wb, cx, dir) = setup(cx, "native-quit");
    let file = dir.join("a.txt");
    std::fs::write(&file, "one").unwrap();
    open(cx, &wb, &file);
    cx.simulate_input("X");
    cx.simulate_keystrokes("ctrl-q");
    answer(cx, "Cancel");
    assert_eq!((windows(cx), text(cx, &wb)), (1, "Xone".to_string()));
    cx.simulate_keystrokes("ctrl-q");
    answer(cx, "Don't Save");
    wait_for(cx, "window closed", |cx| windows(cx) == 0);
    assert_eq!(read(&file), "one");
}

#[gpui::test]
fn a_window_without_changes_closes_at_once(cx: &mut TestAppContext) {
    let (_wb, cx, _) = setup(cx, "native-close-clean");
    assert!(cx.simulate_close());
    assert!(!cx.has_pending_prompt());
}

#[gpui::test]
fn save_all_stops_when_one_save_is_cancelled(cx: &mut TestAppContext) {
    let (wb, cx, dir) = setup(cx, "native-close-all");
    let file = dir.join("a.txt");
    std::fs::write(&file, "one").unwrap();
    open(cx, &wb, &file);
    cx.simulate_input("X");
    cx.simulate_keystrokes("ctrl-n");
    cx.simulate_input("draft");
    assert!(!cx.simulate_close());
    assert_eq!(answer(cx, "Save All"), "Do you want to save the changes to 2 files?");
    wait_for(cx, "path asked for the untitled file", |cx| cx.did_prompt_for_new_path());
    cx.simulate_new_path_selection(|_| None);
    cx.run_until_parked();
    assert_eq!(windows(cx), 1, "no path chosen, so the draft must not be lost");
    assert_eq!(read(&file), "Xone");
    assert_eq!(text(cx, &wb), "draft");

    assert!(!cx.simulate_close());
    answer(cx, "Save");
    wait_for(cx, "path asked again", |cx| cx.did_prompt_for_new_path());
    let target = dir.join("draft.txt");
    let chosen = target.clone();
    cx.simulate_new_path_selection(move |_| Some(chosen));
    wait_for(cx, "window closed", |cx| windows(cx) == 0);
    assert_eq!(read(&target), "draft");
}

#[gpui::test]
fn closing_a_tab_asks_and_saves(cx: &mut TestAppContext) {
    let (wb, cx, dir) = setup(cx, "native-close-tab");
    let file = dir.join("a.txt");
    std::fs::write(&file, "one").unwrap();
    open(cx, &wb, &file);
    cx.simulate_input("X");
    cx.simulate_keystrokes("ctrl-w");
    answer(cx, "Cancel");
    wb.read_with(cx, |w, _| assert_eq!(w.state.docs.len(), 1));
    cx.simulate_keystrokes("ctrl-w");
    answer(cx, "Save");
    wait_until(cx, &wb, "tab closed", |w| w.state.docs.is_empty());
    assert_eq!(read(&file), "Xone");
}

#[gpui::test]
fn a_file_that_did_not_decode_is_locked_until_the_user_decides(cx: &mut TestAppContext) {
    let (wb, cx, dir) = setup(cx, "native-lossy");
    let file = dir.join("a.txt");
    let bytes = b"\xef\xbb\xbfone \xff\xfe two".to_vec();
    std::fs::write(&file, &bytes).unwrap();
    let press = |cx: &mut VisualTestContext, button: usize| {
        let id = wb.read_with(cx, |w, _| {
            let n = &w.tools.notices.open;
            assert!(n.len() == 1 && n[0].text.contains("a.txt: this file did not decode cleanly") && n[0].buttons == ["Reopen with Encoding…", "Hex View", "Edit Anyway"]);
            n[0].id
        });
        wb.update(cx, |w, cx| w.answer_notice(id, Some(button), cx));
        cx.run_until_parked();
    };
    open(cx, &wb, &file);
    cx.run_until_parked();
    let before = text(cx, &wb);
    cx.simulate_input("X");
    assert_eq!(text(cx, &wb), before);
    press(cx, 2);
    cx.simulate_input("X");
    assert_eq!(text(cx, &wb), format!("X{before}"));
    // the bytes are still in danger, so the save asks as before
    cx.simulate_keystrokes("ctrl-s");
    assert_eq!(answer(cx, "Cancel"), "a.txt did not decode cleanly.");
    assert_eq!(std::fs::read(&file).unwrap(), bytes);
    cx.simulate_keystrokes("ctrl-z ctrl-w");
    wait_until(cx, &wb, "closed", |w| w.state.docs.is_empty());

    open(cx, &wb, &file);
    cx.run_until_parked();
    press(cx, 0);
    wb.read_with(cx, |w, _| assert!(w.state.prompt.is_some(), "the list of encodings"));
    cx.simulate_input("Windows 1252");
    cx.simulate_keystrokes("enter");
    wait_until(cx, &wb, "read again", |w| w.state.doc().is_some_and(|d| d.doc.encoding == "windows1252" && !d.doc.locked));
    cx.simulate_input("X");
    assert!(text(cx, &wb).starts_with('X'));
}

#[gpui::test]
fn read_only_files_offer_overwrite_or_save_as(cx: &mut TestAppContext) {
    let (wb, cx, dir) = setup(cx, "native-readonly");
    let file = dir.join("a.txt");
    std::fs::write(&file, "one").unwrap();
    set_readonly(&file, true);
    open(cx, &wb, &file);
    cx.simulate_input("X");
    assert_eq!(text(cx, &wb), "one", "locked until the user says otherwise");
    assert_eq!(status(cx, &wb), "a.txt is read-only");
    wb.update(cx, |w, cx| w.toggle_read_only(cx));
    cx.simulate_input("X");
    cx.simulate_keystrokes("ctrl-s");
    assert_eq!(answer(cx, "Cancel"), "a.txt is read-only.");
    assert_eq!(read(&file), "one");

    cx.simulate_keystrokes("ctrl-s");
    answer(cx, "Save As…");
    wait_for(cx, "path asked", |cx| cx.did_prompt_for_new_path());
    let copy = dir.join("copy.txt");
    let chosen = copy.clone();
    cx.simulate_new_path_selection(move |_| Some(chosen));
    wait_until(cx, &wb, "copy saved", |w| !w.state.doc().unwrap().doc.is_dirty());
    assert_eq!((read(&file), read(&copy)), ("one".to_string(), "Xone".to_string()));

    open(cx, &wb, &file);
    wb.update(cx, |w, cx| w.toggle_read_only(cx));
    cx.simulate_input("Y");
    cx.simulate_keystrokes("ctrl-s");
    answer(cx, "Overwrite");
    wait_until(cx, &wb, "overwritten", |w| !w.state.doc().unwrap().doc.is_dirty());
    assert_eq!(read(&file), "Yone");
}

#[gpui::test]
fn saving_over_a_change_by_another_program_asks(cx: &mut TestAppContext) {
    let (wb, cx, dir) = setup(cx, "native-conflict");
    let file = dir.join("a.txt");
    std::fs::write(&file, "one").unwrap();
    open(cx, &wb, &file);
    cx.simulate_input("X");
    std::fs::write(&file, "someone else's longer text").unwrap();
    cx.simulate_keystrokes("ctrl-s");
    assert_eq!(answer(cx, "Cancel"), "a.txt changed on disk.");
    assert_eq!(read(&file), "someone else's longer text");
    cx.simulate_keystrokes("ctrl-s");
    answer(cx, "Overwrite");
    wait_until(cx, &wb, "saved", |w| !w.state.doc().unwrap().doc.is_dirty());
    assert_eq!(read(&file), "Xone");
    cx.simulate_input("Z");
    cx.simulate_keystrokes("ctrl-s");
    wait_until(cx, &wb, "saved again without a question", |w| !w.state.doc().unwrap().doc.is_dirty());
}

#[gpui::test]
fn characters_the_encoding_cannot_store_are_asked_about(cx: &mut TestAppContext) {
    let (wb, cx, dir) = setup(cx, "native-encoding-ask");
    let file = dir.join("a.txt");
    std::fs::write(&file, [b'c', b'a', b'f', 0xe9]).unwrap();
    open(cx, &wb, &file);
    assert_eq!(text(cx, &wb), "café");
    cx.simulate_input("→");
    cx.simulate_keystrokes("ctrl-s");
    answer(cx, "Save as UTF-8");
    wait_until(cx, &wb, "saved", |w| !w.state.doc().unwrap().doc.is_dirty());
    assert!(read(&file).ends_with("→café"));
    wb.read_with(cx, |w, _| assert_eq!(w.state.doc().unwrap().doc.encoding, "utf8"));
}

#[gpui::test]
fn unsaved_text_survives_a_crash(cx: &mut TestAppContext) {
    let (wb, cx, dir) = setup(cx, "native-crash");
    let file = dir.join("a.txt");
    std::fs::write(&file, "one\r\n").unwrap();
    open(cx, &wb, &file);
    cx.simulate_input("X");
    cx.simulate_keystrokes("ctrl-n");
    cx.simulate_input("draft");
    wait_for(cx, "journals written", |_| journals(&dir).len() == 2);

    // the window vanishes without closing: its lock is released, its journals stay
    let svc = wb.read_with(cx, |w, _| w.services.clone());
    wb.update(cx, |w, cx| {
        w.lifecycle.hot_exit = HotExit::new(svc);
        w.lifecycle.journaled.clear();
        w.state.docs.clear();
        w.state.active = None;
        w.restore_unsaved(cx);
    });
    wait_until(cx, &wb, "text restored", |w| w.state.docs.len() == 2 && w.state.status.is_some());
    wb.read_with(cx, |w, _| {
        let mut docs: Vec<_> = w.state.docs.iter().map(|d| (d.doc.path.clone(), d.doc.model.text(), d.doc.eol, d.doc.is_dirty())).collect();
        docs.sort();
        let eol = if cfg!(windows) { "CRLF" } else { "LF" };
        assert_eq!(docs, vec![(None, "draft".to_string(), eol, true), (Some(file.clone()), "Xone\n".to_string(), "CRLF", true)]);
        assert_eq!(w.state.status.as_ref().unwrap().0, "Restored unsaved changes in 2 files from the last session");
    });
    // the text is journaled by its new window before the old journals go
    let session = wb.read_with(cx, |w, _| w.lifecycle.hot_exit.id_for(0));
    let prefix = session.trim_end_matches('0').to_string();
    wait_for(cx, "journals taken over", |_| journals(&dir).len() == 2 && journals(&dir).iter().all(|n| n.starts_with(&prefix)));

    let i = wb.read_with(cx, |w, _| w.state.find_open_path(&file).unwrap());
    wb.update(cx, |w, _| w.state.activate(i));
    cx.simulate_keystrokes("ctrl-s");
    wait_until(cx, &wb, "recovered text saved", |w| !w.state.doc().unwrap().doc.is_dirty());
    assert_eq!(read(&file), "Xone\r\n");
    wait_for(cx, "its journal is gone", |_| journals(&dir).len() == 1);
}

#[gpui::test]
fn a_file_on_a_server_is_never_written_to_a_local_path(cx: &mut TestAppContext) {
    let (wb, cx, _) = setup(cx, "native-close-remote");
    wb.update(cx, |w, cx| {
        w.state.add(Document::open("sftp://me@host/srv/a.txt".into(), "one", "utf8".into(), false, "LF"));
        w.features.remote.model.docs.insert(
            w.state.docs[0].id,
            crate::remote::RemoteDoc { conn: 1, path: "/srv/a.txt".into(), kind: "sftp".into(), host: "host".into(), port: 22, user: "me".into(), read_only: false, closed: true },
        );
        cx.notify();
    });
    cx.simulate_input("X");
    assert!(!cx.simulate_close());
    answer(cx, "Save");
    wait_until(cx, &wb, "problem reported", |w| w.state.status.as_ref().is_some_and(|s| s.0.contains("Not connected")));
    assert_eq!(windows(cx), 1, "nothing was saved, so the window stays");
    wb.read_with(cx, |w, _| assert!(w.state.docs[0].doc.is_dirty()));
    assert!(!Path::new("sftp:").exists());
}

#[test]
fn long_details_are_broken_into_lines() {
    assert_eq!(break_lines("a.txt\n\nYour changes will be lost if you don't save them.", 38), "a.txt\n\nYour changes will be lost if you\ndon't save them.");
}

#[gpui::test]
fn recovered_text_goes_into_a_clean_tab_of_its_file(cx: &mut TestAppContext) {
    let (wb, cx, dir) = setup(cx, "native-recover-tab");
    let file = dir.join("a.txt");
    std::fs::write(&file, "one").unwrap();
    open(cx, &wb, &file);
    let left = |text: &str| Recovered { id: "native-0-1".into(), path: Some(file.clone()), text: text.into(), encoding: "utf8".into(), bom: false, eol: "LF", disk: None, title: String::new() };
    wb.update(cx, |w, _| w.add_recovered(left("mine"), None));
    wb.read_with(cx, |w, _| assert_eq!((w.state.docs.len(), w.state.docs[0].doc.model.text(), w.state.docs[0].doc.is_dirty()), (1, "mine".to_string(), true)));
    wb.update(cx, |w, _| w.add_recovered(left("other"), None));
    wb.read_with(cx, |w, _| assert_eq!((w.state.docs.len(), w.state.docs[0].doc.model.text(), w.state.docs[1].doc.model.text()), (2, "mine".to_string(), "other".to_string())));
}

#[gpui::test]
fn saving_tidies_the_text_when_the_settings_say_so(cx: &mut TestAppContext) {
    let (wb, cx, dir) = setup_with(cx, "native-tidy", r#"{"lsp.enabled": false, "files.trimTrailingWhitespace": true, "files.insertFinalNewline": true, "editor.fontSize": 21}"#);
    let file = dir.join("a.txt");
    std::fs::write(&file, "one  \r\ntwo").unwrap();
    open(cx, &wb, &file);
    wb.read_with(cx, |w, _| assert_eq!(w.layout.as_ref().unwrap().line_height, gpui::px(30.), "rows follow the font size"));
    cx.simulate_input("X");
    cx.simulate_keystrokes("ctrl-s");
    wait_until(cx, &wb, "saved", |w| !w.state.doc().unwrap().doc.is_dirty());
    assert_eq!(read(&file), "Xone\r\ntwo\r\n");
    wb.update(cx, |w, cx| w.settings_changed(serde_json::json!({"editor.fontSize": 14}), cx));
    cx.run_until_parked();
    wb.read_with(cx, |w, _| assert_eq!(w.layout.as_ref().unwrap().line_height, gpui::px(20.)));
}
