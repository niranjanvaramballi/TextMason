//! The main window: title bar, activity bar, explorer, tab strip, find bar, editor, status bar and command palette,
//! all drawn by GPUI from Rust (no HTML, CSS or JavaScript). State lives in [`State`]; this view renders it, turns
//! input into state calls and runs the file service calls that need the async runtime.
use super::actions::{self, CONTEXT};
use super::editor_element::{hex, EditorElement, EditorLayout, InputSink};
use crate::document::{disk_sig, parse_read, Document, ReadOutcome};
use crate::editor::{EditorModel, Selection};
use crate::services::Services;
use crate::state::{EditCmd, FindToggle, Focus, Outcome, SideView, State};
use crate::theme::Theme;
use crate::workspace::parse_list;
use futures::StreamExt;
use gpui::prelude::*;
use gpui::{
    div, px, svg, Action, App, Bounds, ClipboardItem, Context, Div, FocusHandle, Focusable, MouseButton, MouseDownEvent, PathPromptOptions, Pixels,
    Point, ScrollEvent, Stateful, Task, UTF16Selection, UniformListScrollHandle, Window,
};
use serde_json::{json, Value};
use std::ops::Range;
use std::path::PathBuf;

type PaletteEntry = (&'static str, String, fn() -> Box<dyn Action>);

pub struct Workbench {
    pub state: State,
    pub services: Services,
    pub focus_handle: FocusHandle,
    pub layout: Option<EditorLayout>,
    palette: Vec<PaletteEntry>,
    pub(super) explorer_scroll: UniformListScrollHandle,
    /// IME composition range (characters) in the input target.
    pub(super) marked: Option<Range<usize>>,
    window_title: String,
    _events: Task<()>,
    // ---- Terminal and Source Control (ui::terminal_view, ui::scm_view)
    pub terminal: gpui::Entity<super::terminal_view::TerminalView>,
    pub scm: gpui::Entity<super::scm_view::ScmPanel>,
    // ---- saving, closing and crash recovery (ui::lifecycle)
    pub(super) lifecycle: super::lifecycle::Lifecycle,
    // ---- file tree menu and change detection (ui::explorer_view)
    pub(super) explorer_ui: super::explorer_view::ExplorerUi,
    // ---- selecting with the mouse (ui::editor_mouse)
    pub(super) mouse: super::editor_mouse::MouseSelect,
    // ---- language servers (ui::lsp_view)
    pub lsp: super::lsp_view::LspUi,
    // ---- Settings, AI, Remote and Extensions (ui::features)
    pub features: super::features::Features,
}

impl Workbench {
    pub fn new(services: Services, events: futures::channel::mpsc::UnboundedReceiver<crate::host::Event>, cx: &mut Context<Self>) -> Self {
        let mac = cfg!(target_os = "macos");
        let palette = actions::palette(mac);
        let mut state = State::new(palette.iter().map(|(t, _, _)| *t).collect());
        let settings = tm_files::settings(services.host());
        state.theme = Theme::by_name(settings["workbench.theme"].as_str().unwrap_or("dark"));
        state.font_size = crate::view::font_size(&settings);
        super::debug_view::load_debug_store(&services, &mut state);
        let task = cx.spawn(async move |this, cx| {
            let mut events = events;
            while let Some((channel, payload)) = events.next().await {
                if this.update(cx, |this, cx| this.on_service_event(&channel, &payload, cx)).is_err() {
                    break;
                }
            }
        });
        // ---- Terminal and Source Control: their own views, which hand the keyboard back to this focus handle
        let focus_handle = cx.focus_handle();
        let (svc, wf, theme) = (services.clone(), focus_handle.clone(), state.theme);
        let terminal = cx.new(|cx| super::terminal_view::TerminalView::new(svc, wf, theme, cx));
        let (svc, wf) = (services.clone(), focus_handle.clone());
        let scm = cx.new(|cx| super::scm_view::ScmPanel::new(svc, wf, theme, cx));
        let lifecycle = super::lifecycle::Lifecycle::new(crate::hot_exit::HotExit::new(services.clone()));
        let features = super::features::Features::new(&services, &focus_handle, theme, cx);
        Self {
            state,
            services,
            focus_handle,
            layout: None,
            palette,
            explorer_scroll: UniformListScrollHandle::new(),
            marked: None,
            window_title: String::new(),
            _events: task,
            terminal,
            scm,
            lifecycle,
            explorer_ui: Default::default(),
            mouse: Default::default(),
            lsp: Default::default(),
            features,
        }
    }

    fn on_service_event(&mut self, channel: &str, payload: &Value, cx: &mut Context<Self>) {
        // ---- Find in Files and Run and Debug events (ui::search_view, ui::debug_view)
        match channel {
            "search:event" => return self.on_search_event(payload, cx),
            "debug:event" => return self.on_debug_event(payload, cx),
            // ---- language servers (ui::lsp_view)
            "lsp:event" => return self.on_lsp_event(payload, cx),
            // ---- Terminal and Source Control events
            "pty:data" | "pty:exit" => return self.terminal.update(cx, |t, cx| t.on_event(channel, payload, cx)),
            "git:progress" | "git:askpass" => return self.scm.update(cx, |s, cx| s.on_event(channel, payload, cx)),
            _ => {}
        }
        // ---- Settings, AI, Remote and Extensions events (ui::features)
        if self.on_feature_event(channel, payload, cx) {
            return;
        }
        if channel != "fs:changed" {
            return;
        }
        // ---- reload or keep the user's text (ui::lifecycle)
        if let Some(path) = payload["path"].as_str() {
            self.changed_on_disk(PathBuf::from(path), payload["exists"].as_bool() != Some(false), cx);
        }
    }

    // ---- commands

    pub fn edit(&mut self, cmd: EditCmd, cx: &mut Context<Self>) {
        self.marked = None;
        // ---- keys of the completion list (ui::lsp_view)
        if self.completion_key(cmd, cx) {
            return;
        }
        // ---- file tree keys that need the file service (ui::explorer_view)
        if let Outcome::Explorer(act) = self.state.edit(cmd) {
            self.in_window(cx, move |this, window, cx| this.explorer_act(act, window, cx));
        }
        self.completion_after_key(cmd);
        self.reveal_explorer_selection();
        cx.notify();
    }

    pub fn enter(&mut self, shift: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !shift && self.completion_key(EditCmd::Enter, cx) {
            return;
        }
        match self.state.edit(if shift { EditCmd::ShiftEnter } else { EditCmd::Enter }) {
            Outcome::RunCommand(i) => {
                if let Some((_, _, make)) = self.palette.get(i) {
                    window.dispatch_action(make(), cx);
                }
            }
            // ---- Enter in a Find in Files, Go to File or Run and Debug field
            Outcome::Act(a) => self.run_act(a, cx),
            // ---- the file tree and the question box (ui::explorer_view)
            Outcome::Explorer(a) => self.explorer_act(a, window, cx),
            Outcome::Prompt => self.submit_prompt(cx),
            Outcome::Done => {}
        }
        cx.notify();
    }

    pub fn copy(&mut self, cx: &mut Context<Self>) {
        if let Some(t) = self.state.copy_text().filter(|t| !t.is_empty()) {
            cx.write_to_clipboard(ClipboardItem::new_string(t));
        }
    }

    pub fn cut(&mut self, cx: &mut Context<Self>) {
        if let Some(t) = self.state.cut().filter(|t| !t.is_empty()) {
            cx.write_to_clipboard(ClipboardItem::new_string(t));
        }
        cx.notify();
    }

    pub fn paste(&mut self, cx: &mut Context<Self>) {
        if let Some(t) = cx.read_from_clipboard().and_then(|c| c.text()) {
            self.state.paste(&t);
        }
        cx.notify();
    }

    pub fn new_file(&mut self, cx: &mut Context<Self>) {
        self.state.new_untitled();
        let svc = self.services.clone();
        if let Some(d) = self.state.doc_mut() {
            apply_settings(&svc, &mut d.doc);
            // ---- the files.eol setting
            d.doc.eol = crate::settings::new_file_eol(&tm_files::settings(svc.host())).unwrap_or(d.doc.eol);
        }
        cx.notify();
    }

    pub fn open_file_dialog(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: true, prompt: None });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                let _ = this.update(cx, |this, cx| paths.into_iter().for_each(|p| this.open_path(p, cx)));
            }
        })
        .detach();
    }

    pub fn open_folder_dialog(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: None });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                if let Some(p) = paths.into_iter().next() {
                    let _ = this.update(cx, |this, cx| this.open_folder(p, cx));
                }
            }
        })
        .detach();
    }

    pub fn open_folder(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
        let svc = self.services.clone();
        // without a trailing separator, so that the paths of its entries start with it
        let root = dir.components().collect::<PathBuf>().to_string_lossy().into_owned();
        cx.spawn(async move |this, cx| {
            let listed = svc.call("fs:list", vec![json!(root)]).await;
            let _ = this.update(cx, |this, cx| {
                // ---- Source Control follows the open folder
                let folder = listed.is_ok().then(|| root.clone());
                match listed {
                    Ok(v) => this.state.explorer.set_root(root, parse_list(&v)),
                    Err(e) => this.state.set_status(e, true),
                }
                if folder.is_some() {
                    this.scm.update(cx, |s, cx| s.set_folder(folder, cx));
                }
                this.state.sidebar = true;
                cx.notify();
            });
        })
        .detach();
    }

    pub fn open_path(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        // ---- opening a file closes the settings screen and the Source Control diff view
        self.features.settings.model.open = false;
        self.scm.update(cx, |s, cx| s.close_diff(cx));
        if let Some(i) = self.state.find_open_path(&path) {
            self.state.activate(i);
            cx.notify();
            return;
        }
        let svc = self.services.clone();
        cx.spawn(async move |this, cx| {
            let loaded = load_document(&svc, path).await;
            let _ = this.update(cx, |this, cx| {
                match loaded {
                    Ok(mut doc) => {
                        apply_settings(&this.services, &mut doc);
                        if !doc.lossless {
                            this.state.set_status(format!("{} did not decode cleanly as {}; saving will ask first", doc.title(), doc.encoding_label()), true);
                        }
                        this.state.add(doc);
                        this.watch_open_files();
                    }
                    Err(e) => this.state.set_status(e, true),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn watch_open_files(&self) {
        let paths: Vec<Value> = self.state.docs.iter().filter_map(|d| d.doc.path.as_ref()).map(|p| json!(p.to_string_lossy())).collect();
        // fire and forget: the call is already running on the service runtime
        drop(self.services.call("fs:watch", vec![Value::Array(paths)]));
    }

    pub fn toggle_eol(&mut self, cx: &mut Context<Self>) {
        if let Some(d) = self.state.doc_mut() {
            d.doc.eol = if d.doc.eol == "LF" { "CRLF" } else { "LF" };
            // a line-ending change has to be saved even though the text is the same
            d.doc.model.mark_saved_version(u64::MAX);
        }
        cx.notify();
    }

    pub fn cycle_tab(&mut self, forward: bool, cx: &mut Context<Self>) {
        self.state.cycle_tab(forward);
        cx.notify();
    }

    pub fn open_palette(&mut self, cx: &mut Context<Self>) {
        self.state.open_palette();
        cx.notify();
    }

    pub fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        self.state.sidebar = !self.state.sidebar;
        cx.notify();
    }

    /// Show a side bar view, or hide the side bar when that view is already showing.
    pub fn switch_side_view(&mut self, view: SideView, cx: &mut Context<Self>) {
        self.state.sidebar = !(self.state.sidebar && self.state.side_view == view);
        self.state.side_view = view;
        cx.notify();
    }

    pub fn toggle_theme(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.state.theme = self.state.theme.toggled();
        // ---- the choice is kept (ui::features)
        self.save_settings(json!({ "workbench.theme": if self.state.theme.dark { "textmason-dark" } else { "textmason-light" } }));
        cx.notify();
    }

    pub fn open_find(&mut self, replace: bool, cx: &mut Context<Self>) {
        self.state.open_find(replace);
        cx.notify();
    }

    pub fn find_step(&mut self, backwards: bool, cx: &mut Context<Self>) {
        if !self.state.find.open {
            self.state.open_find(false);
        }
        self.state.find_step(backwards);
        cx.notify();
    }

    pub fn replace_all(&mut self, cx: &mut Context<Self>) {
        self.state.replace_all();
        cx.notify();
    }

    pub fn toggle_find_option(&mut self, which: FindToggle, cx: &mut Context<Self>) {
        self.state.toggle_option(which);
        cx.notify();
    }

    // ---- mouse

    fn scroll(&mut self, e: &ScrollEvent, cx: &mut Context<Self>) {
        let cw = self.layout.as_ref().map_or(px(8.), |l| l.char_width);
        let lh = px(crate::view::line_height(self.state.font_size));
        let d = e.delta.pixel_delta(lh);
        self.state.scroll_by(-(d.y / lh), -(d.x / cw));
        cx.notify();
    }

    fn input_target_utf16(&self, chars: Range<usize>) -> Range<usize> {
        let Some(m) = self.state.target() else { return 0..0 };
        let r = m.rope();
        let clamp = |c: usize| r.char_to_utf16_cu(c.min(r.len_chars()));
        clamp(chars.start)..clamp(chars.end)
    }

    fn chars_from_utf16(&self, u: Range<usize>) -> Range<usize> {
        let Some(m) = self.state.target() else { return 0..0 };
        let r = m.rope();
        let clamp = |x: usize| r.utf16_cu_to_char(x.min(r.len_utf16_cu()));
        clamp(u.start)..clamp(u.end)
    }

    // ---- rendering

    fn title(&self) -> String {
        let doc = self.state.doc().map(|d| format!("{}{}", if d.doc.is_dirty() { "● " } else { "" }, d.doc.title()));
        let folder = self.state.explorer.root_name();
        [doc, folder, Some("TextMason".to_string())].into_iter().flatten().collect::<Vec<_>>().join(" — ")
    }

    fn title_bar(&self, t: &Theme) -> Div {
        div().h(px(30.)).flex_none().flex().items_center().justify_center().bg(hex(t.title_bg)).border_b_1().border_color(hex(t.border)).text_color(hex(t.muted)).text_size(px(12.)).child(self.title())
    }

    fn activity_bar(&self, t: &Theme, cx: &mut Context<Self>) -> Div {
        let item = |id: &'static str, icon: &'static str, active: bool| {
            div()
                .id(id)
                .w(px(44.))
                .h(px(44.))
                .flex()
                .items_center()
                .justify_center()
                .border_l_2()
                .border_color(if active { hex(t.accent) } else { hex(t.activity_bg) })
                .cursor_pointer()
                .hover(|s| s.bg(hex(t.hover)))
                .child(svg().path(icon).size(px(22.)).text_color(if active { hex(t.fg) } else { hex(t.muted) }))
        };
        div()
            .w(px(44.))
            .flex_none()
            .flex()
            .flex_col()
            .bg(hex(t.activity_bg))
            .border_r_1()
            .border_color(hex(t.border))
            // ---- side bar views: a second click on the active view hides the side bar
            .child(item("act-files", "icons/files.svg", self.state.sidebar && self.state.side_view == SideView::Explorer).on_click(cx.listener(|this, _, _, cx| this.switch_side_view(SideView::Explorer, cx))))
            .child(item("act-search", "icons/search.svg", self.state.sidebar && self.state.side_view == SideView::Search).on_click(cx.listener(|this, _, w, cx| {
                if this.state.sidebar && this.state.side_view == SideView::Search {
                    this.switch_side_view(SideView::Search, cx);
                } else {
                    this.show_search(false, w, cx);
                }
            })))
            .child(item("act-debug", "icons/debug.svg", self.state.sidebar && self.state.side_view == SideView::Debug).on_click(cx.listener(|this, _, _, cx| {
                if this.state.sidebar && this.state.side_view == SideView::Debug {
                    this.switch_side_view(SideView::Debug, cx);
                } else {
                    this.show_debug(cx);
                }
            })))
            // ---- Source Control and the terminal panel
            .child(item("act-git", "icons/git.svg", self.state.sidebar && self.state.side_view == SideView::Git).on_click(cx.listener(|this, _, _, cx| {
                if this.state.sidebar && this.state.side_view == SideView::Git {
                    this.switch_side_view(SideView::Git, cx);
                } else {
                    this.show_scm(cx);
                }
            })))
            .child(item("act-terminal", "icons/terminal.svg", self.terminal.read(cx).panel.visible).on_click(cx.listener(|this, _, w, cx| this.toggle_terminal(w, cx))))
            // ---- AI, Remote and Extensions (ui::features)
            .child(item("act-ai", "icons/ai.svg", self.state.sidebar && self.state.side_view == SideView::Ai).on_click(cx.listener(|this, _, _, cx| this.feature_clicked(SideView::Ai, cx))))
            .child(item("act-remote", "icons/remote.svg", self.state.sidebar && self.state.side_view == SideView::Remote).on_click(cx.listener(|this, _, _, cx| this.feature_clicked(SideView::Remote, cx))))
            .child(item("act-extensions", "icons/extensions.svg", self.state.sidebar && self.state.side_view == SideView::Extensions).on_click(cx.listener(|this, _, _, cx| this.feature_clicked(SideView::Extensions, cx))))
            .child(item("act-palette", "icons/command.svg", self.state.palette.open).on_click(cx.listener(|this, _, _, cx| this.open_palette(cx))))
            .child(div().flex_1())
            // ---- Settings (ui::settings_view)
            .child(item("act-settings", "icons/settings.svg", self.features.settings.model.open).on_click(cx.listener(|this, _, _, cx| {
                if this.features.settings.model.open { this.close_settings(cx) } else { this.show_settings(crate::settings::Page::Settings, cx) }
            })))
            .child(item("act-theme", "icons/theme.svg", false).on_click(cx.listener(|this, _, w, cx| this.toggle_theme(w, cx))))
    }

    fn sidebar(&self, t: &Theme, cx: &mut Context<Self>) -> Div {
        // ---- other side bar views (ui::search_view, ui::debug_view)
        let other = match self.state.side_view {
            SideView::Explorer => None,
            SideView::Search => Some(self.search_panel(t, cx)),
            SideView::Debug => Some(self.debug_panel(t, cx)),
            SideView::Git => Some(self.scm_sidebar(cx)),
            // ---- AI, Remote and Extensions, drawn below at their own width
            SideView::Ai | SideView::Remote | SideView::Extensions => None,
        };
        if let Some((view, width)) = self.feature_panel(t, cx) {
            return div().w(px(width)).flex_none().flex().flex_col().bg(hex(t.sidebar_bg)).border_r_1().border_color(hex(t.border)).child(view);
        }
        if let Some(view) = other {
            return div().w(px(280.)).flex_none().flex().flex_col().bg(hex(t.sidebar_bg)).border_r_1().border_color(hex(t.border)).child(view);
        }
        self.explorer_panel(t, cx)
    }

    fn tab_strip(&self, t: &Theme, cx: &mut Context<Self>) -> Div {
        let tabs = self.state.docs.iter().enumerate().map(|(i, d)| {
            let active = self.state.active == Some(i);
            let mark: gpui::AnyElement = if d.doc.is_dirty() {
                div().w(px(16.)).flex().justify_center().text_color(hex(t.fg)).child("●").into_any_element()
            } else {
                div()
                    .id(("close", i))
                    .w(px(16.))
                    .h(px(16.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_sm()
                    .hover(|s| s.bg(hex(t.hover)))
                    .child(svg().path("icons/close.svg").size(px(12.)).text_color(hex(t.muted)))
                    .on_click(cx.listener(move |this, _, w, cx| {
                        cx.stop_propagation();
                        this.close_tab(i, w, cx);
                    }))
                    .into_any_element()
            };
            div()
                .id(("tab", i))
                .h_full()
                .flex()
                .items_center()
                .gap_2()
                .pl_3()
                .pr_2()
                .border_r_1()
                .border_color(hex(t.border))
                .border_t_2()
                .bg(if active { hex(t.tab_active_bg) } else { hex(t.tab_bg) })
                .text_color(if active { hex(t.fg) } else { hex(t.muted) })
                .text_size(px(12.))
                .child(d.doc.title())
                // ---- which server a remote file is on (ui::remote_view)
                .children(self.features.remote.model.docs.get(&d.id).map(|r| div().text_size(px(11.)).text_color(hex(t.muted)).child(r.host.clone())))
                .child(mark)
                .when(active, |s| s.border_t_2().border_color(hex(t.accent)))
                .on_mouse_down(MouseButton::Middle, cx.listener(move |this, _, w, cx| this.close_tab(i, w, cx)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.state.activate(i);
                    // ---- a tab click closes the settings screen and the Source Control diff view
                    this.features.settings.model.open = false;
                    this.scm.update(cx, |s, cx| s.close_diff(cx));
                    cx.notify();
                }))
        });
        div().h(px(34.)).flex_none().flex().bg(hex(t.tab_bg)).border_b_1().border_color(hex(t.border)).children(tabs)
    }

    fn find_bar(&self, t: &Theme, cx: &mut Context<Self>) -> Div {
        let f = &self.state.find;
        let toggle = |id: &'static str, label: &'static str, on: bool, which: FindToggle| {
            div()
                .id(id)
                .px_1()
                .h(px(20.))
                .flex()
                .items_center()
                .rounded_sm()
                .text_size(px(11.))
                .border_1()
                .border_color(if on { hex(t.accent) } else { hex(t.input_bg) })
                .bg(if on { hex(t.hover) } else { hex(t.input_bg) })
                .cursor_pointer()
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| this.toggle_find_option(which, cx)))
        };
        let query = field_view(&f.query, self.state.focus == Focus::Find, "Find", t)
            .id("find-query")
            .w(px(280.))
            .on_click(cx.listener(|this, _, _, cx| {
                this.state.focus = Focus::Find;
                cx.notify();
            }));
        let label_color = if f.error.is_some() { t.error } else { t.muted };
        let row1 = div()
            .flex()
            .items_center()
            .gap_1()
            .child(query)
            .child(toggle("find-case", "Aa", f.opts.case_sensitive, FindToggle::Case))
            .child(toggle("find-word", "ab|", f.opts.whole_word, FindToggle::Word))
            .child(toggle("find-regex", ".*", f.opts.regex, FindToggle::Regex))
            .child(div().min_w(px(90.)).px_2().text_size(px(11.)).text_color(hex(label_color)).child(self.state.match_label()))
            .child(button("find-prev", "↑", t).on_click(cx.listener(|this, _, _, cx| this.find_step(true, cx))))
            .child(button("find-next", "↓", t).on_click(cx.listener(|this, _, _, cx| this.find_step(false, cx))))
            .child(button("find-close", "×", t).on_click(cx.listener(|this, _, _, cx| {
                this.state.find.open = false;
                this.state.find.matches.clear();
                this.state.focus = Focus::Editor;
                cx.notify();
            })));
        let mut bar = div().flex_none().flex().flex_col().gap_1().px_2().py_1().bg(hex(t.sidebar_bg)).border_b_1().border_color(hex(t.border)).child(row1);
        if f.replace {
            let rep = field_view(&f.replacement, self.state.focus == Focus::Replace, "Replace", t)
                .id("find-replacement")
                .w(px(280.))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.state.focus = Focus::Replace;
                    cx.notify();
                }));
            bar = bar.child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(rep)
                    .child(button("replace-one", "Replace", t).on_click(cx.listener(|this, _, _, cx| {
                        this.state.replace_next();
                        cx.notify();
                    })))
                    .child(button("replace-all", "Replace All", t).on_click(cx.listener(|this, _, _, cx| this.replace_all(cx)))),
            );
        }
        bar
    }

    fn editor_area(&self, t: &Theme, cx: &mut Context<Self>) -> Div {
        let area = div().flex_1().min_h_0().flex().overflow_hidden().bg(hex(t.bg));
        if self.state.doc().is_none() {
            let keys = |title: &str| self.palette.iter().find(|(t, _, _)| *t == title).map_or(String::new(), |(_, k, _)| k.clone());
            let line = |label: &str, title: &str| div().flex().gap_4().child(div().w(px(160.)).child(label.to_string())).child(div().text_color(hex(t.fg)).child(keys(title)));
            return area.items_center().justify_center().child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .text_size(px(13.))
                    .text_color(hex(t.muted))
                    .child(div().text_size(px(22.)).text_color(hex(t.fg)).pb_2().child("TextMason"))
                    .child(line("Command Palette", "View: Command Palette"))
                    .child(line("Open File", "File: Open File…"))
                    .child(line("Open Folder", "File: Open Folder…"))
                    .child(line("New File", "File: New File")),
            );
        }
        area.cursor(gpui::CursorStyle::IBeam)
            .on_mouse_down(MouseButton::Left, cx.listener(|this, e: &MouseDownEvent, w, cx| this.editor_mouse_down(e, w, cx)))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, _| this.mouse.stop()))
            .on_mouse_up_out(MouseButton::Left, cx.listener(|this, _, _, _| this.mouse.stop()))
            .on_scroll(cx.listener(|this, e: &ScrollEvent, _, cx| this.scroll(e, cx)))
            .child(EditorElement { workbench: cx.entity() })
    }

    fn status_bar(&self, t: &Theme, cx: &mut Context<Self>) -> Div {
        let mut right: Vec<gpui::AnyElement> = vec![];
        // ---- language server state (ui::lsp_view)
        if let Some(s) = self.lsp_status() {
            right.push(status_item(s).into_any_element());
        }
        if let Some(d) = self.state.doc() {
            let m = &d.doc.model;
            let p = m.primary();
            let (l, _) = m.line_col(p.head);
            let mut pos = format!("Ln {}, Col {}", l + 1, m.display_col(p.head) + 1);
            let selected: usize = m.selections().iter().map(|s| s.range().len()).sum();
            if m.selections().len() > 1 {
                pos.push_str(&format!(" ({} selections)", m.selections().len()));
            } else if selected > 0 {
                pos.push_str(&format!(" ({selected} selected)"));
            }
            right.push(status_item(pos).into_any_element());
            right.push(status_item(if m.insert_spaces { format!("Spaces: {}", m.tab_size) } else { format!("Tab Size: {}", m.tab_size) }).into_any_element());
            right.push(status_item(d.doc.encoding_label()).id("status-encoding").cursor_pointer().on_click(cx.listener(|this, _, _, cx| this.pick_encoding(true, cx))).into_any_element());
            right.push(status_item(d.doc.eol.to_string()).id("status-eol").cursor_pointer().on_click(cx.listener(|this, _, _, cx| this.toggle_eol(cx))).into_any_element());
            right.push(status_item(d.doc.language.name().to_string()).into_any_element());
        }
        let left = match &self.state.status {
            Some((msg, err)) => status_item(msg.clone()).when(*err, |s| s.font_weight(gpui::FontWeight::BOLD)),
            None => status_item(self.state.explorer.root_name().unwrap_or_default()),
        };
        div()
            .h(px(24.))
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .px_2()
            .bg(hex(t.status_bg))
            .text_color(hex(t.status_fg))
            .text_size(px(12.))
            .child(left)
            .child(div().flex().items_center().gap_3().children(right))
    }

    fn palette_overlay(&self, t: &Theme, cx: &mut Context<Self>) -> Div {
        let p = &self.state.palette;
        const VISIBLE: usize = 12;
        let start = p.selected.saturating_sub(VISIBLE - 1);
        let rows = p.items.iter().enumerate().skip(start).take(VISIBLE).map(|(k, &cmd)| {
            let (title, keys, _) = &self.palette[cmd];
            div()
                .id(("palette-item", cmd))
                .h(px(26.))
                .px_3()
                .flex()
                .items_center()
                .justify_between()
                .rounded_sm()
                .when(k == p.selected, |s| s.bg(hex(t.selection)))
                .hover(|s| s.bg(hex(t.hover)))
                .child(div().text_color(hex(t.fg)).child(*title))
                .child(div().text_size(px(11.)).text_color(hex(t.muted)).child(keys.clone()))
                .on_click(cx.listener(move |this, _, w, cx| {
                    this.state.palette.selected = k;
                    this.enter(false, w, cx);
                }))
        });
        let panel = div()
            .id("palette")
            .w(px(600.))
            .mt(px(48.))
            .p_2()
            .flex()
            .flex_col()
            .gap_1()
            .bg(hex(t.sidebar_bg))
            .border_1()
            .border_color(hex(t.border))
            .rounded_md()
            .shadow_lg()
            .text_size(px(13.))
            .child(field_view(&p.query, true, "Type a command", t))
            .children(rows)
            .when(p.items.is_empty(), |s| s.child(div().px_3().py_1().text_color(hex(t.muted)).child("No matching commands")))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .justify_center()
            .items_start()
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                this.state.close_palette();
                cx.notify();
            }))
            .child(panel)
    }
}

