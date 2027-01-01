//! Peek Definition: the code around a definition in a panel between the lines of the editor, under the line of the
//! caret. Go to Definition finds its places here too, and shows them in the panel when there are several.
use super::diff_pane::{code_text, first_row};
use super::editor_element::{hex, mono_font, row_spans, Gap};
use super::workbench::{apply_settings, load_document, Workbench};
use crate::document::Document;
use crate::editor::display::RowSpan;
use crate::editor::Motion;
use crate::lsp::{parse_locations, Location};
use crate::state::{EditCmd, Focus};
use crate::theme::Theme;
use crate::view::line_height;
use futures::future::LocalBoxFuture;
use futures::FutureExt;
use gpui::prelude::*;
use gpui::{div, px, svg, uniform_list, AnyElement, ClickEvent, Context, Pixels, ScrollStrategy, UniformListScrollHandle};
use serde_json::json;
use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};

const MIN_ROWS: usize = 4;
const MAX_ROWS: usize = 16;
const LIST_WIDTH: f32 = 260.0;

/// Where a name is defined; `None` when nobody answered.
pub(super) type Definitions = LocalBoxFuture<'static, Option<Result<Vec<Location>, String>>>;

pub struct Peek {
    doc: u64,
    group: usize,
    /// Caret and text the question was about: the panel belongs to them.
    head: usize,
    version: u64,
    /// Height in rows of the editor.
    rows: usize,
    /// Scrolling before the panel made room for itself, and after.
    scrolled: (f32, f32),
    pub targets: Vec<Location>,
    pub selected: usize,
    /// The files of the targets as far as they were looked at.
    files: HashMap<PathBuf, Result<Document, String>>,
    code: UniformListScrollHandle,
    list: UniformListScrollHandle,
    /// Characters the code is moved to the left.
    shift: usize,
}

impl Peek {
    fn target(&self) -> &Location {
        &self.targets[self.selected]
    }

    fn shown(&self) -> Option<&Result<Document, String>> {
        self.files.get(&self.target().path)
    }

    fn show_target(&mut self) {
        self.shift = 0;
        self.code.scroll_to_item_strict(self.target().line, ScrollStrategy::Center);
        self.list.scroll_to_item(self.selected, ScrollStrategy::Nearest);
    }
}

/// The name at a place, as bytes of its line.
fn name_at(doc: &Document, at: &Location) -> Range<usize> {
    let m = &doc.model;
    let word = m.word_at(m.pos_from_utf16(at.line, at.col16));
    let start = m.rope().line_to_byte(at.line.min(m.line_count() - 1));
    let byte = |p: usize| m.rope().char_to_byte(p).saturating_sub(start);
    byte(word.start)..byte(word.end)
}

fn file_name(p: &Path) -> String {
    p.file_name().map_or_else(|| p.to_string_lossy().into_owned(), |n| n.to_string_lossy().into_owned())
}

impl Workbench {
    // ---- where a name is defined

    /// Ask who knows this document. `None` when nobody does.
    fn definitions(&mut self, cx: &mut Context<Self>) -> Option<Definitions> {
        let (id, (line, character)) = self.state.doc().map(|d| (d.id, d.doc.model.utf16_pos(d.doc.model.primary().head)))?;
        if self.can(id, "definitionProvider") {
            let answer = self.lsp_request(id, "textDocument/definition", json!({ "position": { "line": line, "character": character } }), cx)?;
            return Some(async move { Some(answer.await.ok()?.map(|v| parse_locations(&v, tm_core::platform()))) }.boxed_local());
        }
        // ---- Java works without a server (ui::java_view)
        self.java_definitions()
    }

    /// Go to the definition of the name at the caret, or show it in the panel (`peek`, or when there are several).
    pub fn find_definitions(&mut self, peek: bool, cx: &mut Context<Self>) {
        self.close_peek();
        let Some((id, head)) = self.state.doc().map(|d| (d.id, d.doc.model.primary().head)) else { return };
        let Some(answer) = self.definitions(cx) else {
            self.state.set_status("No language server is ready to find definitions in this file", false);
            return cx.notify();
        };
        cx.spawn(async move |this, cx| {
            let Some(answer) = answer.await else { return };
            let _ = this.update(cx, |this, cx| {
                cx.notify();
                let mut places: Vec<Location> = vec![];
                match answer {
                    Err(e) => return this.state.set_status(e, true),
                    Ok(l) => l.into_iter().for_each(|mut p| {
                        p.path = this.open_path_like(p.path);
                        if !places.contains(&p) {
                            places.push(p);
                        }
                    }),
                }
                match places.len() {
                    0 => this.state.set_status("No definition found", false),
                    1 if !peek => this.open_place(places.remove(0), cx),
                    // the caret went elsewhere while the answer was on its way
                    _ if this.state.doc().is_none_or(|d| d.id != id || d.doc.model.primary().head != head) => {}
                    _ => this.open_peek(places, cx),
                }
            });
        })
        .detach();
    }

