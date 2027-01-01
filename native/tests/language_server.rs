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
    f.cx.simulate_keystrokes("ctrl-pagedown end");
    let end = f.caret();
    assert_eq!(end.0, "main.fake");
    f.cx.simulate_keystrokes("ctrl-home down end f12");
    f.until("nothing found", |f| f.wb.read_with(f.cx, |w, _| w.state.status.as_ref().is_some_and(|s| s.0 == "No definition found")));
}

/// (line of the target, chosen target of all) and whether its code is there.
fn peeked(f: &mut Fixture) -> Option<(usize, usize, usize)> {
    f.cx.run_until_parked();
    let p = f.wb.read_with(f.cx, |w, _| w.lsp.peek.as_ref().map(|p| (p.targets[p.selected].line, p.selected, p.targets.len())))?;
    let row = if p.0 == 0 { "peek-line-0" } else { "peek-line-1" };
    f.cx.debug_bounds(row).map(|_| p)
}

#[gpui::test]
fn peek_shows_the_definition_between_the_lines(cx: &mut TestAppContext) {
    let mut f = start(cx, "native-lsp-peek", "let name\nname elsewhere nothing\nlast\n");
    let below = f.spot(2, 1.2);
    f.cx.simulate_keystrokes("down home ctrl-right ctrl-right left alt-f12");
    f.until("the other file's code", |f| peeked(f) == Some((1, 0, 1)));
    assert_eq!(f.caret(), ("main.fake".into(), (1, 13)), "the caret stays");
    // the panel stands between the line of the caret and the next one
    let panel = f.cx.debug_bounds("peek").unwrap();
    let (caret_line, last_line) = f.wb.read_with(f.cx, |w, _| {
        let l = w.layout.as_ref().unwrap();
        (l.caret_bounds(1, 0).unwrap(), l.caret_bounds(2, 0).unwrap())
    });
    assert!(panel.top() >= caret_line.bottom() - gpui::px(1.) && last_line.top() >= panel.bottom() - gpui::px(1.), "{caret_line:?} {panel:?} {last_line:?}");
    // the line below has moved down; a click there closes the panel and lands on it
    f.cx.simulate_click(point(below.x, last_line.center().y), Modifiers::default());
    assert_eq!((f.caret(), peeked(&mut f)), (("main.fake".into(), (2, 1)), None));

    f.cx.simulate_keystrokes("up end alt-f12");
    f.until("nothing found", |f| status(f) == "No definition found");
    f.cx.simulate_keystrokes("home alt-f12");
    f.until("a place in the same file", |f| peeked(f) == Some((0, 0, 1)));
    f.cx.simulate_keystrokes("escape");
    assert_eq!((f.caret().1, peeked(&mut f)), ((1, 0), None));
    f.cx.simulate_keystrokes("alt-f12");
    f.until("open again", |f| peeked(f).is_some());
    f.cx.simulate_input("x");
    assert_eq!((f.text().as_str(), peeked(&mut f)), ("let name\nxname elsewhere nothing\nlast\n", None), "typing goes into the text");
    f.cx.simulate_keystrokes("ctrl-z home alt-f12");
    f.until("open once more", |f| peeked(f).is_some());
    f.cx.simulate_keystrokes("enter");
    f.until("at the definition", |f| f.caret() == ("main.fake".into(), (0, 4)));
    f.cx.simulate_keystrokes("alt-left");
    assert_eq!(f.caret().1, (1, 0), "and back");
}

#[gpui::test]
fn several_definitions_are_listed_in_the_panel(cx: &mut TestAppContext) {
    let mut f = start(cx, "native-lsp-peek-list", "let twice\ntwice\n");
    // Go to Definition cannot choose between them either
    f.cx.simulate_keystrokes("down f12");
    f.until("two places", |f| peeked(f) == Some((0, 0, 2)));
    f.cx.simulate_keystrokes("down");
    f.until("the second", |f| peeked(f) == Some((1, 1, 2)));
    f.cx.simulate_keystrokes("down up");
    assert_eq!(peeked(&mut f), Some((0, 0, 2)));
    let second = f.cx.debug_bounds("peek-target-1").unwrap().center();
    f.cx.simulate_click(second, Modifiers::default());
    f.until("chosen by click", |f| peeked(f) == Some((1, 1, 2)));
    let code = f.cx.debug_bounds("peek-line-1").unwrap().center();
    f.cx.simulate_event(gpui::MouseDownEvent { position: code, button: MouseButton::Left, click_count: 2, modifiers: Modifiers::default(), first_mouse: false });
    f.cx.simulate_event(gpui::MouseUpEvent { position: code, button: MouseButton::Left, click_count: 2, modifiers: Modifiers::default() });
    f.until("a double-click opens", |f| f.caret() == ("other.fake".into(), (1, 4)));
    assert_eq!(peeked(&mut f), None);
}

