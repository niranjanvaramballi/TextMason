//! The explorer: the folder tree with create, rename, move to trash, a context menu, keyboard navigation, and
//! refreshing when something outside the app changes the folder.
use super::editor_element::hex;
use super::workbench::{field_view, Workbench};
use crate::editor::Motion;
use crate::prompt::{check_name, PromptKind, PromptState};
use crate::state::{EditCmd, Focus, Outcome, SideView, State};
use crate::theme::Theme;
use crate::workspace::{ExplorerAct, is_inside, parent_of, parse_list, relative, Row};
use gpui::prelude::*;
use gpui::{anchored, deferred, div, px, svg, uniform_list, AnyElement, ClipboardItem, Context, Div, MouseButton, MouseDownEvent, Pixels, Point, PromptLevel, ScrollStrategy, SharedString, Stateful, Window};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// How often the folders on screen are checked for changes made outside the app.
const POLL: Duration = Duration::from_secs(2);

#[derive(Clone, Debug, PartialEq)]
pub struct ExplorerMenu {
    pub at: Point<Pixels>,
    /// The clicked row; `None` for the empty space below the tree.
    pub target: Option<(String, bool)>,
}

#[derive(Default)]
pub struct ExplorerUi {
    pub menu: Option<ExplorerMenu>,
    /// Modification time of each folder on screen when it was last listed.
    seen: HashMap<String, f64>,
    /// Bring the selected row into view once its folders are listed.
    reveal: bool,
}

impl State {
    pub(crate) fn edit_explorer(&mut self, cmd: EditCmd) -> Outcome {
        let row = self.explorer.selected_row();
        match (cmd, row) {
            (EditCmd::Move(Motion::Up, _), _) => {
                self.explorer.move_selection(false);
            }
            (EditCmd::Move(Motion::Down, _), _) => {
                self.explorer.move_selection(true);
            }
            (EditCmd::Move(Motion::Right, _), Some(r)) if r.expanded => {
                self.explorer.move_selection(true);
            }
            (EditCmd::Move(Motion::Right, _), Some(r)) if r.entry.is_dir => return Outcome::Explorer(ExplorerAct::Open),
            (EditCmd::Move(Motion::Left, _), Some(r)) if r.expanded => {
                self.explorer.toggle(&r.entry.path);
            }
            (EditCmd::Move(Motion::Left, _), Some(r)) if r.depth > 0 => self.explorer.selected = parent_of(&r.entry.path).map(String::from),
            (EditCmd::Enter | EditCmd::ShiftEnter, Some(_)) => return Outcome::Explorer(ExplorerAct::Open),
            (EditCmd::Delete, Some(_)) => return Outcome::Explorer(ExplorerAct::Trash),
            (EditCmd::Escape, _) => self.focus = Focus::Editor,
            _ => {}
        }
        Outcome::Done
    }
}

