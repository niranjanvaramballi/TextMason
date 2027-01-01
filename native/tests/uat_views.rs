//! Acceptance steps for navigation, editor groups, panels, settings and shortcuts. The ids are those of
//! docs/native/UAT-MAP.md.
#![cfg(feature = "test-support")]
#[path = "support/uat.rs"]
mod uat;
use gpui::TestAppContext;
use serde_json::json;
use textmason_native::ui::actions;
use uat::*;

/// UAT-N1
#[gpui::test]
fn uat_quick_open_finds_a_file_by_name(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-quickopen");
    let fx = fixture(&a.dir);
    a.open_folder(&fx);
    a.keys("ctrl-p");
    a.type_("Util.java");
    let util = at(&fx, UTIL);
    a.wait("file listed", |w, _| w.state.quick_open.chosen().is_some_and(|p| std::path::Path::new(&p) == util));
    a.keys("enter");
    a.wait("Util.java open", |w, _| w.state.doc().is_some_and(|d| d.doc.path.as_deref() == Some(util.as_path())));
}

/// UAT-N2, UAT-N4
#[gpui::test]
fn uat_go_to_line_and_ctrl_tab(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-goto");
    let fx = fixture(&a.dir);
    a.open_text(&at(&fx, UTIL));
    a.keys("ctrl-g");
    a.dialog("Go to line", &[("value", "3")], true);
    assert_eq!(a.caret(), (3, 1));

    a.open_text(&fx.join("README.md"));
    a.open_text(&fx.join("latin.txt"));
    a.keys("ctrl-tab");
    a.wait("documents listed", |w, cx| w.tools.pick.read(cx).labels().first() == Some(&"README.md"));
    a.keys("enter");
    assert_eq!(a.title(), "README.md");
}

/// UAT-N3, SMOKE commands registered, SMOKE FR-K02
#[gpui::test]
fn uat_the_command_palette_lists_commands_with_their_shortcuts(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-palette");
    let commands = actions::palette(false);
    assert!(commands.len() > 170, "{} commands", commands.len());
    a.keys("ctrl-shift-p");
    a.type_("save all");
    let shown = a.read(|w, _| w.state.palette.items.iter().map(|i| w.state.command_title(*i).to_string()).collect::<Vec<_>>());
    assert!(shown.iter().any(|t| t == "File: Save All"), "{shown:?}");
    a.keys("escape");
    assert!(!a.read(|w, _| w.state.palette.open));
    let key = |title: &str| commands.iter().find(|c| c.0 == title).unwrap().1.clone();
    assert_eq!((key("File: Save All").as_str(), key("File: Save").as_str(), key("View: Command Palette…").as_str()), ("Ctrl+K S", "Ctrl+S", "Ctrl+Shift+P"));
}

/// UAT-N5, SMOKE FR-V01/V02, SMOKE join groups, SMOKE FR-V03
#[gpui::test]
fn uat_split_shows_one_document_twice(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-split");
    let fx = fixture(&a.dir);
    a.open_text(&fx.join("README.md"));
    a.keys("ctrl-\\ ctrl-home");
    a.type_("X");
    a.read(|w, _| {
        assert_eq!(w.state.groups.list.len(), 2);
        let shown: Vec<_> = (0..2).map(|g| w.state.shown_in(g).unwrap().0).collect();
        assert_eq!(shown[0].id, shown[1].id, "both groups show the same document");
        assert!(shown[0].doc.model.text().starts_with('X'));
        // and both are on screen
        assert!(w.layout.is_some() && w.other_layout.is_some());
    });
    a.keys("ctrl-z");
    a.palette("View: Synchronized Scrolling");
    assert!(a.read(|w, _| w.state.groups.sync.is_some()));
    a.palette("View: Synchronized Scrolling");
    assert!(a.read(|w, _| w.state.groups.sync.is_none()));
    a.palette("View: Join Editor Groups");
    assert_eq!(a.read(|w, _| w.state.groups.list.len()), 1);
}

