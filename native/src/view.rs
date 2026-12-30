//! How a document is laid out in the editor: word wrap from the settings, folded regions, and what they mean for
//! carets and scrolling. Scroll positions count screen rows (see [`crate::editor::DisplayMap`]).
use crate::document::Document;
use crate::editor::fold::{all_folds, fold_around, fold_at, is_foldable, Fold};
use crate::editor::{map_line, Motion, Selection};
use crate::state::{OpenDoc, State};
use serde_json::Value;

/// `editor.wordWrap`, with the meaning it has in the web UI.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WrapMode {
    #[default]
    Off,
    /// At the edge of the window.
    On,
    /// At `editor.wordWrapColumn`.
    Column(usize),
    /// Whichever of the two comes first.
    Bounded(usize),
}

impl WrapMode {
    pub fn from_settings(s: &Value) -> Self {
        let column = s["editor.wordWrapColumn"].as_u64().filter(|n| (1..=10_000).contains(n)).unwrap_or(100) as usize;
        match s["editor.wordWrap"].as_str() {
            Some("on") => Self::On,
            Some("wordWrapColumn") => Self::Column(column),
            Some("bounded") => Self::Bounded(column),
            _ => Self::Off,
        }
    }

    pub fn columns(self, window: usize) -> Option<usize> {
        match self {
            Self::Off => None,
            Self::On => Some(window),
            Self::Column(c) => Some(c),
            Self::Bounded(c) => Some(c.min(window)),
        }
    }
}

/// `editor.fontSize` in pixels, within what the settings screen allows.
pub fn font_size(s: &Value) -> f32 {
    s["editor.fontSize"].as_f64().filter(|n| (6.0..=72.0).contains(n)).unwrap_or(14.0) as f32
}

