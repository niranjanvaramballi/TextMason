//! Run and Debug end to end on GPUI's headless test platform: a launch.json configuration starts tm-dap's scripted
//! adapter (built as the `native-fake-dap` binary of this package), stops at a breakpoint set from the keyboard, shows
//! the paused line, variables (expanded lazily), watch values and console evaluation, steps, continues and exits.
#![cfg(feature = "test-support")]
use gpui::{Entity, Focusable, TestAppContext, VisualTestContext};
use serde_json::json;
use std::time::Duration;
use textmason_native::host::NativeHost;
use textmason_native::services::Services;
use textmason_native::ui::{actions, debug_view, workbench::Workbench};

const FAKE: &str = env!("CARGO_BIN_EXE_native-fake-dap");

fn wait_until(cx: &mut VisualTestContext, wb: &Entity<Workbench>, what: &str, f: impl Fn(&Workbench) -> bool) {
    for _ in 0..1500 {
        cx.run_until_parked();
        if wb.read_with(cx, |w, _| f(w)) {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let (status, console) = wb.read_with(cx, |w, _| (w.state.status.clone(), w.state.debug.console.lines.iter().map(|l| l.text.clone()).collect::<Vec<_>>()));
    panic!("{what}: not reached (status {status:?}, console {console:?})");
}

fn console(wb: &Entity<Workbench>, cx: &mut VisualTestContext) -> Vec<String> {
    wb.read_with(cx, |w, _| w.state.debug.console.lines.iter().map(|l| l.text.clone()).collect())
}

#[gpui::test]
fn launch_json_session_stops_at_a_breakpoint_shows_state_steps_and_exits(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let dir = tm_core::testing::temp_dir("native-debug-ui");
    let ws = dir.join("ws");
    std::fs::create_dir_all(ws.join(".textmason")).unwrap();
    let prog = ws.join("prog.txt");
    std::fs::write(&prog, "one\ntwo\nthree\nfour\nfive\n").unwrap();
    let launch = json!({"configurations": [{"name": "Fake", "type": "fake", "request": "launch", "program": "${workspaceFolder}/prog.txt", "adapter": {"command": FAKE, "args": []}}]});
    std::fs::write(ws.join(".textmason").join("launch.json"), format!("// written by the test\n{launch}\n")).unwrap();

    let (host, events) = NativeHost::with_user_data(dir.join("ud"));
    // the folder's launch.json names a program; trust it up front instead of answering the native dialog
    assert!(tm_trust::for_host(&host).request(&ws, "test", |_, _| true));
    let services = Services::new(host).unwrap();
    cx.update(|cx| {
        let keys = actions::key_bindings(false, cx);
        cx.bind_keys(keys);
    });
    let (wb, cx) = cx.add_window_view(|_, cx| Workbench::new(services.clone(), events, cx));
    cx.update(|window, cx| window.focus(&wb.focus_handle(cx), cx));

    let root = ws.clone();
    wb.update(cx, |w, cx| w.open_folder(root, cx));
    wait_until(cx, &wb, "folder", |w| w.state.explorer.root.is_some());
    let p = prog.clone();
    wb.update(cx, |w, cx| w.open_path(p, cx));
    wait_until(cx, &wb, "file open", |w| w.state.doc().is_some());
    cx.simulate_keystrokes("down down f9");
    let key = prog.to_string_lossy().into_owned();
    wb.read_with(cx, |w, _| assert_eq!(w.state.debug.breakpoints.of(&key)[0].line, 3));

    wb.update(cx, |w, cx| w.show_debug(cx));
    wait_until(cx, &wb, "configurations read", |w| w.state.debug.config_names() == ["Fake"]);
    cx.simulate_keystrokes("f5");
    wait_until(cx, &wb, "paused at the breakpoint", |w| w.state.debug.frame.as_ref().is_some_and(|f| f.line == 3));
    wb.read_with(cx, |w, _| {
        assert_eq!(debug_view::gutter_marks(&w.state, &w.state.doc().unwrap().doc, 0..5).paused, Some(2), "the paused line is marked in the editor");
        assert_eq!(w.state.debug.breakpoints.of(&key)[0].verified, Some(true));
        assert!(w.state.debug.console_open);
        assert_eq!(w.state.debug.last_config, "Fake");
        assert_eq!(w.state.debug.current_session().unwrap().frames[0].name, "main");
        let m = &w.state.doc().unwrap().doc.model;
        assert_eq!(m.line_col(m.primary().head).0, 2, "the editor shows the paused line");
    });
    wait_until(cx, &wb, "locals loaded", |w| w.state.debug.variable_rows().iter().map(|r| r.name.as_str()).collect::<Vec<_>>() == ["Locals", "x", "obj"]);

    // expanding a structured value asks the adapter for its children
    let obj = wb.read_with(cx, |w, _| w.state.debug.variable_rows()[2].key.clone());
    wb.update(cx, |w, cx| w.debug_toggle_variable(&obj, cx));
    wait_until(cx, &wb, "children loaded", |w| w.state.debug.variable_rows().iter().any(|r| r.name == "a" && r.depth == 2));

    // watch and console evaluation go through the keyboard fields
    wb.update(cx, |w, cx| {
        w.state.focus = textmason_native::state::Focus::Debug(textmason_native::debug::DebugField::Watch);
        cx.notify();
    });
    cx.simulate_input("x");
    cx.simulate_keystrokes("enter");
    wait_until(cx, &wb, "watch value", |w| w.state.debug.watch_results.get("x") == Some(&Ok("1".to_string())));
    wb.update(cx, |w, cx| {
        w.state.focus = textmason_native::state::Focus::Debug(textmason_native::debug::DebugField::Repl);
        cx.notify();
    });
    cx.simulate_input("boom");
    cx.simulate_keystrokes("enter");
    cx.simulate_input("1+1");
    cx.simulate_keystrokes("enter");
    wait_until(cx, &wb, "repl answers", |w| w.state.debug.console.lines.iter().any(|l| l.text == "<1+1@repl>"));
    assert!(console(&wb, cx).iter().any(|l| l == "NameError (evaluate)"), "{:?}", console(&wb, cx));
    cx.simulate_keystrokes("escape");

    // step over moves the paused line; the watch is evaluated again in the new frame
    cx.simulate_keystrokes("f10");
    wait_until(cx, &wb, "stepped", |w| w.state.debug.frame.as_ref().is_some_and(|f| f.line == 4) && w.state.debug.watch_results.get("x") == Some(&Ok("2".to_string())));
    wb.read_with(cx, |w, _| assert!(w.state.debug.variable_rows().iter().any(|r| r.name == "a"), "the expanded node stays open after a step"));

    // continue runs to the end: the session ends and the paused state is cleared
    cx.simulate_keystrokes("f5");
    wait_until(cx, &wb, "session ended", |w| !w.state.debug.is_running());
    wb.read_with(cx, |w, _| {
        assert!(w.state.debug.frame.is_none());
        assert_eq!(debug_view::gutter_marks(&w.state, &w.state.doc().unwrap().doc, 0..5).paused, None);
    });
    let lines = console(&wb, cx);
    for needle in ["Starting \"Fake\"…", "program finished", "Process exited with code 0.", "Session \"Fake\" ended."] {
        assert!(lines.iter().any(|l| l == needle), "{needle:?} in {lines:?}");
    }
    // the store is written in the background; wait for the last save to land before checking it
    let mut stored = json!(null);
    for _ in 0..500 {
        cx.run_until_parked();
        stored = services.call_blocking("store:get", vec![json!("debug")]).unwrap();
        if stored["watches"] == json!(["x"]) && stored["lastConfig"] == "Fake" {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!((stored["lastConfig"].as_str(), stored["watches"].clone()), (Some("Fake"), json!(["x"])));
    assert_eq!(stored["breakpoints"][&key][0]["line"], 3);
    assert_eq!(stored["exceptionFilters"], json!(["uncaught"]), "the adapter's default filters were applied and saved");

    // a configuration name that launch.json does not have is reported, nothing starts
    wb.update(cx, |w, cx| w.debug_start(Some("Nope".into()), cx));
    wait_until(cx, &wb, "missing configuration reported", |w| w.state.status.as_ref().is_some_and(|s| s.0.contains("no configuration called \"Nope\"")));
    assert!(!wb.read_with(cx, |w, _| w.state.debug.is_running()));

    // restart (this adapter has no restart request: the session is stopped and started again), then stop
    cx.simulate_keystrokes("f5");
    wait_until(cx, &wb, "paused again", |w| w.state.debug.frame.as_ref().is_some_and(|f| f.line == 3));
    let first = wb.read_with(cx, |w, _| w.state.debug.current.unwrap());
    wb.update(cx, |w, cx| {
        w.state.focus = textmason_native::state::Focus::Debug(textmason_native::debug::DebugField::FunctionBreakpoint);
        cx.notify();
    });
    cx.simulate_input("main");
    cx.simulate_keystrokes("enter escape");
    wb.read_with(cx, |w, _| assert_eq!(w.state.debug.function_wire(), json!([{"name": "main"}])));
    cx.simulate_keystrokes("ctrl-shift-f5");
    wait_until(cx, &wb, "restarted", |w| w.state.debug.current.is_some_and(|c| c != first) && w.state.debug.frame.as_ref().is_some_and(|f| f.line == 3));
    cx.simulate_keystrokes("shift-f5");
    wait_until(cx, &wb, "stopped", |w| !w.state.debug.is_running() && w.state.debug.frame.is_none());
}