#[gpui::test]
fn other_uses_of_a_name_come_from_the_server(cx: &mut TestAppContext) {
    let mut f = start(cx, "native-lsp-highlight", "let name\nname\nlet name word word\n");
    f.cx.simulate_keystrokes("down");
    let marked = |f: &mut Fixture| f.wb.read_with(f.cx, |w, _| w.marked_occurrences().into_iter().map(|r| r.start).collect::<Vec<_>>());
    f.until("the two declarations", |f| marked(f) == [4, 18]);
    f.cx.simulate_keystrokes("ctrl-end up end");
    f.until("the same words, which the server does not know", |f| marked(f) == [23, 28]);
}

fn accept(f: &mut Fixture, title: &str, value: Option<&str>, yes: bool) {
    f.until(title, |f| f.wb.read_with(f.cx, |w, cx| w.features.dialog.read(cx).form().is_some_and(|x| x.title.contains(title))));
    let dialog = f.wb.read_with(f.cx, |w, _| w.features.dialog.clone());
    dialog.update(f.cx, |d, cx| {
        value.into_iter().for_each(|v| d.set("value", v, cx));
        d.finish(yes, cx);
    });
    f.cx.run_until_parked();
}

fn choose(f: &mut Fixture, label: &str) {
    f.until(label, |f| f.wb.read_with(f.cx, |w, cx| w.tools.pick.read(cx).labels().iter().any(|l| l.contains(label))));
    f.cx.simulate_input(label);
    f.until(label, |f| f.wb.read_with(f.cx, |w, cx| w.tools.pick.read(cx).labels().first().is_some_and(|l| l.contains(label))));
    f.cx.simulate_keystrokes("enter");
}

fn status(f: &mut Fixture) -> String {
    f.wb.read_with(f.cx, |w, _| w.state.status.clone().map(|s| s.0).unwrap_or_default())
}

#[gpui::test]
fn rename_changes_open_and_closed_files(cx: &mut TestAppContext) {
    let mut f = start(cx, "native-lsp-rename", "let name\nname\noutside\n");
    let beside = f.dir.parent().unwrap().join("beside.fake");
    std::fs::write(&beside, "keep! me").unwrap();
    f.cx.simulate_keystrokes("down f2");
    accept(&mut f, "Rename name to…", Some("title"), true);
    f.until("renamed", |f| status(f) == "Renamed name → title in 2 file(s)");
    assert_eq!(f.text(), "let title\ntitle\noutside\n");
    assert_eq!(std::fs::read_to_string(f.dir.join("other.fake")).unwrap(), "title\nlet elsewhere\n", "a closed file is rewritten on disk");
    f.cx.simulate_keystrokes("ctrl-z");
    assert_eq!(f.text(), "let name\nname\noutside\n", "one undo step");

    // a file outside the workspace is only touched after a yes
    f.cx.simulate_keystrokes("ctrl-end up f2");
    accept(&mut f, "Rename outside to…", Some("x"), true);
    accept(&mut f, "outside the workspace", None, false);
    assert_eq!((f.text().as_str(), std::fs::read_to_string(&beside).unwrap().as_str()), ("let name\nname\noutside\n", "keep! me"));
    f.cx.simulate_keystrokes("f2");
    accept(&mut f, "Rename outside to…", Some("x"), true);
    accept(&mut f, "outside the workspace", None, true);
    f.until("written", |_| std::fs::read_to_string(&beside).unwrap() == "x me" );
    f.until("done", |f| status(f).ends_with("in 3 file(s)"));

    f.cx.simulate_keystrokes("ctrl-home f2");
    f.until("refused by the server", |f| status(f) == "This symbol cannot be renamed.");
}