/// Whole pixels, so rows stay sharp at every scroll position.
pub fn line_height(font_size: f32) -> f32 {
    (font_size * 10.0 / 7.0).round()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FoldCmd {
    Fold,
    Unfold,
    Toggle,
    FoldAll,
    UnfoldAll,
}

/// The region that begins at `line`: what a user-defined language marks with its own words, or the deeper indentation.
fn region_at(doc: &Document, line: usize) -> Option<Fold> {
    match doc.line_syntax.as_ref().and_then(|s| s.folds(doc.model.rope())) {
        Some(f) => f.iter().rev().find(|(a, _)| *a == line).map(|(start, end)| Fold { start: *start, end: *end }),
        None => fold_at(doc.model.rope(), line, doc.model.tab_size),
    }
}

/// The innermost region `line` begins or lies in.
fn region_around(doc: &Document, line: usize) -> Option<Fold> {
    match doc.line_syntax.as_ref().and_then(|s| s.folds(doc.model.rope())) {
        Some(f) => f.iter().filter(|(a, b)| *a <= line && line <= *b).max_by_key(|(a, b)| (*a, std::cmp::Reverse(*b))).map(|(start, end)| Fold { start: *start, end: *end }),
        None => fold_around(doc.model.rope(), line, doc.model.tab_size),
    }
}

impl Document {
    /// Cheap test for the arrow in the gutter.
    pub fn can_fold(&self, line: usize) -> bool {
        match self.line_syntax.as_ref().and_then(|s| s.folds(self.model.rope())) {
            Some(f) => f.binary_search_by_key(&line, |f| f.0).is_ok(),
            None => is_foldable(self.model.rope(), line, self.model.tab_size),
        }
    }

    /// The mode in effect: Alt+Z on this document wins over the setting.
    pub fn wrap_mode(&self) -> WrapMode {
        match (self.wrap_toggled, self.wrap_setting) {
            (None, s) => s,
            (Some(false), _) => WrapMode::Off,
            (Some(true), WrapMode::Off) => WrapMode::On,
            (Some(true), s) => s,
        }
    }
}

impl OpenDoc {
    /// Change the layout while the text at the top of the window stays there.
    fn relayout(&mut self, f: impl FnOnce(&mut Document)) {
        let rope = self.doc.model.rope();
        let (line, sub) = self.doc.view.at_row(self.scroll_top as usize, rope);
        let col = self.doc.view.span(rope, line, sub).from;
        let part = self.scroll_top.fract();
        f(&mut self.doc);
        let m = &self.doc.model;
        let top = self.doc.view.header_of(line);
        let row = if top == line { self.doc.view.row_of(m, m.pos(line, col)).0 } else { self.doc.view.first_row(top) };
        if row != self.scroll_top as usize {
            self.scroll_top = row as f32 + part;
        }
    }

    /// Scroll so that `line` is in the middle of a window with `rows` rows.
    pub fn center_line(&mut self, line: usize, rows: usize) {
        self.scroll_top = (self.doc.view.first_row(line) as f32 - rows as f32 / 2.0).max(0.0);
    }
}

impl State {
    /// The editor's size, known when it is laid out: rows for paging, columns for wrapping.
    pub fn set_viewport(&mut self, lines: usize, cols: usize) {
        self.viewport_lines = lines;
        self.viewport_cols = cols;
        self.apply_wrap();
    }

    fn apply_wrap(&mut self) {
        let cols = self.viewport_cols;
        let Some(d) = self.doc_mut() else { return };
        let (wrap, tab) = (d.doc.wrap_mode().columns(cols), d.doc.model.tab_size);
        let wanted = wrap.is_some() || d.doc.view.wrap().is_some();
        if wanted {
            d.relayout(|doc| {
                doc.view.set_wrap(wrap, tab, doc.model.rope());
            });
        }
        if wrap.is_some() {
            d.scroll_left = 0.0;
        }
    }

    pub fn toggle_wrap(&mut self) {
        let Some(d) = self.doc_mut() else { return };
        let on = d.doc.wrap_mode() != WrapMode::Off;
        d.doc.wrap_toggled = Some(!on);
        self.apply_wrap();
        self.reveal_caret();
        self.set_status(if on { "Word wrap off" } else { "Word wrap on" }, false);
    }

    // ---- folding

    pub fn fold(&mut self, cmd: FoldCmd) {
        let Some(d) = self.doc_mut() else { return };
        let tab = d.doc.model.tab_size;
        let lines: Vec<usize> = d.doc.model.selections().iter().map(|s| d.doc.model.line_col(s.head).0).collect();
        d.relayout(|doc| {
            let rope = doc.model.rope();
            match cmd {
                FoldCmd::FoldAll => doc.view.fold(doc.line_syntax.as_ref().and_then(|s| s.folds(rope)).map_or_else(|| all_folds(rope, tab), |f| f.iter().map(|(start, end)| Fold { start: *start, end: *end }).collect()), rope),
                FoldCmd::UnfoldAll => {
                    doc.view.unfold(|_| true, rope);
                }
                _ => {
                    for l in lines {
                        let folded = doc.view.is_folded(l);
                        if cmd == FoldCmd::Unfold || (cmd == FoldCmd::Toggle && folded) {
                            doc.view.unfold(|f| f.start == l, rope);
                        } else {
                            // on a line that is folded already, fold what is around it
                            let around = if folded { l.checked_sub(1).and_then(|p| region_around(doc, p)).filter(|f| f.end >= l) } else { region_around(doc, l) };
                            doc.view.fold(around, rope);
                        }
                    }
                }
            }
        });
        // carets in the hidden lines move to the line that stands for them
        self.carets_out_of_folds(None);
        self.reveal_caret();
    }

    /// A click on the arrow in the gutter. False when the line has nothing to fold.
    pub fn toggle_fold_at(&mut self, line: usize) -> bool {
        let Some(d) = self.doc_mut() else { return false };
        if !d.doc.view.is_folded(line) && region_at(&d.doc, line).is_none() {
            return false;
        }
        d.relayout(|doc| {
            let rope = doc.model.rope();
            if !doc.view.unfold(|f| f.start == line, rope) {
                let region = region_at(doc, line);
                doc.view.fold(region, rope);
            }
        });
        self.carets_out_of_folds(None);
        true
    }

    /// Left and Right step over a folded region; everything else that puts a caret into one opens it.
    pub(crate) fn settle_carets(&mut self, motion: Option<(Motion, bool)>) {
        match motion {
            Some((Motion::Left | Motion::WordLeft, extend)) => self.carets_out_of_folds(Some((false, extend))),
            Some((Motion::Right | Motion::WordRight, extend)) => self.carets_out_of_folds(Some((true, extend))),
            _ => self.open_folds_at_carets(),
        }
    }

    fn open_folds_at_carets(&mut self) {
        let Some(d) = self.doc_mut() else { return };
        if d.doc.view.folds().is_empty() {
            return;
        }
        let lines: Vec<usize> = d.doc.model.selections().iter().map(|s| d.doc.model.line_col(s.head).0).filter(|l| d.doc.view.is_hidden(*l)).collect();
        if !lines.is_empty() {
            d.relayout(|doc| {
                doc.view.unfold(|f| lines.iter().any(|l| f.start < *l && *l <= f.end), doc.model.rope());
            });
        }
    }

    /// `step`: (forward, extending) for a motion; `None` puts carets at the end of the fold's visible line.
    fn carets_out_of_folds(&mut self, step: Option<(bool, bool)>) {
        let Some(d) = self.doc_mut() else { return };
        let (m, view) = (&d.doc.model, &d.doc.view);
        if view.folds().is_empty() {
            return;
        }
        let out = |pos: usize| {
            let line = m.line_col(pos).0;
            if !view.is_hidden(line) {
                return pos;
            }
            let after = step.filter(|(forward, _)| *forward).and_then(|_| view.next_visible(line, m.rope()));
            after.map_or_else(|| m.pos(view.header_of(line), usize::MAX), |l| m.pos(l, 0))
        };
        let extend = step.is_some_and(|(_, e)| e);
        let sels: Vec<Selection> = m.selections().iter().map(|s| Selection { anchor: if extend { s.anchor } else { out(s.anchor) }, head: out(s.head), goal: s.goal }).collect();
        if sels != m.selections() {
            let p = m.primary_index();
            d.doc.model.set_selections(sels, p);
        }
    }

    // ---- breakpoints

    /// Move breakpoints along with the lines they are on. Returns the files whose list changed.
    pub fn sync_breakpoints(&mut self) -> Vec<String> {
        let mut changed = vec![];
        for d in &mut self.docs {
            let edits = std::mem::take(&mut d.doc.line_edits);
            let Some(path) = d.doc.path.as_ref().map(|p| p.to_string_lossy().into_owned()).filter(|_| !edits.is_empty()) else { continue };
            let moved = self.debug.breakpoints.move_lines(&path, |line| edits.iter().try_fold(line, map_line));
            changed.extend(moved);
        }
        self.moved_breakpoints.extend(changed.iter().cloned());
        changed
    }
}

#[cfg(test)]
#[path = "view_tests.rs"]
mod tests;
