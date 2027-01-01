//! The mouse in the editor: carets and selections, scrolling along while a selection is dragged past the edge, and the
//! fold arrows. Also the small commands that only pass on to the state.
use super::editor_element::MAP_ROW;
use super::workbench::Workbench;
use crate::editor::Selection;
use crate::state::Focus;
use crate::view::FoldCmd;
use gpui::{px, Context, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, Point, Task, Window};
use std::time::Duration;

const TICK: Duration = Duration::from_millis(30);

#[derive(Default)]
pub struct MouseSelect {
    /// Where the pointer is while a selection is being dragged.
    at: Option<Point<Pixels>>,
    scroller: Option<Task<()>>,
    /// A box is being selected: its first corner as (line, screen column).
    corner: Option<(usize, usize)>,
    /// The document map is being dragged.
    map: bool,
}

impl MouseSelect {
    pub fn stop(&mut self) {
        *self = Self::default();
    }
}

/// Rows to scroll per tick for a pointer `past` rows beyond the edge: slow next to it, faster further out.
pub fn scroll_speed(past: f32) -> f32 {
    if past <= 0.0 { 0.0 } else { (0.5 + past * 0.5).min(8.0) }
}

impl Workbench {
    /// Work in an editor group from now on, with the geometry it was painted with.
    pub(super) fn enter_group(&mut self, group: usize) {
        if group != self.state.groups.focused && group < self.state.groups.list.len() {
            self.state.focus_group(group);
            std::mem::swap(&mut self.layout, &mut self.other_layout);
        }
    }

