//! The settings screen and the shared dialog, driven headlessly against the real settings store.
use super::super::feature_kit::{rig, Mocks};
use crate::form::Form;
use crate::settings::Page;
use gpui::{Focusable, TestAppContext};
use serde_json::json;

#[gpui::test]
fn settings_are_changed_live_and_saved(cx: &mut TestAppContext) {
    let (r, cx) = rig(cx, "native-settings", json!({ "editor.tabSize": 8, "x.custom": "kept" }), Mocks::new());
    cx.simulate_keystrokes("ctrl-n ctrl-,");
    r.wait(cx, "settings loaded", |w, _| w.features.settings.model.open && !w.features.settings.model.values.is_null());
    r.read(cx, |w, _| {
        assert_eq!(w.state.doc().unwrap().doc.model.tab_size, 8);
        assert!(w.features.settings.model.is_modified("editor.tabSize"));
        assert!(w.state.theme.dark);
    });

    // the search box has the keyboard, not the document behind the screen
    cx.simulate_input("theme");
    assert_eq!(r.read(cx, |w, app| (w.features.settings.search.read(app).text(), w.state.doc().unwrap().doc.model.text())), ("theme".into(), String::new()));
    r.click(cx, "set-workbench.theme-textmason-light");
    r.wait(cx, "light theme", |w, _| !w.state.theme.dark);

    // a typed number is checked, then applied to the open document
    let (search, field) = r.read(cx, |w, _| (w.features.settings.search.clone(), w.features.settings.inputs["editor.tabSize"].clone()));
    search.update(cx, |f, cx| f.set_text("tab size", cx));
    cx.update(|window, cx| window.focus(&field.focus_handle(cx), cx));
    cx.run_until_parked();
    // Home/End rather than Ctrl+A: text boxes follow the host system's own shortcuts, and these are the same everywhere
    cx.simulate_keystrokes("end shift-home");
    cx.simulate_input("99");
    cx.simulate_keystrokes("enter");
    r.read(cx, |w, _| assert_eq!(w.features.settings.model.errors["editor.tabSize"], json!("Enter a number from 1 to 16")));
    cx.simulate_keystrokes("end shift-home");
    cx.simulate_input("2");
    cx.simulate_keystrokes("enter");
    r.wait(cx, "tab size applied", |w, _| w.state.doc().unwrap().doc.model.tab_size == 2 && w.features.settings.model.errors.is_empty());
    let saved = tm_files::settings(r.services.host());
    assert_eq!((&saved["editor.tabSize"], &saved["workbench.theme"], &saved["x.custom"]), (&json!(2), &json!("textmason-light"), &json!("kept")));

    // back to the default
    r.click(cx, "reset-editor.tabSize");
    r.wait(cx, "default tab size", |w, _| w.state.doc().unwrap().doc.model.tab_size == 4);
    assert_eq!(field.read_with(cx, |f, _| f.text()), "4");

    // the theme command is remembered too
    r.wb.update_in(cx, |w, window, cx| w.toggle_theme(window, cx));
    r.wait(cx, "theme saved", |w, _| w.state.theme.dark && tm_files::settings(w.services.host())["workbench.theme"] == "textmason-dark");
}

#[gpui::test]
fn shortcuts_page_and_leaving_the_screen(cx: &mut TestAppContext) {
    let (r, cx) = rig(cx, "native-settings-keys", json!({}), Mocks::new());
    cx.simulate_keystrokes("ctrl-k ctrl-s");
    r.wait(cx, "shortcuts", |w, _| w.features.settings.model.open && w.features.settings.model.page == Page::Shortcuts);
    let all = || crate::ui::actions::palette(false).into_iter().map(|(t, k, _)| (t, k)).collect::<Vec<_>>();
    assert_eq!(super::shortcut_rows(all(), "command palette"), [("View: Command Palette…", "Ctrl+Shift+P".to_string())]);
    assert!(super::shortcut_rows(all(), "").len() > 40);
    // a workbench shortcut still works from the search box, and Escape closes the screen
    cx.simulate_keystrokes("ctrl-shift-p");
    r.read(cx, |w, _| assert!(w.state.palette.open));
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    r.read(cx, |w, _| assert!(!w.features.settings.model.open));
    cx.simulate_keystrokes("ctrl-, ctrl-n");
    cx.run_until_parked();
    r.read(cx, |w, _| assert!(!w.features.settings.model.open, "a new tab replaces the screen"));
    cx.simulate_input("typed");
    r.read(cx, |w, _| assert_eq!(w.state.doc().unwrap().doc.model.text(), "typed"));
}

