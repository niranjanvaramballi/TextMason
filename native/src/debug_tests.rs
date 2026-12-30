use super::*;

fn session(id: u64, state: &str) -> Value {
    json!({"session": id, "kind": "session", "info": {"id": id, "name": "Fake", "state": state, "parent": null, "capabilities": {}}})
}

fn event(id: u64, name: &str, body: Value) -> Value {
    json!({"session": id, "kind": "event", "event": name, "body": body})
}

#[test]
fn breakpoints_toggle_enable_remove_and_go_on_the_wire() {
    let mut b = Breakpoints::default();
    assert_eq!(b.toggle("/p/a.py", 9), "/p/a.py");
    b.toggle("/p/a.py", 3);
    assert_eq!(b.of("/p/a.py").iter().map(|x| x.line).collect::<Vec<_>>(), [3, 9]);
    b.set_enabled("/p/a.py", 9, false);
    b.set_enabled("/p/none.py", 1, false);
    assert_eq!(b.wire("/p/a.py"), json!([{"line": 3}]));
    b.toggle("/p/b.py", 1);
    assert_eq!(b.enabled_map(), json!({"/p/a.py": [{"line": 3}], "/p/b.py": [{"line": 1}]}));
    assert_eq!(b.count(), 3);
    b.toggle("/p/b.py", 1);
    assert!(b.of("/p/b.py").is_empty() && !b.by_file.contains_key("/p/b.py"), "an empty file list is dropped");
    b.apply_verified("/p/a.py", &json!([{"verified": true}]));
    assert_eq!((b.of("/p/a.py")[0].verified, b.of("/p/a.py")[1].verified), (Some(true), None), "results map to the enabled breakpoints in order");
    b.apply_verified("/p/missing.py", &json!([]));
    b.remove("/p/a.py", 3);
    b.remove("/p/a.py", 9);
    b.remove("/p/x.py", 1);
    assert!(b.by_file.is_empty());
    b.toggle("/p/c.py", 2);
    assert_eq!(b.clear(), vec!["/p/c.py".to_string()]);
}

#[test]
fn windows_paths_match_case_insensitively() {
    assert!(same_path("C:\\P\\a.py", "c:/p/A.py", true));
    assert!(!same_path("/p/A.py", "/p/a.py", false));
    let mut b = Breakpoints { windows: true, ..Default::default() };
    b.toggle("C:\\p\\a.py", 4);
    assert_eq!(b.toggle("c:\\P\\A.py", 5), "C:\\p\\a.py");
    assert_eq!(b.of("C:/p/a.py").len(), 2);
}

#[test]
fn the_store_round_trips_in_the_web_ui_shape() {
    let mut d = DebugState::default();
    let stored = json!({
        "breakpoints": {"/a.py": [{"line": 4, "enabled": false, "condition": "x > 1"}, {"line": 2}, {"line": 2}, {"line": 0}], "/empty.py": [], "/bad.py": 3},
        "functionBreakpoints": [{"name": "main", "condition": "n"}, {"name": ""}, {"enabled": true}],
        "exceptionFilters": ["uncaught"],
        "watches": ["x", "", 3],
        "lastConfig": "Run"
    });
    d.load_store(&stored);
    assert_eq!(d.breakpoints.of("/a.py").iter().map(|b| (b.line, b.enabled)).collect::<Vec<_>>(), [(2, true), (4, false)]);
    assert_eq!(d.breakpoints.by_file.len(), 1);
    assert_eq!(d.function_bps, vec![FunctionBreakpoint { name: "main".into(), enabled: true, condition: Some("n".into()) }]);
    assert_eq!((d.exception_filters.clone(), d.watches.clone(), d.last_config.as_str()), (Some(vec!["uncaught".to_string()]), vec!["x".to_string()], "Run"));
    let out = d.to_store();
    assert_eq!(out["breakpoints"]["/a.py"], json!([{"line": 2, "enabled": true}, {"line": 4, "enabled": false, "condition": "x > 1"}]));
    let mut again = DebugState::default();
    again.load_store(&out);
    assert_eq!(again.to_store(), out);
    assert_eq!(d.function_wire(), json!([{"name": "main", "condition": "n"}]));
    d.add_function_breakpoint("plain");
    assert_eq!(d.function_wire()[1], json!({"name": "plain"}));
    assert!(!d.add_function_breakpoint(" plain ") && !d.add_function_breakpoint(""));
    let mut empty = DebugState::default();
    empty.load_store(&Value::Null);
    assert_eq!((empty.exception_filters, empty.breakpoints.count()), (None, 0));
}

