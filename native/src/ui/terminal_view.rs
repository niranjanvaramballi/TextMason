//! The integrated terminal panel: tabs over tm-term's `pty:*` channels, drawn by a custom element that shapes only
//! the visible rows of our own emulator ([`crate::terminal`]). Keys reach the shell through a keystroke interceptor
//! (so the editor's bindings do not fire while the terminal has focus), typed text through the input handler.
use super::editor_element::{hex, mono_font};
use super::quick_pick::PickItem;
use super::text_input::FocusInput;
use super::workbench::Workbench;
use crate::services::Services;
use crate::terminal::emulator::{self, Cell, Color, Point as GridPoint, Selection};
use crate::terminal::links;
use crate::terminal::keys::{classify, paste_bytes, Key, KeyAction};
use crate::terminal::panel::Panel;
use crate::theme::Theme;
use futures::channel::mpsc::{unbounded, UnboundedSender};
use futures::StreamExt;
use gpui::prelude::*;
use gpui::{
    div, fill, point, px, relative, size, App, Bounds, ClipboardItem, Context, ElementId, Entity, FocusHandle, Focusable, FontStyle, FontWeight, GlobalElementId, Hsla, InspectorElementId,
    Keystroke, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, ScrollEvent, SharedString, StrikethroughStyle, Style, Subscription, Task, TextAlign, TextRun, UTF16Selection,
    UnderlineStyle, Window,
};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::ops::Range;
use std::path::PathBuf;

pub const CONTEXT: &str = "Terminal";
const FONT_SIZE: f32 = 13.0;
const CELL_HEIGHT: f32 = 18.0;
const PANEL_HEIGHT: f32 = 260.0;
const MIN_HEIGHT: f32 = 80.0;
/// Left for the editor above the panel.
const MIN_ABOVE: f32 = 160.0;

/// ---- Remote terminals share the panel. tm-remote numbers its shells independently of tm-term, so in the panel
/// their ids carry this bit; [`route`] turns a panel id back into the service's channel and id.
const REMOTE: u64 = 1 << 62;

/// A terminal that tm-remote provides.
pub enum RemoteShell {
    /// On an SFTP (SSH) connection.
    Ssh(u64),
    /// In a local container: an entry of `remote:containers`.
    Container(Value),
}

impl RemoteShell {
    fn call(self, cols: usize, rows: usize) -> (&'static str, Vec<Value>) {
        match self {
            RemoteShell::Ssh(conn) => ("remote:shell", vec![json!(conn), json!({ "cols": cols, "rows": rows })]),
            RemoteShell::Container(c) => ("remote:containerShell", vec![json!({ "engine": c["engine"], "id": c["id"], "name": c["name"], "cols": cols, "rows": rows })]),
        }
    }
}

/// The channel and the service's own id for an operation ("write", "ack", "resize", "kill") on a panel terminal.
fn route(op: &str, panel_id: u64) -> (String, u64) {
    if panel_id & REMOTE == 0 {
        return (format!("pty:{op}"), panel_id);
    }
    let mut name = op.to_string();
    if let Some(first) = name.get_mut(0..1) {
        first.make_ascii_uppercase();
    }
    (format!("remote:shell{name}"), panel_id & !REMOTE)
}

/// Grid geometry of the last painted frame, for mouse hit-testing and IME placement.
#[derive(Clone, Copy, Debug)]
pub struct TermLayout {
    pub origin: gpui::Point<Pixels>,
    pub cell: gpui::Size<Pixels>,
    pub cols: usize,
    pub rows: usize,
    pub first_line: u64,
}

impl TermLayout {
    /// The cell under a point, and the nearest cell boundary (for selection ends).
    fn hit(&self, p: gpui::Point<Pixels>) -> (GridPoint, GridPoint) {
        let x = ((p.x - self.origin.x) / self.cell.width).max(0.0);
        let y = ((p.y - self.origin.y) / self.cell.height).max(0.0);
        let row = (y as usize).min(self.rows.saturating_sub(1));
        let line = self.first_line + row as u64;
        (GridPoint { line, col: (x as usize).min(self.cols.saturating_sub(1)) }, GridPoint { line, col: (x.round() as usize).min(self.cols) })
    }
}

/// A file location under the pointer. It is a link only once its file has been found.
#[derive(Clone, Debug, PartialEq)]
pub struct HoverLink {
    tab: u64,
    line: u64,
    cols: Range<usize>,
    /// Line and column in the file, from 1.
    at: (usize, usize),
    pub path: Option<PathBuf>,
}

/// The user clicked a file location: open it (line and column from 1).
pub struct OpenLocation(pub PathBuf, pub usize, pub usize);

impl gpui::EventEmitter<OpenLocation> for TerminalView {}

pub struct TerminalView {
    pub services: Services,
    pub panel: Panel,
    pub focus_handle: FocusHandle,
    workbench_focus: FocusHandle,
    pub theme: Theme,
    pub layout: Option<TermLayout>,
    pub error: Option<String>,
    pub height: f32,
    /// While the panel's upper edge is dragged: where the pointer and the height were at the start.
    sizing: Option<(Pixels, f32)>,
    pub link: Option<HoverLink>,
    /// The folder each shell was started in.
    started_in: HashMap<u64, String>,
    /// Text an input method is still composing, shown at the cursor.
    pub marked: String,
    selecting: bool,
    scroll_rest: f32,
    writes: UnboundedSender<(u64, Vec<u8>)>,
    _writer: Task<()>,
    _intercept: Subscription,
}

