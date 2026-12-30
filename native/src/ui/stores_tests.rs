use super::super::testkit::{click, fill, open, pick, setup, status, text, typed, wait_for, wait_until};
use super::*;
use gpui::TestAppContext;

#[gpui::test]
fn shortcuts_of_the_users_own(cx: &mut TestAppContext) {
    let (wb, cx, _) = setup(cx, "native-shortcuts");
    typed(cx, &wb, "abc");
    // caught in the settings screen: the first Ctrl+S does not save anything
    cx.simulate_keystrokes("ctrl-k ctrl-s");
    cx.run_until_parked();
    cx.simulate_input("title case");
    click(cx, "shortcut-Case: Title Case");
    cx.simulate_keystrokes("ctrl-s enter");
    cx.run_until_parked();
    assert_eq!(status(cx, &wb), "Ctrl+S now runs Case: Title Case and no longer File: Save");
    wb.update(cx, |w, cx| w.close_settings(cx));
    cx.run_until_parked();
    cx.simulate_keystrokes("ctrl-s");
    assert_eq!(text(cx, &wb), "Abc");
    wb.update(cx, |w, cx| w.reset_shortcut("Case: Title Case", cx));
    wb.read_with(cx, |w, _| {
        assert_eq!(load_store(&w.services, "keybindings"), json!([]));
        assert!(w.shortcuts().iter().any(|(t, k)| *t == "File: Save" && k == "Ctrl+S"));
    });
}

#[gpui::test]
fn a_saved_store_file_is_used_at_once(cx: &mut TestAppContext) {
    let (wb, cx, dir) = setup(cx, "native-store-files");
    let file = dir.join("ud").join("User").join("keybindings.json");
    wb.update(cx, |w, cx| w.open_store_file("keybindings", cx));
    wait_until(cx, &wb, "opened", |w| w.state.doc().is_some_and(|d| d.doc.path.as_deref() == Some(file.as_path())));
    cx.run_until_parked();
    let replace = |cx: &mut gpui::VisualTestContext, t: &str| {
        cx.simulate_keystrokes("ctrl-a delete");
        wb.update(cx, |w, cx| w.insert_text(t, cx));
        cx.simulate_keystrokes("ctrl-s");
    };
    replace(cx, "{ // no list\n}");
    wait_until(cx, &wb, "refused", |w| w.state.status.as_ref().is_some_and(|s| s.1 && s.0.contains("must contain a JSON list")));
    replace(cx, "[ // mine\n { \"key\": \"Ctrl+Alt+U\", \"command\": \"text.upper\" }, ]");
    wait_until(cx, &wb, "in use", |w| w.shortcuts().iter().any(|(t, k)| *t == "Case: UPPERCASE" && k.starts_with("Ctrl+Alt+U")));
}

#[gpui::test]
fn languages_are_chosen_defined_and_reloaded(cx: &mut TestAppContext) {
    let (wb, cx, dir) = setup(cx, "native-languages");
    let file = dir.join("a.zzq");
    std::fs::write(&file, "begin # note\n x\nend\n").unwrap();
    open(cx, &wb, &file);
    let mode = |cx: &mut gpui::VisualTestContext| wb.read_with(cx, |w, _| w.state.doc().unwrap().doc.mode.id.to_string());
    assert_eq!(mode(cx), "plaintext");
    let def = |word: &str| json!({ "languages": [{ "id": "zzq", "name": "Zed Zed", "extensions": [".zzq"], "lineComment": "#", "keywords": { "keyword": ["begin", "end", word] }, "folding": [["begin", "end"]] }] });
    wb.update(cx, |w, cx| {
        w.services.call_blocking("store:set", vec![json!("languages"), def("x")]).unwrap();
        w.reload_languages(cx);
    });
    assert_eq!((mode(cx).as_str(), status(cx, &wb).as_str()), ("zzq", "Loaded 1 user language(s)"));
    cx.simulate_keystrokes("ctrl-/");
    assert!(text(cx, &wb).starts_with("# begin"));
    cx.simulate_keystrokes("ctrl-z");
    wb.update(cx, |w, cx| {
        assert!(w.state.doc().unwrap().doc.can_fold(0));
        w.fold(crate::view::FoldCmd::Fold, cx);
        assert_eq!(w.state.doc().unwrap().doc.view.folds().iter().map(|f| (f.start, f.end)).collect::<Vec<_>>(), [(0, 1)]);
        w.change_language(cx);
    });
    pick(cx, &wb, "Python");
    assert_eq!(mode(cx), "python");
    wb.update(cx, |w, cx| w.reload_languages(cx));
    assert_eq!(mode(cx), "python", "a language that was picked stays");
}

#[gpui::test]
fn back_up_and_restore(cx: &mut TestAppContext) {
    let (wb, cx, dir) = setup(cx, "native-backup");
    let to = dir.join("backup.json");
    wb.update(cx, |w, cx| w.back_up_settings(cx));
    cx.run_until_parked();
    let chosen = to.clone();
    cx.simulate_new_path_selection(move |_| Some(chosen));
    wait_for(cx, "written", |_| to.is_file());
    wb.update(cx, |w, _| w.save_settings(json!({ "editor.tabSize": 7 })));
    wait_until(cx, &wb, "changed", |w| w.ed.settings["editor.tabSize"] == 7);
    wb.update(cx, |w, cx| w.restore_settings(cx));
    cx.run_until_parked();
    cx.simulate_path_prompt_response(move |_| Some(vec![to]));
    fill(cx, &wb, &[]);
    wait_until(cx, &wb, "restored", |w| w.ed.settings["editor.tabSize"] == 4);
}
