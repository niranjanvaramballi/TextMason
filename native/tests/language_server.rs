//! Language servers end to end on GPUI's headless test platform: tm-lsp starts a scripted server (the
//! `native-fake-lsp` binary of this package), and the editor shows its problems, completions, hover text and
//! definitions. The server logs what it received, which shows that changes arrive complete and in order.
#![cfg(feature = "test-support")]
use gpui::{point, Entity, Focusable, Modifiers, MouseButton, Pixels, Point, TestAppContext, VisualTestContext};
use serde_json::json;
use std::path::PathBuf;
use std::time::Duration;
use textmason_native::document::Severity;
use textmason_native::host::NativeHost;
use textmason_native::services::Services;
use textmason_native::ui::{actions, workbench::Workbench};

const FAKE: &str = env!("CARGO_BIN_EXE_native-fake-lsp");

struct Fixture<'a> {
    wb: Entity<Workbench>,
    cx: &'a mut VisualTestContext,
    dir: PathBuf,
    log: PathBuf,
}

fn start<'a>(cx: &'a mut TestAppContext, name: &str, text: &str) -> Fixture<'a> {
    cx.executor().allow_parking();
    let dir = tm_core::testing::temp_dir(name);
    let log = dir.join("server.log");
    let user = dir.join("ud").join("User");
    std::fs::create_dir_all(&user).unwrap();
    // the presets are switched off by the language: no real server takes plain text
    let settings = json!({ "lsp.servers": { "fake": { "command": FAKE, "args": [log.to_string_lossy()], "languages": ["plaintext"] } } });
    std::fs::write(user.join("settings.json"), settings.to_string()).unwrap();
    let ws = dir.join("ws");
    std::fs::create_dir_all(&ws).unwrap();
    std::fs::write(ws.join("main.fake"), text).unwrap();
    std::fs::write(ws.join("other.fake"), "first\nlet elsewhere\n").unwrap();

    let (host, events) = NativeHost::with_user_data(dir.join("ud"));
    let services = Services::new(host).unwrap();
    cx.update(|cx| {
        let keys = actions::key_bindings(false, cx);
        cx.bind_keys(keys);
    });
    let (wb, cx) = cx.add_window_view(|_, cx| Workbench::new(services, events, cx));
    cx.update(|window, cx| window.focus(&wb.focus_handle(cx), cx));
    let mut f = Fixture { wb, cx, dir: ws, log };
    let (root, main) = (f.dir.clone(), f.dir.join("main.fake"));
    f.wb.update(f.cx, |w, cx| {
        w.open_folder(root, cx);
        w.open_path(main, cx);
    });
    f.until("server ready", |f| f.log_lines().iter().any(|l| l == "textDocument/didOpen") && f.wb.read_with(f.cx, |w, _| w.lsp.is_ready()));
    f
}

impl Fixture<'_> {
    #[track_caller]
    fn until(&mut self, what: &str, mut ok: impl FnMut(&mut Self) -> bool) {
        for _ in 0..1500 {
            self.cx.run_until_parked();
            if ok(self) {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
            self.cx.executor().advance_clock(Duration::from_millis(50));
        }
        let status = self.wb.read_with(self.cx, |w, _| w.state.status.clone());
        panic!("{what}: not reached (status {status:?}, text {:?}, server log {:?})", self.text(), self.log_lines());
    }

    fn log_lines(&self) -> Vec<String> {
        std::fs::read_to_string(&self.log).unwrap_or_default().lines().map(String::from).collect()
    }

    fn text(&mut self) -> String {
        self.wb.read_with(self.cx, |w, _| w.state.doc().unwrap().doc.model.text())
    }

    /// The server's idea of the text is the editor's.
    fn in_step(&mut self) -> bool {
        let mine = format!("text {}", json!(self.text()));
        self.log_lines().iter().rev().find(|l| l.starts_with("text ")).is_some_and(|l| *l == mine)
    }

    fn shown(&mut self) -> Vec<String> {
        self.wb.read_with(self.cx, |w, _| w.lsp.completion.as_ref().map(|c| c.shown.iter().map(|i| c.items[*i].label.clone()).collect()).unwrap_or_default())
    }

    fn spot(&mut self, row: usize, col: f32) -> Point<Pixels> {
        self.cx.run_until_parked();
        self.wb.read_with(self.cx, |w, _| {
            let l = w.layout.as_ref().unwrap();
            point(l.text_left + l.char_width * col, l.bounds.top() + l.line_height * (row as f32 + 0.5))
        })
    }

    fn caret(&mut self) -> (String, (usize, usize)) {
        self.wb.read_with(self.cx, |w, _| {
            let d = &w.state.doc().unwrap().doc;
            (d.title(), d.model.line_col(d.model.primary().head))
        })
    }
}