/// Read a file through the file service: large files are read again with `force`, long text in chunks.
pub async fn load_document(svc: &Services, path: PathBuf) -> Result<Document, String> {
    load_document_as(svc, path, None).await
}

/// Like [`load_document`], with an encoding instead of the detected one.
pub async fn load_document_as(svc: &Services, path: PathBuf, encoding: Option<&str>) -> Result<Document, String> {
    let p = json!(path.to_string_lossy());
    let mut answer = svc.call("fs:read", vec![p.clone(), json!({ "encoding": encoding })]).await?;
    let mut outcome = parse_read(&answer)?;
    if outcome == ReadOutcome::Large {
        answer = svc.call("fs:read", vec![p, json!({ "force": true, "encoding": encoding })]).await?;
        outcome = parse_read(&answer)?;
    }
    let mut doc = match outcome {
        ReadOutcome::Text { text, encoding, bom, eol } => Document::open(path, &text, encoding, bom, eol),
        ReadOutcome::Chunked { id, count, encoding, bom, eol } => {
            let mut text = String::new();
            for i in 0..count {
                let part = svc.call("fs:readChunk", vec![json!(id), json!(i)]).await?;
                text.push_str(part.as_str().ok_or("The file service returned an incomplete file")?);
            }
            Document::open(path, &text, encoding, bom, eol)
        }
        ReadOutcome::Binary => return Err(format!("{} is a binary file and is not shown in the text editor", path.display())),
        ReadOutcome::Large => return Err(format!("{} is too large to open", path.display())),
    };
    doc.lossless = answer["lossless"].as_bool().unwrap_or(true);
    doc.disk = disk_sig(&answer);
    Ok(doc)
}

