//! Shared set-up for the headless GPUI tests: a workbench in a test window with the real services behind it.
use super::actions;
use super::workbench::Workbench;
use crate::host::NativeHost;
use crate::services::Services;
use gpui::{Entity, Focusable, TestAppContext, VisualTestContext};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub fn setup<'a>(cx: &'a mut TestAppContext, name: &str) -> (Entity<Workbench>, &'a mut VisualTestContext, PathBuf) {
    // a language server that happens to be installed must not take part
    setup_with(cx, name, r#"{"lsp.enabled": false}"#)
}

/// Like [`setup`], with a settings.json.
pub fn setup_with<'a>(cx: &'a mut TestAppContext, name: &str, settings: &str) -> (Entity<Workbench>, &'a mut VisualTestContext, PathBuf) {
    // the services answer on their own threads; the test executor must be allowed to wait for them
    cx.executor().allow_parking();
    let dir = tm_core::testing::temp_dir(name);
    std::fs::create_dir_all(dir.join("ud").join("User")).unwrap();
    std::fs::write(dir.join("ud").join("User").join("settings.json"), settings).unwrap();
    let (host, events) = NativeHost::with_user_data(dir.join("ud"));
    let services = Services::new(host).unwrap();
    cx.update(|cx| {
        let keys = actions::key_bindings(false, cx);
        cx.bind_keys(keys);
    });
    let (wb, vcx) = cx.add_window_view(|_, cx| Workbench::new(services, events, cx));
    vcx.update(|window, cx| window.focus(&wb.focus_handle(cx), cx));
    vcx.run_until_parked();
    (wb, vcx, dir)
}

/// Poll until `f` holds: service work finishes on other threads, and timers of the app run on the test clock.
#[track_caller]
pub fn wait_until(cx: &mut VisualTestContext, wb: &Entity<Workbench>, what: &str, f: impl Fn(&Workbench) -> bool) {
    wait_for(cx, what, |cx| wb.read_with(cx, |w, _| f(w)));
}

#[track_caller]
pub fn wait_for(cx: &mut VisualTestContext, what: &str, mut f: impl FnMut(&mut VisualTestContext) -> bool) {
    for _ in 0..1500 {
        cx.run_until_parked();
        if f(cx) {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
        cx.executor().advance_clock(Duration::from_millis(100));
    }
    panic!("{what}: not reached");
}

#[track_caller]
pub fn open(cx: &mut VisualTestContext, wb: &Entity<Workbench>, path: &Path) {
    let p = path.to_path_buf();
    wb.update(cx, |w, cx| w.open_path(p, cx));
    wait_until(cx, wb, "file opened", |w| w.state.doc().is_some_and(|d| d.doc.path.as_deref() == Some(path)));
}

pub fn text(cx: &mut VisualTestContext, wb: &Entity<Workbench>) -> String {
    wb.read_with(cx, |w, _| w.state.doc().map(|d| d.doc.model.text()).unwrap_or_default())
}

/// (line, column) of the primary caret, zero-based.
pub fn caret(cx: &mut VisualTestContext, wb: &Entity<Workbench>) -> (usize, usize) {
    wb.read_with(cx, |w, _| {
        let m = &w.state.doc().unwrap().doc.model;
        m.line_col(m.primary().head)
    })
}

/// Wait for a native question and answer it.
#[track_caller]
pub fn answer(cx: &mut VisualTestContext, button: &str) -> String {
    wait_for(cx, "question shown", |cx| cx.has_pending_prompt());
    let (message, _) = cx.pending_prompt().unwrap();
    cx.simulate_prompt_answer(button);
    cx.run_until_parked();
    message
}

/// A new, unsaved document with this text and the caret at its start.
pub fn typed(cx: &mut VisualTestContext, wb: &Entity<Workbench>, text: &str) {
    wb.update(cx, |w, cx| w.new_with(text, None, cx));
    cx.run_until_parked();
}

/// Wait for the dialog, fill in some of its fields and accept it.
#[track_caller]
pub fn fill(cx: &mut VisualTestContext, wb: &Entity<Workbench>, values: &[(&str, &str)]) {
    let dialog = wb.read_with(cx, |w, _| w.features.dialog.clone());
    wait_for(cx, "dialog open", |cx| dialog.read_with(cx, |d, _| d.is_open()));
    dialog.update(cx, |d, cx| {
        values.iter().for_each(|(id, v)| d.set(id, v, cx));
        d.finish(true, cx);
    });
    cx.run_until_parked();
}

/// Wait for the list to choose from and take the first item that matches.
#[track_caller]
pub fn pick(cx: &mut VisualTestContext, wb: &Entity<Workbench>, text: &str) {
    let list = wb.read_with(cx, |w, _| w.tools.pick.clone());
    wait_for(cx, "list open", |cx| list.read_with(cx, |p, _| p.is_open()));
    list.update(cx, |p, cx| p.set_text(text, cx));
    cx.run_until_parked();
    list.update(cx, |p, cx| p.finish(true, cx));
    cx.run_until_parked();
}

#[track_caller]
pub fn click(cx: &mut VisualTestContext, selector: &'static str) {
    cx.run_until_parked();
    let b = cx.debug_bounds(selector).unwrap_or_else(|| panic!("{selector} is not on screen"));
    cx.simulate_click(b.center(), gpui::Modifiers::default());
    cx.run_until_parked();
}

pub fn status(cx: &mut VisualTestContext, wb: &Entity<Workbench>) -> String {
    wb.read_with(cx, |w, _| w.state.status.as_ref().map(|s| s.0.clone()).unwrap_or_default())
}
