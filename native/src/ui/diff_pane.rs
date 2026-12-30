//! A comparison of two texts, side by side or inline, with the options of the `diff.*` settings. The engine is
//! [`crate::compare::diff`]; texts that come from an open document follow its edits.
use super::editor_element::{hex, mono_font};
use super::panes;
use super::text_input::{field_keys, FieldKey};
use super::workbench::Workbench;
use crate::compare::diff::{html_report, hunks, inline, rows, split_lines, stats, Hunk, Lines, Options, Part, Row, Stats};
use crate::editor::Motion;
use crate::state::EditCmd;
use crate::syntax::{Language, Span, Syntax};
use crate::theme::Theme;
use gpui::prelude::*;
use gpui::{combine_highlights, div, px, uniform_list, App, ClipboardItem, Context, Div, FocusHandle, Focusable, HighlightStyle, ScrollStrategy, SharedString, Stateful, StyledText, UniformListScrollHandle, WeakEntity, Window};
use ropey::Rope;
use serde_json::{json, Value};
use std::ops::Range;

const ROW: f32 = 19.0;
/// Together more lines than this: long equal stretches are always left out.
const BIG: usize = 40_000;
const MAX_HIGHLIGHT: usize = 1 << 20;

#[derive(Clone, Debug, PartialEq)]
pub struct Prefs {
    pub inline: bool,
    pub options: Options,
    pub collapse: bool,
    pub context: usize,
    pub chars: bool,
}

impl Prefs {
    pub fn from_settings(s: &Value) -> Self {
        let on = |k: &str, d: bool| s[format!("diff.{k}")].as_bool().unwrap_or(d);
        Self {
            inline: on("inline", false),
            options: Options { ignore_case: on("ignoreCase", false), ignore_whitespace: on("ignoreWhitespace", false), ignore_blank: on("ignoreBlank", false), ignore_eol: on("ignoreEol", true) },
            collapse: on("collapse", false),
            context: s["diff.context"].as_u64().unwrap_or(3).min(50) as usize,
            chars: s["diff.granularity"] == "char",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Side {
    pub name: String,
    pub text: String,
    /// The open document this side shows, and the version of it that `text` is.
    pub doc: Option<(u64, u64)>,
}

impl Side {
    pub fn text(name: impl Into<String>, text: impl Into<String>) -> Self {
        Self { name: name.into(), text: text.into(), doc: None }
    }
}

struct Half {
    lines: Lines,
    rope: Rope,
    syntax: Option<Syntax>,
}

impl Half {
    fn new(side: &Side) -> Self {
        let lines = split_lines(&side.text);
        let rope = Rope::from_str(&lines.lines.join("\n"));
        // names look like "src/a.rs @ HEAD" or "/w/a.rs (on disk)"
        let file = side.name.split(" @ ").next().unwrap_or_default().split(" (").next().unwrap_or_default();
        let mut syntax = Syntax::new(Language::from_path(file)).filter(|_| side.text.len() <= MAX_HIGHLIGHT);
        syntax.iter_mut().for_each(|s| s.parse(&rope));
        Self { lines, rope, syntax }
    }

    fn eol(&self) -> &'static str {
        match self.lines.eols.first() {
            Some(&"\r\n") => "CRLF",
            Some(&"\r") => "CR",
            Some(&"\n") => "LF",
            _ => "",
        }
    }

    fn spans(&self, line: usize) -> Vec<Span> {
        self.syntax.as_ref().and_then(|s| s.highlight_lines(&self.rope, line..line + 1).pop()).unwrap_or_default()
    }
}

/// What one list row shows.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Shown {
    Pair(Row),
    /// Inline view: a line of one side only.
    Removed(usize, usize),
    Added(usize, usize),
}

pub struct DiffPane {
    wb: WeakEntity<Workbench>,
    pub title: String,
    pub left: Side,
    pub right: Side,
    pub prefs: Prefs,
    halves: (Half, Half),
    hunks: Vec<Hunk>,
    pub stats: Stats,
    shown: Vec<Shown>,
    /// The first row of every difference.
    starts: Vec<usize>,
    pub current: Option<usize>,
    /// Columns scrolled to the right.
    shift: usize,
    scroll: UniformListScrollHandle,
    focus_handle: FocusHandle,
}

impl DiffPane {
    pub fn new(wb: WeakEntity<Workbench>, title: impl Into<String>, left: Side, right: Side, prefs: Prefs, cx: &mut Context<Self>) -> Self {
        let halves = (Half::new(&left), Half::new(&right));
        let mut p = Self {
            wb,
            title: title.into(),
            left,
            right,
            prefs,
            halves,
            hunks: vec![],
            stats: Stats::default(),
            shown: vec![],
            starts: vec![],
            current: None,
            shift: 0,
            scroll: UniformListScrollHandle::new(),
            focus_handle: cx.focus_handle(),
        };
        p.compare();
        p.go(0);
        p
    }

