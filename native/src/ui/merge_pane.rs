//! The merge view: left, base and right above the result. Every change is decided with a button or typed by hand;
//! [`crate::compare::merge::Session`] owns the decisions.
use super::diff_pane::{bar, code_text, first_row, tool};
use super::editor_element::{hex, mono_font};
use super::panes;
use super::text_input::{field_keys, FieldKey};
use super::workbench::Workbench;
use crate::compare::merge::{next, previous, Chunk, Decision, Kind, Session};
use crate::editor::Motion;
use crate::state::EditCmd;
use crate::syntax::{Language, Syntax};
use crate::theme::Theme;
use gpui::prelude::*;
use gpui::{div, px, uniform_list, AnyElement, App, Context, FocusHandle, Focusable, FontWeight, MouseButton, ScrollStrategy, UniformListScrollHandle, WeakEntity, Window};
use ropey::Rope;
use std::ops::Range;
use std::path::PathBuf;

const ROW: f32 = 19.0;

/// Where the result goes and what happens afterwards.
#[derive(Clone, Default)]
pub struct Output {
    pub path: Option<PathBuf>,
    /// Suggested in the save dialog while there is no path.
    pub suggested: Option<PathBuf>,
    /// The document the merge was started from, and its version then: saving asks when it was edited since.
    pub source: Option<(u64, u64)>,
    /// The repository path of a Git conflict; after saving it can be staged.
    pub conflict: Option<String>,
}

struct Text {
    title: String,
    lines: Vec<String>,
    /// Which lines every chunk has here.
    ranges: Vec<Range<usize>>,
    rope: Rope,
    syntax: Option<Syntax>,
    scroll: UniformListScrollHandle,
}

impl Text {
    fn new(title: String, lines: Vec<String>, ranges: Vec<Range<usize>>, language: Language) -> Self {
        let mut t = Self { title, lines: vec![], ranges: vec![], rope: Rope::new(), syntax: Syntax::new(language), scroll: UniformListScrollHandle::new() };
        t.set(lines, ranges);
        t
    }

    fn set(&mut self, lines: Vec<String>, ranges: Vec<Range<usize>>) {
        self.rope = Rope::from_str(&lines.join("\n"));
        let small = self.rope.len_bytes() < 1 << 20;
        self.syntax.iter_mut().filter(|_| small).for_each(|s| s.parse(&self.rope));
        (self.lines, self.ranges) = (lines, ranges);
    }
}

pub struct MergePane {
    wb: WeakEntity<Workbench>,
    pub session: Session,
    pub output: Output,
    title: String,
    pub current: Option<usize>,
    /// Left, base (three-way only), right, result.
    texts: Vec<Text>,
    focus_handle: FocusHandle,
}

impl MergePane {
    pub fn new(wb: WeakEntity<Workbench>, title: String, session: Session, language: Language, output: Output, cx: &mut Context<Self>) -> Self {
        let side = |title: String, of: fn(&Chunk) -> &Vec<String>| {
            let (mut lines, mut ranges) = (vec![], vec![]);
            for c in &session.chunks {
                ranges.push(lines.len()..lines.len() + of(c).len());
                lines.extend(of(c).iter().cloned());
            }
            Text::new(title, lines, ranges, language)
        };
        let mut texts = vec![side(format!("Left — {}", session.labels.0), |c| &c.left)];
        if session.three_way {
            texts.push(side("Base (common ancestor)".into(), |c| &c.base));
        }
        texts.push(side(format!("Right — {}", session.labels.1), |c| &c.right));
        let (lines, ranges) = session.layout();
        texts.push(Text::new("Result (decide with the buttons, or Edit… to write a block yourself)".into(), lines, ranges, language));
        let conflicts = session.conflicts();
        let current = next(None, if conflicts.is_empty() { &[] } else { &conflicts }).or(next(None, &session.changes()));
        let p = Self { wb, session, output, title, current, texts, focus_handle: cx.focus_handle() };
        p.reveal();
        p
    }