/// UAT-N6
#[gpui::test]
fn uat_side_bar_and_panel_are_toggled(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-panels");
    let now = |a: &mut App| a.read(|w, cx| (w.state.sidebar, w.terminal.read(cx).panel.visible));
    assert_eq!(now(&mut a), (true, false));
    a.keys("ctrl-b ctrl-j");
    assert_eq!(now(&mut a), (false, true));
    // now from the terminal, which has the keyboard
    a.keys("ctrl-j ctrl-b");
    assert_eq!(now(&mut a), (true, false));
}

/// UAT-N7
#[gpui::test]
fn uat_zoom_in_and_reset(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-zoom");
    a.new_doc("x");
    let height = |a: &mut App| a.read(|w, _| (w.state.look.zoom, w.layout.as_ref().unwrap().line_height));
    let before = height(&mut a);
    a.keys("ctrl-=");
    let bigger = height(&mut a);
    assert!(before.0 == 0 && bigger.0 == 1 && bigger.1 > before.1);
    a.keys("ctrl--");
    assert_eq!(height(&mut a), before);
    a.keys("ctrl-= ctrl-0");
    assert_eq!(height(&mut a), before);
}

/// UAT-S1
#[gpui::test]
fn uat_the_settings_change_the_theme(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-settings");
    a.new_doc("x");
    a.keys("ctrl-,");
    a.wait("settings", |w, _| w.features.settings.model.open && !w.features.settings.model.values.is_null());
    a.cx.simulate_input("theme");
    a.click("set-workbench.theme-textmason-light");
    a.wait("light theme", |w, _| !w.state.theme.dark);
    a.wait("saved", |w, _| tm_files::settings(w.services.host())["workbench.theme"] == "textmason-light");
    a.click("set-workbench.theme-textmason-dark");
    a.wait("dark theme", |w, _| w.state.theme.dark);
}

/// UAT-S2
#[gpui::test]
fn uat_a_command_gets_another_shortcut(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-shortcut");
    a.new_doc("make loud");
    a.keys("ctrl-k ctrl-s");
    a.cx.simulate_input("UPPERCASE");
    a.click("shortcut-Case: UPPERCASE");
    a.keys("ctrl-shift-alt-9 enter");
    a.said("Case: UPPERCASE");
    let stored = a.store("keybindings");
    assert!(stored.as_array().unwrap().iter().any(|k| k["command"] == "text.upper" && k["key"].as_str().is_some_and(|k| k.ends_with('9'))), "{stored}");
    a.keys("escape");
    a.wait("settings closed", |w, _| !w.features.settings.model.open);
    a.keys("end ctrl-shift-alt-9");
    assert_eq!(a.text(), "make LOUD");
}

/// UAT-V1
#[gpui::test]
fn uat_hex_view_and_back_to_text(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-hex");
    let fx = fixture(&a.dir);
    a.open_text(&fx.join("README.md"));
    a.keys("ctrl-k h");
    a.pane::<textmason_native::ui::hex_pane::HexPane>("hex view");
    a.click("hex-as-text");
    a.wait("text again", |w, _| w.pane_in_front().is_none() && w.state.doc().is_some_and(|d| d.doc.title() == "README.md"));
    assert!(a.read(|w, _| w.tools.panes.open.is_empty()));
}

/// UAT-V2
#[gpui::test]
fn uat_document_statistics_and_file_properties(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-stats");
    let f = a.dir.join("words.txt");
    write(&f, "one two\nthree\n");
    a.open_text(&f);
    a.palette("View: Document Statistics");
    let detail = |a: &mut App| a.read(|w, cx| w.features.dialog.read(cx).form().map(|f| f.detail.clone()).unwrap_or_default());
    assert!(detail(&mut a).iter().any(|d| d == "Words: 3"), "{:?}", detail(&mut a));
    a.keys("escape");
    a.palette("File: File Properties");
    a.until("properties", |a| detail(a).iter().any(|d| d.contains("words.txt")));
    a.keys("escape");
    assert!(a.read(|w, cx| !w.features.dialog.read(cx).is_open()));
}

