//! Acceptance steps for editing text, macros and document rules. The ids are those of docs/native/UAT-MAP.md.
#![cfg(feature = "test-support")]
#[path = "support/uat.rs"]
mod uat;
use gpui::TestAppContext;
use serde_json::json;
use textmason_native::document::Severity;
use textmason_native::editor::{EditorModel, Motion};
use textmason_native::macros::Step;
use textmason_native::state::EditCmd;
use textmason_native::view::WrapMode;
use uat::*;

/// UAT-J3, UAT-61 (steps in the Macros & Tools view)
#[gpui::test]
fn uat_j3_a_macro_recorded_with_keys_plays_to_the_end_of_the_file(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-j3");
    a.new_doc("alpha\nbeta\ngamma\n");
    a.keys("ctrl-home ctrl-shift-r home");
    a.type_("// ");
    a.keys("down ctrl-shift-r");
    a.palette("Macro: Play Macro to End of File");
    let text = a.text();
    assert!(["// alpha\n// beta\n// gamma\n// ", "// alpha\n// beta\n// gamma\n"].contains(&text.as_str()), "{text:?}");
    a.palette("View: Macros & Tools");
    a.click("macro-play");
    a.read(|w, _| {
        assert_eq!(w.state.side_view, textmason_native::state::SideView::Macros);
        assert!(w.ed.macros.last.iter().any(|s| s.describe() == "Type \"// \""), "{:?}", w.ed.macros.last);
    });
}

/// UAT-ED1
#[gpui::test]
fn uat_block_select_mode_inserts_on_three_lines(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-block");
    a.new_doc("abc\ndef\nghi");
    a.keys("ctrl-home alt-shift-b shift-down shift-down");
    a.type_(">");
    a.keys("alt-shift-b");
    assert_eq!(a.text(), ">abc\n>def\n>ghi");
    assert!(!a.read(|w, _| w.state.look.block_select));
}

/// UAT-ED2
#[gpui::test]
fn uat_overtype_replaces_characters(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-overtype");
    a.new_doc("hello");
    a.keys("home insert");
    a.type_("J");
    a.keys("insert");
    assert_eq!(a.text(), "Jello");
}

/// UAT-ED3
#[gpui::test]
fn uat_multi_cursor_with_ctrl_d(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-multicursor");
    a.new_doc("cat dog cat cat");
    a.keys("home shift-right shift-right shift-right ctrl-d ctrl-d");
    a.type_("cow");
    assert_eq!(a.text(), "cow dog cow cow");
}

/// UAT-ED4
#[gpui::test]
fn uat_comment_toggle_in_javascript(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-comment");
    a.new_doc("let x = 1;");
    a.palette("Language: Change Language Mode…");
    a.choose("JavaScript");
    a.keys("ctrl-/");
    assert!(a.text().starts_with("// let x"), "{}", a.text());
}

/// UAT-ED5
#[gpui::test]
fn uat_duplicate_and_move_line(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-lines");
    a.new_doc("one\ntwo");
    a.keys("ctrl-shift-d alt-up");
    assert_eq!(a.text(), "one\ntwo\ntwo");
}

/// UAT-ED6, SMOKE FR-ED04
#[gpui::test]
fn uat_column_editor_fills_numbers_down_a_column(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-column");
    a.new_doc("a\nb\nc");
    a.keys("ctrl-home alt-c");
    a.dialog("Column Editor", &[("start", "7"), ("pad", "2")], true);
    assert_eq!(a.text(), "07a\n08b\n09c");
    a.keys("ctrl-z ctrl-home alt-c");
    a.dialog("Column Editor", &[("start", "9"), ("pad", "2")], true);
    assert_eq!(a.text(), "09a\n10b\n11c");
}

/// UAT-ED7
#[gpui::test]
fn uat_sort_numerically_by_the_second_field_descending(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-sort");
    a.new_doc("x,5\ny,30\nz,7");
    a.palette("Text: Sort Lines…");
    a.dialog("Sort Lines", &[("order", "desc"), ("k1", "field"), ("p1", "2"), ("numeric", "true")], true);
    assert_eq!(a.text(), "y,30\nz,7\nx,5");
}

