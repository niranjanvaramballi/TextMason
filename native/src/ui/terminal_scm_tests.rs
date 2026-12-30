//! Headless UI tests for the terminal panel (a real shell through tm-term) and Source Control (a real temporary
//! repository through tm-git), on GPUI's test platform.
use super::super::actions;
use super::super::diff_pane::DiffPane;
use super::super::workbench::Workbench;
use crate::host::NativeHost;
use crate::scm::model::{Group, Repo};
use crate::services::Services;
use crate::state::SideView;
use gpui::{point, px, Entity, Focusable, Modifiers, MouseButton, TestAppContext, VisualTestContext};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;
use tm_core::Host;

fn setup(cx: &mut TestAppContext) -> (Entity<Workbench>, &mut VisualTestContext, PathBuf, Services) {
    cx.executor().allow_parking();
    let dir = tm_core::testing::temp_dir("native-term-scm");
    let (host, events) = NativeHost::with_user_data(dir.join("ud"));
    let services = Services::new(host).unwrap();
    let svc = services.clone();
    cx.update(|cx| {
        let keys = actions::key_bindings(false, cx);
        cx.bind_keys(keys);
    });
    let (wb, vcx) = cx.add_window_view(|_, cx| Workbench::new(svc, events, cx));
    vcx.update(|window, cx| window.focus(&wb.focus_handle(cx), cx));
    (wb, vcx, dir, services)
}