/// Indentation settings from the shared settings file (the same keys the web UI uses).
pub fn apply_settings(svc: &Services, doc: &mut Document) {
    let s = tm_files::settings(svc.host());
    doc.model.tab_size = s["editor.tabSize"].as_u64().filter(|n| (1..=16).contains(n)).unwrap_or(4) as usize;
    doc.model.insert_spaces = s["editor.insertSpaces"].as_bool().unwrap_or(true);
    doc.trim_on_save = s["files.trimTrailingWhitespace"] == true;
    doc.newline_on_save = s["files.insertFinalNewline"] == true;
    doc.wrap_setting = crate::view::WrapMode::from_settings(&s);
}

pub(crate) fn button(id: &'static str, label: &'static str, t: &Theme) -> Stateful<Div> {
    div()
        .id(id)
        .px_2()
        .h(px(22.))
        .flex()
        .items_center()
        .justify_center()
        .rounded_sm()
        .bg(hex(t.input_bg))
        .border_1()
        .border_color(hex(t.border))
        .text_size(px(12.))
        .text_color(hex(t.fg))
        .cursor_pointer()
        .hover(|s| s.bg(hex(t.hover)))
        .child(label)
}

fn status_item(text: String) -> Div {
    div().flex().items_center().child(text)
}

/// A one-line text field drawn from an editor model: text before the caret, the caret (or selection), the rest.
pub(crate) fn field_view(m: &EditorModel, focused: bool, placeholder: &str, t: &Theme) -> Div {
    let text: Vec<char> = m.text().chars().collect();
    let s = m.primary();
    let (a, b) = (s.start().min(text.len()), s.end().min(text.len()));
    let part = |r: Range<usize>| text[r].iter().collect::<String>();
    let mut el = div()
        .h(px(26.))
        .px_2()
        .flex()
        .items_center()
        .overflow_hidden()
        .bg(hex(t.input_bg))
        .border_1()
        .border_color(if focused { hex(t.accent) } else { hex(t.border) })
        .rounded_sm()
        .text_color(hex(t.fg))
        .text_size(px(13.))
        .whitespace_nowrap();
    if text.is_empty() && !focused {
        return el.child(div().text_color(hex(t.muted)).child(placeholder.to_string()));
    }
    el = el.child(part(0..a));
    if a == b {
        if focused {
            el = el.child(div().w(px(1.5)).h(px(16.)).bg(hex(t.cursor)));
        }
    } else {
        el = el.child(div().bg(hex(t.selection)).child(part(a..b)));
    }
    let el = el.child(part(b..text.len()));
    if text.is_empty() { el.child(div().pl_1().text_color(hex(t.muted)).child(placeholder.to_string())) } else { el }
}