impl TerminalView {
    pub fn new(services: Services, workbench_focus: FocusHandle, theme: Theme, cx: &mut Context<Self>) -> Self {
        let mut panel = Panel::default();
        panel.scrollback = Panel::scrollback_setting(&tm_files::settings(services.host())["terminal.scrollback"]);
        // writes go out one at a time, in order: two keystrokes must never race each other to the shell
        let (writes, mut queue) = unbounded::<(u64, Vec<u8>)>();
        let svc = services.clone();
        let writer = cx.background_spawn(async move {
            while let Some((id, bytes)) = queue.next().await {
                let (channel, id) = route("write", id);
                let _ = svc.call(&channel, vec![json!(id), json!(String::from_utf8_lossy(&bytes))]).await;
            }
        });
        let view = cx.entity().downgrade();
        let intercept = cx.intercept_keystrokes(move |e, window, cx| {
            if !e.context_stack.iter().any(|c| c.contains(CONTEXT)) {
                return;
            }
            let handled = view.update(cx, |t, cx| t.on_keystroke(&e.keystroke, window, cx)).unwrap_or(false);
            if handled {
                cx.stop_propagation();
            }
        });
        Self {
            services,
            panel,
            focus_handle: cx.focus_handle(),
            workbench_focus,
            theme,
            layout: None,
            error: None,
            height: PANEL_HEIGHT,
            sizing: None,
            link: None,
            started_in: HashMap::new(),
            marked: String::new(),
            selecting: false,
            scroll_rest: 0.0,
            writes,
            _writer: writer,
            _intercept: intercept,
        }
    }

    fn grid_size(&self) -> (usize, usize) {
        self.layout.map_or((80, 12), |l| (l.cols.max(2), l.rows.max(1)))
    }

    /// Start a shell in a new tab (`folder` is the open workspace folder, the default working directory).
    pub fn new_terminal(&mut self, folder: Option<String>, shell_id: Option<String>, cx: &mut Context<Self>) {
        let (cols, rows) = self.grid_size();
        self.panel.visible = true;
        self.panel.begin_create();
        let opts = json!({ "shellId": shell_id, "folder": folder, "cols": cols, "rows": rows });
        self.create("pty:create", vec![opts], (cols, rows), cx);
    }

    /// ---- a terminal on a remote server or in a container
    pub fn new_remote(&mut self, shell: RemoteShell, cx: &mut Context<Self>) {
        let (cols, rows) = self.grid_size();
        self.panel.visible = true;
        self.panel.begin_create();
        let (channel, args) = shell.call(cols, rows);
        self.create(channel, args, (cols, rows), cx);
    }

