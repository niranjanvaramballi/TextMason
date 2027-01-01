//! Acceptance step: every command runs in every state of the editor without a panic, on any thread. The states are a
//! JavaScript file with a selection, a Java file, an empty document, the hex view, Markdown in two editor groups, and a file
//! that is locked because it is read-only. So does every entry of the menu of a document tab.
#![cfg(feature = "test-support")]
#[path = "support/uat.rs"]
mod uat;
use gpui::{Focusable, TestAppContext};
use std::path::PathBuf;
use std::sync::{Mutex, Once};
use std::time::Duration;
use textmason_native::ui::actions;
use textmason_native::ui::hex_pane::HexPane;
use uat::*;

/// What this test cannot run. GPUI's test window has no minimizing (it panics itself), "Exit" ends the window (tested
/// in ui/lifecycle_tests.rs), and the external terminal is a program on the user's desktop.
const LEFT_OUT: [&str; 3] = ["Window: Minimize", "File: Exit", "Terminal: Open in External Terminal"];

thread_local! {
    static RUNNING: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
}
static PANICS: Mutex<Vec<String>> = Mutex::new(vec![]);

/// Panics on the threads of the services end no test by themselves: they are noted here.
fn note_panics() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let usual = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let running = RUNNING.with(|r| r.borrow().clone());
            eprintln!("panic while running {running:?}");
            PANICS.lock().unwrap_or_else(|e| e.into_inner()).push(format!("{running}: {info}"));
            usual(info);
        }));
    });
}

#[derive(Clone, Copy, PartialEq)]
enum Shown {
    JavaScript,
    Java,
    Empty,
    Hex,
    MarkdownSplit,
    /// A file that is read-only on disk, which locks its text.
    Locked,
}

fn path(shown: Shown, fx: &std::path::Path) -> Option<PathBuf> {
    match shown {
        Shown::JavaScript => Some(fx.join("tool.js")),
        Shown::Java => Some(at(fx, SERVICE)),
        Shown::Empty => None,
        Shown::Hex => Some(fx.join("data.bin")),
        Shown::MarkdownSplit => Some(fx.join("README.md")),
        Shown::Locked => Some(fx.join("locked.md")),
    }
}

/// Bring the state back that the last command may have changed.
fn show(a: &mut App, shown: Shown, fx: &std::path::Path) {
    if a.read(|w, _| w.state.explorer.root.is_none()) {
        a.wb.update(a.cx, |w, cx| w.open_folder(fx.to_path_buf(), cx));
        a.wait("folder", |w, _| w.state.explorer.root.is_some());
    }
    let want = path(shown, fx);
    let there = a.read(|w, cx| match shown {
        Shown::Hex => w.front::<HexPane>().is_some_and(|v| Some(&v.read(cx).path) == want.as_ref()),
        Shown::Empty => w.pane_in_front().is_none() && w.state.doc().is_some_and(|d| d.doc.path.is_none()),
        _ => w.pane_in_front().is_none() && w.state.doc().is_some_and(|d| d.doc.path == want),
    });
    if !there {
        match (&want, shown) {
            (None, _) => a.wb.update(a.cx, |w, cx| w.new_file(cx)),
            (Some(p), Shown::Hex) => a.wb.update(a.cx, |w, cx| w.open_hex(p.clone(), cx)),
            (Some(p), _) => a.wb.update(a.cx, |w, cx| w.open_path(p.clone(), cx)),
        }
        a.wait("the file of this state", |w, cx| match shown {
            Shown::Hex => w.front::<HexPane>().is_some_and(|v| Some(&v.read(cx).path) == want.as_ref()),
            _ => w.pane_in_front().is_none() && w.state.doc().is_some_and(|d| d.doc.path == want),
        });
    }
    a.wb.update(a.cx, |w, cx| {
        if shown == Shown::MarkdownSplit && !w.state.is_split() {
            w.split_editor(cx);
        }
        if let Some(d) = w.state.doc_mut().filter(|d| d.doc.path == want) {
            let m = &mut d.doc.model;
            match shown {
                Shown::JavaScript => m.set_selections(vec![textmason_native::editor::Selection::new(m.pos(0, 0), m.pos(1, 4))], 0),
                Shown::Java => m.set_caret(m.pos(11, 9)),
                _ => {}
            }
        }
        cx.notify();
    });
    // the list of an earlier command may open only now (a service needed its time): the focus must not be taken from it,
    // or Escape would no longer reach it
    a.cx.run_until_parked();
    if in_front(a) {
        settle(a);
    }
    a.cx.update(|window, cx| window.focus(&a.wb.focus_handle(cx), cx));
    a.cx.run_until_parked();
}

/// A dialog or list of the app that Escape closes.
fn in_front(a: &mut App) -> bool {
    a.read(|w, cx| w.features.dialog.read(cx).is_open() || w.tools.pick.read(cx).is_open() || w.state.palette.open || w.state.quick_open.open || w.state.prompt.is_some())
}

