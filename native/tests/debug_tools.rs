//! Breakpoint details, values and launch configurations. In a file of its own: the debug service belongs to the process,
//! and so to one window.
#![cfg(feature = "test-support")]
use gpui::{Entity, Focusable, TestAppContext, VisualTestContext};
use serde_json::json;
use std::time::Duration;
use textmason_native::host::NativeHost;
use textmason_native::services::Services;
use textmason_native::ui::{actions, workbench::Workbench};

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

fn choose(cx: &mut VisualTestContext, wb: &Entity<Workbench>, label: &str) {
    let pick = wb.read_with(cx, |w, _| w.tools.pick.clone());
    for _ in 0..500 {
        cx.run_until_parked();
        if pick.read_with(cx, |p, _| p.labels().iter().any(|l| l.contains(label))) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    pick.update(cx, |p, cx| {
        p.set_text(label, cx);
        assert!(p.labels()[0].contains(label), "{:?}", p.labels());
        p.finish(true, cx);
    });
    cx.run_until_parked();
}

fn answer(cx: &mut VisualTestContext, wb: &Entity<Workbench>, title: &str, fields: &[(&str, &str)]) {
    let dialog = wb.read_with(cx, |w, _| w.features.dialog.clone());
    for _ in 0..500 {
        cx.run_until_parked();
        if dialog.read_with(cx, |d, _| d.form().is_some_and(|f| f.title.contains(title))) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    dialog.update(cx, |d, cx| {
        assert!(d.form().is_some_and(|f| f.title.contains(title)), "{title}");
        fields.iter().for_each(|(k, v)| d.set(k, v, cx));
        d.finish(true, cx);
    });
    cx.run_until_parked();
}

#[gpui::test]
fn breakpoint_details_values_and_launch_configurations(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let dir = tm_core::testing::temp_dir("native-debug-tools");
    let ws = dir.join("ws");
    std::fs::create_dir_all(ws.join(".textmason")).unwrap();
    let prog = ws.join("prog.txt");
    std::fs::write(&prog, "one\nx = obj.a\nthree\nfour\nfive\n").unwrap();
    let launch = ws.join(".textmason").join("launch.json");
    let fake = |name: &str| json!({"name": name, "type": "fake", "request": "launch", "program": "${workspaceFolder}/prog.txt", "adapter": {"command": FAKE, "args": []}});
    std::fs::write(&launch, format!("// kept\n{}\n", json!({"configurations": [fake("One"), fake("Two")]}))).unwrap();
    let (host, events) = NativeHost::with_user_data(dir.join("ud"));
    assert!(tm_trust::for_host(&host).request(&ws, "test", |_, _| true));
    let services = Services::new(host).unwrap();
    cx.update(|cx| {
        let keys = actions::key_bindings(false, cx);
        cx.bind_keys(keys);
    });
    let (wb, cx) = cx.add_window_view(|_, cx| Workbench::new(services.clone(), events, cx));
    cx.update(|window, cx| window.focus(&wb.focus_handle(cx), cx));
    let (root, file) = (ws.clone(), prog.clone());
    wb.update(cx, |w, cx| {
        w.open_folder(root, cx);
        w.open_path(file, cx);
    });
    wait_until(cx, &wb, "open", |w| w.state.explorer.root.is_some() && w.state.doc().is_some());

    // a condition from the command, a logpoint from the menu beside the text
    cx.simulate_keystrokes("down");
    wb.update(cx, |w, cx| w.debug_edit_breakpoint(None, cx));
    answer(cx, &wb, "Breakpoint — prog.txt:2", &[("condition", " x > 0 ")]);
    let key = prog.to_string_lossy().into_owned();
    wb.read_with(cx, |w, _| assert_eq!(w.state.debug.breakpoints.of(&key)[0].condition.as_deref(), Some("x > 0")));
    let beside = wb.read_with(cx, |w, _| {
        let l = w.layout.as_ref().unwrap();
        gpui::point(l.bounds.left() + gpui::px(4.), l.bounds.top() + l.line_height * 3.5)
    });
    cx.simulate_mouse_down(beside, gpui::MouseButton::Right, gpui::Modifiers::default());
    choose(cx, &wb, "Add Logpoint…");
    answer(cx, &wb, "Log message", &[("value", "x is {x}")]);
    wb.read_with(cx, |w, _| assert_eq!(w.state.debug.breakpoints.wire(&key)[1], json!({"line": 4, "logMessage": "x is {x}"})));
    wb.update(cx, |w, cx| w.debug_ask_function_breakpoint(cx));
    answer(cx, &wb, "Function name", &[("value", "main")]);
    wb.read_with(cx, |w, _| assert_eq!(w.state.debug.function_wire(), json!([{"name": "main"}])));
    wb.update(cx, |w, cx| w.debug_remove_all_breakpoints(cx));
    wb.read_with(cx, |w, _| assert_eq!(w.state.debug.breakpoints.count(), 0));

    // several configurations: the user chooses; then a value is changed and hovered
    cx.simulate_keystrokes("f9 f5");
    choose(cx, &wb, "Two");
    wait_until(cx, &wb, "paused", |w| w.state.debug.frame.is_some() && w.state.debug.last_config == "Two" && w.state.debug.variable_rows().len() == 3);
    let row = wb.read_with(cx, |w, _| w.state.debug.variable_rows()[1].clone());
    assert_eq!((row.name.as_str(), row.value.as_str()), ("x", "1"));
    wb.update(cx, |w, cx| w.debug_value_menu(row, cx));
    choose(cx, &wb, "Set Value…");
    answer(cx, &wb, "New value for x", &[("value", "42")]);
    wait_until(cx, &wb, "new value", |w| w.state.debug.variable_rows().get(1).is_some_and(|r| r.value == "42"));
    wb.update(cx, |w, cx| {
        let m = &mut w.state.doc_mut().unwrap().doc.model;
        let at = m.pos(1, 8);
        m.set_caret(at);
        w.show_hover(cx);
    });
    wait_until(cx, &wb, "value in the hover box", |w| w.lsp.hover.as_ref().is_some_and(|h| h.text == "obj.a = <obj.a@hover>"));
    cx.simulate_keystrokes("shift-f5");
    wait_until(cx, &wb, "stopped", |w| !w.state.debug.is_running());

    // a template is added to the file that is there
    wb.update(cx, |w, cx| w.debug_add_configuration(cx));
    choose(cx, &wb, "Go (Delve)");
    wait_until(cx, &wb, "added", |w| w.state.debug.config_names() == ["One", "Two", "Go: package"] && w.state.debug.last_config == "Go: package");
    assert!(std::fs::read_to_string(&launch).unwrap().starts_with("// kept\n"));
    wait_until(cx, &wb, "shown", |w| w.state.doc().is_some_and(|d| d.doc.title() == "launch.json"));
}