#[gpui::test]
fn problems_follow_the_text_and_changes_arrive_in_order(cx: &mut TestAppContext) {
    let mut f = start(cx, "native-lsp-sync", "a bad 😀 bad line\nfine\n");
    f.until("two problems", |f| f.wb.read_with(f.cx, |w, _| w.state.doc().unwrap().doc.diagnostics.len() == 2));
    f.wb.read_with(f.cx, |w, _| {
        let d = &w.state.doc().unwrap().doc;
        assert_eq!(d.diagnostics.iter().map(|x| d.model.slice(x.range.clone())).collect::<Vec<_>>(), ["bad", "bad"]);
        assert_eq!((d.diagnostics[0].severity, d.diagnostics[0].source.as_str()), (Severity::Error, "fake E7"));
    });
    // carets on two lines, typing, deleting, undo: many small changes, some of them several edits at once
    f.cx.simulate_keystrokes("ctrl-home ctrl-alt-down");
    f.cx.simulate_input("xyz bad ");
    f.cx.simulate_keystrokes("backspace backspace enter ctrl-z ctrl-y escape ctrl-end");
    f.cx.simulate_input("last bad");
    f.until("the server has the same text", Fixture::in_step);
    let versions: Vec<i64> = f.log_lines().iter().filter_map(|l| l.strip_prefix("change ")?.parse().ok()).collect();
    assert!(versions.len() > 5 && versions.windows(2).all(|v| v[1] == v[0] + 1), "{versions:?}");
    f.until("problems for the new text", |f| f.wb.read_with(f.cx, |w, _| {
        let d = &w.state.doc().unwrap().doc;
        d.diagnostics.len() == d.model.text().matches("bad").count() && d.diagnostics.iter().all(|x| d.model.slice(x.range.clone()) == "bad")
    }));
    f.cx.simulate_keystrokes("ctrl-s");
    f.until("the server is told about the save", |f| f.log_lines().iter().any(|l| l == "textDocument/didSave"));
    f.cx.simulate_keystrokes("ctrl-w");
    f.until("and about the close", |f| f.log_lines().iter().any(|l| l == "textDocument/didClose"));
}

#[gpui::test]
fn completion_opens_narrows_and_inserts(cx: &mut TestAppContext) {
    let mut f = start(cx, "native-lsp-complete", "\n\n");
    f.cx.simulate_keystrokes("down");
    f.cx.simulate_input("p");
    f.until("list open", |f| f.shown().len() == 3);
    f.cx.simulate_input("ri");
    assert_eq!(f.shown(), ["print", "private"]);
    f.cx.simulate_keystrokes("down up up down enter");
    assert_eq!(f.text(), "\nprint(value)\n", "the snippet's first stop is selected");
    f.cx.simulate_input("x");
    assert_eq!(f.text(), "\nprint(x)\n");

    f.cx.simulate_keystrokes("end enter");
    f.cx.simulate_input("prel");
    f.until("list open again", |f| f.shown() == ["prelude"]);
    f.cx.simulate_keystrokes("tab");
    f.until("the import the server adds afterwards", |f| f.text() == "use prelude\n\nprint(x)\nprelude\n");
    assert_eq!(f.caret().1, (3, 7));

    f.cx.simulate_input(".");
    f.until("a trigger character opens the list", |f| f.shown() == ["member"]);
    f.cx.simulate_keystrokes("escape");
    assert!(f.shown().is_empty());
    f.cx.simulate_keystrokes("enter");
    assert!(f.text().ends_with("prelude.\n\n"), "Enter is Enter again");
    f.cx.simulate_keystrokes("ctrl-space");
    f.until("asked for by key", |f| f.shown().len() == 3);
    f.cx.simulate_keystrokes("left");
    assert!(f.shown().is_empty(), "moving away closes the list");
    f.cx.simulate_keystrokes("ctrl-end ctrl-space");
    f.until("open once more", |f| f.shown().len() == 3);
    let item = f.cx.debug_bounds("completion-2").unwrap().center();
    f.cx.simulate_click(item, Modifiers::default());
    assert!(f.text().ends_with("private"), "{:?}", f.text());
}

#[gpui::test]
fn hover_shows_problems_and_help(cx: &mut TestAppContext) {
    let mut f = start(cx, "native-lsp-hover", "good bad\n");
    f.until("problem", |f| f.wb.read_with(f.cx, |w, _| w.state.doc().unwrap().doc.diagnostics.len() == 1));
    let hover = |f: &mut Fixture| f.wb.read_with(f.cx, |w, _| w.lsp.hover.as_ref().map(|h| h.text.clone()));
    let on_bad = f.spot(0, 6.2);
    f.cx.simulate_mouse_move(on_bad, None::<MouseButton>, Modifiers::default());
    assert_eq!(hover(&mut f), None, "not at once");
    f.until("hover text", |f| hover(f).as_deref() == Some("bad word (fake E7)\n\nbad is a word"));
    let still_on_it = f.spot(0, 7.2);
    f.cx.simulate_mouse_move(still_on_it, None::<MouseButton>, Modifiers::default());
    assert!(hover(&mut f).is_some());
    let beside = f.spot(0, 40.0);
    f.cx.simulate_mouse_move(beside, None::<MouseButton>, Modifiers::default());
    assert_eq!(hover(&mut f), None);
    f.cx.simulate_keystrokes("ctrl-home ctrl-k ctrl-i");
    f.until("by key", |f| hover(f).as_deref() == Some("good is a word"));
    f.cx.simulate_keystrokes("right");
    assert_eq!(hover(&mut f), None);
}

#[gpui::test]
fn go_to_definition_in_this_and_another_file(cx: &mut TestAppContext) {
    let mut f = start(cx, "native-lsp-def", "let name\nname elsewhere nothing\n");
    f.cx.simulate_keystrokes("down f12");
    f.until("same file", |f| f.caret() == ("main.fake".into(), (0, 4)));
    let there = f.spot(1, 7.2);
    let secondary = f.cx.update(|_, cx| Modifiers::secondary_key(cx));
    f.cx.simulate_click(there, secondary);
    f.until("other file", |f| f.caret() == ("other.fake".into(), (1, 4)));
    f.cx.simulate_keystrokes("ctrl-tab end");
    let end = f.caret();
    assert_eq!(end.0, "main.fake");
    f.cx.simulate_keystrokes("ctrl-home down end f12");
    f.until("nothing found", |f| f.wb.read_with(f.cx, |w, _| w.state.status.as_ref().is_some_and(|s| s.0 == "No definition found")));
}