#[gpui::test]
fn references_and_places_to_choose_from(cx: &mut TestAppContext) {
    let mut f = start(cx, "native-lsp-refs", "let alpha\nalpha alpha\n");
    f.cx.simulate_keystrokes("down shift-f12");
    f.until("references listed", |f| f.wb.read_with(f.cx, |w, _| w.tools.results.rows.len() == 6));
    f.wb.read_with(f.cx, |w, _| {
        let r = &w.tools.results;
        assert_eq!(r.title, "4 reference(s) to alpha in 2 file(s)");
        let rows: Vec<&str> = r.rows.iter().map(|r| r.text.as_str()).collect();
        assert_eq!((rows[0], rows[1], rows[4]), ("main.fake (3)", "    1:5    let alpha", "other.fake (1)"));
        assert!(rows[5].ends_with("let elsewhere"));
    });
    let last = f.cx.debug_bounds("result-5").unwrap().center();
    f.cx.simulate_click(last, Modifiers::default());
    f.until("opened", |f| f.caret() == ("other.fake".into(), (1, 13)));

    f.cx.simulate_keystrokes("ctrl-pagedown ctrl-f12");
    choose(&mut f, "other.fake:2");
    f.until("the chosen implementation", |f| f.caret() == ("other.fake".into(), (1, 0)));

    f.wb.update(f.cx, |w, cx| w.workspace_symbol(cx));
    choose(&mut f, "elsewhere");
    f.until("the symbol", |f| f.caret() == ("other.fake".into(), (1, 4)));

    f.cx.simulate_keystrokes("ctrl-pagedown");
    let mut rx = f.wb.update(f.cx, |w, cx| w.document_symbols(cx));
    let mut names = None;
    f.until("symbols", |_| {
        names = names.take().or_else(|| rx.try_recv().ok().flatten());
        names.is_some()
    });
    assert_eq!(names.flatten().unwrap().iter().map(|s| (s.name.as_str(), s.kind, s.line)).collect::<Vec<_>>(), [("alpha", "Variable", 0)]);
}

#[gpui::test]
fn formatting_the_document_or_the_selection(cx: &mut TestAppContext) {
    let mut f = start(cx, "native-lsp-format", "a  b\nc  d\n");
    f.cx.simulate_keystrokes("down shift-end ctrl-k ctrl-f");
    f.until("selection", |f| f.text() == "a  b\nc d\n");
    f.cx.simulate_keystrokes("shift-alt-f");
    f.until("document", |f| f.text() == "a b\nc d\n");
    f.cx.simulate_keystrokes("ctrl-z");
    assert_eq!(f.text(), "a  b\nc d\n");
}