    fn compare(&mut self) {
        let (a, b) = (&self.halves.0.lines, &self.halves.1.lines);
        self.hunks = hunks(a, b, self.prefs.options);
        self.stats = stats(&self.hunks);
        let collapse = self.prefs.collapse || a.lines.len() + b.lines.len() > BIG;
        let rows = rows(&self.hunks, collapse.then_some(self.prefs.context));
        self.shown.clear();
        self.starts.clear();
        let mut k = 0;
        while k < rows.len() {
            let Row::Change(_, _, n) = rows[k] else {
                self.shown.push(Shown::Pair(rows[k].clone()));
                k += 1;
                continue;
            };
            self.starts.push(self.shown.len());
            let end = (k..rows.len()).find(|i| !matches!(rows[*i], Row::Change(_, _, m) if m == n)).unwrap_or(rows.len());
            if self.prefs.inline {
                self.shown.extend(rows[k..end].iter().filter_map(|r| if let Row::Change(Some(x), _, _) = r { Some(Shown::Removed(*x, n)) } else { None }));
                self.shown.extend(rows[k..end].iter().filter_map(|r| if let Row::Change(_, Some(y), _) = r { Some(Shown::Added(*y, n)) } else { None }));
            } else {
                self.shown.extend(rows[k..end].iter().cloned().map(Shown::Pair));
            }
            k = end;
        }
        self.current = self.current.filter(|_| !self.starts.is_empty()).map(|c| c.min(self.starts.len() - 1));
    }

    /// New text for a side that shows an open document.
    pub(super) fn follow(&mut self, left: bool, text: String, version: u64, cx: &mut Context<Self>) {
        let side = if left { &mut self.left } else { &mut self.right };
        side.text = text;
        side.doc.iter_mut().for_each(|d| d.1 = version);
        let half = Half::new(side);
        if left { self.halves.0 = half } else { self.halves.1 = half }
        self.compare();
        cx.notify();
    }

    pub fn differences(&self) -> usize {
        self.starts.len()
    }

    fn go(&mut self, n: usize) {
        if let Some(row) = self.starts.get(n) {
            self.current = Some(n);
            self.scroll.scroll_to_item(*row, ScrollStrategy::Center);
        }
    }

    /// The next or previous difference, going round at the ends.
    pub fn step(&mut self, forward: bool, cx: &mut Context<Self>) {
        let n = self.starts.len();
        if n > 0 {
            self.go(match self.current {
                Some(c) => (c + if forward { 1 } else { n - 1 }) % n,
                None => 0,
            });
            cx.notify();
        }
    }

    pub fn swap(&mut self, cx: &mut Context<Self>) {
        std::mem::swap(&mut self.left, &mut self.right);
        std::mem::swap(&mut self.halves.0, &mut self.halves.1);
        self.compare();
        cx.notify();
    }

    /// Change an option here and in the settings, for the next comparison.
    fn set(&mut self, key: &'static str, value: Value, change: impl FnOnce(&mut Prefs), cx: &mut Context<Self>) {
        change(&mut self.prefs);
        self.compare();
        let _ = self.wb.update(cx, |w, _| w.save_settings(json!({ format!("diff.{key}"): value })));
        cx.notify();
    }