fn name_of(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

fn join(dir: &str, name: &str) -> String {
    Path::new(dir).join(name).to_string_lossy().into_owned()
}

impl Workbench {
    pub fn focus_explorer(&mut self, cx: &mut Context<Self>) {
        self.state.sidebar = true;
        self.state.side_view = SideView::Explorer;
        self.state.focus = Focus::Explorer;
        if self.state.explorer.selected.is_none() {
            self.state.explorer.move_selection(true);
        }
        cx.notify();
    }

    pub(super) fn explorer_act(&mut self, act: ExplorerAct, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.state.explorer.selected_row() else { return };
        match act {
            ExplorerAct::Open if row.entry.is_dir => self.toggle_dir(row.entry.path, cx),
            ExplorerAct::Open => self.open_path(PathBuf::from(row.entry.path), cx),
            ExplorerAct::Trash => self.trash_entry(row.entry.path, window, cx),
        }
    }

    pub(super) fn toggle_dir(&mut self, dir: String, cx: &mut Context<Self>) {
        // an opened folder is always listed again: it may have changed while it was closed
        self.state.explorer.toggle(&dir);
        if self.state.explorer.is_expanded(&dir) {
            self.refresh_dirs(vec![dir], cx);
        }
        cx.notify();
    }

    // ---- refreshing

    /// The entries of a folder without the names in `files.exclude`.
    pub(super) fn listed(&self, answer: &Value) -> Vec<crate::workspace::Entry> {
        let hidden: Vec<&str> = self.ed.settings["files.exclude"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        parse_list(answer).into_iter().filter(|e| !hidden.contains(&e.name.as_str())).collect()
    }

    /// List every folder on screen again.
    pub fn refresh_explorer(&mut self, cx: &mut Context<Self>) {
        self.refresh_dirs(self.state.explorer.shown_dirs(), cx);
    }

    fn refresh_dirs(&mut self, dirs: Vec<String>, cx: &mut Context<Self>) {
        let (svc, root) = (self.services.clone(), self.state.explorer.root.clone());
        cx.spawn(async move |this, cx| {
            for dir in dirs {
                // the time is read before the list, so a change in between shows up as a newer time at the next check
                let mtime = svc.call("fs:stat", vec![json!(dir)]).await.ok().and_then(|v| v["mtime"].as_f64());
                let listed = svc.call("fs:list", vec![json!(dir)]).await;
                let _ = this.update(cx, |this, cx| {
                    if this.state.explorer.root != root {
                        return;
                    }
                    match listed {
                        Ok(v) => {
                            this.state.explorer.set_children(&dir, this.listed(&v));
                            this.explorer_ui.seen.insert(dir, mtime.unwrap_or(0.0));
                        }
                        // a folder that vanished disappears with its parent's listing; only other problems are news
                        Err(e) if mtime.is_some() => this.state.set_status(e, true),
                        Err(_) => this.state.explorer.forget(&dir),
                    }
                    cx.notify();
                });
            }
            let _ = this.update(cx, |this, _| {
                if std::mem::take(&mut this.explorer_ui.reveal) {
                    this.scroll_to_selected();
                }
            });
        })
        .detach();
    }

    /// Select a file or folder of the open folder in the explorer, with everything above it unfolded.
    pub(super) fn reveal_in_explorer(&mut self, path: String, is_dir: bool, cx: &mut Context<Self>) {
        let Some(root) = self.state.explorer.root.clone().filter(|r| is_inside(&path, r)) else {
            return self.report(format!("{} is not in the open folder.", name_of(&path)), true, cx);
        };
        let mut dirs: Vec<String> = std::iter::successors(Some(path.as_str()), |p| parent_of(p)).take_while(|p| is_inside(p, &root) && *p != root).map(String::from).collect();
        if !is_dir {
            dirs.remove(0);
        }
        dirs.iter().for_each(|d| self.state.explorer.expand(d));
        dirs.push(root);
        dirs.reverse();
        self.state.explorer.selected = Some(path);
        self.explorer_ui.reveal = true;
        self.show_side_view(SideView::Explorer, cx);
        self.refresh_dirs(dirs, cx);
    }

    pub fn reveal_active_file(&mut self, cx: &mut Context<Self>) {
        match self.state.doc().map(|d| d.doc.path.clone()) {
            Some(Some(p)) => self.reveal_in_explorer(p.to_string_lossy().into_owned(), false, cx),
            Some(None) => self.report("This document has no file yet.", true, cx),
            None => {}
        }
    }

    /// Watch the folders on screen, and look at everything again when the window gets the focus back.
    pub(super) fn attach_explorer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.refresh_explorer(cx);
                this.check_open_files(cx);
                // ---- what was copied in other programs (ui::clips)
                this.remember_clipboard(cx);
            } else {
                // ---- auto save (ui::files)
                this.save_on_focus_change(cx);
            }
        })
        .detach();
        let svc = self.services.clone();
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(POLL).await;
            let Ok(dirs) = this.update(cx, |this, _| {
                let visible = this.state.sidebar && this.state.side_view == SideView::Explorer;
                if visible { this.state.explorer.shown_dirs() } else { vec![] }
            }) else {
                return;
            };
            let mut changed = vec![];
            for d in dirs {
                let now = svc.call("fs:stat", vec![json!(d)]).await.ok().and_then(|v| v["mtime"].as_f64());
                if this.update(cx, |this, _| this.explorer_ui.seen.get(&d).is_none_or(|s| Some(*s) != now)).unwrap_or(false) {
                    changed.push(d);
                }
            }
            if !changed.is_empty() {
                let _ = this.update(cx, |this, cx| this.refresh_dirs(changed, cx));
            }
        })
        .detach();
    }

    // ---- create, rename, delete

    pub fn new_entry(&mut self, folder: bool, dir: Option<String>, cx: &mut Context<Self>) {
        let Some(dir) = dir.or_else(|| self.state.explorer.target_dir()) else {
            self.state.set_status("Open a folder first", false);
            cx.notify();
            return;
        };
        let title = format!("New {} in {}", if folder { "folder" } else { "file" }, name_of(dir.trim_end_matches(['/', '\\'])));
        let kind = if folder { PromptKind::NewFolder(dir) } else { PromptKind::NewFile(dir) };
        self.state.open_prompt(PromptState::text(kind, title, ""));
        cx.notify();
    }

    /// F2 and the menu: rename the selected row, or the file in the editor when the tree has no selection.
    pub fn rename_entry(&mut self, path: Option<String>, cx: &mut Context<Self>) {
        let open = || self.state.doc().and_then(|d| d.doc.path.as_ref()).map(|p| p.to_string_lossy().into_owned());
        let picked = path.or_else(|| if self.state.focus == Focus::Explorer { self.state.explorer.selected.clone() } else { open() });
        if let Some(p) = picked {
            let name = name_of(&p).to_string();
            self.state.open_prompt(PromptState::text(PromptKind::Rename(p), format!("Rename {name}"), &name));
        }
        cx.notify();
    }

    /// Enter in the question box.
    pub(super) fn submit_prompt(&mut self, cx: &mut Context<Self>) {
        let Some((kind, answer)) = self.state.prompt.as_ref().and_then(|p| Some((p.kind.clone(), p.answer()?))) else { return };
        match kind {
            PromptKind::ReopenWithEncoding | PromptKind::SaveWithEncoding => {
                self.state.close_prompt();
                self.encoding_chosen(kind == PromptKind::SaveWithEncoding, answer, cx);
            }
            kind => self.submit_name(kind, answer, cx),
        }
    }

    /// Enter in the name box. The box stays open with a message when the name cannot be used.
    fn submit_name(&mut self, kind: PromptKind, name: String, cx: &mut Context<Self>) {
        let old = match &kind {
            PromptKind::Rename(p) => name_of(p).to_string(),
            _ => String::new(),
        };
        if name == old && !old.is_empty() {
            self.state.close_prompt();
            return cx.notify();
        }
        if let Err(e) = check_name(&name, cfg!(windows)) {
            return self.prompt_error(e, cx);
        }
        let (channel, args, target) = match &kind {
            PromptKind::NewFile(dir) => ("fs:createFile", vec![json!(join(dir, &name))], join(dir, &name)),
            PromptKind::NewFolder(dir) => ("fs:mkdir", vec![json!(join(dir, &name))], join(dir, &name)),
            PromptKind::Rename(from) => {
                let to = join(parent_of(from).unwrap_or_default(), &name);
                ("fs:rename", vec![json!(from), json!(to)], to)
            }
            _ => return,
        };
        let svc = self.services.clone();
        cx.spawn(async move |this, cx| {
            // creating a folder that exists succeeds silently in the service; the user should know
            let exists = !matches!(kind, PromptKind::Rename(_)) && svc.call("fs:stat", vec![json!(target)]).await.is_ok_and(|v| v["exists"] == true);
            let done = if exists { Err(format!("\"{name}\" already exists")) } else { svc.call(channel, args).await.map(|_| ()) };
            let _ = this.update(cx, |this, cx| match done {
                Err(e) => this.prompt_error(e, cx),
                Ok(()) => {
                    this.state.close_prompt();
                    this.entry_changed(&kind, target, cx);
                }
            });
        })
        .detach();
    }

    fn prompt_error(&mut self, e: String, cx: &mut Context<Self>) {
        match self.state.prompt.as_mut() {
            Some(p) => p.error = Some(e),
            None => self.state.set_status(e, true),
        }
        cx.notify();
    }

    fn entry_changed(&mut self, kind: &PromptKind, target: String, cx: &mut Context<Self>) {
        let mut dirs: Vec<String> = parent_of(&target).map(String::from).into_iter().collect();
        match kind {
            PromptKind::Rename(from) => {
                self.state.explorer.renamed(from, &target);
                self.documents_moved(from, &target, cx);
                dirs.extend(self.state.explorer.shown_dirs().into_iter().filter(|d| is_inside(d, &target)));
                if self.state.explorer.is_expanded(&target) {
                    dirs.push(target.clone());
                }
            }
            _ => dirs.iter().for_each(|d| self.state.explorer.expand(d)),
        }
        self.state.explorer.selected = Some(target.clone());
        if matches!(kind, PromptKind::NewFile(_)) {
            self.open_path(PathBuf::from(&target), cx);
        }
        self.refresh_dirs(dirs, cx);
        cx.notify();
    }

    /// Open documents (and their breakpoints) follow a renamed file or folder.
    fn documents_moved(&mut self, from: &str, to: &str, cx: &mut Context<Self>) {
        for d in &mut self.state.docs {
            let Some(p) = d.doc.path.as_ref().map(|p| p.to_string_lossy().into_owned()).filter(|p| is_inside(p, from)) else { continue };
            d.doc.moved_to(PathBuf::from(format!("{to}{}", &p[from.len()..])));
        }
        let keys: Vec<String> = self.state.debug.breakpoints.by_file.keys().filter(|k| is_inside(k, from)).cloned().collect();
        for k in keys {
            if let Some(list) = self.state.debug.breakpoints.by_file.remove(&k) {
                let new = format!("{to}{}", &k[from.len()..]);
                self.state.debug.breakpoints.by_file.insert(new.clone(), list);
                self.breakpoints_changed(&k, cx);
                self.breakpoints_changed(&new, cx);
            }
        }
        self.watch_open_files();
    }

    pub fn trash_entry(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        let is_dir = self.state.explorer.rows().iter().any(|r| r.entry.path == path && r.entry.is_dir);
        let bin = if cfg!(windows) { "Recycle Bin" } else { "Trash" };
        let msg = format!("Delete {}{}?", name_of(&path), if is_dir { " and everything in it" } else { "" });
        let answer = window.prompt(PromptLevel::Warning, &msg, Some(&format!("You can restore it from the {bin}.")), &[&format!("Move to {bin}") as &str, "Cancel"], cx);
        let svc = self.services.clone();
        cx.spawn(async move |this, cx| {
            if answer.await != Ok(0) {
                return;
            }
            let done = svc.call("fs:trash", vec![json!(path)]).await;
            let _ = this.update(cx, |this, cx| {
                match done {
                    Ok(_) => {
                        this.documents_deleted(&path, cx);
                        this.state.explorer.forget(&path);
                        this.state.set_status(format!("Moved {} to the {bin}", name_of(&path)), false);
                    }
                    Err(e) => this.state.set_status(format!("Could not delete {}: {e}", name_of(&path)), true),
                }
                this.refresh_explorer(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Tabs of deleted files close, except the ones with unsaved text.
    fn documents_deleted(&mut self, path: &str, cx: &mut Context<Self>) {
        let hit: Vec<u64> = self.state.docs.iter().filter(|d| d.doc.path.as_ref().is_some_and(|p| is_inside(&p.to_string_lossy(), path))).map(|d| d.id).collect();
        for id in hit {
            let Some(i) = self.state.index_of(id) else { continue };
            if self.state.docs[i].doc.is_dirty() {
                self.state.docs[i].doc.disk = None;
            } else {
                self.drop_doc(id, cx);
            }
        }
    }

    // ---- drawing

    pub(super) fn explorer_panel(&self, t: &Theme, cx: &mut Context<Self>) -> Div {
        let tool = |id: &'static str, icon: &'static str| {
            div().id(id).size(px(20.)).flex().items_center().justify_center().rounded_sm().cursor_pointer().hover(|s| s.bg(hex(t.hover))).child(svg().path(icon).size(px(14.)).text_color(hex(t.muted)))
        };
        let mut header = div().h(px(32.)).flex_none().flex().items_center().px_3().text_size(px(11.)).text_color(hex(t.muted)).child(div().flex_1().child("EXPLORER"));
        if self.state.explorer.root.is_some() {
            header = header
                .child(tool("explorer-new-file", "icons/new-file.svg").on_click(cx.listener(|this, _, _, cx| this.new_entry(false, None, cx))))
                .child(tool("explorer-new-folder", "icons/new-folder.svg").on_click(cx.listener(|this, _, _, cx| this.new_entry(true, None, cx))))
                .child(tool("explorer-refresh", "icons/debug-restart.svg").on_click(cx.listener(|this, _, _, cx| this.refresh_explorer(cx))));
        }
        let body: AnyElement = match self.state.explorer.root_name() {
            None => div()
                .p_3()
                .flex()
                .flex_col()
                .gap_2()
                .text_size(px(12.))
                .text_color(hex(t.muted))
                .child("No folder is open.")
                .child(super::workbench::button("open-folder", "Open Folder", t).on_click(cx.listener(|this, _, w, cx| this.open_folder_dialog(w, cx))))
                .into_any_element(),
            Some(name) => {
                let count = self.state.explorer.rows().len();
                let theme = *t;
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .child(div().h(px(24.)).flex_none().px_3().flex().items_center().text_size(px(11.)).font_weight(gpui::FontWeight::BOLD).child(name.to_uppercase()))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_h_0()
                            .on_mouse_down(MouseButton::Right, cx.listener(|this, e: &MouseDownEvent, w, cx| this.open_explorer_menu(e.position, None, w, cx)))
                            .child(
                                uniform_list("explorer", count, cx.processor(move |this, range: Range<usize>, _w, cx| {
                                    let rows = this.state.explorer.rows();
                                    let selected = this.state.explorer.selected.clone();
                                    let keyboard = this.state.focus == Focus::Explorer;
                                    let active = this.file_in_front(cx).map(|p| p.to_string_lossy().into_owned());
                                    let lit = lit_row(&rows, selected.as_deref(), active.as_deref(), keyboard);
                                    rows[range.start.min(rows.len())..range.end.min(rows.len())]
                                        .iter()
                                        .enumerate()
                                        .map(|(k, row)| {
                                            let path = Some(row.entry.path.as_str());
                                            let look = match lit == path {
                                                true if keyboard => RowLook::Focused,
                                                true => RowLook::Marked,
                                                false => RowLook::Plain,
                                            };
                                            explorer_row(range.start + k, row, look, &theme, cx)
                                        })
                                        .collect::<Vec<_>>()
                                }))
                                .track_scroll(&self.explorer_scroll)
                                .flex_1(),
                            ),
                    )
                    .into_any_element()
            }
        };
        div().w(px(self.side_width.unwrap_or(240.))).flex_none().flex().flex_col().bg(hex(t.sidebar_bg)).border_r_1().border_color(hex(t.border)).child(header).child(body)
    }

    /// Keep the selected row in view after a key press.
    pub(super) fn reveal_explorer_selection(&self) {
        if self.state.focus == Focus::Explorer {
            self.scroll_to_selected();
        }
    }

    fn scroll_to_selected(&self) {
        if let Some(sel) = self.state.explorer.selected.as_deref() {
            if let Some(i) = self.state.explorer.rows().iter().position(|r| r.entry.path == sel) {
                self.explorer_scroll.scroll_to_item(i, ScrollStrategy::Nearest);
            }
        }
    }

    pub(super) fn open_explorer_menu(&mut self, at: Point<Pixels>, target: Option<(String, bool)>, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle, cx);
        if let Some((p, _)) = &target {
            self.state.explorer.selected = Some(p.clone());
        }
        self.state.focus = Focus::Explorer;
        self.explorer_ui.menu = Some(ExplorerMenu { at, target });
        cx.notify();
    }

    fn close_explorer_menu(&mut self, cx: &mut Context<Self>) {
        self.explorer_ui.menu = None;
        cx.notify();
    }

    pub(super) fn explorer_menu(&self, t: &Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        type Run = Box<dyn Fn(&mut Workbench, &mut Window, &mut Context<Workbench>)>;
        let menu = self.explorer_ui.menu.clone()?;
        let root = self.state.explorer.root.clone()?;
        let dir = match &menu.target {
            Some((p, true)) => p.clone(),
            Some((p, false)) => parent_of(p).unwrap_or(&root).to_string(),
            None => root.clone(),
        };
        let d2 = dir.clone();
        let mut items: Vec<(&'static str, &'static str, Run)> = vec![
            ("menu-new-file", "New File…", Box::new(move |w, _, cx| w.new_entry(false, Some(dir.clone()), cx))),
            ("menu-new-folder", "New Folder…", Box::new(move |w, _, cx| w.new_entry(true, Some(d2.clone()), cx))),
        ];
        if let Some((path, _)) = menu.target {
            let (p1, p2, p3, p4) = (path.clone(), path.clone(), path.clone(), path);
            items.push(("menu-rename", "Rename…", Box::new(move |w, _, cx| w.rename_entry(Some(p1.clone()), cx))));
            items.push(("menu-delete", "Delete", Box::new(move |w, win, cx| w.trash_entry(p2.clone(), win, cx))));
            items.push(("menu-copy-path", "Copy Path", Box::new(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(p3.clone())))));
            items.push(("menu-copy-relative", "Copy Relative Path", Box::new(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(relative(&p4, &root).to_string())))));
        }
        items.push(("menu-refresh", "Refresh", Box::new(|w, _, cx| w.refresh_explorer(cx))));
        items.push(("menu-collapse", "Collapse All", Box::new(|w, _, cx| {
            w.state.explorer.collapse_all();
            cx.notify();
        })));
        let rows = items.into_iter().map(|(id, label, run)| {
            div().id(id).debug_selector(|| id.into()).h(px(26.)).px_3().flex().items_center().rounded_sm().cursor_pointer().hover(|s| s.bg(hex(t.hover))).child(label).on_click(cx.listener(move |this, _, w, cx| {
                this.close_explorer_menu(cx);
                run(this, w, cx);
            }))
        });
        let panel = div()
            .occlude()
            .w(px(200.))
            .p_1()
            .flex()
            .flex_col()
            .bg(hex(t.sidebar_bg))
            .border_1()
            .border_color(hex(t.border))
            .rounded_md()
            .shadow_lg()
            .text_size(px(13.))
            .text_color(hex(t.fg))
            .children(rows)
            .on_mouse_down_out(cx.listener(|this, _, _, cx| this.close_explorer_menu(cx)));
        Some(deferred(anchored().position(menu.at).snap_to_window().child(panel)).with_priority(1).into_any_element())
    }

    /// The question box at the top of the window (names, encodings).
    pub(super) fn prompt_overlay(&self, t: &Theme, cx: &mut Context<Self>) -> Option<Div> {
        const VISIBLE: usize = 12;
        let p = self.state.prompt.as_ref()?;
        let start = p.selected.saturating_sub(VISIBLE - 1);
        let rows = p.shown.iter().enumerate().skip(start).take(VISIBLE).map(|(k, &i)| {
            div()
                .id(("prompt-item", i))
                .h(px(26.))
                .px_3()
                .flex()
                .items_center()
                .rounded_sm()
                .when(k == p.selected, |s| s.bg(hex(t.selection)))
                .hover(|s| s.bg(hex(t.hover)))
                .child(p.items[i].0.clone())
                .on_click(cx.listener(move |this, _, w, cx| {
                    if let Some(p) = this.state.prompt.as_mut() {
                        p.selected = k;
                    }
                    this.enter(false, w, cx);
                }))
        });
        let panel = div()
            .id("prompt")
            .w(px(520.))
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
            .child(div().px_1().text_color(hex(t.muted)).text_size(px(12.)).child(p.title.clone()))
            .child(field_view(&p.query, true, if p.items.is_empty() { "Name" } else { "Type to filter" }, t))
            .children(rows)
            .when(!p.items.is_empty() && p.shown.is_empty(), |s| s.child(div().px_3().py_1().text_color(hex(t.muted)).child("No match")))
            .when_some(p.error.clone(), |s, e| s.child(div().px_1().text_color(hex(t.error)).child(e)))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        Some(div().absolute().top_0().left_0().size_full().flex().justify_center().items_start().child(panel).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
            this.state.close_prompt();
            cx.notify();
        })))
    }
}