/// Poll until `f` holds; the services answer on their own threads. Fails with `what` after about 20 seconds.
fn wait_until(cx: &mut VisualTestContext, wb: &Entity<Workbench>, what: &str, f: impl Fn(&Workbench, &gpui::App) -> bool) {
    for _ in 0..2000 {
        cx.run_until_parked();
        if wb.read_with(cx, |w, app| f(w, app)) {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let detail = wb.read_with(cx, |w, app| {
        let t = w.terminal.read(app);
        let s = w.scm.read(app);
        let screen = t.panel.active_tab().map(|t| t.term.all_text()).unwrap_or_default();
        format!("terminal error {:?}, screen {screen:?}; scm {:?} error {:?}", t.error, s.model.repo(), s.model.error)
    });
    panic!("{what}: not reached ({detail})");
}

fn screen(w: &Workbench, app: &gpui::App) -> String {
    w.terminal.read(app).panel.active_tab().map(|t| t.term.all_text()).unwrap_or_default()
}

fn doc_text(wb: &Entity<Workbench>, cx: &mut VisualTestContext) -> String {
    wb.read_with(cx, |w, _| w.state.doc().map(|d| d.doc.model.text()).unwrap_or_default())
}

/// The shell to test with: /bin/sh on Unix (when listed), cmd on Windows.
fn test_shell(services: &Services) -> Option<String> {
    let info = services.call_blocking("pty:info", vec![]).ok()?;
    let shells = info["shells"].as_array()?.clone();
    let want = if cfg!(windows) { "cmd" } else { "sh" };
    shells.iter().find(|s| s["id"] == want).or(shells.first()).and_then(|s| s["id"].as_str().map(String::from))
}

#[gpui::test]
fn a_real_shell_runs_and_its_output_is_shown(cx: &mut TestAppContext) {
    let (wb, cx, dir, services) = setup(cx);
    let shell = test_shell(&services);
    let folder = dir.to_string_lossy().into_owned();
    wb.update(cx, |w, cx| w.terminal.update(cx, |t, cx| t.new_terminal(Some(folder), shell, cx)));
    wait_until(cx, &wb, "terminal created", |w, app| w.terminal.read(app).panel.tabs.len() == 1);
    let fh = wb.read_with(cx, |w, app| w.terminal.read(app).focus_handle.clone());
    cx.update(|window, cx| window.focus(&fh, cx));
    cx.run_until_parked();
    // the arithmetic result (42) differs from the command text, so seeing it proves the shell ran the command
    cx.simulate_input(if cfg!(windows) { "set /a 6*7" } else { "echo $((6*7))" });
    cx.simulate_keystrokes("enter");
    wait_until(cx, &wb, "shell output", |w, app| screen(w, app).lines().any(|l| l.trim() == "42"));
    let layout = wb.read_with(cx, |w, app| w.terminal.read(app).layout.expect("terminal painted"));
    assert!(layout.cols >= 20 && layout.rows >= 3, "grid follows the panel: {layout:?}");
    wb.read_with(cx, |w, app| {
        let t = w.terminal.read(app).panel.active_tab().unwrap();
        assert_eq!((t.term.cols(), t.term.rows()), (layout.cols, layout.rows));
    });
    cx.simulate_input("exit");
    cx.simulate_keystrokes("enter");
    wait_until(cx, &wb, "shell exit", |w, app| w.terminal.read(app).panel.tabs[0].exited);
    wb.read_with(cx, |w, app| assert!(screen(w, app).contains("[Process exited")));
}

#[gpui::test]
fn ctrl_backtick_toggles_the_panel_and_keys_go_to_the_shell_not_the_editor(cx: &mut TestAppContext) {
    let (wb, cx, _dir, _services) = setup(cx);
    cx.simulate_keystrokes("ctrl-n");
    cx.simulate_input("x");
    cx.simulate_keystrokes("ctrl-`");
    wait_until(cx, &wb, "terminal shown", |w, app| w.terminal.read(app).panel.tabs.len() == 1);
    let fh = wb.read_with(cx, |w, app| w.terminal.read(app).focus_handle.clone());
    cx.update(|window, _| assert!(fh.is_focused(window)));
    cx.simulate_keystrokes("enter backspace left ctrl-shift-k tab escape");
    cx.simulate_input("abc");
    assert_eq!(doc_text(&wb, cx), "x", "keys typed in the terminal never reach the editor");
    cx.simulate_keystrokes("ctrl-`");
    wb.read_with(cx, |w, app| assert!(!w.terminal.read(app).panel.visible));
    cx.simulate_input("y");
    assert_eq!(doc_text(&wb, cx), "xy", "the editor has the keyboard again");
    cx.simulate_keystrokes("ctrl-`");
    wb.read_with(cx, |w, app| assert!(w.terminal.read(app).panel.visible && w.terminal.read(app).panel.tabs.len() == 1, "reopening keeps the shell"));
    cx.simulate_keystrokes("ctrl-shift-p");
    wb.read_with(cx, |w, _| assert!(w.state.palette.open, "the command palette still opens from the terminal"));
    cx.simulate_input("kill the active");
    cx.simulate_keystrokes("enter");
    wait_until(cx, &wb, "terminal killed", |w, app| w.terminal.read(app).panel.tabs.is_empty());
    wb.read_with(cx, |w, app| assert!(!w.terminal.read(app).panel.visible));
    cx.simulate_input("z");
    assert_eq!(doc_text(&wb, cx), "xyz");
}

#[gpui::test]
fn selection_copy_paste_clear_and_scrolling(cx: &mut TestAppContext) {
    let (wb, cx, _dir, _services) = setup(cx);
    // a tab without a process: output is fed the way tm-term's events deliver it
    wb.update(cx, |w, cx| {
        w.terminal.update(cx, |t, cx| {
            t.panel.add(9_999_001, "fake", 40, 10);
            t.on_event("pty:data", &json!({"id": 9_999_001, "data": "hello world\r\nsecond line\r\n"}), cx);
            t.on_event("pty:data", &json!({"id": 424_242, "data": "ignored"}), cx);
        })
    });
    let fh = wb.read_with(cx, |w, app| w.terminal.read(app).focus_handle.clone());
    cx.update(|window, cx| window.focus(&fh, cx));
    cx.run_until_parked();
    let l = wb.read_with(cx, |w, app| w.terminal.read(app).layout.expect("painted"));
    let at = |col: f32, row: f32| point(l.origin.x + l.cell.width * col, l.origin.y + l.cell.height * row + px(2.));
    cx.simulate_mouse_down(at(0.0, 0.0), MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_move(at(5.0, 0.0), MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_up(at(5.0, 0.0), MouseButton::Left, Modifiers::default());
    // the terminal follows the host's copy convention (Cmd+C on macOS, Ctrl+Shift+C elsewhere)
    cx.simulate_keystrokes(if cfg!(target_os = "macos") { "cmd-c" } else { "ctrl-shift-c" });
    assert_eq!(cx.read_from_clipboard().and_then(|c| c.text()).as_deref(), Some("hello"));
    cx.simulate_click(at(1.0, 1.0), Modifiers::default());
    wb.read_with(cx, |w, app| assert!(w.terminal.read(app).panel.active_tab().unwrap().term.selection.is_none(), "a plain click clears the selection"));
    cx.simulate_event(gpui::MouseDownEvent { button: MouseButton::Left, position: at(8.0, 0.0), modifiers: Modifiers::default(), click_count: 2, first_mouse: false });
    cx.simulate_mouse_up(at(8.0, 0.0), MouseButton::Left, Modifiers::default());
    cx.simulate_keystrokes("ctrl-c");
    assert_eq!(cx.read_from_clipboard().and_then(|c| c.text()).as_deref(), Some("world"), "Ctrl+C copies when text is selected");
    for _ in 0..30 {
        wb.update(cx, |w, cx| w.terminal.update(cx, |t, cx| t.on_event("pty:data", &json!({"id": 9_999_001, "data": "more\r\n"}), cx)));
    }
    cx.simulate_event(gpui::ScrollEvent { position: at(2.0, 2.0), delta: gpui::ScrollDelta::Lines(point(0.0, 3.0)), modifiers: Modifiers::default(), touch_phase: gpui::TouchPhase::Moved, source: Default::default() });
    wb.read_with(cx, |w, app| assert_eq!(w.terminal.read(app).panel.active_tab().unwrap().term.display_offset, 3));
    cx.simulate_keystrokes("ctrl-shift-p");
    cx.simulate_input("terminal: clear");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    wb.read_with(cx, |w, app| {
        let t = &w.terminal.read(app).panel.active_tab().unwrap().term;
        assert_eq!((t.history_len(), t.display_offset), (0, 0));
        assert_eq!(t.all_text(), "");
    });
}

// ---- Source Control

fn git(dir: &Path, args: &[&str]) -> Option<String> {
    let out = Command::new("git").args(args).current_dir(dir).env("GIT_CONFIG_NOSYSTEM", "1").output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// A repository with one commit, trusted for the test's settings folder. `None` when Git is not installed.
fn temp_repo(dir: &Path, services: &Services) -> Option<PathBuf> {
    let repo = dir.join("repo");
    std::fs::create_dir_all(&repo).ok()?;
    git(&repo, &["init", "-q"])?;
    for (k, v) in [("user.name", "Test"), ("user.email", "test@example.com"), ("commit.gpgsign", "false"), ("core.autocrlf", "false")] {
        git(&repo, &["config", k, v])?;
    }
    std::fs::write(repo.join("a.txt"), "one\ntwo\n").ok()?;
    git(&repo, &["add", "a.txt"])?;
    git(&repo, &["commit", "-q", "-m", "first"])?;
    git(&repo, &["branch", "-M", "main"])?;
    assert!(tm_trust::for_host(services.host()).request(&repo, "test", |_, _| true));
    Some(repo)
}

fn files(w: &Workbench, app: &gpui::App, g: Group) -> Vec<String> {
    w.scm.read(app).model.paths(g)
}

#[gpui::test]
fn source_control_on_a_real_repository(cx: &mut TestAppContext) {
    let (wb, cx, dir, services) = setup(cx);
    let Some(repo) = temp_repo(&dir, &services) else {
        eprintln!("git is not installed; skipping");
        return;
    };
    std::fs::write(repo.join("a.txt"), "one\nTWO\nthree\n").unwrap();
    std::fs::write(repo.join("new.txt"), "fresh\n").unwrap();
    wb.update(cx, |w, cx| w.open_folder(repo.clone(), cx));
    cx.simulate_keystrokes("ctrl-shift-g");
    wb.read_with(cx, |w, _| assert_eq!(w.state.side_view, SideView::Git));
    wait_until(cx, &wb, "status", |w, app| files(w, app, Group::Changes) == ["a.txt"] && files(w, app, Group::Untracked) == ["new.txt"]);
    wb.read_with(cx, |w, app| assert_eq!(w.scm.read(app).model.status.branch, "main"));

    // the diff against HEAD, side by side and inline
    wb.update(cx, |w, cx| w.git_open_change(Group::Changes, "a.txt".into(), cx));
    wait_until(cx, &wb, "diff", |w, _| w.front::<DiffPane>().is_some());
    wb.read_with(cx, |w, app| {
        let d = w.front::<DiffPane>().unwrap();
        let d = d.read(app);
        assert_eq!((d.stats.added, d.stats.modified, d.stats.deleted), (1, 1, 0));
        assert!(d.title.starts_with("a.txt (HEAD)"));
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    wb.read_with(cx, |w, _| assert!(w.tools.panes.open.is_empty(), "Escape closes the comparison"));

    // stage, unstage, discard (asks first)
    wb.update(cx, |w, cx| w.scm.update(cx, |s, cx| s.stage(vec!["a.txt".into()], true, cx)));
    wait_until(cx, &wb, "staged", |w, app| files(w, app, Group::Staged) == ["a.txt"] && files(w, app, Group::Changes).is_empty());
    wb.update(cx, |w, cx| w.git_open_change(Group::Staged, "a.txt".into(), cx));
    wait_until(cx, &wb, "staged diff", |w, app| w.front::<DiffPane>().is_some_and(|d| d.read(app).right.name.contains("staged")));
    wb.update(cx, |w, cx| w.scm.update(cx, |s, cx| s.stage(vec!["a.txt".into()], false, cx)));
    wait_until(cx, &wb, "unstaged", |w, app| files(w, app, Group::Changes) == ["a.txt"]);
    cx.update(|window, cx| wb.update(cx, |w, cx| w.scm.update(cx, |s, cx| s.discard(vec!["new.txt".into()], window, cx))));
    cx.run_until_parked();
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Discard");
    wait_until(cx, &wb, "discarded", |w, app| files(w, app, Group::Untracked).is_empty());
    assert!(!repo.join("new.txt").exists());

    // commit from the message box with Ctrl+Enter; nothing staged, so it asks to stage everything
    let fh = wb.read_with(cx, |w, app| w.scm.read(app).message_focus.clone());
    cx.update(|window, cx| window.focus(&fh, cx));
    cx.run_until_parked();
    cx.simulate_input("Change a");
    cx.simulate_keystrokes("enter");
    cx.simulate_input("body");
    wb.read_with(cx, |w, app| assert_eq!(w.scm.read(app).model.message.text(), "Change a\nbody"));
    cx.simulate_keystrokes("ctrl-enter");
    cx.run_until_parked();
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Stage All and Commit");
    wait_until(cx, &wb, "committed", |w, app| w.scm.read(app).model.status.is_clean() && w.scm.read(app).model.message.text().is_empty());
    assert_eq!(git(&repo, &["log", "-1", "--format=%B"]).as_deref(), Some("Change a\nbody"));

    // create a branch and switch back through the prompt
    cx.simulate_keystrokes("ctrl-shift-p");
    cx.simulate_input("git: create branch");
    cx.simulate_keystrokes("enter");
    wait_until(cx, &wb, "name asked for", |w, app| w.features.dialog.read(app).is_open());
    cx.run_until_parked();
    cx.simulate_input("topic");
    cx.simulate_keystrokes("enter");
    wait_until(cx, &wb, "on topic", |w, app| w.scm.read(app).model.status.branch == "topic");
    wb.update(cx, |w, cx| w.git_checkout(None, cx));
    wait_until(cx, &wb, "branches listed", |w, app| w.tools.pick.read(app).labels() == ["main", "topic"]);
    cx.run_until_parked();
    cx.simulate_input("mai");
    cx.simulate_keystrokes("enter");
    wait_until(cx, &wb, "back on main", |w, app| w.scm.read(app).model.status.branch == "main" && !w.tools.pick.read(app).is_open());

    // a credential prompt (as tm-git emits it) is masked and answered
    services.host().emit("git:askpass", json!({"id": 77, "prompt": "Password for 'https://host':", "secret": true}));
    wait_until(cx, &wb, "askpass prompt", |w, app| w.scm.read(app).model.prompt.is_some());
    cx.run_until_parked();
    cx.simulate_input("hunter2");
    wb.read_with(cx, |w, app| assert_eq!(w.scm.read(app).model.prompt.as_ref().unwrap().display_text(), "•••••••"));
    cx.simulate_keystrokes("enter");
    wb.read_with(cx, |w, app| assert!(w.scm.read(app).model.prompt.is_none()));
    services.host().emit("git:progress", json!({"op": 5, "state": "start", "title": "Pushing"}));
    wait_until(cx, &wb, "progress", |w, app| w.scm.read(app).model.progress_label().as_deref() == Some("Pushing…"));
    services.host().emit("git:progress", json!({"op": 5, "state": "end"}));
    wait_until(cx, &wb, "progress end", |w, app| w.scm.read(app).model.progress_label().is_none());

    // saving a file and coming back to the window both refresh the list
    let file = repo.join("a.txt");
    wb.update(cx, |w, cx| w.open_path(file.clone(), cx));
    wait_until(cx, &wb, "opened", |w, _| w.state.doc().is_some());
    cx.update(|window, cx| window.focus(&wb.focus_handle(cx), cx));
    cx.simulate_keystrokes("ctrl-end");
    cx.simulate_input("four\n");
    cx.simulate_keystrokes("ctrl-s");
    wait_until(cx, &wb, "refresh after save", |w, app| files(w, app, Group::Changes) == ["a.txt"]);
    std::fs::write(repo.join("b.txt"), "b").unwrap();
    cx.deactivate_window();
    cx.update(|window, _| window.activate_window());
    wait_until(cx, &wb, "refresh on focus", |w, app| files(w, app, Group::Untracked) == ["b.txt"]);
}

#[gpui::test]
fn git_not_found_offers_locate_git(cx: &mut TestAppContext) {
    let (wb, cx, dir, services) = setup(cx);
    let exe = if cfg!(windows) { "git.exe" } else { "git" };
    let Some(git_path) = std::env::var_os("PATH").and_then(|p| std::env::split_paths(&p).map(|d| d.join(exe)).find(|f| f.is_file())) else {
        eprintln!("git is not installed; skipping");
        return;
    };
    wb.update(cx, |w, cx| {
        w.state.sidebar = true;
        w.state.side_view = SideView::Git;
        w.scm.update(cx, |s, cx| {
            s.model.folder = Some(dir.to_string_lossy().into_owned());
            s.model.repo = Some(Repo::NoGit("Git was not found. Install Git.".into()));
            cx.notify();
        });
        cx.notify();
    });
    cx.run_until_parked();
    wb.update(cx, |w, cx| w.git_locate(cx));
    cx.run_until_parked();
    assert!(cx.did_prompt_for_paths());
    let chosen = git_path.clone();
    cx.simulate_path_prompt_response(move |_| Some(vec![chosen]));
    wait_until(cx, &wb, "located", |w, app| w.scm.read(app).notice.as_deref().is_some_and(|n| n.starts_with("Using Git")));
    let settings = tm_files::settings(services.host());
    assert_eq!(settings["git.path"].as_str(), Some(git_path.to_string_lossy().as_ref()));
    wb.update(cx, |w, cx| w.git_locate(cx));
    cx.run_until_parked();
    cx.simulate_path_prompt_response(|_| Some(vec![PathBuf::from("/definitely/not/git")]));
    wait_until(cx, &wb, "bad git rejected", |w, app| w.scm.read(app).model.error.is_some());
}

#[gpui::test]
fn file_locations_in_the_output_open_the_file(cx: &mut TestAppContext) {
    let (wb, cx, dir, services) = setup(cx);
    std::fs::write(dir.join("a.txt"), "one\ntwo\nthree\n").unwrap();
    let (shell, folder) = (test_shell(&services), dir.to_string_lossy().into_owned());
    wb.update(cx, |w, cx| w.terminal.update(cx, |t, cx| t.new_terminal(Some(folder), shell, cx)));
    wait_until(cx, &wb, "terminal created", |w, app| w.terminal.read(app).panel.tabs.len() == 1);
    let fh = wb.read_with(cx, |w, app| w.terminal.read(app).focus_handle.clone());
    cx.update(|window, cx| window.focus(&fh, cx));
    cx.simulate_input("echo gone.txt:1 a.txt:2:3");
    cx.simulate_keystrokes("enter");
    let printed = |w: &Workbench, app: &gpui::App| {
        let t = w.terminal.read(app);
        t.panel.active_tab().and_then(|tab| tab.term.visible().position(|(_, r)| r.text().trim() == "gone.txt:1 a.txt:2:3"))
    };
    wait_until(cx, &wb, "output", |w, app| printed(w, app).is_some());
    let spot = |cx: &mut VisualTestContext, col: f32| {
        wb.read_with(cx, |w, app| {
            let l = w.terminal.read(app).layout.unwrap();
            l.origin + point(l.cell.width * (col + 0.5), l.cell.height * (printed(w, app).unwrap() as f32 + 0.5))
        })
    };
    let at = spot(cx, 13.);
    cx.simulate_mouse_move(at, None, Modifiers::default());
    wait_until(cx, &wb, "link found", |w, app| w.terminal.read(app).link.as_ref().is_some_and(|l| l.path.is_some()));
    cx.simulate_click(at, Modifiers::default());
    wait_until(cx, &wb, "file at its line", |w, _| w.state.doc().is_some_and(|d| d.doc.path.as_ref().is_some_and(|p| p.ends_with("a.txt")) && d.doc.model.line_col(d.doc.model.primary().head) == (1, 2)));
    // no link without a file
    let at = spot(cx, 2.);
    cx.simulate_mouse_move(at, None, Modifiers::default());
    cx.simulate_click(at, Modifiers::default());
    cx.run_until_parked();
    wb.read_with(cx, |w, app| assert!(w.terminal.read(app).link.as_ref().is_some_and(|l| l.path.is_none())));
}

#[gpui::test]
fn the_panel_is_resized_and_shells_are_picked(cx: &mut TestAppContext) {
    let (wb, cx, _dir, services) = setup(cx);
    let shells = services.call_blocking("pty:info", vec![]).unwrap()["shells"].as_array().unwrap().clone();
    let run = |cx: &mut VisualTestContext| cx.update(|window, cx| window.dispatch_action(Box::new(actions::NewTerminalWithShell), cx));
    run(cx);
    wait_until(cx, &wb, "shells listed", |w, app| w.tools.pick.read(app).labels().len() == shells.len());
    let pick = wb.read_with(cx, |w, _| w.tools.pick.clone());
    pick.update(cx, |p, cx| p.finish(true, cx));
    wait_until(cx, &wb, "terminal created", |w, app| w.terminal.read(app).panel.tabs.len() == 1);

    let height = |cx: &mut VisualTestContext| wb.read_with(cx, |w, app| w.terminal.read(app).height);
    let (before, rows) = (height(cx), wb.read_with(cx, |w, app| w.terminal.read(app).layout.unwrap().rows));
    let edge = cx.debug_bounds("terminal-edge").unwrap().center();
    cx.simulate_mouse_down(edge, MouseButton::Left, Modifiers::default());
    cx.run_until_parked();
    cx.simulate_mouse_move(edge - point(px(0.), px(90.)), MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_move(edge - point(px(0.), px(72.)), MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_up(edge - point(px(0.), px(72.)), MouseButton::Left, Modifiers::default());
    cx.run_until_parked();
    assert_eq!(height(cx), before + 72.);
    wb.read_with(cx, |w, app| assert_eq!(w.terminal.read(app).layout.unwrap().rows, rows + 4, "the shell gets the new size"));
    cx.simulate_mouse_move(edge, None, Modifiers::default());
    assert_eq!(height(cx), before + 72., "the drag is over");
}

#[gpui::test]
fn composed_text_is_shown_and_sent_once(cx: &mut TestAppContext) {
    use gpui::EntityInputHandler;
    let (wb, cx, dir, services) = setup(cx);
    let (shell, folder) = (test_shell(&services), dir.to_string_lossy().into_owned());
    wb.update(cx, |w, cx| w.terminal.update(cx, |t, cx| t.new_terminal(Some(folder), shell, cx)));
    wait_until(cx, &wb, "terminal created", |w, app| w.terminal.read(app).panel.tabs.len() == 1);
    let term = wb.read_with(cx, |w, _| w.terminal.clone());
    cx.update(|window, cx| {
        term.update(cx, |t, cx| {
            t.replace_and_mark_text_in_range(None, "にほ", None, window, cx);
            assert_eq!((t.marked.as_str(), t.marked_text_range(window, cx)), ("にほ", Some(0..2)));
        })
    });
    cx.run_until_parked();
    cx.update(|window, cx| {
        term.update(cx, |t, cx| {
            let enter = gpui::Keystroke::parse("enter").unwrap();
            assert!(!t.on_keystroke(&enter, window, cx), "Enter belongs to the input method");
            t.replace_text_in_range(None, "echo ok-1", window, cx);
            assert_eq!((t.marked.as_str(), t.marked_text_range(window, cx)), ("", None));
        })
    });
    wait_until(cx, &wb, "committed text", |w, app| screen(w, app).contains("echo ok-1") && !screen(w, app).contains('に'));
}