    pub fn report(&self) -> String {
        let p = &self.prefs;
        html_report((&self.left.name, &self.right.name), (&self.left.text, &self.right.text), p.options, p.collapse.then_some(p.context), p.chars)
    }

    /// The lines of the current difference: the new ones, or the removed ones where nothing replaced them.
    fn current_text(&self) -> Option<String> {
        let h = self.hunks.iter().filter(|h| h.is_change()).nth(self.current?)?;
        let lines = if h.b.is_empty() { &self.halves.0.lines.lines[h.a.clone()] } else { &self.halves.1.lines.lines[h.b.clone()] };
        Some(lines.join("\n") + "\n")
    }

    /// Show the current difference in the document that is compared, to edit it there.
    fn edit(&mut self, line: Option<usize>, cx: &mut Context<Self>) {
        let at = self.current.and_then(|c| self.hunks.iter().filter(|h| h.is_change()).nth(c));
        let (doc, line) = match (self.right.doc, self.left.doc) {
            (Some(d), _) => (d.0, line.or(at.map(|h| h.b.start)).unwrap_or(0)),
            (None, Some(d)) => (d.0, at.map_or(0, |h| h.a.start)),
            _ => return,
        };
        let wb = self.wb.clone();
        // the workbench may be drawing this view right now
        cx.defer(move |cx| {
            let _ = wb.update(cx, |w, cx| {
                let path = w.state.index_of(doc).map(|i| {
                    w.state.activate(i);
                    w.state.docs[i].doc.path.clone()
                });
                if let Some(Some(path)) = path {
                    w.open_at(path, line, 0, 0, cx);
                }
                cx.notify();
            });
        });
    }

    fn key(&mut self, key: FieldKey, _: &mut Window, cx: &mut Context<Self>) {
        let top = first_row(&self.scroll, ROW);
        let last = self.shown.len().saturating_sub(1);
        let to = |s: &Self, row: usize| s.scroll.scroll_to_item_strict(row.min(last), ScrollStrategy::Top);
        match key {
            FieldKey::Edit(EditCmd::Escape) => {
                let wb = self.wb.clone();
                cx.defer(move |cx| {
                    let _ = wb.update(cx, |w, cx| w.close_front_pane(cx));
                });
            }
            FieldKey::Edit(EditCmd::Move(Motion::Up, _)) => to(self, top.saturating_sub(1)),
            FieldKey::Edit(EditCmd::Move(Motion::Down, _)) => to(self, top + 1),
            FieldKey::Edit(EditCmd::Move(Motion::PageUp(_), _)) => to(self, top.saturating_sub(25)),
            FieldKey::Edit(EditCmd::Move(Motion::PageDown(_), _)) => to(self, top + 25),
            FieldKey::Edit(EditCmd::Move(Motion::DocStart | Motion::LineStart, _)) => {
                self.shift = 0;
                to(self, 0);
            }
            FieldKey::Edit(EditCmd::Move(Motion::DocEnd, _)) => to(self, last),
            FieldKey::Edit(EditCmd::Move(Motion::Left, _)) => self.shift = self.shift.saturating_sub(8),
            FieldKey::Edit(EditCmd::Move(Motion::Right, _)) => self.shift += 8,
            FieldKey::Edit(EditCmd::Enter) => self.edit(None, cx),
            FieldKey::Copy => {
                if let Some(t) = self.current_text() {
                    cx.write_to_clipboard(ClipboardItem::new_string(t));
                }
            }
            _ => {}
        }
        cx.notify();
    }

    // ---- drawing

    fn line(&self, left: bool, line: Option<usize>, marks: Vec<Range<usize>>, t: &Theme) -> Div {
        let half = if left { &self.halves.0 } else { &self.halves.1 };
        let number = div().w(px(48.)).flex_none().pr_2().flex().justify_end().text_color(hex(t.gutter_fg)).children(line.map(|n| (n + 1).to_string()));
        let text = line.map(|n| code_text(&half.lines.lines[n], half.spans(n), &marks, if left { removed_strong(t) } else { added_strong(t) }, self.shift, t));
        div().flex_1().min_w_0().h_full().flex().items_center().overflow_hidden().whitespace_nowrap().child(number).children(text)
    }