    fn create(&mut self, channel: &'static str, args: Vec<Value>, (cols, rows): (usize, usize), cx: &mut Context<Self>) {
        let svc = self.services.clone();
        let mark = if channel.starts_with("remote:") { REMOTE } else { 0 };
        cx.spawn(async move |this, cx| {
            let created = svc.call(channel, args).await;
            let _ = this.update(cx, |t, cx| {
                match created {
                    Ok(v) => match v["id"].as_u64().map(|id| id | mark) {
                        Some(id) => {
                            // the panel may have been hidden while the shell was starting: it stays hidden
                            let visible = t.panel.visible;
                            let reply = t.panel.add(id, v["shell"].as_str().or(v["title"].as_str()).unwrap_or("shell"), cols, rows);
                            t.panel.visible = visible;
                            if let (0, Some(cwd)) = (mark, v["cwd"].as_str()) {
                                t.started_in.insert(id, cwd.into());
                            }
                            t.send(id, reply);
                            t.error = None;
                        }
                        None => t.error = Some("The terminal service gave no terminal id".into()),
                    },
                    Err(e) => t.error = Some(e),
                }
                t.panel.end_create();
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn kill_active(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.panel.active_tab().map(|t| t.id) {
            if let Some(tab) = self.panel.remove(id) {
                self.started_in.remove(&id);
                if !tab.exited {
                    let (channel, id) = route("kill", id);
                    drop(self.services.call(&channel, vec![json!(id)]));
                }
            }
        }
        cx.notify();
    }

    pub fn clear_active(&mut self, cx: &mut Context<Self>) {
        if let Some(t) = self.panel.active_tab_mut() {
            t.term.clear();
        }
        cx.notify();
    }

    fn send(&self, id: u64, bytes: Vec<u8>) {
        if !bytes.is_empty() {
            let _ = self.writes.unbounded_send((id, bytes));
        }
    }

    /// Input from the user to the active shell; the view jumps back to the newest output.
    pub fn input(&mut self, bytes: Vec<u8>, cx: &mut Context<Self>) {
        let Some(tab) = self.panel.active_tab_mut().filter(|t| !t.exited) else { return };
        tab.term.display_offset = 0;
        tab.term.selection = None;
        let id = tab.id;
        self.send(id, bytes);
        cx.notify();
    }

    pub fn on_event(&mut self, channel: &str, payload: &Value, cx: &mut Context<Self>) {
        let mark = if channel.starts_with("remote:") { REMOTE } else { 0 };
        let Some(id) = payload["id"].as_u64().map(|id| id | mark) else { return };
        match channel {
            "pty:data" | "remote:data" => {
                let f = self.panel.on_data(id, payload["data"].as_str().unwrap_or(""));
                let (channel, service_id) = route("ack", id);
                drop(self.services.call(&channel, vec![json!(service_id), json!(f.ack)]));
                self.send(id, f.reply);
            }
            "pty:exit" | "remote:exit" => self.panel.on_exit(id, payload["code"].as_i64(), payload["signal"].as_i64()),
            _ => return,
        }
        cx.notify();
    }

    pub fn copy(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(text) = self.panel.active_tab().and_then(|t| t.term.selection_text()) else { return false };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        true
    }

    pub fn paste(&mut self, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) else { return };
        let bracketed = self.panel.active_tab().is_some_and(|t| t.term.modes.bracketed_paste);
        self.input(paste_bytes(&text, bracketed), cx);
    }

    /// A keystroke while the terminal has focus. Returns true when the terminal used it.
    pub fn on_keystroke(&mut self, ks: &Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let m = ks.modifiers;
        // the input method gets Enter, Backspace and the arrows while it is composing
        if !self.marked.is_empty() && !m.control && !m.alt && !m.platform {
            return false;
        }
        let key = Key { key: &ks.key, key_char: ks.key_char.as_deref(), ctrl: m.control, alt: m.alt, shift: m.shift, platform: m.platform };
        let app_cursor = self.panel.active_tab().is_some_and(|t| t.term.modes.app_cursor);
        match classify(&key, cfg!(target_os = "macos"), cfg!(windows), app_cursor) {
            KeyAction::Send(bytes) => self.input(bytes, cx),
            KeyAction::Copy => {
                self.copy(cx);
            }
            KeyAction::Paste => self.paste(cx),
            KeyAction::CopyOrInterrupt => {
                if self.copy(cx) {
                    if let Some(t) = self.panel.active_tab_mut() {
                        t.term.selection = None;
                    }
                    cx.notify();
                } else {
                    self.input(vec![3], cx);
                }
            }
            KeyAction::Clear => self.clear_active(cx),
            KeyAction::PassThrough => {
                // the workbench's command runs next and its fields (palette, editor) take the keyboard from here;
                // the panel's own toggles decide about focus themselves
                if ks.key != "`" {
                    window.focus(&self.workbench_focus, cx);
                }
                return false;
            }
            KeyAction::Text => return false,
        }
        true
    }

    // ---- mouse

    fn mouse_down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle, cx);
        let Some(l) = self.layout else { return };
        let (cell, edge) = l.hit(e.position);
        let Some(t) = self.panel.active_tab_mut() else { return };
        t.term.selection = match (e.click_count, t.term.selection) {
            (2, _) => Some(t.term.word_at(cell)),
            (n, _) if n >= 3 => Some(Selection { anchor: GridPoint { line: cell.line, col: 0 }, head: GridPoint { line: cell.line, col: l.cols } }),
            (_, Some(s)) if e.modifiers.shift => Some(Selection { head: edge, ..s }),
            _ => Some(Selection { anchor: edge, head: edge }),
        };
        self.selecting = true;
        cx.notify();
    }

    fn mouse_move(&mut self, e: &MouseMoveEvent, cx: &mut Context<Self>) {
        if e.pressed_button.is_none() {
            return self.hover(e.position, cx);
        }
        if !self.selecting || e.pressed_button != Some(MouseButton::Left) {
            return;
        }
        let Some(l) = self.layout else { return };
        let (_, edge) = l.hit(e.position);
        if let Some(s) = self.panel.active_tab_mut().and_then(|t| t.term.selection.as_mut()) {
            s.head = edge;
            cx.notify();
        }
    }

    fn mouse_up(&mut self, e: &MouseUpEvent, cx: &mut Context<Self>) {
        self.selecting = false;
        let mut clicked = false;
        if let Some(t) = self.panel.active_tab_mut() {
            if t.term.selection.is_some_and(|s| s.anchor == s.head) {
                t.term.selection = None;
                clicked = !e.modifiers.shift;
            }
        }
        if clicked {
            let under = self.layout.map(|l| l.hit(e.position).0);
            if let Some(HoverLink { path: Some(p), at, .. }) = self.link.as_ref().filter(|l| under.is_some_and(|c| c.line == l.line && l.cols.contains(&c.col))) {
                cx.emit(OpenLocation(p.clone(), at.0, at.1));
            }
        }
        cx.notify();
    }

    /// The file location in a cell of the active terminal, with its name as it is written there.
    fn location_at(&self, cell: GridPoint) -> Option<(HoverLink, String)> {
        // the files of a remote shell are not on this computer
        let tab = self.panel.active_tab().filter(|t| t.id & REMOTE == 0)?;
        let (_, row) = tab.term.visible().find(|(line, _)| *line == cell.line)?;
        let (cols, text): (Vec<usize>, String) = row.cells.iter().enumerate().filter(|(_, c)| c.flags & emulator::SPACER == 0).map(|(x, c)| (x, c.c)).unzip();
        links::find(&text).into_iter().find_map(|l| {
            let end = cols.get(l.range.end).copied().unwrap_or(row.cells.len());
            let cols = *cols.get(l.range.start)?..end;
            cols.contains(&cell.col).then(|| (HoverLink { tab: tab.id, line: cell.line, cols, at: (l.line, l.column), path: None }, l.file))
        })
    }

    /// Find the file under the pointer: relative names count from the folder the shell announced (OSC 7), the one it
    /// is in now, or the one it was started in.
    fn hover(&mut self, at: gpui::Point<Pixels>, cx: &mut Context<Self>) {
        let found = self.layout.and_then(|l| self.location_at(l.hit(at).0));
        let Some((link, file)) = found else {
            if self.link.take().is_some() {
                cx.notify();
            }
            return;
        };
        if self.link.as_ref().is_some_and(|l| (l.tab, l.line, &l.cols, l.at) == (link.tab, link.line, &link.cols, link.at)) {
            return;
        }
        self.link = Some(link.clone());
        cx.notify();
        let tab = self.panel.active_tab();
        let (announced, exited) = (tab.and_then(|t| t.term.cwd.clone()), tab.is_none_or(|t| t.exited));
        let (started, svc) = (self.started_in.get(&link.tab).cloned(), self.services.clone());
        cx.spawn(async move |this, cx| {
            let now = if exited { None } else { svc.call("pty:cwd", vec![json!(link.tab)]).await.ok().and_then(|v| v.as_str().map(String::from)) };
            let home = std::env::home_dir().map(|h| h.to_string_lossy().into_owned());
            let mut folders: Vec<Option<String>> = [announced, now, started].into_iter().filter(Option::is_some).collect();
            // absolute names need no folder
            folders.push(None);
            for cwd in folders {
                let Some(p) = links::resolve(&file, cwd.as_deref(), home.as_deref(), cfg!(windows)) else { continue };
                let st = svc.call("fs:stat", vec![json!(p)]).await.unwrap_or(Value::Null);
                if st["exists"] == true && st["isDir"] != true {
                    let _ = this.update(cx, |t, cx| {
                        if let Some(l) = t.link.as_mut().filter(|l| **l == link) {
                            l.path = Some(PathBuf::from(p));
                            cx.notify();
                        }
                    });
                    return;
                }
            }
        })
        .detach();
    }

    /// The most the panel can take of a window.
    fn max_height(window_height: Pixels) -> f32 {
        (window_height / px(1.) - MIN_ABOVE).max(MIN_HEIGHT)
    }

    /// A height from the last session.
    pub(super) fn set_height(&mut self, height: f32) {
        self.height = height.max(MIN_HEIGHT);
    }

    /// The upper edge of the panel is being dragged.
    fn drag_edge(&mut self, y: Pixels, window_height: Pixels, cx: &mut Context<Self>) {
        if let Some((from, height)) = self.sizing {
            self.height = (height + (from - y) / px(1.)).clamp(MIN_HEIGHT, Self::max_height(window_height));
            cx.notify();
        }
    }

    fn scroll(&mut self, e: &ScrollEvent, cx: &mut Context<Self>) {
        let ch = px(CELL_HEIGHT);
        let lines = e.delta.pixel_delta(ch).y / ch + self.scroll_rest;
        let whole = lines.trunc();
        self.scroll_rest = lines - whole;
        let Some(t) = self.panel.active_tab_mut() else { return };
        if whole == 0.0 {
            return;
        }
        if t.term.alt_screen() {
            // full-screen programs (less, vim) scroll with the arrow keys, like xterm's alternate scroll mode
            let seq: &[u8] = match (whole > 0.0, t.term.modes.app_cursor) {
                (true, true) => b"\x1bOA",
                (true, false) => b"\x1b[A",
                (false, true) => b"\x1bOB",
                (false, false) => b"\x1b[B",
            };
            let bytes = seq.repeat(whole.abs() as usize);
            let id = t.id;
            self.send(id, bytes);
        } else {
            t.term.scroll_view(whole as isize);
        }
        cx.notify();
    }

    /// The painted grid size; every tab follows it (tm-term is told about the change).
    fn set_layout(&mut self, l: TermLayout, cx: &mut Context<Self>) {
        self.layout = Some(l);
        let mut changed = false;
        for t in self.panel.tabs.iter_mut() {
            if (t.term.cols(), t.term.rows()) != (l.cols, l.rows) {
                t.term.resize(l.cols, l.rows);
                if !t.exited {
                    let (channel, id) = route("resize", t.id);
                    drop(self.services.call(&channel, vec![json!(id), json!(l.cols), json!(l.rows)]));
                }
                changed = true;
            }
        }
        if changed {
            cx.notify();
        }
    }

    fn header(&self, t: &Theme, cx: &mut Context<Self>) -> gpui::Div {
        let tabs = self.panel.tabs.iter().enumerate().map(|(i, tab)| {
            let active = self.panel.active == Some(i);
            div()
                .id(("term-tab", i))
                .px_2()
                .h(px(22.))
                .flex()
                .items_center()
                .rounded_sm()
                .text_size(px(12.))
                .text_color(if active { hex(t.fg) } else { hex(t.muted) })
                .when(active, |d| d.bg(hex(t.hover)))
                .cursor_pointer()
                .child(SharedString::from(tab.label(i)))
                .on_click(cx.listener(move |this, _, w, cx| {
                    this.panel.activate(i);
                    w.focus(&this.focus_handle, cx);
                    cx.notify();
                }))
        });
        let tool = |id: &'static str, label: &'static str| {
            div().id(id).debug_selector(|| id.into()).px_2().h(px(22.)).flex().items_center().rounded_sm().text_color(hex(t.muted)).cursor_pointer().hover(|s| s.bg(hex(t.hover))).child(label)
        };
        div()
            .h(px(30.))
            .flex_none()
            .flex()
            .items_center()
            .gap_1()
            .px_2()
            .border_b_1()
            .border_color(hex(t.border))
            .child(div().text_size(px(11.)).text_color(hex(t.muted)).pr_2().child("TERMINAL"))
            .children(tabs)
            .child(div().flex_1())
            .when_some(self.error.clone(), |d, e| d.child(div().text_size(px(11.)).text_color(hex(t.error)).child(e)))
            .child(tool("term-new", "+").on_click(cx.listener(|this, _, w, cx| {
                this.new_terminal(None, None, cx);
                w.focus(&this.focus_handle, cx);
            })))
            .child(tool("term-shells", "▾").on_click(|_, w, cx| w.dispatch_action(Box::new(super::actions::NewTerminalWithShell), cx)))
            .child(tool("term-kill", "Kill").on_click(cx.listener(|this, _, w, cx| {
                this.kill_active(cx);
                if this.panel.tabs.is_empty() {
                    w.focus(&this.workbench_focus, cx);
                }
            })))
            .child(tool("term-hide", "×").on_click(cx.listener(|this, _, w, cx| {
                this.panel.visible = false;
                w.focus(&this.workbench_focus, cx);
                cx.notify();
            })))
    }
}

impl Focusable for TerminalView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for TerminalView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        // the window can be smaller than when the height was chosen
        let height = self.height.min(Self::max_height(window.viewport_size().height));
        let body = div()
            .id("terminal-body")
            .key_context(CONTEXT)
            .track_focus(&self.focus_handle)
            .flex_1()
            .min_h_0()
            .flex()
            .px_1()
            .bg(hex(t.bg))
            .cursor(if self.link.as_ref().is_some_and(|l| l.path.is_some()) { gpui::CursorStyle::PointingHand } else { gpui::CursorStyle::IBeam })
            .on_mouse_down(MouseButton::Left, cx.listener(|this, e: &MouseDownEvent, w, cx| this.mouse_down(e, w, cx)))
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| this.mouse_move(e, cx)))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, e: &MouseUpEvent, _, cx| this.mouse_up(e, cx)))
            .on_scroll(cx.listener(|this, e: &ScrollEvent, _, cx| this.scroll(e, cx)))
            .child(FocusInput { view: cx.entity(), focus: self.focus_handle.clone() })
            .child(TerminalElement { view: cx.entity() });
        let edge = div().id("terminal-edge").debug_selector(|| "terminal-edge".into()).absolute().top(px(-2.)).left_0().w_full().h(px(5.)).cursor(gpui::CursorStyle::ResizeUpDown).on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                this.sizing = Some((e.position.y, height));
                cx.stop_propagation();
            }),
        );
        div().debug_selector(|| "terminal-panel".into()).relative().h(px(height)).flex_none().flex().flex_col().border_t_1().border_color(hex(t.border)).bg(hex(t.bg)).child(self.header(&t, cx)).child(body).child(edge)
    }
}