    fn reveal(&self) {
        let Some(c) = self.current else { return };
        for t in &self.texts {
            if let Some(r) = t.ranges.get(c) {
                t.scroll.scroll_to_item(r.start.min(t.lines.len().saturating_sub(1)), ScrollStrategy::Center);
            }
        }
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let (lines, ranges) = self.session.layout();
        if let Some(result) = self.texts.last_mut() {
            result.set(lines, ranges);
        }
        self.reveal();
        cx.notify();
    }

    fn say(&self, text: String, cx: &mut Context<Self>) {
        self.tell(cx, move |w, cx| w.report(text, false, cx));
    }

    fn tell(&self, cx: &mut Context<Self>, f: impl FnOnce(&mut Workbench, &mut Context<Workbench>) + 'static) {
        let wb = self.wb.clone();
        // the workbench may be drawing this view, or calling it, right now
        cx.defer(move |cx| {
            let _ = wb.update(cx, f);
        });
    }

    pub fn go(&mut self, forward: bool, conflicts: bool, cx: &mut Context<Self>) {
        let list = if conflicts { self.session.conflicts() } else { self.session.changes() };
        if list.is_empty() {
            return self.say(if conflicts { "There are no conflicts." } else { "There are no changes." }.into(), cx);
        }
        self.current = if forward { next(self.current, &list) } else { previous(self.current, &list) };
        self.reveal();
        cx.notify();
    }

    /// Decide the current change and go on to the next open one.
    pub fn decide(&mut self, d: Decision, cx: &mut Context<Self>) {
        let Some(c) = self.current.filter(|c| self.session.resolve(*c, d)) else { return self.say("Go to a change or conflict first (◀ ▶).".into(), cx) };
        let open = self.session.changes().into_iter().find(|i| *i > c && self.session.chunks[*i].is_unresolved());
        self.current = open.or(Some(c));
        self.refresh(cx);
    }

    pub fn decide_all(&mut self, d: Decision, cx: &mut Context<Self>) {
        let n = self.session.resolve_all(&d);
        self.refresh(cx);
        self.say(if n == 0 { "There are no changes.".into() } else { format!("{n} block(s) set. Undo reverts this in one step.") }, cx);
    }

    pub fn undo(&mut self, cx: &mut Context<Self>) {
        if self.session.undo() { self.refresh(cx) } else { self.say("Nothing to undo.".into(), cx) }
    }

    /// The current text of the block that is edited by hand.
    pub fn block(&self) -> Option<(usize, String)> {
        let c = self.current?;
        Some((c, self.session.lines_of(&self.session.chunks[c]).join("\n")))
    }

    pub fn summary(&self) -> Vec<String> {
        let m = self.session.summary();
        vec![
            format!("Mode: {}", if self.session.three_way { "three-way" } else { "two-way" }),
            format!("Change blocks: {} (conflicts: {})", self.session.changes().len(), m.conflicts),
            format!("Auto-merged (non-conflicting): {}", m.auto_merged),
            format!("Resolved — left: {}, right: {}, both: {}, rejected: {}, edited by hand: {}", m.left, m.right, m.both, m.base, m.manual),
            format!("Unresolved: {}", m.unresolved),
            format!("Result: {} line(s)", self.session.layout().0.len()),
            format!("Output: {}", self.output.path.as_ref().map_or_else(|| "(not chosen yet)".into(), |p| p.to_string_lossy().into_owned())),
        ]
    }

    pub fn left_text(&self) -> String {
        self.texts[0].lines.join("\n") + if self.session.final_eol { "\n" } else { "" }
    }