    fn row(&self, i: usize, t: &Theme) -> Div {
        let (removed, added) = shades(t);
        let here = |n: usize| self.current == Some(n);
        let base = div().h(px(ROW)).w_full().flex().items_center().font(mono_font()).text_size(px(13.));
        let split = || div().w(px(1.)).h_full().bg(hex(t.border));
        let mark = |on: bool| div().w(px(3.)).h_full().flex_none().when(on, |d| d.bg(hex(t.accent)));
        let parts = |x: usize, y: usize| {
            let (mut a, mut b) = ((vec![], 0), (vec![], 0));
            for (p, text) in inline(&self.halves.0.lines.lines[x], &self.halves.1.lines.lines[y], self.prefs.chars, self.prefs.options.ignore_case) {
                let n = text.len();
                match p {
                    Part::Removed => a.0.push(a.1..a.1 + n),
                    Part::Added => b.0.push(b.1..b.1 + n),
                    Part::Equal => {}
                }
                a.1 += if p == Part::Added { 0 } else { n };
                b.1 += if p == Part::Removed { 0 } else { n };
            }
            (a.0, b.0)
        };
        match &self.shown[i] {
            Shown::Pair(Row::Skipped(n)) => base.justify_center().bg(hex(t.sidebar_bg)).text_color(hex(t.muted)).child(format!("⋯ {n} unchanged line(s)")),
            Shown::Pair(Row::Same(x, y)) if self.prefs.inline => base.child(mark(false)).child(div().w(px(48.)).flex_none().flex().justify_end().text_color(hex(t.gutter_fg)).children(x.map(|n| (n + 1).to_string()))).child(self.line(false, *y, vec![], t)),
            Shown::Pair(Row::Same(x, y)) => base.child(mark(false)).child(self.line(true, *x, vec![], t)).child(split()).child(self.line(false, *y, vec![], t)),
            Shown::Pair(Row::Change(x, y, n)) => {
                let (a, b) = x.zip(*y).map(|(x, y)| parts(x, y)).unwrap_or_default();
                base.child(mark(here(*n)))
                    .child(self.line(true, *x, a, t).when(x.is_some(), |d| d.bg(hex(removed))))
                    .child(split())
                    .child(self.line(false, *y, b, t).when(y.is_some(), |d| d.bg(hex(added))))
            }
            Shown::Removed(x, n) => base.child(mark(here(*n))).bg(hex(removed)).child(self.line(true, Some(*x), vec![], t)),
            Shown::Added(y, n) => base.child(mark(here(*n))).bg(hex(added)).child(div().w(px(48.)).flex_none()).child(self.line(false, Some(*y), vec![], t)),
        }
    }
}

/// The first visible row of a list whose rows are `height` pixels.
pub fn first_row(scroll: &UniformListScrollHandle, height: f32) -> usize {
    (-scroll.0.borrow().base_handle.offset().y / px(height)).max(0.0) as usize
}

/// Backgrounds of removed and added lines.
pub fn shades(t: &Theme) -> (u32, u32) {
    if t.dark { (0x4a2326, 0x1f3d26) } else { (0xfbe1e1, 0xdcf5df) }
}

fn removed_strong(t: &Theme) -> u32 {
    if t.dark { 0x7d2f33 } else { 0xf5b5b1 }
}

fn added_strong(t: &Theme) -> u32 {
    if t.dark { 0x2c6b3b } else { 0xa6e5b0 }
}

/// One line of code: tabs drawn as spaces, `skip` characters scrolled away on the left, `marks` (bytes of the line) on
/// a background of their own.
pub fn code_text(line: &str, spans: Vec<Span>, marks: &[Range<usize>], mark: u32, skip: usize, t: &Theme) -> StyledText {
    const MAX: usize = 2000;
    let mut out = String::new();
    // display byte of every source byte
    let mut map = vec![0; line.len() + 1];
    for (n, (i, c)) in line.char_indices().enumerate() {
        map[i..i + c.len_utf8()].fill(out.len());
        match c {
            _ if n < skip || n > skip + MAX => {}
            '\t' => out.push_str("    "),
            c => out.push(c),
        }
    }
    map[line.len()] = out.len();
    let place = |r: &Range<usize>| map[r.start.min(line.len())]..map[r.end.min(line.len())];
    let colours = spans.iter().map(|(r, k)| (place(r), HighlightStyle { color: Some(hex(t.syntax.color(*k))), ..Default::default() })).filter(|(r, _)| !r.is_empty()).collect::<Vec<_>>();
    let backs = marks.iter().map(|r| (place(r), HighlightStyle { background_color: Some(hex(mark)), ..Default::default() })).filter(|(r, _)| !r.is_empty()).collect::<Vec<_>>();
    let all: Vec<_> = combine_highlights(colours, backs).collect();
    StyledText::new(SharedString::from(out)).with_highlights(all)
}

/// A small button for the bar above a pane; `on` marks an option that is switched on.
pub(super) fn tool(id: &'static str, label: impl Into<SharedString>, on: bool, t: &Theme) -> Stateful<Div> {
    div()
        .id(id)
        .debug_selector(|| id.into())
        .px_2()
        .h(px(20.))
        .flex()
        .flex_none()
        .items_center()
        .rounded_sm()
        .text_size(px(11.))
        .whitespace_nowrap()
        .border_1()
        .border_color(hex(if on { t.accent } else { t.border }))
        .bg(hex(if on { t.selection } else { t.input_bg }))
        .cursor_pointer()
        .hover(|s| s.bg(hex(t.hover)))
        .child(label.into())
}

pub(super) fn bar(t: &Theme) -> Div {
    div().flex_none().flex().flex_wrap().items_center().gap_1().px_2().py_1().border_b_1().border_color(hex(t.border)).bg(hex(t.sidebar_bg)).text_size(px(12.))
}

impl Render for DiffPane {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = panes::theme(cx);
        let p = self.prefs.clone();
        let s = self.stats;
        let count = self.differences();
        let counter = match (count, self.current) {
            (0, _) => "No differences".to_string(),
            (n, Some(c)) => format!("{} of {n} difference(s)", c + 1),
            (n, None) => format!("{n} difference(s)"),
        };
        let (ea, eb) = (self.halves.0.eol(), self.halves.1.eol());
        let eol = (!ea.is_empty() && !eb.is_empty() && ea != eb).then(|| div().text_color(hex(t.error)).child(format!("Line endings differ: {ea} ↔ {eb}")));
        let first = bar(&t)
            .child(div().flex_none().font_weight(gpui::FontWeight::BOLD).child("Compare"))
            .child(div().text_color(hex(t.muted)).child(counter))
            .child(div().text_color(hex(t.muted)).child(format!("· {} added · {} deleted · {} modified", s.added, s.deleted, s.modified)))
            .children(eol)
            .child(div().flex_1())
            .child(tool("diff-prev", "↑ Previous", false, &t).on_click(cx.listener(|d, _, _, cx| d.step(false, cx))))
            .child(tool("diff-next", "↓ Next", false, &t).on_click(cx.listener(|d, _, _, cx| d.step(true, cx))))
            .child(tool("diff-swap", "⇄ Swap", false, &t).on_click(cx.listener(|d, _, _, cx| d.swap(cx))))
            .when(self.right.doc.is_some() || self.left.doc.is_some(), |b| b.child(tool("diff-edit", "Edit", false, &t).on_click(cx.listener(|d, _, _, cx| d.edit(None, cx)))))
            .child(tool("diff-export", "Export…", false, &t).on_click(cx.listener(|d, _, _, cx| {
                let wb = d.wb.clone();
                cx.defer(move |cx| {
                    let _ = wb.update(cx, |w, cx| w.compare_export(cx));
                });
            })));
        let o = p.options;
        let second = bar(&t)
            .child(tool("diff-inline", "Inline", p.inline, &t).on_click(cx.listener(move |d, _, _, cx| d.set("inline", json!(!p.inline), |x| x.inline = !p.inline, cx))))
            .child(tool("diff-chars", if p.chars { "Character level" } else { "Word level" }, p.chars, &t).on_click(cx.listener(move |d, _, _, cx| d.set("granularity", json!(if p.chars { "word" } else { "char" }), |x| x.chars = !p.chars, cx))))
            .child(tool("diff-ws", "Ignore whitespace", o.ignore_whitespace, &t).on_click(cx.listener(move |d, _, _, cx| d.set("ignoreWhitespace", json!(!o.ignore_whitespace), |x| x.options.ignore_whitespace = !o.ignore_whitespace, cx))))
            .child(tool("diff-case", "Ignore case", o.ignore_case, &t).on_click(cx.listener(move |d, _, _, cx| d.set("ignoreCase", json!(!o.ignore_case), |x| x.options.ignore_case = !o.ignore_case, cx))))
            .child(tool("diff-blank", "Ignore blank lines", o.ignore_blank, &t).on_click(cx.listener(move |d, _, _, cx| d.set("ignoreBlank", json!(!o.ignore_blank), |x| x.options.ignore_blank = !o.ignore_blank, cx))))
            .child(tool("diff-eol", "Ignore line endings", o.ignore_eol, &t).on_click(cx.listener(move |d, _, _, cx| d.set("ignoreEol", json!(!o.ignore_eol), |x| x.options.ignore_eol = !o.ignore_eol, cx))))
            .child(tool("diff-collapse", "Collapse unchanged", p.collapse, &t).on_click(cx.listener(move |d, _, _, cx| d.set("collapse", json!(!p.collapse), |x| x.collapse = !p.collapse, cx))))
            .when(p.collapse, |b| {
                b.child(tool("diff-less", "−", false, &t).on_click(cx.listener(move |d, _, _, cx| d.set("context", json!(p.context.saturating_sub(1)), |x| x.context = p.context.saturating_sub(1), cx))))
                    .child(div().text_color(hex(t.muted)).child(format!("Context {}", p.context)))
                    .child(tool("diff-more", "+", false, &t).on_click(cx.listener(move |d, _, _, cx| d.set("context", json!((p.context + 1).min(50)), |x| x.context = (p.context + 1).min(50), cx))))
            });
        let name = |s: &Side| div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().px_3().child(s.name.clone());
        let names = div().h(px(22.)).flex_none().flex().items_center().text_size(px(11.)).text_color(hex(t.muted)).border_b_1().border_color(hex(t.border)).child(name(&self.left)).child(name(&self.right));
        let list = uniform_list("diff-pane-rows", self.shown.len(), cx.processor(move |d, range: Range<usize>, _, cx| {
            (range.start.min(d.shown.len())..range.end.min(d.shown.len()))
                .map(|i| {
                    let (line, change) = match &d.shown[i] {
                        Shown::Pair(Row::Same(_, y)) => (*y, None),
                        Shown::Pair(Row::Change(_, y, n)) => (*y, Some(*n)),
                        Shown::Added(y, n) => (Some(*y), Some(*n)),
                        Shown::Removed(_, n) => (None, Some(*n)),
                        Shown::Pair(Row::Skipped(_)) => (None, None),
                    };
                    d.row(i, &t).id(("diff-row", i)).on_click(cx.listener(move |d, e: &gpui::ClickEvent, _, cx| {
                        d.current = change.or(d.current);
                        if e.click_count() > 1 {
                            d.edit(line, cx);
                        }
                        cx.notify();
                    }))
                })
                .collect::<Vec<_>>()
        }))
        .track_scroll(&self.scroll)
        .flex_1();
        field_keys(
            div().id("diff-pane").track_focus(&self.focus_handle).flex_1().min_h_0().flex().flex_col().bg(hex(t.bg)).text_color(hex(t.fg)).on_mouse_down(gpui::MouseButton::Left, cx.listener(|d, _, w, cx| w.focus(&d.focus_handle, cx))),
            cx,
            Self::key,
        )
        .child(first)
        .child(second)
        .child(names)
        .child(list)
    }
}

impl Focusable for DiffPane {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}
