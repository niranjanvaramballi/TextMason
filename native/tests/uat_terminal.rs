//! Acceptance steps for the integrated terminal, with the real default shell (bash or zsh; PowerShell on Windows). The
//! ids are those of docs/native/UAT-MAP.md.
#![cfg(feature = "test-support")]
#[path = "support/uat.rs"]
mod uat;
use gpui::{point, px, ClipboardItem, Modifiers, MouseButton, MouseDownEvent, Pixels, Point, TestAppContext};
use serde_json::json;
use uat::*;

const WIN: bool = cfg!(windows);
const COPY: &str = if cfg!(target_os = "macos") { "cmd-c" } else { "ctrl-shift-c" };
const PASTE: &str = if cfg!(target_os = "macos") { "cmd-v" } else { "ctrl-shift-v" };

fn screen(a: &mut App) -> String {
    a.read(|w, cx| w.terminal.read(cx).panel.active_tab().map(|t| t.term.all_text()).unwrap_or_default())
}

#[track_caller]
fn seen(a: &mut App, text: &str) {
    a.until(text, |a| screen(a).contains(text));
}

/// Type a line into the shell.
fn run(a: &mut App, line: &str) {
    a.cx.simulate_input(line);
    a.keys("enter");
}

/// A terminal in `folder` whose shell has answered, with the keyboard in it.
fn terminal(a: &mut App, folder: Option<&std::path::Path>) {
    if let Some(f) = folder {
        a.open_folder(f);
    }
    a.new_doc("keep me");
    a.keys("ctrl-`");
    a.wait("a shell", |w, cx| {
        let t = w.terminal.read(cx);
        t.panel.tabs.len() == 1 && t.error.is_none()
    });
    let info = a.services.call_blocking("pty:info", vec![]).unwrap();
    assert_eq!(info["available"], json!(true));
    // a short prompt, so that no line of a test wraps
    run(a, if WIN { "function prompt { '$ ' }" } else { "PS1='$ '" });
    run(a, if WIN { "echo ready-$(1+1)" } else { "echo ready-$((1+1))" });
    seen(a, "ready-2");
}

fn focused(a: &mut App) -> bool {
    let fh = a.read(|w, cx| w.terminal.read(cx).focus_handle.clone());
    a.cx.update(|window, _| fh.is_focused(window))
}

/// The middle of a cell: `col` characters into the last row that `ok` accepts.
#[track_caller]
fn cell(a: &mut App, what: &str, ok: impl Fn(&str) -> bool, col: impl Fn(&str) -> usize) -> Point<Pixels> {
    a.read(|w, cx| {
        let t = w.terminal.read(cx);
        let l = t.layout.unwrap();
        let rows: Vec<String> = t.panel.active_tab().unwrap().term.visible().map(|(_, r)| r.text()).collect();
        let row = rows.iter().rposition(|r| ok(r)).unwrap_or_else(|| panic!("{what} is on screen: {rows:?}"));
        l.origin + point(l.cell.width * (col(&rows[row]) as f32 + 0.5), l.cell.height * (row as f32 + 0.5))
    })
}

/// UAT-TERM1, UAT-T2 (Basic terminal)
#[gpui::test]
fn terminal_runs_a_command_and_shows_its_output(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-term-run");
    terminal(&mut a, None);
    assert!(focused(&mut a));
    run(&mut a, if WIN { "echo uat-$(6*7)" } else { "echo uat-$((6*7))" });
    seen(&mut a, "uat-42");
}

/// UAT-TERM2
#[gpui::test]
fn terminal_keys_stay_in_the_shell(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-term-keys");
    terminal(&mut a, None);
    // it asks first: PowerShell keeps what is typed before that for its next command line
    run(&mut a, if WIN { "$x = Read-Host \"ask-$(3+3)\"; echo \"got:$x\"" } else { "echo ask-$((3+3)); read x; echo got:$x" });
    seen(&mut a, "ask-6");
    run(&mut a, "hello");
    seen(&mut a, "got:hello");
    // the shell says that it is about to wait, so that Ctrl+C arrives while it does
    run(&mut a, if WIN { "echo go-$(1+2); Start-Sleep 30" } else { "echo go-$((1+2)); sleep 30" });
    seen(&mut a, "go-3");
    let t = std::time::Instant::now();
    a.keys("ctrl-c");
    run(&mut a, if WIN { "echo after-$(2+2)" } else { "echo after-$((2+2))" });
    seen(&mut a, "after-4");
    assert!(t.elapsed().as_secs() < 25, "Ctrl+C ended the wait");
    a.cx.simulate_input("echo abc def");
    a.keys("ctrl-w");
    if WIN {
        // PowerShell's Windows key mode has no Ctrl+W; the editor must not get it either
        a.keys("escape");
    } else {
        run(&mut a, "z");
        seen(&mut a, "\nabc z");
    }
    assert_eq!(a.text(), "keep me");
}