impl Focusable for Workbench {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for Workbench {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // ---- saving, closing and crash recovery (ui::lifecycle)
        self.attach_window(window, cx);
        self.schedule_journals(cx);
        // ---- language servers and breakpoints follow the text (ui::lsp_view)
        self.sync_documents(cx);
        // ---- Settings, AI, Remote and Extensions (ui::features)
        self.features_sync(window, cx);
        let t = self.state.theme;
        let title = self.title();
        if title != self.window_title {
            window.set_window_title(&title);
            self.window_title = title;
        }
        let mut main = div().flex_1().min_w_0().flex().flex_col().child(self.tab_strip(&t, cx));
        if self.state.find.open {
            main = main.child(self.find_bar(&t, cx));
        }
        // ---- the Source Control diff view takes the editor's place while it is open (ui::scm_view)
        // ---- and so does the settings screen (ui::settings_view)
        main = match (self.settings_screen(&t, cx), self.scm_diff(cx)) {
            (Some(settings), _) => main.child(settings),
            (None, Some(diff)) => main.child(diff),
            (None, None) => main.child(self.editor_area(&t, cx)),
        };
        // ---- Debug Console panel (ui::debug_view)
        if self.state.debug.console_open {
            main = main.child(self.debug_console(&t, cx));
        }
        // ---- Terminal panel (ui::terminal_view)
        if let Some(terminal) = self.terminal_panel(cx) {
            main = main.child(terminal);
        }
        let scm_prompt = self.scm_overlay(window, cx);
        let mut body = div().flex_1().min_h_0().flex().child(self.activity_bar(&t, cx));
        if self.state.sidebar {
            body = body.child(self.sidebar(&t, cx));
        }
        body = body.child(main);
        let root = div()
            .key_context(CONTEXT)
            .track_focus(&self.focus_handle)
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .bg(hex(t.bg))
            .text_color(hex(t.fg))
            .text_size(px(13.))
            .child(InputSink { workbench: cx.entity() })
            .child(self.title_bar(&t))
            .child(body)
            .child(self.status_bar(&t, cx))
            .when(self.state.palette.open, |d| d.child(self.palette_overlay(&t, cx)))
            // ---- Go to File (ui::search_view)
            .when(self.state.quick_open.open, |d| d.child(self.quick_open_overlay(&t, cx)))
            // ---- file tree menu and question box (ui::explorer_view)
            .children(self.explorer_menu(&t, cx))
            .children(self.prompt_overlay(&t, cx))
            // ---- completion list and hover text (ui::lsp_view)
            .children(self.lsp_popups(&t, cx))
            // ---- Source Control prompts: credentials, branches (ui::scm_view)
            .when_some(scm_prompt, |d, p| d.child(p))
            // ---- dialogs of Settings, AI, Remote and Extensions (ui::dialog_view)
            .child(self.features.dialog.clone());
        actions::register(root, cx)
    }
}