impl gpui::EntityInputHandler for TerminalView {
    fn text_for_range(&mut self, _: Range<usize>, _: &mut Option<Range<usize>>, _: &mut Window, _: &mut Context<Self>) -> Option<String> {
        None
    }
    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        Some(UTF16Selection { range: 0..0, reversed: false })
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        (!self.marked.is_empty()).then(|| 0..self.marked.encode_utf16().count())
    }
    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.marked.clear();
        cx.notify();
    }
    fn replace_text_in_range(&mut self, _: Option<Range<usize>>, text: &str, _: &mut Window, cx: &mut Context<Self>) {
        self.marked.clear();
        self.input(text.as_bytes().to_vec(), cx);
    }
    /// Text that is still being composed is only shown; the shell gets it once it is committed.
    fn replace_and_mark_text_in_range(&mut self, _: Option<Range<usize>>, text: &str, _: Option<Range<usize>>, _: &mut Window, cx: &mut Context<Self>) {
        self.marked = text.replace(char::is_control, "");
        cx.notify();
    }
    fn bounds_for_range(&mut self, _: Range<usize>, _: Bounds<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<Bounds<Pixels>> {
        let l = self.layout?;
        let (r, c) = self.panel.active_tab()?.term.cursor();
        Some(Bounds::new(point(l.origin.x + l.cell.width * c as f32, l.origin.y + l.cell.height * r as f32), l.cell))
    }
    fn character_index_for_point(&mut self, _: gpui::Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        None
    }
}