/// UAT-TERM3
#[gpui::test]
fn terminal_paste_and_copy(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-term-clip");
    terminal(&mut a, None);
    a.cx.write_to_clipboard(ClipboardItem::new_string(if WIN { "echo pasted-$(2+3)" } else { "echo pasted-$((2+3))" }.into()));
    a.keys(PASTE);
    a.keys("enter");
    seen(&mut a, "pasted-5");
    run(&mut a, "echo copy-me-77");
    a.until("output", |a| screen(a).lines().any(|l| l.trim() == "copy-me-77"));
    let at = cell(&mut a, "copy-me-77", |r| r.trim() == "copy-me-77", |_| 2);
    // a double click selects the word
    for click_count in [1, 2] {
        a.cx.simulate_event(MouseDownEvent { button: MouseButton::Left, position: at, modifiers: Modifiers::default(), click_count, first_mouse: false });
        a.cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::default());
    }
    a.keys(COPY);
    assert_eq!(a.cx.read_from_clipboard().and_then(|c| c.text()).as_deref(), Some("copy-me-77"));
}

/// UAT-TERM4
#[gpui::test]
fn terminal_resizing_the_panel_resizes_the_shell(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-term-size");
    terminal(&mut a, None);
    let rows = |a: &mut App| a.read(|w, cx| w.terminal.read(cx).layout.unwrap().rows);
    let before = rows(&mut a);
    let edge = a.spot("terminal-edge");
    let up = |by: f32| edge - point(px(0.), px(by));
    a.cx.simulate_mouse_down(edge, MouseButton::Left, Modifiers::default());
    a.cx.run_until_parked();
    a.cx.simulate_mouse_move(up(80.), MouseButton::Left, Modifiers::default());
    a.cx.simulate_mouse_move(up(160.), MouseButton::Left, Modifiers::default());
    a.cx.simulate_mouse_up(up(160.), MouseButton::Left, Modifiers::default());
    a.cx.run_until_parked();
    let after = rows(&mut a);
    assert!(after > before, "{before} rows, then {after}");
    run(&mut a, if WIN { "\"size $($Host.UI.RawUI.WindowSize.Height)\"" } else { "echo size $(stty size)" });
    let want = format!("size {after}");
    a.until(&want, |a| screen(a).lines().any(|l| l.trim().starts_with(&want)));
}

/// UAT-TERM5. The shells of Windows do not tell their folder, so there the file is where the terminal started.
#[gpui::test]
fn terminal_a_place_in_the_output_opens_the_file(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-term-link");
    let (home, other) = (a.dir.join("fx"), a.dir.join("other"));
    let file = if WIN { home.join("term-link.txt") } else { other.join("term-link.txt") };
    std::fs::create_dir_all(&home).unwrap();
    write(&file, "one\ntwo\nthree words\n");
    terminal(&mut a, Some(&home));
    if !WIN {
        run(&mut a, &format!("cd \"{}\"", other.display()));
    }
    run(&mut a, "echo \"see term-link.txt:3:6 here\"");
    a.until("output", |a| screen(a).lines().any(|l| l.trim() == "see term-link.txt:3:6 here"));
    let at = cell(&mut a, "the link", |r| r.trim() == "see term-link.txt:3:6 here", |r| r.find("term-link").unwrap() + 4);
    a.cx.simulate_mouse_move(at, None, Modifiers::default());
    a.wait("link found", |w, cx| w.terminal.read(cx).link.as_ref().is_some_and(|l| l.path.is_some()));
    a.click_at(at, Modifiers::default());
    a.wait("file open", |w, _| w.state.doc().is_some_and(|d| d.doc.path.as_deref() == Some(file.as_path())));
    assert_eq!(a.caret(), (3, 6));
}

/// UAT-TERM6
#[gpui::test]
fn terminal_follows_the_theme(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-term-theme");
    terminal(&mut a, None);
    let bg = |a: &mut App| a.read(|w, cx| (w.terminal.read(cx).theme.bg, w.state.theme.bg));
    let dark = bg(&mut a);
    a.palette("Preferences: Toggle Light/Dark Theme");
    let light = bg(&mut a);
    assert!(dark.0 == dark.1 && light.0 == light.1 && light.0 != dark.0, "{dark:?} {light:?}");
}

/// UAT-TERM7
#[gpui::test]
fn terminal_a_second_one_is_killed_with_its_button(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-term-kill");
    terminal(&mut a, None);
    let shells = a.services.call_blocking("pty:info", vec![]).unwrap()["shells"].as_array().unwrap().len();
    assert!(shells >= 1);
    a.palette("Terminal: New Terminal");
    a.wait("second shell", |w, cx| w.terminal.read(cx).panel.tabs.len() == 2);
    run(&mut a, if WIN { "Start-Job { Start-Sleep 300 } | Out-Null; echo bg-$(3+3)" } else { "sleep 300 & echo bg-$((3+3))" });
    seen(&mut a, "bg-6");
    let id = a.read(|w, cx| w.terminal.read(cx).panel.active_tab().unwrap().id);
    a.click("term-kill");
    a.wait("one left", |w, cx| w.terminal.read(cx).panel.tabs.len() == 1);
    a.until("the shell has ended", |a| a.services.call_blocking("pty:write", vec![json!(id), json!("")]).map_or(true, |v| v == json!(false)));
}

/// UAT-TERM8
#[gpui::test]
fn terminal_ctrl_backtick_goes_back_to_the_editor(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-term-toggle");
    terminal(&mut a, None);
    assert!(focused(&mut a));
    a.keys("ctrl-`");
    assert!(a.read(|w, cx| !w.terminal.read(cx).panel.visible));
    assert!(!focused(&mut a));
    a.type_("!");
    assert_eq!(a.text(), "keep me!");
}
