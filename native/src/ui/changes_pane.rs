//! A list of changed files (folder comparison, two commits, two branches) and the byte comparison of two files.
use super::diff_pane::{bar, tool};
use super::editor_element::{hex, mono_font};
use super::panes;
use super::text_input::{field_keys, FieldKey};
use super::workbench::Workbench;
use crate::editor::Motion;
use crate::state::EditCmd;
use gpui::prelude::*;
use gpui::{div, px, uniform_list, App, ClickEvent, Context, FocusHandle, Focusable, FontWeight, ScrollStrategy, UniformListScrollHandle, WeakEntity, Window};
use serde_json::Value;
use std::ops::Range;
use std::rc::Rc;

pub type Open = Rc<dyn Fn(&mut Workbench, &mut Context<Workbench>)>;

#[derive(Clone)]
pub struct Entry {
    pub label: String,
    /// Git's status letter, or `same`, `modified`, `leftOnly`, `rightOnly` for folders.
    pub status: String,
    pub detail: String,
    pub open: Open,
}

fn describe(status: &str) -> (&'static str, &'static str) {
    match status {
        "same" => ("=", "Identical"),
        "modified" | "M" => ("≠", "Modified"),
        "leftOnly" => ("◀", "Only in left (missing on right)"),
        "rightOnly" => ("▶", "Only in right (missing on left)"),
        "A" => ("+", "Added"),
        "D" => ("−", "Deleted"),
        "R" => ("→", "Renamed"),
        "C" => ("⧉", "Copied"),
        "T" => ("≠", "Type changed"),
        _ => ("•", ""),
    }
}

pub struct ChangesPane {
    wb: WeakEntity<Workbench>,
    pub heading: String,
    pub subtitle: String,
    pub entries: Vec<Entry>,
    pub hide_same: bool,
    refresh: Option<Open>,
    selected: usize,
    scroll: UniformListScrollHandle,
    focus_handle: FocusHandle,
}

impl ChangesPane {
    pub fn new(wb: WeakEntity<Workbench>, heading: impl Into<String>, subtitle: impl Into<String>, entries: Vec<Entry>, refresh: Option<Open>, cx: &mut Context<Self>) -> Self {
        Self { wb, heading: heading.into(), subtitle: subtitle.into(), entries, hide_same: true, refresh, selected: 0, scroll: UniformListScrollHandle::new(), focus_handle: cx.focus_handle() }
    }

    pub fn shown(&self) -> Vec<&Entry> {
        self.entries.iter().filter(|e| !(self.hide_same && e.status == "same")).collect()
    }

    fn run(&self, what: Open, cx: &mut Context<Self>) {
        let wb = self.wb.clone();
        // the workbench may be drawing this view right now
        cx.defer(move |cx| {
            let _ = wb.update(cx, |w, cx| what(w, cx));
        });
    }

    pub fn open(&mut self, i: usize, cx: &mut Context<Self>) {
        if let Some(open) = self.shown().get(i).map(|e| e.open.clone()) {
            self.run(open, cx);
        }
    }

    fn key(&mut self, key: FieldKey, _: &mut Window, cx: &mut Context<Self>) {
        let last = self.shown().len().saturating_sub(1);
        self.selected = match key {
            FieldKey::Edit(EditCmd::Enter) => return self.open(self.selected, cx),
            FieldKey::Edit(EditCmd::Move(Motion::Up, _)) => self.selected.saturating_sub(1),
            FieldKey::Edit(EditCmd::Move(Motion::Down, _)) => self.selected + 1,
            FieldKey::Edit(EditCmd::Move(Motion::PageUp(_), _)) => self.selected.saturating_sub(20),
            FieldKey::Edit(EditCmd::Move(Motion::PageDown(_), _)) => self.selected + 20,
            FieldKey::Edit(EditCmd::Move(Motion::DocStart | Motion::LineStart, _)) => 0,
            FieldKey::Edit(EditCmd::Move(Motion::DocEnd | Motion::LineEnd, _)) => last,
            _ => return,
        }
        .min(last);
        self.scroll.scroll_to_item(self.selected, ScrollStrategy::Nearest);
        cx.notify();
    }
}

