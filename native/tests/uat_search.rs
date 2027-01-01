//! Acceptance steps for searching, replacing and bookmarks, and for user tools and filters. The ids are those of
//! docs/native/UAT-MAP.md.
#![cfg(feature = "test-support")]
#[path = "support/uat.rs"]
mod uat;
use gpui::TestAppContext;
use serde_json::json;
use std::process::Command;
use textmason_native::ui::changes_pane::ChangesPane;
use uat::*;

/// UAT-J2
#[gpui::test]
fn uat_j2_matching_lines_are_bookmarked_and_deleted_and_the_encoding_stays(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-j2");
    let f = a.dir.join("j2.txt");
    write(&f, b"keep 1\r\ndrop \xe9\r\nkeep 2\r\ndrop \xe8\r\n");
    a.open_text(&f);
    a.keys("ctrl-k f");
    a.cx.simulate_input("drop");
    a.click("adv-mark");
    a.said("Bookmarked 2 line(s)");
    a.palette("Bookmarks: Delete Bookmarked Lines");
    a.save();
    assert_eq!(std::fs::read(&f).unwrap(), b"keep 1\r\nkeep 2\r\n");
}

/// UAT BUG-004
#[gpui::test]
fn uat_bug_004_replace_with_a_lookbehind(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-bug004");
    a.new_doc("price: 10, cost: 20");
    a.keys("ctrl-k f");
    a.cx.simulate_input(r"(?<=: )\d+");
    a.click("adv-regex");
    // the click leaves the keyboard where it was; Tab goes to the replacement
    a.keys("tab");
    a.cx.simulate_input("[$&]");
    a.click("adv-replace");
    assert_eq!(a.text(), "price: [10], cost: [20]");
}

/// UAT BUG-001
#[gpui::test]
fn uat_bug_001_an_invalid_pattern_in_find_in_files_is_reported(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-bug001");
    let fx = fixture(&a.dir);
    a.open_folder(&fx);
    a.keys("ctrl-shift-f");
    a.cx.simulate_input("(");
    a.click("search-regex");
    a.click("search-run");
    a.wait("error", |w, _| w.state.search.error.is_some() && w.state.search.running.is_none() && !w.state.search.pending);
    let error = a.read(|w, _| w.state.search.error.clone().unwrap());
    assert!(error.to_lowercase().contains("invalid regular expression"), "{error}");
}

/// UAT-N8, SMOKE FR-S03
#[gpui::test]
fn uat_a_result_of_find_in_files_opens_at_its_line(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-findfiles");
    let fx = fixture(&a.dir);
    a.open_folder(&fx);
    a.keys("ctrl-shift-f");
    a.cx.simulate_input("Util.log");
    a.keys("enter");
    a.wait("results", |w, _| w.state.search.summary.is_some() && w.state.search.running.is_none() && w.state.search.total == 1);
    a.click("search-row-1");
    a.until("file open", |a| a.title() == "OrderService.java");
    assert_eq!(a.caret().0, 13);

    // whole words in *.java
    a.keys("ctrl-shift-f");
    a.type_("OrderService");
    a.keys("tab tab");
    a.type_("*.java");
    a.click("search-case");
    a.click("search-word");
    a.click("search-run");
    a.wait("results", |w, _| w.state.search.running.is_none() && w.state.search.total >= 4);
    let files = a.read(|w, _| w.state.search.files.iter().map(|f| std::path::Path::new(&f.path).file_name().unwrap().to_string_lossy().into_owned()).collect::<Vec<_>>());
    assert!(files.iter().any(|f| f == "OrderController.java") && files.iter().any(|f| f == "OrderService.java"), "{files:?}");
}

/// FR-SRCH-019/020
#[gpui::test]
fn fr_srch_019_020_the_replace_preview_writes_nothing_and_hidden_files_can_be_left_out(cx: &mut TestAppContext) {
    let mut a = start_with(cx, "uat-preview-replace", json!({ "search.includeHidden": true }));
    let v2 = a.dir.join("v2");
    write(&v2.join("p1.txt"), "foo foo\n");
    write(&v2.join(".hidden.txt"), "foo\n");
    a.open_folder(&v2);
    a.keys("ctrl-k f");
    a.cx.simulate_input("foo");
    a.keys("tab");
    a.cx.simulate_input("bar");
    a.click("adv-folder");
    a.click("adv-preview");
    let p = a.pane::<ChangesPane>("preview");
    let labels = |a: &mut App, p: &gpui::Entity<ChangesPane>| p.read_with(a.cx, |p, _| p.entries.iter().map(|e| e.label.clone()).filter(|l| l != "Apply all of these changes").collect::<Vec<_>>());
    let all = labels(&mut a, &p);
    assert!(all.len() == 2 && all.iter().any(|l| l.contains(".hidden")), "{all:?}");
    assert_eq!((read(&v2.join("p1.txt")).as_str(), read(&v2.join(".hidden.txt")).as_str()), ("foo foo\n", "foo\n"));

    a.keys("ctrl-,");
    a.wait("settings", |w, _| w.features.settings.model.open && !w.features.settings.model.values.is_null());
    a.cx.simulate_input("includeHidden");
    a.click("set-search.includeHidden");
    a.wait("saved", |w, _| tm_files::settings(w.services.host())["search.includeHidden"] == false);
    a.keys("escape");
    a.close_all();
    a.click("adv-preview");
    let p = a.pane::<ChangesPane>("preview without hidden files");
    let all = labels(&mut a, &p);
    assert!(all.len() == 1 && all[0].contains("p1.txt"), "{all:?}");
}

/// UAT-J4, SMOKE FR-X03
#[gpui::test]
fn uat_j4_a_place_in_the_output_of_a_tool_is_a_link(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-j4");
    if !available("Node.js", Command::new("node").arg("--version").output().is_ok()) {
        return;
    }
    let f = fixture(&a.dir).join("tool.js");
    let tool = json!({ "id": "n", "name": "Run node", "command": "node \"$(FilePath)\"", "cwd": "$(FileDir)", "action": "output", "saveFirst": true });
    a.services.call_blocking("store:set", vec![json!("tools"), json!({ "tools": [tool] })]).unwrap();
    a.open_text(&f);
    a.keys("ctrl-1");
    a.wait("output", |w, _| w.tools.results.rows.iter().any(|r| r.target.is_some()));
    let row = a.read(|w, _| w.tools.results.rows.iter().position(|r| r.target.is_some()).unwrap());
    a.click(&format!("result-{row}"));
    a.until("at the place", |a| a.title() == "tool.js" && a.caret() == (2, 1));
}

/// UAT-T1, SMOKE FR-X02
#[gpui::test]
fn uat_a_filter_replaces_the_selection_with_the_output_of_a_command(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-filter");
    a.services.call_blocking("store:set", vec![json!("tools"), json!({ "tools": [{ "name": "sort", "command": "sort", "action": "filter" }] })]).unwrap();
    a.new_doc("c\na\nb");
    a.keys("ctrl-a ctrl-1");
    a.until("sorted", |a| a.text() == "a\nb\nc");
    a.new_doc("b\na\nc\n");
    a.keys("ctrl-a");
    a.palette("Tools: Run Selection Through Command (Text Filter)…");
    a.dialog("", &[("value", "sort")], true);
    a.until("sorted", |a| a.text().trim_end() == "a\nb\nc");
}