    fn open_place(&mut self, at: Location, cx: &mut Context<Self>) {
        self.open_at(at.path, at.line, at.col16, 0, cx);
    }

    // ---- the panel

    fn open_peek(&mut self, targets: Vec<Location>, cx: &mut Context<Self>) {
        if self.pane_in_front().is_some() || self.features.settings.model.open {
            return;
        }
        self.close_completion();
        self.lsp.hover = None;
        self.state.focus = Focus::Editor;
        let before = self.state.doc().map_or(0.0, |d| d.scroll_top);
        self.state.reveal_caret();
        let (visible, group) = (self.state.viewport_lines, self.state.groups.focused);
        let rows = (visible / 2).clamp(MIN_ROWS, MAX_ROWS);
        let Some(d) = self.state.doc_mut() else { return };
        let head = d.doc.model.primary().head;
        let row = below_line(&d.doc, head);
        // the whole panel in view, but never at the cost of the line it is about
        d.scroll_top = d.scroll_top.max((row + 1 + rows) as f32 - visible as f32).min(row as f32);
        let mut p = Peek {
            doc: d.id,
            group,
            head,
            version: d.doc.model.version(),
            rows,
            scrolled: (before, d.scroll_top),
            targets,
            selected: 0,
            files: HashMap::new(),
            code: UniformListScrollHandle::new(),
            list: UniformListScrollHandle::new(),
            shift: 0,
        };
        p.show_target();
        self.lsp.peek = Some(p);
        self.load_peek(cx);
        cx.notify();
    }

    /// Read the chosen target's file, or take the text of its open document.
    fn load_peek(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.lsp.peek.as_ref().filter(|p| p.shown().is_none()).map(|p| p.target().path.clone()) else { return };
        if let Some(i) = self.state.find_open_path(&path) {
            let d = &self.state.docs[i].doc;
            let copy = Document::open(path.clone(), &d.model.text(), d.encoding.clone(), d.bom, d.eol);
            return self.peek_loaded(path, Ok(copy), cx);
        }
        let svc = self.services.clone();
        cx.spawn(async move |this, cx| {
            let loaded = load_document(&svc, path.clone()).await;
            let _ = this.update(cx, |this, cx| this.peek_loaded(path, loaded, cx));
        })
        .detach();
    }

    fn peek_loaded(&mut self, path: PathBuf, mut loaded: Result<Document, String>, cx: &mut Context<Self>) {
        if let Ok(d) = loaded.as_mut() {
            apply_settings(&self.services, d);
        }
        if let Some(p) = self.lsp.peek.as_mut() {
            p.files.insert(path, loaded);
            p.show_target();
        }
        cx.notify();
    }

    fn select_peek(&mut self, i: usize, cx: &mut Context<Self>) {
        if let Some(p) = self.lsp.peek.as_mut().filter(|p| i < p.targets.len()) {
            p.selected = i;
            p.show_target();
        }
        self.load_peek(cx);
        cx.notify();
    }

    pub(super) fn close_peek(&mut self) {
        let Some(p) = self.lsp.peek.take() else { return };
        // back to where the text was, unless it was scrolled since
        if let Some(d) = self.state.doc_mut().filter(|d| d.id == p.doc && d.scroll_top == p.scrolled.1) {
            d.scroll_top = p.scrolled.0;
        }
    }

    fn open_peeked(&mut self, cx: &mut Context<Self>) {
        let Some(at) = self.lsp.peek.as_ref().map(|p| p.target().clone()) else { return };
        self.close_peek();
        self.open_place(at, cx);
        cx.notify();
    }

    /// Called on every frame: the panel goes when its document, caret or text is no longer what it was opened for.
    pub(super) fn peek_sync(&mut self) {
        let group = self.state.groups.focused;
        let stays = |p: &Peek| p.group == group && self.state.doc().is_some_and(|d| d.id == p.doc && d.doc.model.version() == p.version && d.doc.model.primary().head == p.head);
        if self.lsp.peek.as_ref().is_some_and(|p| !stays(p)) {
            // the caret that moved has chosen its own place on screen
            self.lsp.peek = None;
        }
    }