/// UAT-V3. The native question can be answered here, so the whole flow is tested.
#[gpui::test]
fn uat_closing_a_changed_document_asks(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-dirty");
    a.new_doc("unsaved");
    assert!(a.read(|w, _| w.state.doc().unwrap().doc.is_dirty()));
    a.keys("ctrl-w");
    a.answer("Do you want to save the changes", "Cancel");
    assert_eq!(a.text(), "unsaved");
    a.keys("ctrl-w");
    a.answer("Do you want to save the changes", "Don't Save");
    a.wait("closed", |w, _| w.state.docs.is_empty());
}

/// SMOKE FR-X05
#[gpui::test]
fn smoke_the_markdown_preview_shows_bold_text(cx: &mut TestAppContext) {
    use textmason_native::markdown::Block;
    let mut a = start(cx, "uat-preview");
    let fx = fixture(&a.dir);
    a.open_text(&fx.join("README.md"));
    a.keys("ctrl-k p");
    a.wait("preview", |w, cx| {
        w.tools.preview.as_ref().is_some_and(|p| p.read(cx).blocks.iter().any(|b| matches!(b, Block::Para(runs) if runs.iter().any(|r| r.bold && r.text == "bold"))))
    });
}

/// SMOKE statusbar shows encoding + EOL: the labels its items are made of
#[gpui::test]
fn smoke_the_status_bar_names_encoding_and_line_ends(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-status");
    let fx = fixture(&a.dir);
    a.open_text(&fx.join("utf16.txt"));
    assert_eq!(a.read(|w, _| (w.state.doc().unwrap().doc.encoding_label(), w.state.doc().unwrap().doc.eol)), ("UTF-16 LE".to_string(), "CRLF"));
}

/// SMOKE FR-L03
#[gpui::test]
fn smoke_a_user_defined_language_is_recognised(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-udl");
    let fx = fixture(&a.dir);
    a.open_text(&fx.join("sample.kini"));
    assert_eq!(a.read(|w, _| w.state.doc().unwrap().doc.mode.id.to_string()), "textmasonini");
    a.keys("ctrl-/");
    assert!(a.text().starts_with(';'), "its comment sign is used: {}", a.text());
}

/// SMOKE FR-F05: the session file, and a second start that reads it
#[gpui::test]
fn smoke_the_session_is_saved_and_comes_back(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-session");
    let fx = fixture(&a.dir);
    a.open_folder(&fx);
    for f in ["README.md", "utf16.txt", "sample.kini", "tool.js"] {
        a.open_text(&fx.join(f));
    }
    let folder = json!(fx.to_string_lossy());
    a.until("session saved", |a| {
        let s = a.store("session");
        s["folder"] == folder && s["groups"][0]["tabs"].as_array().is_some_and(|t| t.len() == 4)
    });
    let dir = a.dir.clone();
    assert!(a.cx.simulate_close());
    let mut b = start_in(cx, dir);
    b.wait("tabs back", |w, _| w.state.docs.len() == 4 && w.state.explorer.root.is_some());
    assert_eq!(b.title(), "tool.js");
}

/// More tabs than fit: the one in front is always on screen, as in the current app
#[gpui::test]
fn the_tab_in_front_is_in_view(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-many-tabs");
    let in_view = |a: &mut App, tab: &str| {
        let width = a.cx.update(|window, _| window.viewport_size().width);
        let at = a.spot(tab);
        assert!(at.x > gpui::px(0.) && at.x < width, "{tab} is at {at:?} of {width:?}");
        a.click(tab);
    };
    for _ in 0..40 {
        a.keys("ctrl-n");
    }
    in_view(&mut a, "tab-0-Untitled-40");
    // Next Document goes round to the first
    a.keys("ctrl-pagedown");
    assert_eq!(a.title(), "Untitled-1");
    in_view(&mut a, "tab-0-Untitled-1");
    assert_eq!(a.title(), "Untitled-1");
}
