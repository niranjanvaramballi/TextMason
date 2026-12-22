//! Run and Debug: the side bar view (configurations, toolbar, variables, watch, call stack, breakpoints), the Debug
//! Console panel, breakpoints in the editor gutter and the paused-line highlight. State lives in
//! [`crate::debug::DebugState`]; this file draws it and talks to the debug service (`debug:*` channels, `debug:event`).
use super::editor_element::{hex, EditorLayout};
use super::workbench::{button, field_view, Workbench};
use crate::debug::{preset_for, ConsoleKind, DebugField, Follow, Frame, Target, VarRow};
use crate::services::Services;
use crate::state::{Focus, SideView, State};
use crate::theme::Theme;
use gpui::prelude::*;
use gpui::{div, px, svg, uniform_list, AnyElement, Context, Div, Pixels, Point, SharedString, Stateful, Window};
use serde_json::{json, Value};
use std::future::Future;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;
use tm_core::Res;

const BREAKPOINT: u32 = 0xE51400;
const BREAKPOINT_UNVERIFIED: u32 = 0x9E6A6A;
const BREAKPOINT_DISABLED: u32 = 0x8C8C8C;
const PAUSED_MARK: u32 = 0xFFCC00;

/// Breakpoints and the paused line of the active document, for the editor element to paint.
#[derive(Debug, Default, PartialEq)]
pub struct GutterMarks {
    /// (0-based line, colour)
    pub breakpoints: Vec<(usize, u32)>,
    /// 0-based line where execution is paused.
    pub paused: Option<usize>,
}

pub fn gutter_marks(state: &State, lines: Range<usize>) -> GutterMarks {
    let Some(path) = state.doc().and_then(|d| d.doc.path.as_ref()).map(|p| p.to_string_lossy().into_owned()) else { return GutterMarks::default() };
    let breakpoints = state
        .debug
        .breakpoints
        .of(&path)
        .iter()
        .map(|b| (b.line - 1, b))
        .filter(|(l, _)| lines.contains(l))
        .map(|(l, b)| (l, if !b.enabled { BREAKPOINT_DISABLED } else if b.verified == Some(false) { BREAKPOINT_UNVERIFIED } else { BREAKPOINT }))
        .collect();
    GutterMarks { breakpoints, paused: state.debug.current_line(&path, cfg!(windows)) }
}

/// Background of the line where execution is paused.
pub fn paused_line_color(t: &Theme) -> u32 {
    if t.dark { 0x4D4A1E } else { 0xFFF3B0 }
}

pub fn paused_mark_color() -> u32 {
    PAUSED_MARK
}

/// The dot drawn in the gutter: centred in the two columns between the line numbers and the text.
pub fn breakpoint_dot(layout_left: Pixels, text_left: Pixels, top: Pixels, line_height: Pixels, char_width: Pixels) -> gpui::Bounds<Pixels> {
    let d = (line_height * 0.6).min(char_width * 1.6);
    let cx = text_left - char_width * 1.2;
    let x = (cx - d / 2.0).max(layout_left);
    gpui::Bounds::new(gpui::point(x, top + (line_height - d) / 2.0), gpui::size(d, d))
}

/// Breakpoints, watches and filters saved by an earlier session (store `debug`); read once when the window opens.
pub fn load_debug_store(svc: &Services, state: &mut State) {
    if let Ok(v) = svc.call_blocking("store:get", vec![json!("debug")]) {
        state.debug.load_store(&v);
    }
}

fn request(svc: &Services, session: u64, command: &str, args: Value) -> impl Future<Output = Res> + Send + 'static {
    svc.call("debug:request", vec![json!(session), json!(command), args])
}

impl Workbench {
    pub fn show_debug(&mut self, cx: &mut Context<Self>) {
        self.state.sidebar = true;
        self.state.side_view = SideView::Debug;
        self.reload_launch(None, cx);
        cx.notify();
    }

