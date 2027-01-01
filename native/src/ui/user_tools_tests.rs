use super::super::testkit::{fill, open, setup, status, text, typed, wait_until};
use super::*;
use crate::editor::Selection;
use gpui::{Entity, TestAppContext, VisualTestContext};

/// User tools run in the system's shell: a command line for sh, or the one for cmd.exe.
fn either(sh: &'static str, cmd: &'static str) -> &'static str {
    if cfg!(windows) { cmd } else { sh }
}

fn tools(cx: &mut VisualTestContext, wb: &Entity<Workbench>, list: Value) {
    wb.read_with(cx, |w, _| w.services.call_blocking("store:set", vec![json!("tools"), json!({ "tools": list })]).unwrap());
}

#[gpui::test]
fn output_new_document_and_filter(cx: &mut TestAppContext) {
    let (wb, cx, dir) = setup(cx, "native-tools");
    let file = dir.join("a.txt");
    std::fs::write(&file, "b\na\n").unwrap();
    open(cx, &wb, &file);
    tools(cx, &wb, json!([
        { "name": "Show", "command": either("echo \"$(FileName):2:1: error here\"; echo end; exit 3", "echo $(FileName):2:1: error here& echo end& exit 3"), "action": "output", "cwd": "$(FileDir)" },
        { "name": "New", "command": either("cat \"$(FilePath)\"", "type \"$(FilePath)\""), "action": "newdoc", "saveFirst": true },
        { "name": "Sort", "command": "sort", "action": "filter" }
    ]));
    cx.simulate_keystrokes("ctrl-1");
    wait_until(cx, &wb, "tool finished", |w| w.tools.results.text().contains("[Show finished with exit code 3"));
    let target = wb.read_with(cx, |w, _| w.tools.results.rows.iter().find_map(|r| r.target.clone()).expect("the place can be clicked"));
    assert_eq!((target.path.as_path(), target.line, target.col16), (file.as_path(), 1, 0));

    // saved first, so the program sees what was typed
    cx.simulate_input("c");
    cx.simulate_keystrokes("ctrl-2");
    wait_until(cx, &wb, "new document", |w| w.state.docs.len() == 2 && w.state.doc().unwrap().doc.model.text().starts_with("cb"));
    wb.read_with(cx, |w, _| assert_eq!(w.state.doc().unwrap().doc.title(), "New output"));

    cx.simulate_keystrokes("ctrl-3");
    wait_until(cx, &wb, "filtered", |w| w.state.doc().unwrap().doc.model.text() == "a\ncb\n");
    cx.simulate_keystrokes("ctrl-4");
    assert!(status(cx, &wb).starts_with("No user tool #4"));
}

#[gpui::test]
fn a_filter_replaces_only_the_selection_and_only_when_it_works(cx: &mut TestAppContext) {
    let (wb, cx, _) = setup(cx, "native-filter");
    typed(cx, &wb, "one two three");
    wb.update(cx, |w, _| w.state.doc_mut().unwrap().doc.model.set_selections(vec![Selection::new(4, 7)], 0));
    wb.update(cx, |w, cx| w.filter_through_command(cx));
    fill(cx, &wb, &[("value", either("tr a-z A-Z", "powershell -NoProfile -Command \"[Console]::Write([Console]::In.ReadToEnd().ToUpper())\""))]);
    wait_until(cx, &wb, "filtered", |w| w.state.doc().unwrap().doc.model.text() == "one TWO three");
    wb.update(cx, |w, cx| w.filter_through_command(cx));
    fill(cx, &wb, &[("value", either("echo no >&2; exit 2", "echo no>&2& exit 2"))]);
    wait_until(cx, &wb, "failure told", |w| w.state.status.as_ref().is_some_and(|s| s.0 == "Filter failed (exit 2): no" || s.0.starts_with("Filter failed (exit 2): no")));
    assert_eq!(text(cx, &wb), "one TWO three");
}

#[gpui::test]
fn a_tool_that_needs_a_file_says_so(cx: &mut TestAppContext) {
    let (wb, cx, _) = setup(cx, "native-tools-unsaved");
    typed(cx, &wb, "x");
    tools(cx, &wb, json!([{ "name": "T", "command": "cat $(FilePath)", "action": "output" }]));
    cx.simulate_keystrokes("ctrl-1");
    cx.run_until_parked();
    assert_eq!(status(cx, &wb), "This tool needs a saved file.");
}
