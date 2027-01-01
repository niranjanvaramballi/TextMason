//! Acceptance steps with the real Python debug adapter (debugpy). Skipped with a message when it is not installed;
//! TEXTMASON_REQUIRE_TOOLS=1 makes that a failure. In a file of its own: the debug service belongs to the process, and
//! so to one window. The ids are those of docs/native/UAT-MAP.md.
#![cfg(feature = "test-support")]
#[path = "support/uat.rs"]
mod uat;
use gpui::{point, px, Modifiers, TestAppContext};
use std::process::Command;
use textmason_native::ui::debug_view::gutter_marks;
use textmason_native::ui::workbench::Workbench;
use uat::*;

/// The Python the app itself starts, unless `debug.pythonPath` names another.
const PYTHON: &str = if cfg!(windows) { "py" } else { "python3" };

fn debugpy() -> bool {
    available(&format!("debugpy ({PYTHON} -m pip install debugpy)"), Command::new(PYTHON).args(["-c", "import debugpy"]).output().is_ok_and(|o| o.status.success()))
}

fn console(w: &Workbench) -> String {
    w.state.debug.console.lines.iter().map(|l| l.text.clone() + "\n").collect()
}

/// FR-DBG-01 to FR-DBG-08
#[gpui::test]
fn fr_dbg_01_to_08_a_python_program_from_breakpoint_to_exit(cx: &mut TestAppContext) {
    if !debugpy() {
        return;
    }
    let mut a = start(cx, "uat-real-debugpy");
    let ws = a.dir.join("ws");
    let file = ws.join("dbg").join("demo.py");
    write(&file, "def add(a, b):\n    total = a + b\n    return total\n\nx = 10\ny = add(x, 5)\nprint(\"result\", y)\n");
    let key = file.to_string_lossy().into_owned();
    a.open_folder(&ws);
    a.open_text(&file);
    let lines = |a: &mut App| a.read(|w, _| w.state.debug.breakpoints.of(&key).iter().map(|b| b.line).collect::<Vec<_>>());

    // FR-DBG-01: a click beside line 6
    let gutter = a.read(|w, _| {
        let l = w.layout.as_ref().unwrap();
        point(l.bounds.left() + px(4.), l.bounds.top() + l.line_height * 5.5)
    });
    a.click_at(gutter, Modifiers::default());
    assert_eq!(lines(&mut a), [6]);
    let marks = |w: &Workbench| gutter_marks(&w.state, &w.state.doc().unwrap().doc, 0..10);
    assert_eq!(a.read(|w, _| marks(w).breakpoints.iter().map(|b| b.0).collect::<Vec<_>>()), [5]);
    a.until("stored", |a| a.store("debug")["breakpoints"].as_object().is_some_and(|f| f.values().any(|l| l[0]["line"] == 6)));

    // FR-DBG-02: F9
    a.click_word("total", 0);
    a.keys("f9");
    assert_eq!(lines(&mut a), [2, 6]);
    a.keys("f9");
    assert_eq!(lines(&mut a), [6]);

    // FR-DBG-03: a configuration for the open file, then F5
    a.palette("Debug: Create Launch Configuration…");
    a.choose("Python (debugpy)");
    let launch = ws.join(".textmason").join("launch.json");
    a.until("launch.json", |_| launch.is_file());
    a.wait("configuration shown", |w, _| w.state.debug.config_names().len() == 1 && w.state.doc().is_some_and(|d| d.doc.title() == "launch.json"));
    a.open_text(&file);
    a.keys("f5");
    a.wait("stopped in line 6", |w, _| w.state.debug.frame.as_ref().is_some_and(|f| f.line == 6));
    a.read(|w, _| {
        assert_eq!((w.state.doc().unwrap().doc.title().as_str(), marks(w).paused), ("demo.py", Some(5)));
        assert!(w.state.debug.is_running());
    });

    // FR-DBG-04: the variables, with the call stack
    a.palette("View: Run and Debug View");
    a.wait("x = 10", |w, _| w.state.debug.variable_rows().iter().any(|r| r.name == "x" && r.value == "10"));
    assert!(a.read(|w, _| !w.state.debug.current_session().unwrap().frames.is_empty()));

    // FR-DBG-05: the Debug Console
    a.click("debug-repl");
    a.cx.simulate_input("x * 3");
    a.keys("enter");
    a.wait("30", |w, _| console(w).lines().any(|l| l == "30"));

    // FR-DBG-06: the value under the pointer
    a.click_word("add(x", 0);
    let at = a.word("add(x", 0, 4);
    a.cx.simulate_mouse_move(at, None, Modifiers::default());
    a.wait("x = 10 under the pointer", |w, _| w.lsp.hover.as_ref().is_some_and(|h| h.text.contains("x = 10")));
    a.keys("escape");

    // FR-DBG-07: F10
    a.keys("f10");
    a.wait("line 7", |w, _| w.state.debug.frame.as_ref().is_some_and(|f| f.line == 7));

    // FR-DBG-08: to the end
    a.keys("f5");
    a.wait("ended", |w, _| !w.state.debug.is_running() && w.state.debug.frame.is_none() && console(w).contains("result 15"));
}