    /// Keys of the open panel. True when the key is used up; any other key closes it and does its own work.
    pub(super) fn peek_key(&mut self, cmd: EditCmd, cx: &mut Context<Self>) -> bool {
        if self.state.focus != Focus::Editor {
            return false;
        }
        let height = line_height(self.state.text_size());
        let Some(p) = self.lsp.peek.as_mut() else { return false };
        let several = p.targets.len() > 1;
        let last = p.shown().and_then(|d| d.as_ref().ok()).map_or(0, |d| d.model.line_count() - 1);
        let top = first_row(&p.code, height);
        let scroll = |p: &Peek, row: usize| p.code.scroll_to_item_strict(row.min(last), ScrollStrategy::Top);
        cx.notify();
        match cmd {
            EditCmd::Move(Motion::Up, false) if several => {
                let to = p.selected.saturating_sub(1);
                self.select_peek(to, cx);
            }
            EditCmd::Move(Motion::Down, false) if several => {
                let to = p.selected + 1;
                self.select_peek(to, cx);
            }
            EditCmd::Move(Motion::Up, false) => scroll(p, top.saturating_sub(1)),
            EditCmd::Move(Motion::Down, false) => scroll(p, top + 1),
            EditCmd::Move(Motion::PageUp(_), false) => scroll(p, top.saturating_sub(p.rows - 2)),
            EditCmd::Move(Motion::PageDown(_), false) => scroll(p, top + p.rows - 2),
            EditCmd::Move(Motion::Left, false) => p.shift = p.shift.saturating_sub(4),
            EditCmd::Move(Motion::Right, false) => p.shift += 4,
            EditCmd::Enter => self.open_peeked(cx),
            EditCmd::Escape => self.close_peek(),
            _ => {
                self.close_peek();
                return false;
            }
        }
        true
    }

    // ---- drawing

    /// The room the editor leaves for the panel.
    pub(super) fn peek_gap(&self, group: usize, line_height: Pixels) -> Option<Gap> {
        let p = self.lsp.peek.as_ref().filter(|p| p.group == group && group == self.state.groups.focused)?;
        let d = self.state.doc().filter(|d| d.id == p.doc)?;
        Some(Gap { row: below_line(&d.doc, p.head), height: line_height * p.rows as f32 })
    }

    pub(super) fn peek_panel(&self, group: usize, t: &Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let size = self.state.text_size();
        let row = px(line_height(size));
        let gap = self.peek_gap(group, row)?;
        let p = self.lsp.peek.as_ref()?;
        let top = row * ((gap.row + 1) as f32 - self.state.doc()?.scroll_top);
        let at = p.target();
        let folder = at.path.parent().map(|d| self.relative_name(d)).unwrap_or_default();
        let count = if p.targets.len() > 1 { format!("{} of {}", p.selected + 1, p.targets.len()) } else { String::new() };
        let header = div()
            .h(px(26.))
            .flex_none()
            .px_3()
            .flex()
            .items_center()
            .gap_3()
            .whitespace_nowrap()
            .overflow_hidden()
            .bg(hex(t.sidebar_bg))
            .border_b_1()
            .border_color(hex(t.border))
            .text_size(px(12.))
            .child(div().flex_none().font_weight(gpui::FontWeight::BOLD).child(format!("{}:{}", file_name(&at.path), at.line + 1)))
            .child(div().flex_1().min_w_0().overflow_hidden().text_color(hex(t.muted)).child(folder))
            .child(div().flex_none().text_color(hex(t.muted)).child(count))
            .child(
                div().id("peek-close").debug_selector(|| "peek-close".into()).size(px(18.)).flex_none().flex().items_center().justify_center().rounded_sm().cursor_pointer().hover(|s| s.bg(hex(t.hover))).child(svg().path("icons/close.svg").size(px(12.)).text_color(hex(t.muted))).on_click(cx.listener(|w, _, _, cx| {
                    w.close_peek();
                    cx.notify();
                })),
            );
        let note = |text: String, color: u32| div().flex_1().p_3().text_size(px(12.)).text_color(hex(color)).child(text).into_any_element();
        let code = match p.shown() {
            None => note("Loading…".into(), t.muted),
            Some(Err(e)) => note(e.clone(), t.error),
            Some(Ok(d)) => self.peek_code(d, row, size, t, cx),
        };
        let mut body = div().flex_1().min_h_0().flex().child(code);
        if p.targets.len() > 1 {
            body = body.child(self.peek_list(p, t, cx));
        }
        Some(
            div()
                .id("peek")
                .debug_selector(|| "peek".into())
                .occlude()
                .cursor_default()
                .absolute()
                .left_0()
                .right_0()
                .top(top)
                .h(gap.height)
                .flex()
                .flex_col()
                .bg(hex(t.bg))
                .border_t_2()
                .border_b_2()
                .border_color(hex(t.accent))
                .child(header)
                .child(body)
                .into_any_element(),
        )
    }