impl Render for ChangesPane {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = panes::theme(cx);
        let count = self.shown().len();
        let any_same = self.entries.iter().any(|e| e.status == "same");
        let head = bar(&t)
            .child(div().font_weight(FontWeight::BOLD).child(self.heading.clone()))
            .child(div().text_color(hex(t.muted)).child(self.subtitle.clone()))
            .child(div().flex_1())
            .when(any_same, |b| {
                b.child(tool("changes-same", "Hide identical", self.hide_same, &t).on_click(cx.listener(|c, _, _, cx| {
                    c.hide_same = !c.hide_same;
                    c.selected = 0;
                    cx.notify();
                })))
            })
            .children(self.refresh.clone().map(|r| tool("changes-refresh", "Refresh", false, &t).on_click(cx.listener(move |c, _, _, cx| c.run(r.clone(), cx)))));
        let list = uniform_list("changes-rows", count, cx.processor(move |c, range: Range<usize>, _, cx| {
            let (shown, c_selected) = (c.shown(), c.selected);
            (range.start.min(shown.len())..range.end.min(shown.len()))
                .map(|i| {
                    let e = shown[i];
                    let (mark, tip) = describe(&e.status);
                    let color = match e.status.as_str() {
                        "A" | "rightOnly" => t.green(),
                        "D" | "leftOnly" => t.red(),
                        "same" => t.muted,
                        _ => t.amber(),
                    };
                    let on = |c: u32| hex(if i == c_selected { t.on_selection(c) } else { c });
                    div()
                        .id(("change", i))
                        .debug_selector(|| format!("change-{i}"))
                        .h(px(24.))
                        .w_full()
                        .px_3()
                        .flex()
                        .items_center()
                        .gap_3()
                        .whitespace_nowrap()
                        .cursor_pointer()
                        .when(i == c.selected, |d| d.bg(hex(t.selection)))
                        .hover(|d| d.bg(hex(t.hover)))
                        .child(div().w(px(14.)).flex_none().text_color(on(color)).child(mark))
                        .child(div().child(e.label.clone()))
                        .child(div().text_size(px(11.)).text_color(on(t.muted)).child(if e.detail.is_empty() { tip.to_string() } else { e.detail.clone() }))
                        .on_click(cx.listener(move |c, e: &ClickEvent, _, cx| {
                            c.selected = i;
                            if e.click_count() > 1 {
                                c.open(i, cx);
                            }
                            cx.notify();
                        }))
                })
                .collect::<Vec<_>>()
        }))
        .track_scroll(&self.scroll)
        .flex_1();
        let empty = if self.entries.is_empty() { "No differences." } else { "All files are identical." };
        let root = div().id("changes-pane").track_focus(&self.focus_handle).flex_1().min_h_0().flex().flex_col().text_size(px(13.)).on_mouse_down(gpui::MouseButton::Left, cx.listener(|c, _, w, cx| w.focus(&c.focus_handle, cx)));
        field_keys(root, cx, Self::key).child(head).child(if count == 0 { div().p_3().text_color(hex(t.muted)).child(empty).into_any_element() } else { list.into_any_element() })
    }
}

impl Focusable for ChangesPane {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

// ---- two files byte by byte

pub struct BinaryPane {
    pub summary: String,
    paths: String,
    /// (offset, left byte, right byte)
    pub diffs: Vec<(u64, u8, u8)>,
    note: Option<String>,
    focus_handle: FocusHandle,
}

impl BinaryPane {
    /// `result` is the answer of `fs:compareBinary`.
    pub fn new(left: &str, right: &str, result: &Value, cx: &mut Context<Self>) -> Self {
        let n = |k: &str| result[k].as_u64().unwrap_or(0);
        let (a, b, count) = (n("sizeA"), n("sizeB"), n("diffCount"));
        let summary = if result["equal"] == true {
            "The files are byte-for-byte identical.".to_string()
        } else {
            let sizes = if a == b { String::new() } else { format!("; sizes differ by {}", size_text(a.abs_diff(b))) };
            format!("{count} differing byte(s) in the common range{sizes}.")
        };
        let diffs: Vec<(u64, u8, u8)> = result["diffs"].as_array().into_iter().flatten().filter_map(|d| Some((d["offset"].as_u64()?, d["a"].as_u64()? as u8, d["b"].as_u64()? as u8))).collect();
        let note = (result["truncated"] == true).then(|| format!("… first {} of {count} shown", diffs.len()));
        Self { summary, paths: format!("Left: {left} ({a} bytes) · Right: {right} ({b} bytes)"), diffs, note, focus_handle: cx.focus_handle() }
    }
}

pub fn size_text(n: u64) -> String {
    match n {
        0..1024 => format!("{n} B"),
        1024..0x10_0000 => format!("{:.1} KB", n as f64 / 1024.),
        0x10_0000..0x4000_0000 => format!("{:.1} MB", n as f64 / 1_048_576.),
        _ => format!("{:.2} GB", n as f64 / 1_073_741_824.),
    }
}

impl Render for BinaryPane {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = panes::theme(cx);
        let row = |a: String, b: String, c: String| div().h(px(20.)).px_3().flex().gap_4().child(div().w(px(110.)).child(a)).child(div().w(px(50.)).child(b)).child(div().w(px(50.)).child(c));
        let list = uniform_list("binary-rows", self.diffs.len(), cx.processor(move |p, range: Range<usize>, _, _| {
            p.diffs[range.start.min(p.diffs.len())..range.end.min(p.diffs.len())].iter().map(|(o, a, b)| row(format!("0x{o:08X}"), format!("{a:02X}"), format!("{b:02X}"))).collect::<Vec<_>>()
        }))
        .flex_1();
        div()
            .id("binary-pane")
            .track_focus(&self.focus_handle)
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(bar(&t).child(div().font_weight(FontWeight::BOLD).child("Binary compare")).child(self.summary.clone()))
            .child(div().px_3().py_1().text_size(px(11.)).text_color(hex(t.muted)).child(self.paths.clone()))
            .when(!self.diffs.is_empty(), |d| d.child(row("Offset".into(), "Left".into(), "Right".into()).font_weight(FontWeight::BOLD)).child(list.font(mono_font()).text_size(px(12.))))
            .children(self.note.clone().map(|n| div().px_3().py_1().text_color(hex(t.muted)).child(n)))
    }
}

impl Focusable for BinaryPane {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}