/// UAT-ED8
#[gpui::test]
fn uat_upper_case_of_the_word_at_the_caret(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-case");
    a.new_doc("make loud");
    a.keys("end ctrl-shift-u");
    assert_eq!(a.text(), "make LOUD");
    a.keys("ctrl-z");
    assert_eq!(a.text(), "make loud");
}

/// UAT-ED9
#[gpui::test]
fn uat_a_clip_wraps_the_selection(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-clip");
    a.services.call_blocking("store:set", vec![json!("clips"), json!({ "groups": [{ "name": "HTML", "clips": [{ "name": "Strong", "text": "<b>$SEL$</b>" }] }] })]).unwrap();
    a.new_doc("word");
    a.keys("ctrl-a");
    a.palette("Clips: Insert Clip…");
    a.choose("Strong");
    assert_eq!(a.text(), "<b>word</b>");
}

/// UAT-ED10
#[gpui::test]
fn uat_an_older_copy_is_pasted_from_the_history(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-history");
    a.new_doc("first");
    a.keys("ctrl-a ctrl-c");
    a.type_("second");
    a.keys("ctrl-a ctrl-c end");
    a.type_(" ");
    a.keys("ctrl-shift-v");
    a.wait("history", |w, cx| w.tools.pick.read(cx).labels().len() >= 2);
    a.keys("down enter");
    assert_eq!(a.text(), "second first");
}

/// SMOKE FR-T02, FR-T01, FR-ED15, FR-ED03, FR-T08
#[gpui::test]
fn smoke_sorting_case_bookmarked_lines_and_hashes(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-smoke-text");
    a.new_doc("pear\napple\nfig");
    a.palette("Text: Sort Ascending");
    assert_eq!(a.text(), "apple\nfig\npear");
    a.keys("ctrl-a ctrl-shift-u");
    assert_eq!(a.text(), "APPLE\nFIG\nPEAR");
    a.keys("ctrl-z");
    assert_eq!(a.text(), "apple\nfig\npear", "one undo step");

    a.new_doc("ok 1\nERROR a\nok 2\nERROR b\nok 3");
    a.palette("Bookmarks: Bookmark Lines Matching…");
    a.dialog("", &[("value", "ERROR")], true);
    assert_eq!(a.read(|w, _| w.state.doc().unwrap().doc.bookmarks.clone()), [1, 3]);
    a.palette("Bookmarks: Delete Bookmarked Lines");
    assert_eq!(a.text(), "ok 1\nok 2\nok 3");

    a.palette("Edit: Block Select Mode");
    assert!(a.read(|w, _| w.state.look.block_select));
    a.palette("Edit: Block Select Mode");
    assert!(!a.read(|w, _| w.state.look.block_select));

    a.new_doc("abc");
    a.palette("Hash to Clipboard: MD5");
    assert_eq!(a.cx.read_from_clipboard().and_then(|c| c.text()).as_deref(), Some("900150983cd24fb0d6963f7d28e17f72"));
}

/// SMOKE FR-M01
#[gpui::test]
fn smoke_a_macro_of_commands_plays_to_the_end(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-smoke-macro");
    let steps = json!([{ "t": "cmd", "id": "cursorHome" }, { "t": "type", "text": "// " }, { "t": "cmd", "id": "cursorDown" }]);
    a.services.call_blocking("store:set", vec![json!("macros"), json!({ "macros": [{ "name": "Comment", "steps": steps }] })]).unwrap();
    a.new_doc("a\nb\nc\n");
    a.keys("ctrl-home");
    a.palette("View: Macros & Tools");
    a.right_click("saved-macro-0");
    a.choose("Play to End of File");
    let text = a.text();
    assert!(["// a\n// b\n// c\n", "// a\n// b\n// c\n// "].contains(&text.as_str()), "{text:?}");
}