// ---- colours

const DARK: [u32; 16] = [0x1c1c1c, 0xd2453f, 0x3fb950, 0xd4b13a, 0x3d7fd6, 0xb75fc9, 0x2fb4c4, 0xd0d0d0, 0x707070, 0xf06a63, 0x5fd377, 0xf0d45c, 0x6aa5f2, 0xd88ae6, 0x5ad2e0, 0xf5f5f5];
const LIGHT: [u32; 16] = [0x1a1a1a, 0xc4302b, 0x1f8a3a, 0x9a7a00, 0x1f5fc0, 0x9c3ab0, 0x13879a, 0x6e6e6e, 0x5c5c5c, 0xdc4a44, 0x2ba64b, 0xb08e00, 0x3a76d4, 0xb553c8, 0x1ea2b6, 0x9a9a9a];

/// An xterm colour index as 0xRRGGBB: 16 theme colours, the 6×6×6 cube, then 24 greys.
pub fn indexed(i: u8, dark: bool) -> u32 {
    match i {
        0..=15 => if dark { DARK[i as usize] } else { LIGHT[i as usize] },
        16..=231 => {
            let n = i - 16;
            let level = |v: u8| if v == 0 { 0 } else { 55 + 40 * v as u32 };
            (level(n / 36) << 16) | (level(n / 6 % 6) << 8) | level(n % 6)
        }
        _ => {
            let g = 8 + 10 * (i as u32 - 232);
            (g << 16) | (g << 8) | g
        }
    }
}