    pub(super) fn editor_mouse_down(&mut self, e: &MouseDownEvent, group: usize, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle, cx);
        self.enter_group(group);
        self.state.focus = Focus::Editor;
        self.marked = None;
        self.close_peek();
        self.state.look.end_box();
        if self.map_click(e.position) {
            self.mouse.map = true;
            return cx.notify();
        }
        if self.fold_click(e.position) {
            return cx.notify();
        }
        // ---- Ctrl+click in the gutter toggles a bookmark (ui::navigate)
        let gutter = self.layout.as_ref().is_some_and(|l| e.position.x < l.text_left);
        if gutter && e.modifiers.secondary(cx) {
            if let (Some(pos), Some(d)) = (self.pos_at(e.position), self.state.doc_mut()) {
                let line = d.doc.model.line_col(pos).0;
                d.doc.toggle_bookmark(line);
            }
            return cx.notify();
        }
        // ---- breakpoints: a click in the gutter toggles one (ui::debug_view)
        if self.gutter_click(e.position, cx) {
            return;
        }
        let Some(pos) = self.pos_at(e.position) else { return };
        // ---- a box: in block select mode, or with Shift+Alt (crate::look)
        if e.click_count == 1 && ((self.state.look.block_select && !e.modifiers.modified()) || (e.modifiers.alt && e.modifiers.shift)) {
            let corner = self.corner_at(e.position);
            let from = if e.modifiers.shift { self.state.doc().map(|d| d.doc.model.primary().anchor).map(|a| self.corner_of(a)) } else { corner };
            self.mouse.corner = from;
            if let (Some(from), Some(to)) = (from, corner) {
                self.state.drag_box(Some(from), to);
            }
            self.mouse.at = Some(e.position);
            return cx.notify();
        }
        let Some(m) = self.state.doc_mut().map(|d| &mut d.doc.model) else { return };
        match e.click_count {
            2 => {
                let w = m.word_at(pos);
                m.set_selections(vec![Selection::new(w.start, w.end)], 0);
            }
            n if n >= 3 => {
                let (l, _) = m.line_col(pos);
                let end = if l + 1 < m.line_count() { m.pos(l + 1, 0) } else { m.len_chars() };
                m.set_selections(vec![Selection::new(m.pos(l, 0), end)], 0);
            }
            _ if e.modifiers.alt => m.toggle_caret(pos),
            _ if e.modifiers.shift => m.extend_primary_to(pos),
            _ => m.set_caret(pos),
        }
        self.close_completion();
        self.lsp.hover = None;
        if e.modifiers.secondary(cx) && e.click_count == 1 {
            return self.go_to_definition(cx);
        }
        self.mouse.at = Some(e.position);
        cx.notify();
    }

    /// The arrow in the gutter, or the "…" after a folded line.
    fn fold_click(&mut self, p: Point<Pixels>) -> bool {
        let (Some(l), Some(d)) = (self.layout.as_ref(), self.state.doc()) else { return false };
        let line = match l.fold_marks.iter().find(|(_, b)| b.contains(&p)) {
            Some((line, _)) => *line,
            None if p.x >= l.fold_left && p.x < l.text_left => l.position_at(p, d.doc.model.line_count()).0,
            None => return false,
        };
        self.state.toggle_fold_at(line)
    }

    fn corner_of(&self, pos: usize) -> (usize, usize) {
        self.state.doc().map_or((0, 0), |d| (d.doc.model.line_col(pos).0, d.doc.model.display_col(pos)))
    }

    /// Line and screen column under the pointer, also past the end of the line.
    fn corner_at(&self, p: Point<Pixels>) -> Option<(usize, usize)> {
        let l = self.layout.as_ref()?;
        let line = self.corner_of(self.pos_at(p)?).0;
        Some((line, (((p.x - l.text_left + l.scroll_left_px) / l.char_width).round().max(0.)) as usize))
    }

    /// A press or drag on the document map puts the place under the pointer in the middle of the window.
    fn map_click(&mut self, p: Point<Pixels>) -> bool {
        let Some(m) = self.layout.as_ref().and_then(|l| l.map.as_ref()).filter(|m| self.mouse.map || m.bounds.contains(&p)) else { return false };
        let row = m.first as f32 + (p.y - m.bounds.top()) / MAP_ROW;
        let to = row - self.state.viewport_lines as f32 / 2.0;
        if let Some(now) = self.state.doc().map(|d| d.scroll_top) {
            let g = self.state.groups.focused;
            self.state.scroll_group(g, to - now, 0.0);
        }
        true
    }

    /// Every pointer move in the window while the editor is shown.
    pub(super) fn drag_select(&mut self, e: &MouseMoveEvent, cx: &mut Context<Self>) {
        self.hover_moved(e, cx);
        if self.mouse.map {
            if e.pressed_button != Some(MouseButton::Left) {
                return self.mouse.stop();
            }
            self.map_click(e.position);
            return cx.notify();
        }
        if self.mouse.at.is_none() {
            return;
        }
        if e.pressed_button != Some(MouseButton::Left) {
            return self.mouse.stop();
        }
        self.mouse.at = Some(e.position);
        self.select_to_pointer(cx);
        if self.mouse.scroller.is_none() && self.pointer_past_edge() != (0.0, 0.0) {
            self.mouse.scroller = Some(cx.spawn(async move |this, cx| loop {
                cx.background_executor().timer(TICK).await;
                if !this.update(cx, |this, cx| this.scroll_with_pointer(cx)).unwrap_or(false) {
                    return;
                }
            }));
        }
    }

    fn select_to_pointer(&mut self, cx: &mut Context<Self>) {
        if let (Some(from), Some(to)) = (self.mouse.corner, self.mouse.at.and_then(|p| self.corner_at(p))) {
            self.state.drag_box(Some(from), to);
            return cx.notify();
        }
        let Some(pos) = self.mouse.at.and_then(|p| self.pos_at(p)) else { return };
        if let Some(d) = self.state.doc_mut() {
            d.doc.model.extend_primary_to(pos);
        }
        cx.notify();
    }

    /// (rows, columns) the pointer is outside the text; negative is up or left.
    fn pointer_past_edge(&self) -> (f32, f32) {
        let (Some(p), Some(l)) = (self.mouse.at, self.layout.as_ref()) else { return (0.0, 0.0) };
        let past = |v: Pixels, from: Pixels, to: Pixels, unit: Pixels| if v < from { (v - from) / unit } else if v > to { (v - to) / unit } else { 0.0 };
        (past(p.y, l.bounds.top(), l.bounds.bottom(), l.line_height), past(p.x, l.text_left, l.bounds.right(), l.char_width))
    }

    /// One step of scrolling while dragging; false when it is over.
    fn scroll_with_pointer(&mut self, cx: &mut Context<Self>) -> bool {
        let (rows, cols) = self.pointer_past_edge();
        if (rows, cols) == (0.0, 0.0) {
            self.mouse.scroller = None;
            return false;
        }
        self.state.scroll_by(scroll_speed(rows.abs()).copysign(rows), scroll_speed(cols.abs()).copysign(cols));
        self.select_to_pointer(cx);
        true
    }

    pub(super) fn pos_at(&self, p: Point<Pixels>) -> Option<usize> {
        let layout = self.layout.as_ref()?;
        let m = &self.state.doc()?.doc.model;
        // past the top or bottom edge the selection goes to the first or last whole row
        let p = Point { x: p.x, y: p.y.clamp(layout.bounds.top(), (layout.bounds.bottom() - px(1.)).max(layout.bounds.top())) };
        let (line, col) = layout.position_at(p, m.line_count());
        Some(m.pos(line, col))
    }

    pub fn toggle_wrap(&mut self, cx: &mut Context<Self>) {
        self.state.toggle_wrap();
        cx.notify();
    }

    pub fn fold(&mut self, cmd: FoldCmd, cx: &mut Context<Self>) {
        self.state.fold(cmd);
        cx.notify();
    }
}

#[cfg(all(test, feature = "test-support"))]
#[path = "editor_mouse_tests.rs"]
mod tests;