#[gpui::test]
fn code_actions_and_edits_the_server_asks_for(cx: &mut TestAppContext) {
    let mut f = start(cx, "native-lsp-actions", "bad\nfine\n");
    f.until("problem", |f| f.wb.read_with(f.cx, |w, _| w.lsp.actions.problems.len() == 1));
    f.cx.simulate_keystrokes("ctrl-.");
    f.until("actions", |f| f.wb.read_with(f.cx, |w, cx| w.tools.pick.read(cx).labels() == ["Make it good", "Run a command", "Write outside"]));
    f.cx.simulate_keystrokes("enter");
    f.until("fixed", |f| f.text() == "good\nfine\n");
    assert!(f.log_lines().iter().any(|l| l == "diagnostics 1"), "the problem at the caret is sent along");
    f.until("no problems left", |f| f.wb.read_with(f.cx, |w, _| w.lsp.actions.problems.is_empty()));
    f.cx.simulate_keystrokes("ctrl-.");
    choose(&mut f, "Run a command");
    f.until("the server's edit", |f| f.text() == "from the server\ngood\nfine\n");
    f.until("answered", |f| f.log_lines().iter().any(|l| l == r#"answer {"applied":true}"#));
    f.cx.simulate_keystrokes("ctrl-.");
    choose(&mut f, "Write outside");
    f.until("refused", |f| f.log_lines().iter().any(|l| l.contains(r#""applied":false"#)));
    assert!(!f.dir.parent().unwrap().join("beside.fake").exists());

    // the log arrives in batches
    f.until("logged", |f| {
        f.wb.update(f.cx, |w, cx| w.show_lsp_log(cx));
        f.wb.read_with(f.cx, |w, _| w.tools.results.text().contains("Refused workspace/applyEdit"))
    });
}

#[gpui::test]
fn parameter_hints_follow_the_call(cx: &mut TestAppContext) {
    let mut f = start(cx, "native-lsp-signature", "\n");
    let hint = |f: &mut Fixture| f.wb.read_with(f.cx, |w, _| w.lsp.actions.signature.as_ref().map(|s| (s.shown.label.clone(), s.shown.active.clone().map(|r| s.shown.label[r].to_string()))));
    f.cx.simulate_input("call");
    f.cx.simulate_input("(");
    f.until("first parameter", |f| hint(f) == Some(("call(first, second)".into(), Some("first".into()))));
    f.cx.simulate_input("1");
    f.cx.simulate_input(",");
    f.until("second parameter", |f| hint(f).is_some_and(|h| h.1.as_deref() == Some("second")));
    f.cx.simulate_keystrokes("escape");
    assert_eq!(hint(&mut f), None);
    f.cx.simulate_keystrokes("ctrl-shift-space");
    f.until("by key", |f| hint(f).is_some());
    f.cx.simulate_keystrokes("down");
    assert_eq!(hint(&mut f), Some(("call()".into(), None)), "the other overload");
    f.cx.simulate_input(")");
    f.until("closed after the call", |f| hint(f).is_none());
    assert_eq!(f.log_lines().iter().filter(|l| l.starts_with("null in textDocument/")).count(), 0, "absent fields are left out: {:?}", f.log_lines());
}

#[gpui::test]
fn a_server_that_refuses_background_questions_is_not_in_the_way(cx: &mut TestAppContext) {
    let mut f = start(cx, "native-lsp-refused", "reject word\n");
    let asked = |f: &mut Fixture, m: &str| f.log_lines().iter().filter(|l| **l == format!("textDocument/{m}")).count();
    let before = status(&mut f);
    f.cx.simulate_keystrokes("end");
    f.until("other uses of the name", |f| asked(f, "documentHighlight") > 0);
    f.wb.update(f.cx, |w, cx| w.show_hover(cx));
    f.until("hover", |f| asked(f, "hover") > 0);
    f.cx.simulate_keystrokes("end");
    f.cx.simulate_input("x");
    f.cx.simulate_input("(");
    f.until("completion and signature help", |f| asked(f, "completion") > 0 && asked(f, "signatureHelp") > 0);
    f.until("the log has the reason", |f| f.wb.read_with(f.cx, |w, _| w.lsp.actions.log.iter().any(|l| l.contains("signatureHelp failed") && l.contains("InvalidParams"))));
    assert_eq!(status(&mut f), before);
}

#[gpui::test]
fn problems_and_servers_are_listed(cx: &mut TestAppContext) {
    let mut f = start(cx, "native-lsp-lists", "one bad\n");
    f.until("problem", |f| f.wb.read_with(f.cx, |w, _| w.lsp.actions.problems.len() == 1));
    f.wb.update(f.cx, |w, cx| w.show_problems(cx));
    f.wb.read_with(f.cx, |w, _| assert_eq!((w.tools.results.title.as_str(), w.tools.results.rows[1].text.as_str()), ("Problems: 1 error(s), 0 warning(s), 1 file(s)", "    1:5    error: bad word (fake)")));
    f.wb.update(f.cx, |w, cx| w.server_actions(cx));
    f.until("the running server", |f| f.wb.read_with(f.cx, |w, cx| w.tools.pick.read(cx).labels().starts_with(&["Restart fake", "Stop fake"])));
    choose(&mut f, "Stop fake");
    f.until("stopped", |f| f.wb.read_with(f.cx, |w, _| !w.lsp.is_ready() && w.lsp.actions.problems.is_empty() && w.state.doc().unwrap().doc.diagnostics.is_empty()));
}