#[gpui::test]
fn an_edited_settings_file_applies_when_saved(cx: &mut TestAppContext) {
    let (r, cx) = rig(cx, "native-settings-json", json!({}), Mocks::new());
    std::fs::remove_file(r.dir.join("ud").join("User").join("settings.json")).unwrap();
    r.wb.update(cx, |w, cx| w.open_settings_file(cx));
    r.wait(cx, "settings.json open", |w, _| w.state.doc().is_some_and(|d| d.doc.title() == "settings.json"));
    cx.run_until_parked();
    let replace = |cx: &mut gpui::VisualTestContext, text: &str| {
        cx.simulate_keystrokes("ctrl-a");
        r.wb.update(cx, |w, cx| {
            w.state.paste(text);
            cx.notify();
        });
        cx.simulate_keystrokes("ctrl-s");
    };
    replace(cx, "{ // mine\n \"workbench.theme\": \"textmason-light\", }");
    r.wait(cx, "theme from the file", |w, _| !w.state.theme.dark);
    r.wait(cx, "file shown as stored", |w, _| w.state.doc().unwrap().doc.model.text().contains("editor.tabSize"));
    replace(cx, "{ broken");
    r.wait(cx, "error shown", |w, _| w.state.status.as_ref().is_some_and(|s| s.1 && s.0.contains("not valid JSON")));
    r.read(cx, |w, _| assert!(!w.state.theme.dark));
}

#[gpui::test]
fn the_dialog_is_modal_and_hides_secrets(cx: &mut TestAppContext) {
    let (r, cx) = rig(cx, "native-dialog", json!({}), Mocks::new());
    cx.simulate_keystrokes("ctrl-n");
    let form = Form::new("Sign in", "OK").text("user", "User", "me").secret("pw", "Password").check("keep", "Keep", false).choice("kind", "Kind", "a", vec![("a".into(), "A".into()), ("b".into(), "B".into())]);
    let mut first = r.wb.update(cx, |w, cx| w.ask(form, cx));
    let mut second = r.wb.update(cx, |w, cx| w.ask(Form::new("Next", "OK"), cx));
    cx.run_until_parked();
    cx.simulate_input("!");
    cx.simulate_keystrokes("tab");
    cx.simulate_input("s3cret");
    // neither copying nor a workbench shortcut gets the secret out or leaves the dialog
    cx.simulate_keystrokes("shift-home ctrl-c ctrl-x cmd-c cmd-x ctrl-shift-p");
    assert_eq!(cx.read_from_clipboard().and_then(|c| c.text()), None);
    r.read(cx, |w, _| assert!(!w.state.palette.open));
    cx.simulate_keystrokes("tab space tab down enter");
    cx.run_until_parked();
    let a = first.try_recv().unwrap().unwrap().expect("accepted");
    assert_eq!((a.text("user"), a.text("pw"), a.checked("keep"), a.text("kind")), ("me!", "s3cret", true, "b"));
    r.read(cx, |w, app| assert_eq!(w.features.dialog.read(app).form().unwrap().title, "Next"));
    cx.simulate_input("lost");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(second.try_recv().unwrap().unwrap().is_none());
    cx.simulate_input("back");
    r.read(cx, |w, _| assert_eq!(w.state.doc().unwrap().doc.model.text(), "back"));
}