    fn peek_code(&self, d: &Document, height: Pixels, size: f32, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let (theme, lines) = (*t, d.model.line_count());
        let digits = lines.to_string().len().max(3);
        uniform_list("peek-code", lines, cx.processor(move |w, range: Range<usize>, _, cx| {
            let Some(p) = w.lsp.peek.as_ref() else { return vec![] };
            let Some(Ok(d)) = p.shown() else { return vec![] };
            let m = &d.model;
            let range = range.start.min(m.line_count())..range.end.min(m.line_count());
            let texts: Vec<String> = range.clone().map(|l| m.line(l)).collect();
            let rows: Vec<RowSpan> = range.clone().zip(&texts).map(|(line, s)| RowSpan { line, from: 0, to: s.chars().count(), last: true }).collect();
            let (at, name) = (p.target(), name_at(d, p.target()));
            range
                .zip(texts)
                .zip(row_spans(d, &rows))
                .map(|((l, text), spans)| {
                    let here = l == at.line;
                    let marks = if here { vec![name.clone()] } else { vec![] };
                    div()
                        .id(("peek-line", l))
                        .debug_selector(|| format!("peek-line-{l}"))
                        .h(height)
                        .w_full()
                        .flex()
                        .items_center()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .font(mono_font())
                        .text_size(px(size))
                        .when(here, |d| d.bg(hex(theme.line_highlight)))
                        .child(div().flex_none().px_3().text_color(hex(if here { theme.gutter_active_fg } else { theme.gutter_fg })).child(format!("{:>digits$}", l + 1)))
                        .child(code_text(&text, spans, &marks, theme.find_match, p.shift, &theme))
                        .on_click(cx.listener(|w, e: &ClickEvent, _, cx| {
                            if e.click_count() > 1 {
                                w.open_peeked(cx);
                            }
                        }))
                })
                .collect::<Vec<_>>()
        }))
        .track_scroll(&self.lsp.peek.as_ref().map(|p| p.code.clone()).unwrap_or_default())
        .flex_1()
        .into_any_element()
    }

    fn peek_list(&self, p: &Peek, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let theme = *t;
        let rows = uniform_list("peek-targets", p.targets.len(), cx.processor(move |w, range: Range<usize>, _, cx| {
            let Some(p) = w.lsp.peek.as_ref() else { return vec![] };
            (range.start.min(p.targets.len())..range.end.min(p.targets.len()))
                .map(|i| {
                    let at = &p.targets[i];
                    div()
                        .id(("peek-target", i))
                        .debug_selector(|| format!("peek-target-{i}"))
                        .h(px(22.))
                        .w_full()
                        .px_2()
                        .flex()
                        .items_center()
                        .gap_2()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_size(px(12.))
                        .cursor_pointer()
                        .when(i == p.selected, |d| d.bg(hex(theme.selection)))
                        .hover(|s| s.bg(hex(theme.hover)))
                        .child(div().flex_none().child(format!("{}:{}", file_name(&at.path), at.line + 1)))
                        .child(div().text_size(px(11.)).text_color(hex(if i == p.selected { theme.on_selection(theme.muted) } else { theme.muted })).child(at.path.parent().map(|d| w.relative_name(d)).unwrap_or_default()))
                        .on_click(cx.listener(move |w, e: &ClickEvent, _, cx| {
                            w.select_peek(i, cx);
                            if e.click_count() > 1 {
                                w.open_peeked(cx);
                            }
                        }))
                })
                .collect::<Vec<_>>()
        }))
        .track_scroll(&p.list)
        .flex_1();
        div().w(px(LIST_WIDTH)).flex_none().flex().flex_col().border_l_1().border_color(hex(t.border)).bg(hex(t.sidebar_bg)).child(rows).into_any_element()
    }
}

/// The last screen row of the line with a character.
fn below_line(doc: &Document, pos: usize) -> usize {
    let line = doc.view.header_of(doc.model.line_col(pos).0);
    doc.view.first_row(line) + doc.view.rows_of(line).max(1) - 1
}