/// Foreground and background of a cell after bold brightening, inverse, hidden and selection.
pub fn cell_colors(c: &Cell, selected: bool, t: &Theme) -> (u32, u32) {
    let resolve = |col: Color, default: u32, bold: bool| match col {
        Color::Default => default,
        Color::Indexed(i) if bold && i < 8 => indexed(i + 8, t.dark),
        Color::Indexed(i) => indexed(i, t.dark),
        Color::Rgb(r, g, b) => ((r as u32) << 16) | ((g as u32) << 8) | b as u32,
    };
    let mut fg = resolve(c.fg, t.fg, c.flags & emulator::BOLD != 0);
    let mut bg = resolve(c.bg, t.bg, false);
    if c.flags & emulator::INVERSE != 0 {
        std::mem::swap(&mut fg, &mut bg);
    }
    if c.flags & emulator::HIDDEN != 0 {
        fg = bg;
    }
    if selected {
        bg = t.selection;
    }
    (fg, bg)
}

// ---- the grid element

struct Segment {
    col: usize,
    cols: usize,
    text: String,
    fg: u32,
    bg: u32,
    flags: u16,
    wide: bool,
}

/// Cells of one row merged into runs that share colours and attributes; wide characters stand alone so every glyph
/// starts on its own cell boundary whatever the font's advance.
fn segments(cells: &[Cell], line: u64, sel: Option<Selection>, t: &Theme) -> Vec<Segment> {
    let mut out: Vec<Segment> = vec![];
    for (x, c) in cells.iter().enumerate() {
        if c.flags & emulator::SPACER != 0 {
            continue;
        }
        let (fg, bg) = cell_colors(c, sel.is_some_and(|s| s.contains(line, x)), t);
        let wide = c.flags & emulator::WIDE != 0;
        let style = c.flags & (emulator::BOLD | emulator::ITALIC | emulator::UNDERLINE | emulator::STRIKE | emulator::DIM);
        match out.last_mut() {
            Some(s) if !wide && !s.wide && s.fg == fg && s.bg == bg && s.flags == style && s.col + s.cols == x => {
                s.text.push(c.c);
                s.cols += 1;
            }
            _ => out.push(Segment { col: x, cols: if wide { 2 } else { 1 }, text: c.c.to_string(), fg, bg, flags: style, wide }),
        }
    }
    out
}

pub struct Frame {
    quads: Vec<gpui::PaintQuad>,
    text: Vec<(gpui::Point<Pixels>, gpui::ShapedLine)>,
    cursor: Vec<gpui::PaintQuad>,
    composing: Option<(gpui::Point<Pixels>, gpui::ShapedLine)>,
    layout: TermLayout,
}

pub struct TerminalElement {
    view: Entity<TerminalView>,
}