#[test]
fn launch_configurations_and_start_arguments() {
    let mut d = DebugState::default();
    d.set_launch_json(Some("// c\n{\"configurations\": [{\"name\": \"A\", \"type\": \"python\", \"request\": \"launch\"},]}"));
    assert_eq!((d.config_names(), d.default_config()), (vec!["A".to_string()], Some("A".to_string())));
    d.set_launch_json(Some(r#"{"configurations": [{"name": "A", "type": "x", "request": "launch"}, {"name": "B", "type": "x", "request": "attach"}]}"#));
    assert_eq!(d.default_config(), None, "two configurations and none used before: the user picks");
    d.last_config = "B".into();
    assert_eq!(d.default_config().as_deref(), Some("B"));
    d.set_launch_json(Some("{}"));
    assert!(d.config_error.as_deref().is_some_and(|e| e.contains("configurations")));
    d.set_launch_json(None);
    assert_eq!((d.configs.len(), d.config_error.clone()), (0, None));
    d.breakpoints.toggle("/w/a.py", 3);
    let a = d.start_args(&Target::Config("A".into()), "/w", "/w/a.py");
    assert_eq!(a, json!({"name": "A", "folder": "/w", "file": "/w/a.py", "breakpoints": {"/w/a.py": [{"line": 3}]}, "functionBreakpoints": [], "exceptionFilters": []}));
    assert_eq!(d.start_args(&Target::Preset("Python (debugpy)".into()), "", "")["preset"], "Python (debugpy)");
    assert_eq!(preset_for("Rust"), "C/C++/Rust (lldb-dap)");
    assert_eq!(preset_for("TypeScript"), "Node.js (js-debug)");
    assert_eq!(preset_for("Java"), "Java (jdtls + java-debug)");
    assert_eq!(preset_for("Plain Text"), "Python (debugpy)");
    let all = templates("Rust", false);
    assert!(all[0].0.contains("lldb") && all.len() > templates("Rust", true).len(), "the language's own comes first; presets leave out custom adapters");
    let parse = |t: &str| tm_dap::config::parse_launch_json(t).unwrap().iter().map(|c| c["name"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    let one = launch_file(&json!({ "name": "A", "type": "x", "request": "launch" }));
    let two = add_config(&one, &json!({ "name": "B", "type": "x", "request": "launch", "args": [1] })).unwrap();
    assert_eq!(parse(&two), ["A", "B"]);
    assert_eq!(parse(&add_config("// mine\n{ \"configurations\": [\n] }", &json!({ "name": "C", "type": "x", "request": "launch" })).unwrap()), ["C"]);
    assert_eq!(parse(&add_config("{ \"configurations\": [{\"name\": \"A\", \"type\": \"x\", \"request\": \"launch\"},] }", &json!({ "name": "D", "type": "x", "request": "attach" })).unwrap()), ["A", "D"]);
    assert_eq!(add_config("{}", &json!({})), None);
}

#[test]
fn the_expression_under_the_pointer() {
    let at = |line: &str, col| expression_at(line, col).map(|r| line.chars().skip(r.start).take(r.len()).collect::<String>());
    assert_eq!(at("x = a.b.c + 1", 4).as_deref(), Some("a"));
    assert_eq!(at("x = a.b.c + 1", 6).as_deref(), Some("a.b"));
    assert_eq!(at("x = a.b.c + 1", 9).as_deref(), Some("a.b.c"), "a caret just behind the name");
    assert_eq!(at("p->next->v", 9).as_deref(), Some("p->next->v"));
    assert_eq!(at("é.ß", 2).as_deref(), Some("é.ß"));
    assert_eq!((at("x = 12", 5), at("a  +", 3), at("", 0), at(".x", 1).as_deref()), (None, None, None, Some("x")));
}

#[test]
fn breakpoint_details_are_sent_and_described() {
    let mut b = Breakpoints::default();
    b.update("/a", Breakpoint { condition: Some("x > 1".into()), hit_condition: Some(">= 5".into()), ..Breakpoint::at(4) });
    b.update("/a", Breakpoint { log_message: Some("x = {x}".into()), ..Breakpoint::at(2) });
    assert_eq!(b.of("/a").iter().map(|x| (x.line, x.details())).collect::<Vec<_>>(), [(2, "logs x = {x}".to_string()), (4, "if x > 1 · hits >= 5".into())]);
    assert_eq!(b.wire("/a")[1], json!({ "line": 4, "condition": "x > 1", "hitCondition": ">= 5" }));
    b.update("/a", Breakpoint::at(4));
    assert_eq!((b.of("/a").len(), b.of("/a")[1].details().as_str()), (2, ""));
}

#[test]
fn console_joins_partial_lines_and_keeps_a_bounded_history() {
    let mut c = Console::default();
    c.push("hel", ConsoleKind::Out);
    c.push("lo\nwor", ConsoleKind::Out);
    c.push("oops\r\n", ConsoleKind::Err);
    c.push("ld\n", ConsoleKind::Out);
    let lines: Vec<(&str, ConsoleKind, bool)> = c.lines.iter().map(|l| (l.text.as_str(), l.kind, l.partial)).collect();
    assert_eq!(lines, [("hello", ConsoleKind::Out, false), ("wor", ConsoleKind::Out, true), ("oops", ConsoleKind::Err, false), ("ld", ConsoleKind::Out, false)]);
    assert_eq!((Console::kind_of("stderr"), Console::kind_of("important"), Console::kind_of("stdout")), (ConsoleKind::Err, ConsoleKind::Meta, ConsoleKind::Out));
    c.push(&"x\n".repeat(CONSOLE_MAX + 10), ConsoleKind::Out);
    assert_eq!(c.lines.len(), CONSOLE_MAX);
    c.push("", ConsoleKind::Out);
    assert_eq!(c.lines.len(), CONSOLE_MAX);
}

#[test]
fn session_events_drive_the_stopped_state_and_filters() {
    let mut d = DebugState::default();
    let mut info = session(1, "starting");
    info["info"]["capabilities"] = json!({"exceptionBreakpointFilters": [{"filter": "raised", "label": "Raised"}, {"filter": "uncaught", "label": "Uncaught", "default": true}]});
    assert_eq!(d.on_event(&info), vec![Follow::ExceptionFilters(vec!["uncaught".into()]), Follow::Persist]);
    assert_eq!(d.known_filters.len(), 2);
    assert_eq!(d.on_event(&info), vec![], "defaults are applied once");
    assert_eq!(d.current, Some(1));
    assert!(d.is_running());
    assert_eq!(d.toggle_filter("raised"), vec!["uncaught".to_string(), "raised".to_string()]);
    assert_eq!(d.toggle_filter("uncaught"), vec!["raised".to_string()]);
    d.on_event(&session(1, "stopped"));
    assert_eq!(d.on_event(&event(1, "stopped", json!({"reason": "breakpoint", "threadId": 1}))), vec![Follow::Stopped { session: 1, thread: Some(1) }]);
    d.set_threads(1, &json!({"threads": [{"id": 1, "name": "Main"}, {"id": 2}]}));
    assert_eq!(d.stopped_thread(), Some(1));
    let top = d.set_frames(1, &json!({"stackFrames": [{"id": 9, "name": "native", "line": 0}, {"id": 7, "name": "main", "line": 3, "column": 2, "source": {"path": "/w/p.py"}}, {"bad": 1}]})).unwrap();
    assert_eq!((top.id, top.line, top.column, top.path.as_deref()), (7, 3, 2, Some("/w/p.py")));
    assert_eq!(d.current_session().unwrap().frames.len(), 2);
    d.focus_frame(1, top);
    assert_eq!(d.current_line("/w/p.py", false), Some(2));
    assert_eq!(d.current_line("/w/other.py", false), None);
    d.on_event(&event(1, "output", json!({"category": "stdout", "output": "hi\n"})));
    d.on_event(&event(1, "output", json!({"category": "telemetry", "output": "secret\n"})));
    d.on_event(&event(1, "stopped", json!({"reason": "exception", "text": "ValueError", "description": "bad"})));
    d.on_event(&event(1, "thread", json!({"reason": "exited", "threadId": 2})));
    d.on_event(&event(1, "unknown", json!({})));
    d.on_event(&json!({"kind": "other"}));
    assert_eq!(d.current_session().unwrap().threads.len(), 1);
    let texts: Vec<&str> = d.console.lines.iter().map(|l| l.text.as_str()).collect();
    assert_eq!(texts, ["hi", "Paused on exception: ValueError — bad"]);
    d.on_event(&session(1, "running"));
    assert_eq!((d.frame.clone(), d.stopped_thread()), (None, None), "running clears the paused location");
    d.on_event(&json!({"session": 1, "kind": "breakpoints", "path": "/w/p.py", "breakpoints": []}));
    d.on_event(&event(1, "continued", json!({})));
    d.on_event(&event(1, "exited", json!({"exitCode": 0})));
    d.on_event(&session(1, "ended"));
    assert!(!d.is_running() && d.current.is_none());
    assert!(d.console.lines.iter().any(|l| l.text == "Process exited with code 0."));
    assert!(d.console.lines.back().is_some_and(|l| l.text == "Session \"Fake\" ended." && l.kind == ConsoleKind::Meta));
    assert_eq!(d.on_event(&json!({"kind": "session", "info": {}})), vec![]);
}

#[test]
fn child_sessions_and_the_current_session_after_one_ends() {
    let mut d = DebugState::default();
    d.on_event(&session(1, "running"));
    let mut child = session(2, "running");
    child["info"]["parent"] = json!(1);
    d.on_event(&child);
    assert_eq!(d.top_sessions(), vec![1]);
    d.on_event(&event(2, "stopped", json!({"threadId": 5})));
    assert_eq!((d.current, d.session(2).unwrap().stopped_thread), (Some(2), Some(5)));
    d.on_event(&session(2, "ended"));
    assert_eq!(d.current, Some(1));
    d.set_threads(9, &json!({}));
    assert_eq!(d.set_frames(9, &json!({})), None);
}

#[test]
fn variables_load_lazily_and_expansion_survives_a_new_stop() {
    let mut d = DebugState::default();
    d.set_scopes(&json!({"scopes": [{"name": "Globals", "variablesReference": 50, "expensive": true}, {"name": "Locals", "variablesReference": 100}]}));
    assert_eq!(d.take_wanted(), vec![100], "the first cheap scope opens by itself");
    assert_eq!(d.take_wanted(), Vec::<i64>::new(), "a request in flight is not repeated");
    d.set_children(100, &json!({"variables": [{"name": "x", "value": "1", "type": "int", "variablesReference": 0}, {"name": "obj", "value": "{a}", "variablesReference": 101}, {"value": "nameless"}]}));
    let rows = d.variable_rows();
    assert_eq!(rows.iter().map(|r| (r.depth, r.name.as_str(), r.expanded)).collect::<Vec<_>>(), [(0, "Globals", false), (0, "Locals", true), (1, "x", false), (1, "obj", false)]);
    d.toggle_expanded(&rows[3].key);
    assert_eq!(d.take_wanted(), vec![101]);
    d.children_failed(101);
    assert_eq!(d.variable_rows().len(), 4);
    d.toggle_expanded(&rows[3].key);
    d.toggle_expanded(&rows[3].key);
    // a new stop: references change, the expanded names stay
    d.focus_frame(1, Frame { id: 1, name: "f".into(), path: None, line: 1, column: 1 });
    d.set_scopes(&json!({"scopes": [{"name": "Locals", "variablesReference": 200}]}));
    assert_eq!(d.take_wanted(), vec![200]);
    d.set_children(200, &json!({"variables": [{"name": "obj", "value": 3, "variablesReference": 201}]}));
    assert_eq!(d.take_wanted(), vec![201]);
    d.set_children(201, &json!({"variables": [{"name": "a", "value": null}]}));
    assert_eq!(d.variable_rows().last().map(|r| (r.depth, r.value.as_str())), Some((2, "")));
    assert_eq!(d.variable_rows()[1].value, "3");
}

#[test]
fn watches_and_fields() {
    let mut d = DebugState::default();
    assert!(d.add_watch(" x "));
    assert!(!d.add_watch("x") && !d.add_watch("  "));
    d.add_watch("y");
    d.set_watch_result("x", Ok(&json!({"result": "42"})));
    d.set_watch_result("y", Err("NameError".into()));
    assert_eq!(d.watch_results["x"], Ok("42".to_string()));
    d.remove_watch(0);
    d.remove_watch(5);
    assert_eq!(d.watches, vec!["y".to_string()]);
    assert!(!d.watch_results.contains_key("x"));
    for f in [DebugField::Watch, DebugField::Repl, DebugField::FunctionBreakpoint] {
        d.field_mut(f).type_text("ab");
        assert_eq!(d.field(f).text(), "ab");
    }
}