    /// Read `.textmason/launch.json` again; with `start`, start that configuration (or the default one) afterwards.
    fn reload_launch(&mut self, start: Option<Option<String>>, cx: &mut Context<Self>) {
        let Some(folder) = self.state.explorer.root.clone() else {
            self.state.debug.set_launch_json(None);
            return;
        };
        let path = Path::new(&folder).join(".textmason").join("launch.json").to_string_lossy().into_owned();
        let svc = self.services.clone();
        cx.spawn(async move |this, cx| {
            // a missing file is "no configurations", not an error
            let text = svc.call("fs:readText", vec![json!(path)]).await.ok().and_then(|v| v.as_str().map(String::from));
            let _ = this.update(cx, |this, cx| {
                this.state.debug.set_launch_json(text.as_deref());
                if let Some(name) = start {
                    let d = &this.state.debug;
                    match name.or_else(|| d.default_config()).filter(|n| d.config_names().contains(n)) {
                        Some(n) => this.debug_launch(Target::Config(n), folder, cx),
                        None => {
                            let msg = if d.configs.is_empty() && d.config_error.is_none() { "Create a launch configuration (.textmason/launch.json) to debug this folder" } else { "Choose a launch configuration in Run and Debug" };
                            this.state.set_status(msg, false);
                            this.state.sidebar = true;
                            this.state.side_view = SideView::Debug;
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// F5: start, or continue when paused, or pause when running.
    pub fn debug_continue(&mut self, cx: &mut Context<Self>) {
        if !self.state.debug.is_running() {
            self.debug_start(None, cx);
        } else if self.state.debug.stopped_thread().is_some() {
            self.debug_step("continue", cx);
        } else {
            self.debug_pause(cx);
        }
    }

    /// Start a launch.json configuration (folder open) or the built-in preset for the open file (no folder).
    pub fn debug_start(&mut self, name: Option<String>, cx: &mut Context<Self>) {
        if self.state.explorer.root.is_some() {
            self.reload_launch(Some(name), cx);
            return;
        }
        let Some((path, lang)) = self.state.doc().and_then(|d| d.doc.path.as_ref().map(|p| (p.clone(), d.doc.language.name()))) else {
            self.state.set_status("Open a folder or save the file to debug it", false);
            cx.notify();
            return;
        };
        let folder = path.parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        self.debug_launch(Target::Preset(preset_for(lang).to_string()), folder, cx);
    }

    fn debug_launch(&mut self, target: Target, folder: String, cx: &mut Context<Self>) {
        let file = self.state.doc().and_then(|d| d.doc.path.as_ref()).map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        let label = match &target {
            Target::Config(n) => {
                self.state.debug.last_config = n.clone();
                self.persist_debug(cx);
                n.clone()
            }
            Target::Preset(p) => p.clone(),
        };
        let args = self.state.debug.start_args(&target, &folder, &file);
        let d = &mut self.state.debug;
        d.console_open = true;
        d.console.push(&format!("Starting \"{label}\"…\n"), ConsoleKind::Meta);
        let svc = self.services.clone();
        cx.spawn(async move |this, cx| {
            if let Err(e) = svc.call("debug:start", vec![args]).await {
                let _ = this.update(cx, |this, cx| {
                    this.state.debug.console.push(&format!("{e}\n"), ConsoleKind::Err);
                    this.state.set_status(format!("Debugging failed: {e}"), true);
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }

    /// continue / next / stepIn / stepOut on the paused thread.
    pub fn debug_step(&mut self, command: &'static str, cx: &mut Context<Self>) {
        let (Some(session), Some(thread)) = (self.state.debug.current, self.state.debug.stopped_thread()) else { return };
        self.debug_call(request(&self.services, session, command, json!({"threadId": thread})), cx);
    }

    pub fn debug_pause(&mut self, cx: &mut Context<Self>) {
        let Some(s) = self.state.debug.current_session() else { return };
        let thread = s.threads.first().map_or(1, |t| t.0);
        self.debug_call(request(&self.services, s.id, "pause", json!({"threadId": thread})), cx);
    }

    pub fn debug_restart(&mut self, cx: &mut Context<Self>) {
        match self.state.debug.current {
            Some(id) => self.debug_call(self.services.call("debug:restart", vec![json!(id)]), cx),
            None => self.debug_start(None, cx),
        }
    }

    pub fn debug_stop(&mut self, cx: &mut Context<Self>) {
        for id in self.state.debug.top_sessions() {
            drop(self.services.call("debug:stop", vec![json!(id)]));
        }
        cx.notify();
    }

    /// Run a request whose answer only matters when it fails (the console shows why).
    fn debug_call(&self, call: impl Future<Output = Res> + Send + 'static, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            if let Err(e) = call.await {
                let _ = this.update(cx, |this, cx| {
                    this.state.debug.console.push(&format!("{e}\n"), ConsoleKind::Err);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    // ---- breakpoints

    /// F9 on the caret line of the active file.
    pub fn toggle_breakpoint_at_caret(&mut self, cx: &mut Context<Self>) {
        let Some(d) = self.state.doc() else { return };
        let Some(path) = d.doc.path.as_ref().map(|p| p.to_string_lossy().into_owned()) else {
            self.state.set_status("Save the file to set breakpoints in it", false);
            cx.notify();
            return;
        };
        let line = d.doc.model.line_col(d.doc.model.primary().head).0 + 1;
        self.toggle_breakpoint(&path, line, cx);
    }

    pub fn toggle_breakpoint(&mut self, path: &str, line: usize, cx: &mut Context<Self>) {
        let key = self.state.debug.breakpoints.toggle(path, line);
        self.breakpoints_changed(&key, cx);
    }

    pub(super) fn breakpoints_changed(&mut self, key: &str, cx: &mut Context<Self>) {
        let wire = self.state.debug.breakpoints.wire(key);
        self.debug_call(self.services.call("debug:setBreakpoints", vec![json!(key), wire]), cx);
        self.persist_debug(cx);
        cx.notify();
    }

    /// A click left of the text toggles the breakpoint on that line. True when the click was in the gutter.
    pub(super) fn gutter_click(&mut self, p: Point<Pixels>, cx: &mut Context<Self>) -> bool {
        let Some(layout): Option<&EditorLayout> = self.layout.as_ref() else { return false };
        if p.x >= layout.text_left - px(2.) {
            return false;
        }
        let Some(d) = self.state.doc() else { return false };
        let line = layout.position_at(p, d.doc.model.line_count()).0;
        match d.doc.path.as_ref().map(|p| p.to_string_lossy().into_owned()) {
            Some(path) => self.toggle_breakpoint(&path, line + 1, cx),
            None => self.state.set_status("Save the file to set breakpoints in it", false),
        }
        cx.notify();
        true
    }

    /// Save breakpoints, watches and filters. Saves run one at a time and an older one never overwrites a newer one.
    pub(super) fn persist_debug(&self, cx: &mut Context<Self>) {
        // ---- one queue per settings folder: windows with different folders must not skip each other's saves
        type Queues = std::sync::Mutex<std::collections::HashMap<std::path::PathBuf, std::sync::Arc<futures::lock::Mutex<u64>>>>;
        static SAVES: OnceLock<Queues> = OnceLock::new();
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let seq = SEQ.fetch_add(1, Ordering::SeqCst) + 1;
        let (svc, value) = (self.services.clone(), self.state.debug.to_store());
        let folder = tm_core::Host::user_data(svc.host());
        let queue = SAVES.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner()).entry(folder).or_default().clone();
        cx.background_spawn(async move {
            let mut last = queue.lock().await;
            if seq > *last {
                let _ = svc.call("store:set", vec![json!("debug"), value]).await;
                *last = seq;
            }
        })
        .detach();
    }

    // ---- events and the paused state

    pub(super) fn on_debug_event(&mut self, payload: &Value, cx: &mut Context<Self>) {
        for f in self.state.debug.on_event(payload) {
            match f {
                Follow::Stopped { session, thread } => self.debug_load_stop(session, thread, cx),
                Follow::ExceptionFilters(list) => drop(self.services.call("debug:setExceptionFilters", vec![json!(list)])),
                Follow::Persist => self.persist_debug(cx),
            }
        }
        cx.notify();
    }

    fn debug_load_stop(&mut self, session: u64, thread: Option<i64>, cx: &mut Context<Self>) {
        let svc = self.services.clone();
        cx.spawn(async move |this, cx| {
            let threads = request(&svc, session, "threads", json!({})).await.unwrap_or(Value::Null);
            let Ok(Some(tid)) = this.update(cx, |this, _| {
                this.state.debug.set_threads(session, &threads);
                thread.or_else(|| this.state.debug.session(session).and_then(|s| s.stopped_thread))
            }) else {
                return;
            };
            let stack = request(&svc, session, "stackTrace", json!({"threadId": tid, "startFrame": 0, "levels": 100})).await.unwrap_or(Value::Null);
            let _ = this.update(cx, |this, cx| {
                if let Some(top) = this.state.debug.set_frames(session, &stack) {
                    this.debug_focus_frame(session, top, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Show a frame: its source at the paused line, then its scopes, variables and watch values.
    pub fn debug_focus_frame(&mut self, session: u64, frame: Frame, cx: &mut Context<Self>) {
        if let Some(p) = &frame.path {
            let focus = self.state.focus;
            self.open_at(PathBuf::from(p), frame.line - 1, frame.column - 1, 0, cx);
            // opening a file moves the keyboard to the editor; a REPL or watch field keeps it
            if matches!(focus, Focus::Debug(_)) {
                self.state.focus = focus;
            }
        }
        let frame_id = frame.id;
        self.state.debug.focus_frame(session, frame);
        let svc = self.services.clone();
        cx.spawn(async move |this, cx| {
            let scopes = request(&svc, session, "scopes", json!({"frameId": frame_id})).await.unwrap_or(Value::Null);
            let _ = this.update(cx, |this, cx| {
                if this.state.debug.frame.as_ref().map(|f| f.id) == Some(frame_id) {
                    this.state.debug.set_scopes(&scopes);
                    this.debug_fetch_variables(cx);
                    this.debug_eval_watches(cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn debug_fetch_variables(&mut self, cx: &mut Context<Self>) {
        let Some(session) = self.state.debug.current else { return };
        for reference in self.state.debug.take_wanted() {
            let call = request(&self.services, session, "variables", json!({"variablesReference": reference}));
            cx.spawn(async move |this, cx| {
                let answer = call.await;
                let _ = this.update(cx, |this, cx| {
                    match answer {
                        Ok(v) => this.state.debug.set_children(reference, &v),
                        Err(_) => this.state.debug.children_failed(reference),
                    }
                    this.debug_fetch_variables(cx);
                    cx.notify();
                });
            })
            .detach();
        }
    }

    pub fn debug_toggle_variable(&mut self, key: &str, cx: &mut Context<Self>) {
        self.state.debug.toggle_expanded(key);
        self.debug_fetch_variables(cx);
        cx.notify();
    }

    fn debug_eval_watches(&mut self, cx: &mut Context<Self>) {
        let (Some(session), Some(frame)) = (self.state.debug.current, self.state.debug.frame.as_ref().map(|f| f.id)) else { return };
        for expr in self.state.debug.watches.clone() {
            let call = request(&self.services, session, "evaluate", json!({"expression": expr, "frameId": frame, "context": "watch"}));
            cx.spawn(async move |this, cx| {
                let answer = call.await;
                let _ = this.update(cx, |this, cx| {
                    this.state.debug.set_watch_result(&expr, answer.as_ref().map_err(Clone::clone));
                    cx.notify();
                });
            })
            .detach();
        }
    }

    pub fn debug_add_watch(&mut self, cx: &mut Context<Self>) {
        let expr = self.state.debug.watch_input.text();
        if self.state.debug.add_watch(&expr) {
            self.state.debug.watch_input = Default::default();
            self.persist_debug(cx);
            self.debug_eval_watches(cx);
        }
        cx.notify();
    }

    pub fn debug_remove_watch(&mut self, i: usize, cx: &mut Context<Self>) {
        self.state.debug.remove_watch(i);
        self.persist_debug(cx);
        cx.notify();
    }

    /// Evaluate the Debug Console input in the paused frame (or globally when running).
    pub fn debug_evaluate(&mut self, cx: &mut Context<Self>) {
        let expr = self.state.debug.repl_input.text();
        if expr.trim().is_empty() {
            return;
        }
        self.state.debug.repl_input = Default::default();
        self.state.debug.console.push(&format!("> {expr}\n"), ConsoleKind::Input);
        let Some(session) = self.state.debug.current else {
            self.state.debug.console.push("No debug session is running.\n", ConsoleKind::Err);
            cx.notify();
            return;
        };
        let mut args = json!({"expression": expr, "context": "repl"});
        if let Some(f) = &self.state.debug.frame {
            args["frameId"] = json!(f.id);
        }
        let call = request(&self.services, session, "evaluate", args);
        cx.spawn(async move |this, cx| {
            let answer = call.await;
            let _ = this.update(cx, |this, cx| {
                match answer {
                    Ok(v) => this.state.debug.console.push(&format!("{}\n", v["result"].as_str().map_or_else(|| v["result"].to_string(), String::from)), ConsoleKind::Out),
                    Err(e) => this.state.debug.console.push(&format!("{e}\n"), ConsoleKind::Err),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn debug_add_function_breakpoint(&mut self, cx: &mut Context<Self>) {
        let name = self.state.debug.function_input.text();
        if self.state.debug.add_function_breakpoint(&name) {
            self.state.debug.function_input = Default::default();
            self.function_breakpoints_changed(cx);
        }
        cx.notify();
    }

    fn function_breakpoints_changed(&mut self, cx: &mut Context<Self>) {
        let wire = self.state.debug.function_wire();
        self.debug_call(self.services.call("debug:setFunctionBreakpoints", vec![wire]), cx);
        self.persist_debug(cx);
        cx.notify();
    }

    fn create_launch_json(&mut self, cx: &mut Context<Self>) {
        let Some(folder) = self.state.explorer.root.clone() else { return };
        let lang = self.state.doc().map_or("Python", |d| d.doc.language.name());
        let text = crate::debug::launch_file_for(lang);
        let dir = Path::new(&folder).join(".textmason");
        let file = dir.join("launch.json");
        let svc = self.services.clone();
        cx.spawn(async move |this, cx| {
            let made = async {
                svc.call("fs:mkdir", vec![json!(dir.to_string_lossy())]).await?;
                svc.call("fs:write", vec![json!(file.to_string_lossy()), json!(text), json!({"encoding": "utf8", "eol": "LF"})]).await
            }
            .await;
            let _ = this.update(cx, |this, cx| {
                match made {
                    Ok(_) => {
                        this.reload_launch(None, cx);
                        this.open_path(file, cx);
                    }
                    Err(e) => this.state.set_status(format!("Could not create launch.json: {e}"), true),
                }
                cx.notify();
            });
        })
        .detach();
    }

    // ---- drawing

    fn debug_field(&self, id: &'static str, f: DebugField, placeholder: &str, t: &Theme, cx: &mut Context<Self>) -> Stateful<Div> {
        field_view(self.state.debug.field(f), self.state.focus == Focus::Debug(f), placeholder, t).id(id).flex_1().min_w_0().on_click(cx.listener(move |this, _, w: &mut Window, cx| {
            this.state.focus = Focus::Debug(f);
            w.focus(&this.focus_handle, cx);
            cx.notify();
        }))
    }

    /// Continue/pause, step over/into/out, restart, stop (or Start when nothing runs).
    fn debug_toolbar(&self, prefix: &'static str, t: &Theme, cx: &mut Context<Self>) -> Div {
        let d = &self.state.debug;
        let tool = |id: (&'static str, &'static str), icon: &'static str, enabled: bool| {
            div()
                .id(SharedString::from(format!("{}-{}", id.0, id.1)))
                .w(px(24.))
                .h(px(22.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_sm()
                .when(enabled, |s| s.cursor_pointer().hover(|s| s.bg(hex(t.hover))))
                .child(svg().path(icon).size(px(16.)).text_color(if enabled { hex(t.fg) } else { hex(t.border) }))
        };
        let bar = div().flex().items_center().gap_1();
        if !d.is_running() {
            return bar.child(tool((prefix, "start"), "icons/debug-continue.svg", true).on_click(cx.listener(|this, _, _, cx| this.debug_continue(cx))));
        }
        let paused = d.stopped_thread().is_some();
        bar.child(if paused {
            tool((prefix, "continue"), "icons/debug-continue.svg", true).on_click(cx.listener(|this, _, _, cx| this.debug_step("continue", cx)))
        } else {
            tool((prefix, "pause"), "icons/debug-pause.svg", true).on_click(cx.listener(|this, _, _, cx| this.debug_pause(cx)))
        })
        .child(tool((prefix, "over"), "icons/debug-step-over.svg", paused).on_click(cx.listener(|this, _, _, cx| this.debug_step("next", cx))))
        .child(tool((prefix, "into"), "icons/debug-step-into.svg", paused).on_click(cx.listener(|this, _, _, cx| this.debug_step("stepIn", cx))))
        .child(tool((prefix, "out"), "icons/debug-step-out.svg", paused).on_click(cx.listener(|this, _, _, cx| this.debug_step("stepOut", cx))))
        .child(tool((prefix, "restart"), "icons/debug-restart.svg", true).on_click(cx.listener(|this, _, _, cx| this.debug_restart(cx))))
        .child(tool((prefix, "stop"), "icons/debug-stop.svg", true).on_click(cx.listener(|this, _, _, cx| this.debug_stop(cx))))
    }

    pub(super) fn debug_panel(&self, t: &Theme, cx: &mut Context<Self>) -> Div {
        let d = &self.state.debug;
        let section = |title: String| div().h(px(24.)).px_2().mt_1().flex().items_center().text_size(px(11.)).font_weight(gpui::FontWeight::BOLD).text_color(hex(t.muted)).child(title);
        let row = |id: SharedString| div().id(id).h(px(22.)).px_2().flex().items_center().gap_1().text_size(px(12.)).whitespace_nowrap().overflow_hidden().hover(|s| s.bg(hex(t.hover)));
        let muted = |text: String| div().px_3().py_1().text_size(px(12.)).text_color(hex(t.muted)).child(text);
        let mut body = div().id("debug-body").flex().flex_col().flex_1().min_h_0().overflow_y_scroll();

        // configurations
        body = body.child(section("CONFIGURATIONS".into()));
        if let Some(e) = &d.config_error {
            body = body.child(div().px_3().py_1().text_size(px(12.)).text_color(hex(t.error)).child(e.clone()));
        }
        let names = d.config_names();
        if names.is_empty() {
            body = body.child(muted(if self.state.explorer.root.is_some() { "No launch configurations.".into() } else { "No folder is open: F5 debugs the open file.".into() }));
            if self.state.explorer.root.is_some() {
                body = body.child(div().px_3().child(button("debug-create-launch", "Create launch.json", t).on_click(cx.listener(|this, _, _, cx| this.create_launch_json(cx)))));
            }
        }
        for (i, n) in names.into_iter().enumerate() {
            let last = n == d.last_config;
            let name = n.clone();
            body = body.child(
                row(SharedString::from(format!("debug-config-{i}")))
                    .cursor_pointer()
                    .child(svg().path("icons/debug-continue.svg").size(px(13.)).text_color(hex(t.accent)))
                    .child(div().when(last, |s| s.font_weight(gpui::FontWeight::BOLD)).child(SharedString::from(n)))
                    .on_click(cx.listener(move |this, _, _, cx| this.debug_start(Some(name.clone()), cx))),
            );
        }

        // variables
        body = body.child(section("VARIABLES".into()));
        let rows = d.variable_rows();
        if rows.is_empty() {
            body = body.child(muted(if d.is_running() { "Not paused.".into() } else { "Not debugging.".into() }));
        }
        for (i, r) in rows.into_iter().enumerate() {
            body = body.child(self.variable_row(i, r, t, cx));
        }

        // watch
        body = body.child(section("WATCH".into())).child(div().px_2().py_1().flex().child(self.debug_field("debug-watch-input", DebugField::Watch, "Add expression", t, cx)));
        for (i, w) in d.watches.iter().enumerate() {
            let value: AnyElement = match d.watch_results.get(w) {
                Some(Ok(v)) => div().text_color(hex(t.fg)).child(SharedString::from(v.clone())).into_any_element(),
                Some(Err(e)) => div().text_color(hex(t.error)).child(SharedString::from(e.clone())).into_any_element(),
                None => div().text_color(hex(t.muted)).child("not available").into_any_element(),
            };
            body = body.child(
                row(SharedString::from(format!("debug-watch-{i}")))
                    .child(div().text_color(hex(t.syntax.property)).child(SharedString::from(w.clone())))
                    .child(div().text_color(hex(t.muted)).child("="))
                    .child(div().flex_1().min_w_0().overflow_hidden().child(value))
                    .child(close_button(SharedString::from(format!("debug-watch-remove-{i}")), t).on_click(cx.listener(move |this, _, _, cx| this.debug_remove_watch(i, cx)))),
            );
        }

        // call stack
        body = body.child(section("CALL STACK".into()));
        if d.sessions.is_empty() {
            body = body.child(muted("Not debugging.".into()));
        }
        for s in &d.sessions {
            body = body.child(
                row(SharedString::from(format!("debug-session-{}", s.id)))
                    .child(svg().path("icons/debug.svg").size(px(13.)).text_color(hex(t.muted)))
                    .child(div().text_color(hex(t.fg)).child(SharedString::from(s.name.clone())))
                    .child(div().text_size(px(11.)).text_color(hex(t.muted)).child(SharedString::from(s.state.to_uppercase()))),
            );
            for (k, f) in s.frames.iter().enumerate() {
                let focused = d.frame.as_ref().is_some_and(|x| x.id == f.id) && d.current == Some(s.id);
                let file = f.path.as_deref().map(|p| Path::new(p).file_name().map_or(p.to_string(), |n| n.to_string_lossy().into_owned())).unwrap_or_default();
                let (sid, frame) = (s.id, f.clone());
                body = body.child(
                    row(SharedString::from(format!("debug-frame-{}-{k}", s.id)))
                        .pl(px(24.))
                        .cursor_pointer()
                        .when(focused, |r| r.bg(hex(t.selection)))
                        .child(div().text_color(hex(t.fg)).child(SharedString::from(f.name.clone())))
                        .child(div().text_size(px(11.)).text_color(hex(t.muted)).child(SharedString::from(format!("{file}:{}", f.line))))
                        .on_click(cx.listener(move |this, _, _, cx| this.debug_focus_frame(sid, frame.clone(), cx))),
                );
            }
        }

        // breakpoints
        body = body.child(section(format!("BREAKPOINTS ({})", d.breakpoints.count())));
        for (fi, f) in d.known_filters.iter().enumerate() {
            let on = d.exception_filters.as_ref().is_some_and(|l| l.contains(&f.0));
            let filter = f.0.clone();
            body = body.child(
                row(SharedString::from(format!("debug-filter-{fi}")))
                    .cursor_pointer()
                    .child(check(on, t))
                    .child(SharedString::from(f.1.clone()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let list = this.state.debug.toggle_filter(&filter);
                        drop(this.services.call("debug:setExceptionFilters", vec![json!(list)]));
                        this.persist_debug(cx);
                        cx.notify();
                    })),
            );
        }
        for (fi, f) in d.function_bps.iter().enumerate() {
            body = body.child(
                row(SharedString::from(format!("debug-fn-{fi}")))
                    .child(div().id(SharedString::from(format!("debug-fn-check-{fi}"))).cursor_pointer().child(check(f.enabled, t)).on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(b) = this.state.debug.function_bps.get_mut(fi) {
                            b.enabled = !b.enabled;
                        }
                        this.function_breakpoints_changed(cx);
                    })))
                    .child(div().flex_1().child(SharedString::from(format!("ƒ {}", f.name))))
                    .child(close_button(SharedString::from(format!("debug-fn-remove-{fi}")), t).on_click(cx.listener(move |this, _, _, cx| {
                        if fi < this.state.debug.function_bps.len() {
                            this.state.debug.function_bps.remove(fi);
                        }
                        this.function_breakpoints_changed(cx);
                    }))),
            );
        }
        let root = self.state.explorer.root.clone();
        let mut k = 0;
        for (path, list) in &d.breakpoints.by_file {
            let rel = crate::quick_open::relative(root.as_deref(), path);
            for b in list {
                k += 1;
                let (p1, p2, p3, line, enabled) = (path.clone(), path.clone(), path.clone(), b.line, b.enabled);
                let color = if !b.enabled { BREAKPOINT_DISABLED } else if b.verified == Some(false) { BREAKPOINT_UNVERIFIED } else { BREAKPOINT };
                body = body.child(
                    row(SharedString::from(format!("debug-bp-{k}")))
                        .child(div().id(SharedString::from(format!("debug-bp-check-{k}"))).cursor_pointer().child(check(enabled, t)).on_click(cx.listener(move |this, _, _, cx| {
                            let key = this.state.debug.breakpoints.set_enabled(&p1, line, !enabled);
                            this.breakpoints_changed(&key, cx);
                        })))
                        .child(div().size(px(8.)).rounded_full().bg(hex(color)))
                        .child(
                            div()
                                .id(SharedString::from(format!("debug-bp-open-{k}")))
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .cursor_pointer()
                                .child(SharedString::from(format!("{rel}:{line}")))
                                .on_click(cx.listener(move |this, _, _, cx| this.open_at(PathBuf::from(&p2), line - 1, 0, 0, cx))),
                        )
                        .child(close_button(SharedString::from(format!("debug-bp-remove-{k}")), t).on_click(cx.listener(move |this, _, _, cx| {
                            let key = this.state.debug.breakpoints.remove(&p3, line);
                            this.breakpoints_changed(&key, cx);
                        }))),
                );
            }
        }
        body = body.child(div().px_2().py_1().flex().child(self.debug_field("debug-fn-input", DebugField::FunctionBreakpoint, "Add function breakpoint", t, cx)));

        let header = div()
            .h(px(32.))
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .px_3()
            .text_size(px(11.))
            .text_color(hex(t.muted))
            .child("RUN AND DEBUG")
            .child(self.debug_toolbar("debug-view", t, cx));
        div().flex().flex_col().flex_1().min_h_0().child(header).child(body)
    }

    fn variable_row(&self, i: usize, r: VarRow, t: &Theme, cx: &mut Context<Self>) -> Stateful<Div> {
        let chevron: AnyElement = if r.reference > 0 {
            svg().path(if r.expanded { "icons/chevron-down.svg" } else { "icons/chevron-right.svg" }).size(px(12.)).text_color(hex(t.muted)).into_any_element()
        } else {
            div().w(px(12.)).into_any_element()
        };
        let key = r.key.clone();
        let mut el = div()
            .id(SharedString::from(format!("debug-var-{i}")))
            .h(px(22.))
            .pl(px(8. + 12. * r.depth as f32))
            .pr_2()
            .flex()
            .items_center()
            .gap_1()
            .text_size(px(12.))
            .whitespace_nowrap()
            .overflow_hidden()
            .hover(|s| s.bg(hex(t.hover)))
            .child(chevron);
        if r.is_scope {
            el = el.child(div().font_weight(gpui::FontWeight::BOLD).child(SharedString::from(r.name)));
        } else {
            el = el.child(div().text_color(hex(t.syntax.property)).child(SharedString::from(r.name))).child(div().text_color(hex(t.muted)).child(":")).child(div().text_color(hex(t.fg)).child(SharedString::from(r.value)));
        }
        el.when(r.reference > 0, |el| el.cursor_pointer().on_click(cx.listener(move |this, _, _, cx| this.debug_toggle_variable(&key, cx))))
    }

    pub(super) fn debug_console(&self, t: &Theme, cx: &mut Context<Self>) -> Div {
        let count = self.state.debug.console.lines.len();
        let theme = *t;
        let header = div()
            .h(px(28.))
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .px_2()
            .border_b_1()
            .border_color(hex(t.border))
            .text_size(px(11.))
            .text_color(hex(t.muted))
            .child("DEBUG CONSOLE")
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(self.debug_toolbar("debug-console", t, cx))
                    .child(button("debug-console-clear", "Clear", t).on_click(cx.listener(|this, _, _, cx| {
                        this.state.debug.console.lines.clear();
                        cx.notify();
                    })))
                    .child(close_button("debug-console-close".into(), t).on_click(cx.listener(|this, _, _, cx| {
                        this.state.debug.console_open = false;
                        cx.notify();
                    }))),
            );
        let lines = uniform_list("debug-console-lines", count, cx.processor(move |this, range: Range<usize>, _w, _cx| {
            let lines = &this.state.debug.console.lines;
            (range.start.min(lines.len())..range.end.min(lines.len()))
                .map(|i| {
                    let l = &lines[i];
                    let color = match l.kind {
                        ConsoleKind::Err => theme.error,
                        ConsoleKind::Meta => theme.muted,
                        ConsoleKind::Input => theme.accent,
                        ConsoleKind::Out => theme.fg,
                    };
                    div().id(("console-line", i)).h(px(18.)).px_2().whitespace_nowrap().text_size(px(12.)).font_family(super::editor_element::mono_font().family).text_color(hex(color)).child(SharedString::from(l.text.clone()))
                })
                .collect::<Vec<_>>()
        }))
        .flex_1();
        div()
            .h(px(200.))
            .flex_none()
            .flex()
            .flex_col()
            .bg(hex(t.bg))
            .border_t_1()
            .border_color(hex(t.border))
            .child(header)
            .child(lines)
            .child(div().p_1().flex().child(self.debug_field("debug-repl", DebugField::Repl, "Evaluate expression", t, cx)))
    }
}

fn check(on: bool, t: &Theme) -> Div {
    div().size(px(12.)).flex_none().rounded_sm().border_1().border_color(hex(t.muted)).when(on, |s| s.bg(hex(t.accent)).border_color(hex(t.accent)))
}

fn close_button(id: SharedString, t: &Theme) -> Stateful<Div> {
    div().id(id).w(px(16.)).h(px(16.)).flex().flex_none().items_center().justify_center().rounded_sm().cursor_pointer().hover(|s| s.bg(hex(t.hover))).child(svg().path("icons/close.svg").size(px(11.)).text_color(hex(t.muted)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::Document;

    #[test]
    fn gutter_marks_follow_the_active_file() {
        let mut s = State::new(vec![]);
        assert_eq!(gutter_marks(&s, 0..10), GutterMarks::default());
        s.add(Document::open(PathBuf::from("/w/a.py"), "a\nb\nc\n", "utf8".into(), false, "LF"));
        s.debug.breakpoints.toggle("/w/a.py", 2);
        s.debug.breakpoints.toggle("/w/a.py", 3);
        s.debug.breakpoints.set_enabled("/w/a.py", 3, false);
        s.debug.breakpoints.toggle("/w/a.py", 40);
        s.debug.breakpoints.toggle("/w/b.py", 1);
        s.debug.breakpoints.apply_verified("/w/a.py", &json!([{"verified": false}]));
        s.debug.focus_frame(1, Frame { id: 1, name: "m".into(), path: Some("/w/a.py".into()), line: 2, column: 1 });
        assert_eq!(gutter_marks(&s, 0..10), GutterMarks { breakpoints: vec![(1, BREAKPOINT_UNVERIFIED), (2, BREAKPOINT_DISABLED)], paused: Some(1) });
        s.debug.breakpoints.apply_verified("/w/a.py", &json!([{"verified": true}]));
        assert_eq!(gutter_marks(&s, 1..2).breakpoints, vec![(1, BREAKPOINT)]);
        assert_ne!(paused_line_color(&Theme::dark()), paused_line_color(&Theme::light()));
        assert_eq!(paused_mark_color(), PAUSED_MARK);
    }

    #[test]
    fn the_breakpoint_dot_sits_between_numbers_and_text() {
        let b = breakpoint_dot(px(0.), px(50.), px(100.), px(20.), px(8.));
        assert!(b.right() < px(50.) && b.left() > px(30.));
        assert_eq!(b.size.width, px(12.));
        assert_eq!(b.top(), px(104.));
        assert_eq!(breakpoint_dot(px(45.), px(50.), px(0.), px(20.), px(8.)).left(), px(45.), "never left of the editor");
    }
}