impl gpui::Element for TerminalElement {
    type RequestLayoutState = ();
    type PrepaintState = Frame;

    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = relative(1.).into();
        style.flex_grow = 1.0;
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) -> Frame {
        let v = self.view.read(cx);
        let t = v.theme;
        let focused = v.focus_handle.is_focused(window);
        let font = mono_font();
        let font_size = px(FONT_SIZE);
        let ts = window.text_system().clone();
        let cw = ts.advance(ts.resolve_font(&font), font_size, '0').map(|s| s.width).unwrap_or(px(7.8));
        let ch = px(CELL_HEIGHT);
        let cols = ((bounds.size.width / cw).floor() as usize).max(2);
        let rows = ((bounds.size.height / ch).floor() as usize).max(1);
        let mut frame = Frame { quads: vec![fill(bounds, hex(t.bg))], text: vec![], cursor: vec![], composing: None, layout: TermLayout { origin: bounds.origin, cell: size(cw, ch), cols, rows, first_line: 0 } };
        let Some(tab) = v.panel.active_tab() else { return frame };
        let term = &tab.term;
        frame.layout.first_line = term.first_visible_line();
        let sel = term.selection;
        for (r, (line, row)) in term.visible().enumerate() {
            let top = bounds.top() + ch * r as f32;
            for s in segments(&row.cells, line, sel, &t) {
                let x = bounds.left() + cw * s.col as f32;
                if s.bg != t.bg {
                    frame.quads.push(fill(Bounds::new(point(x, top), size(cw * s.cols as f32, ch)), hex(s.bg)));
                }
                if s.text.trim().is_empty() && s.flags & (emulator::UNDERLINE | emulator::STRIKE) == 0 {
                    continue;
                }
                let mut color: Hsla = hex(s.fg);
                if s.flags & emulator::DIM != 0 {
                    color.a = 0.6;
                }
                let run = TextRun {
                    len: s.text.len(),
                    font: gpui::Font {
                        weight: if s.flags & emulator::BOLD != 0 { FontWeight::BOLD } else { FontWeight::NORMAL },
                        style: if s.flags & emulator::ITALIC != 0 { FontStyle::Italic } else { FontStyle::Normal },
                        ..font.clone()
                    },
                    color,
                    background_color: None,
                    underline: (s.flags & emulator::UNDERLINE != 0).then_some(UnderlineStyle { thickness: px(1.), color: Some(color), wavy: false }),
                    strikethrough: (s.flags & emulator::STRIKE != 0).then_some(StrikethroughStyle { thickness: px(1.), color: Some(color) }),
                };
                let shaped = ts.shape_line(SharedString::from(s.text), font_size, &[run], None);
                frame.text.push((point(x, top), shaped));
            }
        }
        if let Some(l) = v.link.as_ref().filter(|l| l.tab == tab.id && l.path.is_some() && l.line >= frame.layout.first_line) {
            let r = (l.line - frame.layout.first_line) as f32;
            if r < rows as f32 {
                let at = point(bounds.left() + cw * l.cols.start as f32, bounds.top() + ch * (r + 1.) - px(2.));
                frame.cursor.push(fill(Bounds::new(at, size(cw * l.cols.len() as f32, px(1.))), hex(t.syntax.link)));
            }
        }
        let (cr, cc) = term.cursor();
        if !v.marked.is_empty() && !tab.exited {
            let color = hex(t.fg);
            let run = TextRun { len: v.marked.len(), font: font.clone(), color, background_color: Some(hex(t.input_bg)), underline: Some(UnderlineStyle { thickness: px(1.), color: Some(color), wavy: false }), strikethrough: None };
            let shaped = ts.shape_line(SharedString::from(v.marked.clone()), font_size, &[run], None);
            // near the right edge it moves left, so that its end stays visible
            let x = (bounds.left() + cw * cc as f32).min(bounds.right() - shaped.width).max(bounds.left());
            frame.composing = Some((point(x, bounds.top() + ch * cr as f32), shaped));
            return frame;
        }
        if term.modes.cursor_visible && term.display_offset == 0 && !tab.exited {
            let wide = term.screen_row(cr).cells.get(cc).is_some_and(|c| c.flags & emulator::WIDE != 0);
            let b = Bounds::new(point(bounds.left() + cw * cc as f32, bounds.top() + ch * cr as f32), size(cw * if wide { 2.0 } else { 1.0 }, ch));
            let color = hex(t.cursor);
            if focused {
                let mut c = color;
                c.a = 0.7;
                frame.cursor.push(fill(b, c));
            } else {
                let w = px(1.);
                frame.cursor.extend([
                    fill(Bounds::new(b.origin, size(b.size.width, w)), color),
                    fill(Bounds::new(point(b.left(), b.bottom() - w), size(b.size.width, w)), color),
                    fill(Bounds::new(b.origin, size(w, b.size.height)), color),
                    fill(Bounds::new(point(b.right() - w, b.top()), size(w, b.size.height)), color),
                ]);
            }
        }
        frame
    }

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, _: &mut (), frame: &mut Frame, window: &mut Window, cx: &mut App) {
        window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
            for q in frame.quads.drain(..) {
                window.paint_quad(q);
            }
            for (origin, line) in frame.text.drain(..) {
                let _ = line.paint(origin, px(CELL_HEIGHT), TextAlign::Left, None, window, cx);
            }
            for q in frame.cursor.drain(..) {
                window.paint_quad(q);
            }
            if let Some((origin, line)) = frame.composing.take() {
                let size = size(line.width, px(CELL_HEIGHT));
                window.paint_quad(fill(Bounds::new(origin, size), hex(self.view.read(cx).theme.input_bg)));
                let _ = line.paint(origin, px(CELL_HEIGHT), TextAlign::Left, None, window, cx);
            }
        });
        // the pointer leaves the narrow edge at once while it is dragged
        if self.view.read(cx).sizing.is_some() {
            let view = self.view.clone();
            window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
                if phase == gpui::DispatchPhase::Capture && e.pressed_button == Some(MouseButton::Left) {
                    let height = window.viewport_size().height;
                    view.update(cx, |v, cx| v.drag_edge(e.position.y, height, cx));
                }
            });
            let view = self.view.clone();
            window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                if phase == gpui::DispatchPhase::Capture {
                    view.update(cx, |v, cx| {
                        v.sizing = None;
                        cx.notify();
                    });
                }
            });
        }
        let layout = frame.layout;
        self.view.update(cx, |v, cx| v.set_layout(layout, cx));
    }
}

// ---- workbench commands

