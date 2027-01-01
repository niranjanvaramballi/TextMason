//! Acceptance steps with the real TypeScript language server (typescript-language-server, or `tsc --lsp` of TypeScript
//! 7). Skipped with a message when neither is installed; TEXTMASON_REQUIRE_TOOLS=1 makes that a failure. The ids are
//! those of docs/native/UAT-MAP.md.
#![cfg(feature = "test-support")]
#[path = "support/uat.rs"]
mod uat;
use gpui::TestAppContext;
use serde_json::json;
use std::process::Command;
use uat::*;

/// npm installs its programs as .cmd files on Windows.
fn answers(program: &str) -> bool {
    let program = if cfg!(windows) { format!("{program}.cmd") } else { program.to_string() };
    Command::new(program).arg("--version").output().is_ok_and(|o| o.status.success())
}

/// UAT-LSP1 to UAT-LSP8: one server for all of them, as one user would work with it
#[gpui::test]
fn lsp_the_typescript_server_from_start_to_stop(cx: &mut TestAppContext) {
    if !available("A TypeScript language server (npm install -g typescript@5 typescript-language-server)", answers("typescript-language-server") || answers("tsc")) {
        return;
    }
    let mut a = start_with(cx, "uat-real-lsp", json!({ "lsp.enabled": true }));
    let ws = a.dir.join("ws");
    let (lib, main) = (ws.join("lib.ts"), ws.join("main.ts"));
    write(&ws.join("tsconfig.json"), "{ \"compilerOptions\": { \"strict\": true } }\n");
    write(&lib, "export function greet(name: string): string {\n  return \"hi \" + name;\n}\n");
    write(&main, "import { greet } from \"./lib\";\nconst n: number = greet(\"a\");\nconsole.log(n);\n");
    a.open_folder(&ws);
    a.open_text(&lib);
    a.open_text(&main);

    // UAT-LSP1: started, and shown in the status bar
    a.wait("server ready", |w, _| w.lsp.is_ready());
    a.spot("status-lsp");
    let servers = a.services.call_blocking("lsp:servers", vec![]).unwrap();
    assert!(servers["running"].as_array().unwrap().iter().any(|s| ["typescript", "tsgo"].contains(&s["name"].as_str().unwrap_or_default())), "{servers}");

    // UAT-LSP2: its problems
    let wrong = "not assignable to type 'number'";
    a.wait("problem", |w, _| w.state.doc().unwrap().doc.diagnostics.iter().any(|d| d.message.contains(wrong)));
    a.palette("Language Servers: Show Problems");
    a.read(|w, _| assert!(w.tools.results.title.starts_with("Problems: 1 error(s)") && w.tools.results.text().contains("not assignable"), "{} {}", w.tools.results.title, w.tools.results.text()));

    // UAT-LSP3: completion while typing
    a.keys("ctrl-end");
    a.cx.simulate_input("greet(\"b\").toUpp");
    a.keys("ctrl-space");
    a.wait("completion", |w, _| w.lsp.completion.as_ref().is_some_and(|c| c.chosen().is_some_and(|i| i.label.starts_with("toUpperCase"))));
    a.keys("enter");
    a.until("inserted", |a| a.text().lines().nth(3).is_some_and(|l| l.starts_with("greet(\"b\").toUpperCase")));

    // UAT-LSP4: hover, with the pointer and with the keys
    let at = a.word("greet(\"a\")", 0, 2);
    a.cx.simulate_mouse_move(at, None, gpui::Modifiers::default());
    let signature = |w: &textmason_native::ui::workbench::Workbench| w.lsp.hover.as_ref().is_some_and(|h| format!("{}{:?}", h.text, h.docs).contains("greet(name: string): string"));
    a.wait("signature under the pointer", |w, _| signature(w));
    a.keys("escape");
    a.click_word("greet(\"a\")", 2);
    a.palette("Go: Show Hover");
    a.wait("signature by command", |w, _| signature(w));
    a.keys("escape");

    // UAT-LSP5: F12
    a.click_word("greet(\"a\")", 2);
    a.keys("f12");
    a.until("definition", |a| a.title() == "lib.ts" && a.caret().0 == 1);

    // UAT-LSP6: references, symbols, log
    a.click("tab-0-main.ts");
    a.click_word("n: number", 0);
    a.keys("shift-f12");
    a.wait("references", |w, _| w.tools.results.title == "2 reference(s) to n in 1 file(s)");
    a.palette("Language Servers: Go to Symbol in Workspace…");
    a.wait("list", |w, cx| w.tools.pick.read(cx).is_open());
    a.cx.run_until_parked();
    a.cx.simulate_input("gree");
    a.wait("symbol", |w, cx| w.tools.pick.read(cx).labels().iter().any(|l| l.contains("greet")));
    a.keys("escape");
    a.until("log", |a| {
        a.palette("Language Servers: Show Log");
        a.read(|w, _| w.tools.results.rows.len() > 1)
    });

    // UAT-LSP7: rename in an open and a closed file, undone in one step
    a.save();
    a.keys("ctrl-w");
    a.wait("main.ts closed", |w, _| w.state.find_open_path(&main).is_none() && w.state.doc().is_some_and(|d| d.doc.title() == "lib.ts"));
    a.click_word("greet", 2);
    a.keys("f2");
    a.dialog("Rename greet to…", &[("value", "welcome")], true);
    a.until("renamed here", |a| a.text().contains("function welcome("));
    a.until("renamed on disk", |_| read(&main).contains("welcome(\"a\")"));
    a.keys("ctrl-z");
    assert!(a.text().contains("function greet("));

    // UAT-LSP8: stopped, with everything it showed
    a.open_text(&main);
    a.wait("problems again", |w, _| !w.state.doc().unwrap().doc.diagnostics.is_empty());
    a.palette("Language Servers: Restart / Stop Server…");
    a.choose("Stop ");
    a.wait("stopped", |w, _| !w.lsp.is_ready() && w.state.docs.iter().all(|d| d.doc.diagnostics.is_empty()) && w.lsp.actions.problems.is_empty());
}