    fn key(&mut self, key: FieldKey, _: &mut Window, cx: &mut Context<Self>) {
        let scroll = |s: &Self, by: isize| {
            for t in &s.texts {
                let top = (first_row(&t.scroll, ROW) as isize + by).max(0) as usize;
                t.scroll.scroll_to_item_strict(top.min(t.lines.len().saturating_sub(1)), ScrollStrategy::Top);
            }
        };
        match key {
            FieldKey::Edit(EditCmd::Undo) => return self.undo(cx),
            FieldKey::Edit(EditCmd::Move(Motion::Left, _)) => return self.decide(Decision::Left, cx),
            FieldKey::Edit(EditCmd::Move(Motion::Right, _)) => return self.decide(Decision::Right, cx),
            FieldKey::Edit(EditCmd::Enter) => return self.tell(cx, |w, cx| w.merge_edit_block(cx)),
            FieldKey::Edit(EditCmd::Move(Motion::Up, _)) => scroll(self, -1),
            FieldKey::Edit(EditCmd::Move(Motion::Down, _)) => scroll(self, 1),
            FieldKey::Edit(EditCmd::Move(Motion::PageUp(_), _)) => scroll(self, -12),
            FieldKey::Edit(EditCmd::Move(Motion::PageDown(_), _)) => scroll(self, 12),
            _ => return,
        }
        cx.notify();
    }

    fn color(&self, chunk: usize, t: &Theme) -> Option<u32> {
        let c = &self.session.chunks[chunk];
        let (dark, light) = match (c.kind, c.is_unresolved()) {
            (Kind::Stable, _) => return None,
            (Kind::Conflict, true) => (0x5a2a2a, 0xfbd9d7),
            (Kind::Conflict, false) => (0x24452f, 0xd6f2dc),
            _ => (0x23384f, 0xdbe9fb),
        };
        Some(if t.dark { dark } else { light })
    }

    fn text(&self, n: usize, t: Theme, cx: &mut Context<Self>) -> AnyElement {
        let x = &self.texts[n];
        let list = uniform_list(("merge-text", n), x.lines.len(), cx.processor(move |p, range: Range<usize>, _, cx| {
            let x = &p.texts[n];
            (range.start.min(x.lines.len())..range.end.min(x.lines.len()))
                .map(|i| {
                    // the chunk whose lines include this one: the ranges are in order
                    let chunk = x.ranges.partition_point(|r| r.end <= i);
                    let color = x.ranges.get(chunk).and_then(|_| p.color(chunk, &t));
                    let spans = x.syntax.as_ref().and_then(|s| s.highlight_lines(&x.rope, i..i + 1).pop()).unwrap_or_default();
                    div()
                        .id(("merge-line", i))
                        .h(px(ROW))
                        .w_full()
                        .flex()
                        .items_center()
                        .whitespace_nowrap()
                        .font(mono_font())
                        .text_size(px(13.))
                        .when_some(color, |d, c| d.bg(hex(c)).cursor_pointer())
                        .child(div().w(px(3.)).h_full().flex_none().when(color.is_some() && p.current == Some(chunk), |d| d.bg(hex(t.accent))))
                        .child(div().w(px(40.)).flex_none().pr_2().flex().justify_end().text_color(hex(t.gutter_fg)).child((i + 1).to_string()))
                        .child(code_text(&x.lines[i], spans, &[], 0, 0, &t))
                        .when(color.is_some(), |d| {
                            d.on_click(cx.listener(move |p, _, _, cx| {
                                p.current = Some(chunk);
                                p.reveal();
                                cx.notify();
                            }))
                        })
                })
                .collect::<Vec<_>>()
        }))
        .track_scroll(&x.scroll)
        .flex_1();
        div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .border_r_1()
            .border_color(hex(t.border))
            .child(div().h(px(20.)).flex_none().px_2().text_size(px(11.)).text_color(hex(t.muted)).bg(hex(t.sidebar_bg)).overflow_hidden().whitespace_nowrap().child(x.title.clone()))
            .child(list)
            .into_any_element()
    }
}