/// FR-UTIL-004..007, FR-CODE-013
#[gpui::test]
fn fr_util_conversions_and_validation(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-convert");
    a.new_doc("");
    a.cx.write_to_clipboard(gpui::ClipboardItem::new_string(r#"{"r":{"@id":"7","i":[1,2]}}"#.into()));
    a.keys("ctrl-v");
    a.palette("Convert: JSON to XML");
    a.until("XML in a new document", |a| a.text().contains("<r id=\"7\">"));
    a.palette("Convert: XML to JSON");
    a.until("JSON in a new document", |a| a.text().contains("\"@id\""));
    let back: serde_json::Value = serde_json::from_str(&a.text()).unwrap();
    assert_eq!(back["r"]["@id"], "7");

    a.new_doc("0");
    a.keys("ctrl-a");
    a.palette("Convert: Unix Timestamp ↔ Date");
    assert_eq!(a.text(), "1970-01-01T00:00:00.000Z");

    a.new_doc("");
    a.palette("Convert: Insert UUID");
    let uuid = a.text();
    assert!(uuid.len() == 36 && uuid.chars().enumerate().all(|(i, c)| if [8, 13, 18, 23].contains(&i) { c == '-' } else { c.is_ascii_digit() || ('a'..='f').contains(&c) }), "{uuid}");

    a.new_doc("<a><b></a>");
    a.palette("Format: Validate XML");
    a.read(|w, _| {
        let d = &w.state.doc().unwrap().doc.diagnostics;
        assert_eq!((d.len(), d[0].severity), (1, Severity::Error));
    });

    a.new_doc("select a from t where b=1");
    a.palette("Format: Format SQL");
    assert_eq!(a.text(), "SELECT a\nFROM t\nWHERE b = 1");

    a.new_doc("");
    a.cx.write_to_clipboard(gpui::ClipboardItem::new_string(r#"{"a":1,}"#.into()));
    a.keys("ctrl-v");
    a.palette("Format: Validate JSON");
    assert_eq!(a.caret(), (1, 8));
}

/// FR-CODE-014
#[gpui::test]
fn fr_code_014_breadcrumbs_name_the_file_and_the_symbols_around_the_caret(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-crumbs");
    let root = uat::fixture(&a.dir.clone());
    a.open_folder(&root);
    a.open_text(&uat::at(&root, uat::SERVICE));
    a.click_word("Order o = new", 3);
    a.until("file, class and method", |a| a.read(|w, _| w.crumbs_text()).is_some_and(|t| t.ends_with("order›OrderService.java›OrderService›place")));
    a.click("crumb-OrderService.java");
    a.wait("the file in the explorer", |w, _| w.state.explorer.selected_row().is_some_and(|r| r.entry.name == "OrderService.java"));
}

/// FR-TP-002
#[gpui::test]
fn fr_tp_002_a_macro_plays_once_on_each_selected_line(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-tp002");
    // recorded in another document
    a.new_doc("x");
    a.keys("ctrl-shift-r end");
    a.type_(";");
    a.keys("ctrl-shift-r");
    assert_eq!(a.read(|w, _| w.ed.macros.last.len()), 2);
    a.new_doc("a\nb\nc\nd");
    a.keys("ctrl-home down shift-down shift-end");
    a.palette("Macro: Play Macro on Each Selected Line");
    assert_eq!(a.text(), "a\nb;\nc;\nd");
    a.keys("ctrl-z");
    assert_eq!(a.text(), "a\nb\nc\nd", "one undo step");
}

/// FR-TP-003
#[gpui::test]
fn fr_tp_003_a_saved_macro_is_renamed_and_moved_to_a_group(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-tp003");
    a.services.call_blocking("store:set", vec![json!("macros"), json!({ "macros": [{ "name": "m1", "steps": [Step::Type("x".into()).to_json()] }] })]).unwrap();
    a.palette("View: Macros & Tools");
    a.right_click("saved-macro-0");
    a.choose("Rename…");
    a.dialog("New name", &[("value", "renamed")], true);
    a.until("renamed", |a| a.store("macros")["macros"][0]["name"] == "renamed");
    a.right_click("saved-macro-0");
    a.choose("Move to Group…");
    a.dialog("Move to Group", &[("group", "Formatting")], true);
    a.until("moved", |a| a.store("macros")["macros"][0]["group"] == "Formatting");
}

/// FR-TP-015
#[gpui::test]
fn fr_tp_015_document_classes_set_tabs_and_word_wrap(cx: &mut TestAppContext) {
    // the user's classes stand beside the ones the app comes with
    let defaults = {
        let d = temp("uat-tp015-defaults");
        let (host, _events) = textmason_native::host::NativeHost::with_user_data(d);
        tm_files::settings(&host)["files.documentClasses"].clone()
    };
    let mut classes = defaults.as_array().unwrap().clone();
    classes.push(json!({ "name": "Notes", "patterns": ["*.notes"], "wordWrap": "on" }));
    let mut a = start_with(cx, "uat-tp015", json!({ "files.documentClasses": classes }));
    let dir = a.dir.clone();
    write(&dir.join("Makefile"), "all:\n\techo hi\n");
    write(&dir.join("c.yml"), "a: 1\n");
    write(&dir.join("a.notes"), "x");
    let rules = |a: &mut App| {
        a.read(|w, _| {
            let d = &w.state.doc().unwrap().doc;
            (d.model.tab_size, d.model.insert_spaces, d.wrap_setting)
        })
    };
    a.open_text(&dir.join("Makefile"));
    let r = rules(&mut a);
    assert_eq!((r.0, r.1), (8, false));
    a.open_text(&dir.join("c.yml"));
    let r = rules(&mut a);
    assert_eq!((r.0, r.1), (2, true));
    assert_eq!(r.2, WrapMode::Off);
    a.open_text(&dir.join("a.notes"));
    assert_ne!(rules(&mut a).2, WrapMode::Off);
}

/// FR-TP-017. The edits go to the document as its keys send them, without drawing 40,000 frames.
#[gpui::test]
fn fr_tp_017_undo_and_redo_through_20000_separate_edits(cx: &mut TestAppContext) {
    const N: usize = 20_000;
    let mut a = start(cx, "uat-tp017");
    a.new_doc("");
    let len = |m: &EditorModel| m.len_chars();
    a.wb.update(a.cx, |w, _| {
        for _ in 0..N {
            w.state.type_text("x");
            // a caret movement ends the undo step
            w.state.edit(EditCmd::Move(Motion::DocStart, false));
        }
    });
    a.keys("ctrl-end");
    assert_eq!(a.read(|w, _| len(&w.state.doc().unwrap().doc.model)), N);
    let steps = a.wb.update(a.cx, |w, _| {
        let mut n = 0;
        while len(&w.state.doc().unwrap().doc.model) > 0 && n < 2 * N {
            w.state.edit(EditCmd::Undo);
            n += 1;
        }
        n
    });
    assert_eq!((steps, a.text().as_str()), (N, ""), "every edit is one step, and all of them come back");
    a.wb.update(a.cx, |w, _| (0..N).for_each(|_| {
        w.state.edit(EditCmd::Redo);
    }));
    assert_eq!(a.read(|w, _| len(&w.state.doc().unwrap().doc.model)), N);
}

/// FR-TP-018
#[gpui::test]
fn fr_tp_018_a_paragraph_is_reflowed_and_joined(cx: &mut TestAppContext) {
    let mut a = start_with(cx, "uat-tp018", json!({ "editor.wordWrapColumn": 20 }));
    a.new_doc("# one two three four five six seven\n\nkeep");
    a.keys("ctrl-home right right ctrl-k ctrl-p");
    assert_eq!(a.text(), "# one two three four\n# five six seven\n\nkeep");
    a.palette("Paragraph: Join Lines of Each Paragraph");
    assert_eq!(a.text(), "# one two three four five six seven\n\nkeep");
}

/// FR-TP-019
#[gpui::test]
fn fr_tp_019_characters_words_and_lines_are_transposed(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-tp019");
    a.new_doc("teh cat\nalpha beta\nline1\nline2");
    a.keys("ctrl-home right right ctrl-t");
    a.keys("ctrl-home down right");
    a.palette("Transpose: Words");
    a.keys("ctrl-end home");
    a.palette("Transpose: Lines");
    assert_eq!(a.text(), "the cat\nbeta alpha\nline2\nline1");
}