impl gpui::EntityInputHandler for Workbench {
    fn text_for_range(&mut self, range: Range<usize>, adjusted: &mut Option<Range<usize>>, _: &mut Window, _: &mut Context<Self>) -> Option<String> {
        let chars = self.chars_from_utf16(range);
        *adjusted = Some(self.input_target_utf16(chars.clone()));
        Some(self.state.target()?.slice(chars))
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        let s = self.state.target()?.primary();
        Some(UTF16Selection { range: self.input_target_utf16(s.range()), reversed: s.reversed() })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.clone().map(|m| self.input_target_utf16(m))
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.marked = None;
    }

    fn replace_text_in_range(&mut self, range: Option<Range<usize>>, text: &str, _: &mut Window, cx: &mut Context<Self>) {
        let target = range.map(|r| self.chars_from_utf16(r)).or(self.marked.take());
        if let (Some(r), Some(m)) = (target, self.state.target_mut()) {
            m.set_selections(vec![Selection::new(r.start, r.end)], 0);
        }
        self.state.type_text(text);
        // ---- completion while typing, not while an input method composes (ui::lsp_view)
        self.completion_after_typing(text, cx);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(&mut self, range: Option<Range<usize>>, text: &str, selected: Option<Range<usize>>, w: &mut Window, cx: &mut Context<Self>) {
        let start = range.clone().map(|r| self.chars_from_utf16(r).start).or(self.marked.as_ref().map(|m| m.start)).or(self.state.target().map(|m| m.primary().start()));
        self.replace_text_in_range(range, text, w, cx);
        self.close_completion();
        let Some(start) = start else { return };
        let len = text.chars().count();
        self.marked = (len > 0).then(|| start..start + len);
        if let (Some(sel), Some(m)) = (selected, self.state.target_mut()) {
            let prefix: Vec<char> = text.chars().collect();
            let to_chars = |u: usize| {
                let mut n = 0;
                let mut seen = 0;
                for c in &prefix {
                    if n >= u {
                        break;
                    }
                    n += c.len_utf16();
                    seen += 1;
                }
                start + seen
            };
            m.set_selections(vec![Selection::new(to_chars(sel.start), to_chars(sel.end))], 0);
        }
    }

    fn bounds_for_range(&mut self, range: Range<usize>, _: Bounds<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<Bounds<Pixels>> {
        let pos = self.chars_from_utf16(range).start;
        let m = &self.state.doc()?.doc.model;
        let (l, c) = m.line_col(pos);
        self.layout.as_ref()?.caret_bounds(l, c)
    }

    fn character_index_for_point(&mut self, point: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        let pos = self.pos_at(point)?;
        Some(self.input_target_utf16(pos..pos).start)
    }
}

#[cfg(all(test, feature = "test-support"))]
#[path = "workbench_tests.rs"]
mod tests;