impl Workbench {
    /// Ctrl+`: show the panel (starting a shell if there is none) and focus it; from the terminal, hide it.
    pub fn toggle_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let term = self.terminal.clone();
        let focused = term.read(cx).focus_handle.is_focused(window);
        let (visible, empty) = term.read_with(cx, |t, _| (t.panel.visible, t.panel.tabs.is_empty() && t.panel.creating == 0));
        if visible && focused {
            term.update(cx, |t, cx| {
                t.panel.visible = false;
                cx.notify();
            });
            window.focus(&self.focus_handle, cx);
        } else {
            if empty {
                let folder = self.state.explorer.root.clone();
                term.update(cx, |t, cx| t.new_terminal(folder, None, cx));
            }
            term.update(cx, |t, cx| {
                t.panel.visible = true;
                cx.notify();
            });
            let fh = term.read(cx).focus_handle.clone();
            window.focus(&fh, cx);
        }
        cx.notify();
    }

    pub fn new_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let folder = self.state.explorer.root.clone();
        self.terminal.update(cx, |t, cx| t.new_terminal(folder, None, cx));
        let fh = self.terminal.read(cx).focus_handle.clone();
        window.focus(&fh, cx);
        cx.notify();
    }

    pub fn new_terminal_with_shell(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.flow(cx, |f| async move {
            let info = match f.call("pty:info", vec![]).await {
                Ok(i) => i,
                Err(e) => {
                    f.fail(e);
                    return None;
                }
            };
            let text = |s: &Value, k: &str| s[k].as_str().unwrap_or_default().to_string();
            let shells = info["shells"].as_array().into_iter().flatten().map(|s| PickItem::new(text(s, "name"), text(s, "path"), s["id"].clone())).collect();
            let shell = f.pick("Select a shell for the new terminal", shells).await?.value.as_str()?.to_string();
            f.update(|w, cx| {
                let folder = w.state.explorer.root.clone();
                w.terminal.update(cx, |t, cx| t.new_terminal(folder, Some(shell), cx));
                w.in_window(cx, |w, window, cx| {
                    let fh = w.terminal.read(cx).focus_handle.clone();
                    window.focus(&fh, cx);
                });
            })
        });
    }

    pub fn kill_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let empty = self.terminal.update(cx, |t, cx| {
            t.kill_active(cx);
            t.panel.tabs.is_empty()
        });
        if empty {
            window.focus(&self.focus_handle, cx);
        }
        cx.notify();
    }

    pub fn clear_terminal(&mut self, cx: &mut Context<Self>) {
        self.terminal.update(cx, |t, cx| t.clear_active(cx));
    }

    /// The bottom panel, when it is showing.
    pub(crate) fn terminal_panel(&self, cx: &mut Context<Self>) -> Option<Entity<TerminalView>> {
        let theme = self.state.theme;
        self.terminal.update(cx, |t, _| t.theme = theme);
        self.terminal.read(cx).panel.visible.then(|| self.terminal.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palette_cube_and_greys() {
        assert_eq!(indexed(1, true), DARK[1]);
        assert_eq!(indexed(9, false), LIGHT[9]);
        assert_eq!(indexed(16, true), 0x000000);
        assert_eq!(indexed(231, true), 0xffffff);
        assert_eq!(indexed(196, true), 0xff0000);
        assert_eq!(indexed(232, true), 0x080808);
        assert_eq!(indexed(255, true), 0xeeeeee);
    }

    #[test]
    fn cell_colours_apply_bold_inverse_hidden_and_selection() {
        let t = Theme::dark();
        let c = |fg, bg, flags| Cell { c: 'x', fg, bg, flags };
        assert_eq!(cell_colors(&c(Color::Default, Color::Default, 0), false, &t), (t.fg, t.bg));
        assert_eq!(cell_colors(&c(Color::Indexed(1), Color::Default, emulator::BOLD), false, &t).0, DARK[9]);
        assert_eq!(cell_colors(&c(Color::Rgb(1, 2, 3), Color::Indexed(4), emulator::INVERSE), false, &t), (DARK[4], 0x010203));
        assert_eq!(cell_colors(&c(Color::Indexed(2), Color::Default, emulator::HIDDEN), false, &t), (t.bg, t.bg));
        assert_eq!(cell_colors(&c(Color::Default, Color::Default, 0), true, &t).1, t.selection);
    }

    #[test]
    fn segments_merge_runs_and_isolate_wide_characters() {
        let t = Theme::dark();
        let mut term = crate::terminal::emulator::Terminal::new(10, 1, 0);
        term.advance("ab\x1b[1mcd\x1b[0m漢e".as_bytes());
        let row = term.screen_row(0).cells.clone();
        let segs = segments(&row, 0, None, &t);
        let texts: Vec<(usize, usize, &str)> = segs.iter().map(|s| (s.col, s.cols, s.text.as_str())).collect();
        assert_eq!(texts, [(0, 2, "ab"), (2, 2, "cd"), (4, 2, "漢"), (6, 4, "e   ")]);
        let sel = Selection { anchor: GridPoint { line: 0, col: 1 }, head: GridPoint { line: 0, col: 2 } };
        assert_eq!(segments(&row, 0, Some(sel), &t).iter().map(|s| s.text.as_str()).collect::<Vec<_>>(), ["a", "b", "cd", "漢", "e   "]);
    }

    #[test]
    fn remote_terminals_use_their_own_channels_and_ids() {
        assert_eq!(route("write", 7), ("pty:write".to_string(), 7));
        assert_eq!(route("ack", 7 | REMOTE), ("remote:shellAck".to_string(), 7));
        assert_eq!(RemoteShell::Ssh(3).call(80, 24), ("remote:shell", vec![json!(3), json!({ "cols": 80, "rows": 24 })]));
        let (channel, args) = RemoteShell::Container(json!({ "engine": "docker", "id": "abc", "name": "web", "status": "Up" })).call(90, 20);
        assert_eq!((channel, &args[0]), ("remote:containerShell", &json!({ "engine": "docker", "id": "abc", "name": "web", "cols": 90, "rows": 20 })));
    }

    #[test]
    fn layout_hit_testing() {
        let l = TermLayout { origin: point(px(10.), px(20.)), cell: size(px(8.), px(18.)), cols: 10, rows: 4, first_line: 100 };
        assert_eq!(l.hit(point(px(10.), px(20.))), (GridPoint { line: 100, col: 0 }, GridPoint { line: 100, col: 0 }));
        assert_eq!(l.hit(point(px(31.), px(57.))), (GridPoint { line: 102, col: 2 }, GridPoint { line: 102, col: 3 }));
        assert_eq!(l.hit(point(px(500.), px(500.))), (GridPoint { line: 103, col: 9 }, GridPoint { line: 103, col: 10 }));
        assert_eq!(l.hit(point(px(0.), px(0.))).0, GridPoint { line: 100, col: 0 });
    }
}

#[cfg(all(test, feature = "test-support"))]
#[path = "terminal_scm_tests.rs"]
mod ui_tests;