/// Answer whatever the command asks with "no", as often as it asks.
fn settle(a: &mut App) {
    let mut quiet = 0;
    for _ in 0..200 {
        a.cx.run_until_parked();
        let asks = if a.cx.pending_prompt().is_some() {
            a.cx.simulate_prompt_answer("Cancel");
            true
        } else if a.cx.did_prompt_for_paths() {
            a.cx.simulate_path_prompt_response(|_| None);
            true
        } else if a.cx.did_prompt_for_new_path() {
            a.cx.simulate_new_path_selection(|_| None);
            true
        } else if in_front(a) {
            a.cx.simulate_keystrokes("escape");
            true
        } else {
            false
        };
        quiet = if asks { 0 } else { quiet + 1 };
        // the services have a moment to answer
        if quiet == 4 {
            return;
        }
        std::thread::sleep(Duration::from_millis(4));
        a.cx.executor().advance_clock(Duration::from_millis(100));
    }
    panic!("it asks without end\n{}", a.situation());
}

/// The menu of the right mouse button on the tab of the document, one entry after the other. "Reveal in File Manager" is
/// left out: GPUI's test platform has no file manager and panics itself.
fn sweep_tab_menu(a: &mut App, shown: Shown, fx: &std::path::Path) {
    let open = |a: &mut App| {
        show(a, shown, fx);
        let tab = a.read(|w, _| format!("tab-{}-{}", w.state.groups.focused, w.state.doc().unwrap().doc.title()));
        a.right_click(&tab);
        a.read(|w, _| w.tools.menu.as_ref().expect("the menu is open").entries.iter().map(|e| e.label.clone()).filter(|l| !l.is_empty()).collect::<Vec<_>>())
    };
    // the commands before have opened more tabs than fit
    a.close_all();
    let labels = open(a);
    assert!(labels.iter().any(|l| l == "Close to the Right"), "{labels:?}");
    a.keys("escape");
    for label in labels.into_iter().filter(|l| l != "Reveal in File Manager") {
        RUNNING.with(|r| *r.borrow_mut() = format!("tab menu: {label}"));
        open(a);
        a.click(&format!("menu-{label}"));
        settle(a);
    }
}

fn sweep(cx: &mut TestAppContext, name: &str, shown: Shown) {
    note_panics();
    let mut a = start(cx, name);
    let fx = fixture(&a.dir);
    if let Some(p) = path(shown, &fx).filter(|_| shown == Shown::Locked) {
        write(&p, "# Locked\n\nSome text.\n");
        let mut rights = std::fs::metadata(&p).unwrap().permissions();
        rights.set_readonly(true);
        std::fs::set_permissions(&p, rights).unwrap();
        show(&mut a, shown, &fx);
        assert!(a.read(|w, _| w.state.doc().unwrap().doc.locked));
    }
    let commands: Vec<_> = actions::table().into_iter().filter(|c| !LEFT_OUT.contains(&c.0)).collect();
    assert!(commands.len() > 300, "{}", commands.len());
    for title in ["Go: Peek Definition", "Java: Rebuild Java Index", "Java: Go to Java Class…"] {
        assert!(commands.iter().any(|c| c.0 == title), "{title}");
    }
    for (title, _, make) in commands {
        let command = make();
        RUNNING.with(|r| *r.borrow_mut() = format!("{} {title}", command.name()));
        show(&mut a, shown, &fx);
        a.cx.update(|window, cx| window.dispatch_action(command, cx));
        settle(&mut a);
        // a recording would play all that follows again
        if a.read(|w, _| w.ed.macros.recorder.on) {
            a.palette("Macro: Start/Stop Macro Recording");
        }
        // shells of the terminal commands
        while a.read(|w, cx| w.terminal.read(cx).panel.tabs.len()) > 1 {
            a.wb.update(a.cx, |w, cx| w.terminal.update(cx, |t, cx| t.kill_active(cx)));
        }
    }
    // bytes have no document tab
    if shown != Shown::Hex {
        sweep_tab_menu(&mut a, shown, &fx);
    }
    RUNNING.with(|r| r.borrow_mut().clear());
    // the workbench still works
    a.new_doc("alive");
    assert!(a.text().contains("alive"));
    let panics = PANICS.lock().unwrap_or_else(|e| e.into_inner()).clone();
    assert!(panics.is_empty(), "{panics:#?}");
}

#[gpui::test]
fn every_command_runs_on_a_javascript_file(cx: &mut TestAppContext) {
    sweep(cx, "uat-sweep-js", Shown::JavaScript);
}

#[gpui::test]
fn every_command_runs_on_a_java_file(cx: &mut TestAppContext) {
    sweep(cx, "uat-sweep-java", Shown::Java);
}

#[gpui::test]
fn every_command_runs_on_an_empty_document(cx: &mut TestAppContext) {
    sweep(cx, "uat-sweep-empty", Shown::Empty);
}

#[gpui::test]
fn every_command_runs_on_the_hex_view(cx: &mut TestAppContext) {
    sweep(cx, "uat-sweep-hex", Shown::Hex);
}

#[gpui::test]
fn every_command_runs_with_two_editor_groups(cx: &mut TestAppContext) {
    sweep(cx, "uat-sweep-split", Shown::MarkdownSplit);
}

#[gpui::test]
fn every_command_runs_on_a_locked_file(cx: &mut TestAppContext) {
    sweep(cx, "uat-sweep-locked", Shown::Locked);
}