impl Render for MergePane {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = panes::theme(cx);
        let s = &self.session;
        let conflicts = s.conflicts();
        let which = match (conflicts.len(), self.current.and_then(|c| conflicts.iter().position(|x| *x == c))) {
            (0, _) => "No conflicts".to_string(),
            (n, Some(i)) => format!("Conflict {} of {n}", i + 1),
            (n, None) => format!("{n} conflict(s)"),
        };
        let open = s.unresolved();
        let status = format!("{which} · {open} unresolved · {} auto-merged", s.summary().auto_merged);
        let base = if s.three_way { "Reject (base)" } else { "Reject (left)" };
        let reject = if s.three_way { Decision::Base } else { Decision::Left };
        let reject_all = reject.clone();
        macro_rules! go {
            ($id:literal, $label:literal, $forward:literal, $conflicts:literal) => {
                tool($id, $label, false, &t).on_click(cx.listener(|p, _, _, cx| p.go($forward, $conflicts, cx)))
            };
        }
        let first = bar(&t)
            .child(div().font_weight(FontWeight::BOLD).child(if s.three_way { "Three-way merge" } else { "Two-way merge" }))
            .child(div().text_color(hex(t.muted)).child(self.title.clone()))
            .child(div().text_color(hex(if open > 0 { t.error } else { t.muted })).child(status))
            .child(div().flex_1())
            .child(go!("merge-prev-conflict", "◀ Conflict", false, true))
            .child(go!("merge-next-conflict", "Conflict ▶", true, true))
            .child(go!("merge-prev-change", "◀ Change", false, false))
            .child(go!("merge-next-change", "Change ▶", true, false));
        let second = bar(&t)
            .child(tool("merge-left", "Accept Left", false, &t).on_click(cx.listener(|p, _, _, cx| p.decide(Decision::Left, cx))))
            .child(tool("merge-right", "Accept Right", false, &t).on_click(cx.listener(|p, _, _, cx| p.decide(Decision::Right, cx))))
            .child(tool("merge-both", "Both (L+R)", false, &t).on_click(cx.listener(|p, _, _, cx| p.decide(Decision::Both, cx))))
            .child(tool("merge-both-rl", "Both (R+L)", false, &t).on_click(cx.listener(|p, _, _, cx| p.decide(Decision::BothRl, cx))))
            .child(tool("merge-reject", base, false, &t).on_click(cx.listener(move |p, _, _, cx| p.decide(reject.clone(), cx))))
            .child(tool("merge-edit", "Edit…", false, &t).on_click(cx.listener(|p, _, _, cx| p.tell(cx, |w, cx| w.merge_edit_block(cx)))))
            .child(div().w(px(12.)))
            .child(tool("merge-all-left", "All Left", false, &t).on_click(cx.listener(|p, _, _, cx| p.decide_all(Decision::Left, cx))))
            .child(tool("merge-all-right", "All Right", false, &t).on_click(cx.listener(|p, _, _, cx| p.decide_all(Decision::Right, cx))))
            .child(tool("merge-reject-all", "Reject All", false, &t).on_click(cx.listener(move |p, _, _, cx| p.decide_all(reject_all.clone(), cx))))
            .child(div().w(px(12.)))
            .child(tool("merge-undo", "Undo", false, &t).on_click(cx.listener(|p, _, _, cx| p.undo(cx))))
            .child(tool("merge-summary", "Summary", false, &t).on_click(cx.listener(|p, _, _, cx| p.tell(cx, |w, cx| w.merge_summary(cx)))))
            .child(tool("merge-preview", "Preview", false, &t).on_click(cx.listener(|p, _, _, cx| p.tell(cx, |w, cx| w.merge_preview(cx)))))
            .child(div().flex_1())
            .child(tool("merge-save", "Save Result", true, &t).on_click(cx.listener(|p, _, _, cx| p.tell(cx, |w, cx| w.merge_save(cx)))));
        let result = self.texts.len() - 1;
        let sides: Vec<AnyElement> = (0..result).map(|i| self.text(i, t, cx)).collect();
        let below = self.text(result, t, cx);
        let root = div().id("merge-pane").track_focus(&self.focus_handle).flex_1().min_h_0().flex().flex_col().on_mouse_down(MouseButton::Left, cx.listener(|p, _, w, cx| w.focus(&p.focus_handle, cx)));
        field_keys(root, cx, Self::key)
            .child(first)
            .child(second)
            .child(div().flex_1().min_h_0().flex().children(sides))
            .child(div().flex_1().min_h_0().flex().border_t_1().border_color(hex(t.border)).child(below))
    }
}

impl Focusable for MergePane {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}