#[derive(Clone, Copy, PartialEq)]
enum RowLook {
    Plain,
    /// Selected, or the file in the editor.
    Marked,
    /// Selected while the tree has the keyboard.
    Focused,
}

/// The one row with a background: the selection while the keyboard is in the tree, else the file in front if it is listed.
fn lit_row<'a>(rows: &[Row], selected: Option<&'a str>, active: Option<&'a str>, keyboard: bool) -> Option<&'a str> {
    let listed = active.filter(|a| rows.iter().any(|r| r.entry.path == *a));
    if keyboard { selected.or(listed) } else { listed.or(selected) }
}

fn explorer_row(ix: usize, row: &Row, look: RowLook, t: &Theme, cx: &mut Context<Workbench>) -> Stateful<Div> {
    let (path, menu_path) = (row.entry.path.clone(), row.entry.path.clone());
    let is_dir = row.entry.is_dir;
    let chevron: AnyElement = if is_dir {
        svg().path(if row.expanded { "icons/chevron-down.svg" } else { "icons/chevron-right.svg" }).size(px(14.)).flex_none().text_color(hex(t.muted)).into_any_element()
    } else {
        div().w(px(14.)).flex_none().into_any_element()
    };
    div()
        .id(("explorer-row", ix))
        .debug_selector(|| format!("explorer-row-{ix}"))
        .h(px(22.))
        .w_full()
        .pl(px(8. + 12. * row.depth as f32))
        .pr_2()
        .flex()
        .items_center()
        .gap_1()
        .text_size(px(13.))
        .whitespace_nowrap()
        .when(look == RowLook::Marked, |s| s.bg(hex(t.hover)))
        .when(look == RowLook::Focused, |s| s.bg(hex(t.selection)))
        .hover(|s| s.bg(hex(t.hover)))
        .child(chevron)
        .child(svg().path(if is_dir { "icons/folder.svg" } else { "icons/file.svg" }).size(px(15.)).flex_none().text_color(if is_dir { hex(t.accent) } else { hex(t.muted) }))
        .child(div().flex_1().min_w_0().truncate().child(SharedString::from(row.entry.name.clone())))
        .on_mouse_down(MouseButton::Right, cx.listener(move |this, e: &MouseDownEvent, w, cx| {
            cx.stop_propagation();
            this.open_explorer_menu(e.position, Some((menu_path.clone(), is_dir)), w, cx);
        }))
        .on_click(cx.listener(move |this, _, w, cx| {
            w.focus(&this.focus_handle, cx);
            this.state.explorer.selected = Some(path.clone());
            this.state.focus = Focus::Explorer;
            if is_dir {
                this.toggle_dir(path.clone(), cx);
            } else {
                this.open_path(PathBuf::from(&path), cx);
            }
        }))
}

#[cfg(all(test, feature = "test-support"))]
#[path = "explorer_tests.rs"]
mod tests;
