//! From text lines to screen rows: word wrap gives a line several rows, a folded region gives its hidden lines none.
//! With neither (the usual case) rows are lines and the map holds nothing. Otherwise it keeps two numbers per line and
//! their running sum, so finding the text at a scroll position is a binary search even with a million lines, and an
//! edit only looks at the lines it touched.
use super::fold::Fold;
use super::model::{EditorModel, Motion, TextChange};
use super::selection::Selection;
use super::text;
use ropey::{Rope, RopeSlice};
use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;
use unicode_width::UnicodeWidthChar;

/// Lines `start..=old_end` became `start..=new_end`. `leading`: the edit began before the first character of `start`
/// that is not blank, so the text of that line moved with it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LineEdit {
    pub start: usize,
    pub old_end: usize,
    pub new_end: usize,
    pub leading: bool,
    /// The edit only took text away.
    pub deletion: bool,
}

impl From<&TextChange> for LineEdit {
    fn from(c: &TextChange) -> Self {
        Self { start: c.start.0, old_end: c.end.0, new_end: c.start.0 + c.text.matches('\n').count(), leading: c.leading, deletion: c.text.is_empty() }
    }
}

/// Where a line went. `None` when the edit removed it.
pub fn map_line(line: usize, e: &LineEdit) -> Option<usize> {
    if line < e.start || (line == e.start && !e.leading) {
        return Some(line);
    }
    if line >= e.old_end {
        return Some(line - e.old_end + e.new_end);
    }
    // inside a replaced block: keep the place in the new text; inside removed text there is none
    if e.deletion { None } else { Some(line.min(e.new_end)) }
}

/// Rows a wrapped line can have at least this many columns, however narrow the window is.
const MIN_COLS: usize = 10;
/// Rebuild instead of patching when a command changed more places than this (replace all).
const MANY_EDITS: usize = 500;

fn cell(c: char, at: usize, tab: usize) -> usize {
    match c {
        '\t' => tab - at % tab,
        c => c.width().unwrap_or(1),
    }
}

fn breaks_after(c: char) -> bool {
    c.is_whitespace() || matches!(c, '-' | '/' | ',' | ';' | ')' | ']' | '}' | '|' | '&' | '?') || c.width() == Some(2)
}

/// Character columns where the rows after the first begin, for text shown `cols` columns wide.
pub fn wrap_points(line: &str, cols: usize, tab: usize) -> Vec<usize> {
    let mut points = vec![];
    each_wrap_point(line, cols.max(1), tab.max(1), |p| points.push(p));
    points
}

fn each_wrap_point(line: &str, cols: usize, tab: usize, mut found: impl FnMut(usize)) {
    let b = line.as_bytes();
    if line.is_ascii() && !b.contains(&b'\t') {
        // the common case: a character is a byte is a column, so whole rows can be skipped at a time
        let mut start = 0;
        while b.len() - start > cols {
            let full = start + cols;
            let at = (start + 1..=full).rev().find(|&i| breaks_after(b[i - 1] as char) && !b[i].is_ascii_whitespace()).unwrap_or(full);
            found(at);
            start = at;
        }
        return;
    }
    let chars: Vec<char> = line.chars().collect();
    let (mut row_start, mut width, mut candidate) = (0, 0, 0);
    let mut i = 0;
    while i < chars.len() {
        let w = cell(chars[i], width, tab);
        if width + w > cols && i > row_start {
            // a word longer than the row is cut where the row is full
            let at = if candidate > row_start { candidate } else { i };
            found(at);
            (row_start, width, i) = (at, 0, at);
            continue;
        }
        width += w;
        i += 1;
        if breaks_after(chars[i - 1]) && chars.get(i).is_some_and(|n| !n.is_whitespace()) {
            candidate = i;
        }
    }
}

#[derive(Default)]
pub struct DisplayMap {
    wrap: Option<usize>,
    tab: usize,
    folds: Vec<Fold>,
    /// Screen columns of each line, and its rows when it is not hidden (both only with wrapping on).
    widths: Vec<u32>,
    rows: Vec<u32>,
    /// `sums[l]` is the number of rows above line `l`; empty while rows are lines.
    sums: Vec<u32>,
    /// Wrap positions of lines asked for since the last change: a frame asks for the same lines many times, and a
    /// minified file is a single line of megabytes.
    cache: RefCell<HashMap<usize, Arc<[usize]>>>,
}

/// One screen row: characters `from..to` of `line`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RowSpan {
    pub line: usize,
    pub from: usize,
    pub to: usize,
    pub last: bool,
}

impl DisplayMap {
    pub fn is_identity(&self) -> bool {
        self.sums.is_empty()
    }

    pub fn wrap(&self) -> Option<usize> {
        self.wrap
    }

    pub fn folds(&self) -> &[Fold] {
        &self.folds
    }

    // ---- changing

    /// Wrap at `cols` columns, or not at all. Returns whether anything changed.
    pub fn set_wrap(&mut self, cols: Option<usize>, tab: usize, rope: &Rope) -> bool {
        let cols = cols.map(|c| c.max(MIN_COLS));
        let tab = tab.max(1);
        if cols == self.wrap && (tab == self.tab || cols.is_none()) {
            return false;
        }
        let keep_widths = self.wrap.is_some() && tab == self.tab;
        (self.wrap, self.tab) = (cols, tab);
        match cols {
            None => (self.widths, self.rows) = (vec![], vec![]),
            Some(cols) => {
                if !keep_widths {
                    self.widths = all_widths(rope, tab);
                }
                self.rows = all_rows(rope, &self.widths, cols, tab);
            }
        }
        self.sum_from(0, rope.len_lines());
        true
    }

    /// The text changed; `rope` is the text after all `edits` (each in the coordinates after the ones before it).
    pub fn edited(&mut self, edits: &[LineEdit], rope: &Rope) {
        if self.is_identity() || edits.is_empty() {
            return;
        }
        let mut first = edits.iter().map(|e| e.start).min().unwrap_or(0);
        for e in edits {
            self.folds.retain_mut(|f| {
                if e.start > f.end || (e.start == f.start && e.old_end == f.start && e.new_end == f.start) {
                    return true;
                }
                // a change that ends above the region moves it; one that touches it opens it
                let above = e.old_end < f.start || (e.old_end == f.start && e.leading);
                if above {
                    (f.start, f.end) = (f.start - e.old_end + e.new_end, f.end - e.old_end + e.new_end);
                } else {
                    first = first.min(f.start);
                }
                above
            });
        }
        if let Some(cols) = self.wrap {
            if edits.len() > MANY_EDITS {
                self.widths = all_widths(rope, self.tab);
                self.rows = all_rows(rope, &self.widths, cols, self.tab);
                first = 0;
            } else {
                // touched lines are marked, because a later edit can still move them, and measured at the end
                const STALE: u32 = u32::MAX;
                let mut last = 0;
                for e in edits {
                    let end = (e.old_end + 1).min(self.widths.len());
                    let start = e.start.min(end);
                    let new = e.new_end + 1 - e.start;
                    self.widths.splice(start..end, std::iter::repeat_n(STALE, new));
                    self.rows.splice(start..end, std::iter::repeat_n(1, new));
                    last = if last > e.old_end { last - e.old_end + e.new_end } else { last.max(e.new_end) };
                }
                for l in first..=last.min(self.widths.len().saturating_sub(1)) {
                    if self.widths[l] == STALE {
                        self.widths[l] = width_of(rope, l, self.tab);
                        self.rows[l] = rows_for(rope, l, self.widths[l], cols, self.tab);
                    }
                }
            }
        }
        self.sum_from(first, rope.len_lines());
    }

    /// Fold regions in addition to the ones already folded.
    pub fn fold(&mut self, more: impl IntoIterator<Item = Fold>, rope: &Rope) {
        self.folds.extend(more);
        self.folds.sort_by_key(|f| (f.start, f.end));
        self.folds.dedup_by_key(|f| f.start);
        self.sum_from(0, rope.len_lines());
    }

    /// Open the folds `f` picks; returns whether there were any.
    pub fn unfold(&mut self, f: impl Fn(&Fold) -> bool, rope: &Rope) -> bool {
        let n = self.folds.len();
        self.folds.retain(|x| !f(x));
        let changed = self.folds.len() != n;
        if changed {
            self.sum_from(0, rope.len_lines());
        }
        changed
    }

    fn sum_from(&mut self, first: usize, lines: usize) {
        self.cache.get_mut().clear();
        if self.wrap.is_none() && self.folds.is_empty() {
            self.sums = vec![];
            return;
        }
        // hidden lines above `first` can only be told apart by walking the folds, so start at a fold that covers it
        let first = self.folds.iter().filter(|f| f.start < first && f.end >= first).map(|f| f.start).min().unwrap_or(first).min(self.sums.len().saturating_sub(1));
        self.sums.truncate(first + 1);
        if self.sums.is_empty() {
            self.sums.push(0);
        }
        let first = self.sums.len() - 1;
        let mut total = self.sums[first];
        let mut folds = self.folds.iter().skip_while(|f| f.end < first).peekable();
        let mut hidden_to = 0;
        for l in first..lines {
            let hidden = l < hidden_to;
            while let Some(f) = folds.next_if(|f| f.start <= l) {
                hidden_to = hidden_to.max(f.end + 1);
            }
            if !hidden {
                total += self.rows.get(l).copied().unwrap_or(1);
            }
            self.sums.push(total);
        }
    }

    // ---- reading

    pub fn row_count(&self, rope: &Rope) -> usize {
        self.sums.last().map_or(rope.len_lines(), |n| *n as usize)
    }

    pub fn rows_of(&self, line: usize) -> usize {
        if self.is_identity() {
            return 1;
        }
        let at = |l: usize| self.sums.get(l).or(self.sums.last()).map_or(0, |n| *n as usize);
        at(line + 1) - at(line)
    }

    pub fn is_hidden(&self, line: usize) -> bool {
        self.rows_of(line) == 0
    }

    pub fn is_folded(&self, line: usize) -> bool {
        self.folds.binary_search_by_key(&line, |f| f.start).is_ok()
    }

    /// First row of a line; for a hidden line, the row below which it would be.
    pub fn first_row(&self, line: usize) -> usize {
        if self.is_identity() { line } else { self.sums.get(line).or(self.sums.last()).map_or(0, |n| *n as usize) }
    }

    /// (line, row inside the line) of a screen row; past the end, the last row.
    pub fn at_row(&self, row: usize, rope: &Rope) -> (usize, usize) {
        if self.is_identity() {
            return (row.min(rope.len_lines() - 1), 0);
        }
        let row = row.min(self.row_count(rope).saturating_sub(1));
        let line = self.sums.partition_point(|n| *n as usize <= row).saturating_sub(1);
        (line, row - self.sums[line] as usize)
    }

    /// The visible line whose region hides `line` (or `line` itself).
    pub fn header_of(&self, line: usize) -> usize {
        let mut l = line;
        while self.is_hidden(l) {
            match self.folds.iter().find(|f| f.start < l && l <= f.end) {
                Some(f) => l = f.start,
                None => break,
            }
        }
        l
    }

    /// First visible line after `line`.
    pub fn next_visible(&self, line: usize, rope: &Rope) -> Option<usize> {
        (line + 1..rope.len_lines()).find(|l| !self.is_hidden(*l))
    }

    /// Where the rows of a line after its first begin.
    pub fn points(&self, rope: &Rope, line: usize) -> Arc<[usize]> {
        const KEPT: usize = 500;
        let Some(cols) = self.wrap.filter(|_| self.rows.get(line).is_some_and(|n| *n > 1)) else { return Arc::new([]) };
        let mut cache = self.cache.borrow_mut();
        if cache.len() > KEPT {
            cache.clear();
        }
        cache.entry(line).or_insert_with(|| wrap_points(&text::line_text(rope, line), cols, self.tab).into()).clone()
    }

    /// The screen rows from `first` on, at most `count`.
    pub fn rows(&self, rope: &Rope, first: usize, count: usize) -> Vec<RowSpan> {
        let end = (first + count).min(self.row_count(rope));
        (first..end)
            .map(|r| {
                let (line, sub) = self.at_row(r, rope);
                self.span(rope, line, sub)
            })
            .collect()
    }

    pub fn span(&self, rope: &Rope, line: usize, sub: usize) -> RowSpan {
        let points = self.points(rope, line);
        let sub = sub.min(points.len());
        RowSpan { line, from: if sub == 0 { 0 } else { points[sub - 1] }, to: points.get(sub).copied().unwrap_or_else(|| text::line_len(rope, line)), last: sub == points.len() }
    }

    /// Screen row of a text position, and the characters on that row.
    pub fn row_of(&self, m: &EditorModel, pos: usize) -> (usize, RowSpan) {
        let (line, col) = m.line_col(pos);
        let points = self.points(m.rope(), line);
        let sub = points.partition_point(|p| *p <= col);
        (self.first_row(line) + sub, self.span(m.rope(), line, sub))
    }

    // ---- moving the caret by rows

    /// Up, Down, Page Up / Down, Home and End on screen rows. Other motions do not depend on the layout.
    pub fn moved(&self, m: &EditorModel, s: Selection, motion: Motion, extend: bool) -> Option<Selection> {
        let rows = match motion {
            Motion::Up => -1,
            Motion::Down => 1,
            Motion::PageUp(n) => -(n.max(1) as isize),
            Motion::PageDown(n) => n.max(1) as isize,
            Motion::LineStart | Motion::LineEnd => {
                let (_, span) = self.row_of(m, s.head);
                let start = m.pos(span.line, 0);
                let to = match motion {
                    // a second press goes on to the start or end of the whole line
                    Motion::LineStart if span.from > 0 && s.head != start + span.from => start + span.from,
                    Motion::LineEnd if !span.last && s.head != start + span.to - 1 => start + span.to - 1,
                    _ => return None,
                };
                return Some(s.moved(to, extend));
            }
            _ => return None,
        };
        let rope = m.rope();
        let (row, span) = self.row_of(m, s.head);
        let goal = s.goal.unwrap_or_else(|| {
            let from = m.pos(span.line, span.from);
            text::display_col(&m.slice(from..m.pos(span.line, span.to)), s.head - from, m.tab_size)
        });
        let target = row as isize + rows;
        let head = if target < 0 {
            0
        } else if target as usize >= self.row_count(rope) {
            let (line, sub) = self.at_row(usize::MAX, rope);
            m.pos(line, self.span(rope, line, sub).to)
        } else {
            let (line, sub) = self.at_row(target as usize, rope);
            let span = self.span(rope, line, sub);
            let from = m.pos(line, span.from);
            let col = text::char_col_for_display(&m.slice(from..m.pos(line, span.to)), goal, m.tab_size);
            // the position after a row's last character is the start of the next row
            from + if span.last { col } else { col.min(span.to - span.from - 1) }
        };
        Some(Selection { anchor: if extend { s.anchor } else { head }, head, goal: Some(goal) })
    }
}

fn rows_for(rope: &Rope, line: usize, width: u32, cols: usize, tab: usize) -> u32 {
    if width as usize <= cols { 1 } else { count_rows(rope.line(line), cols, tab) }
}

fn count_rows(line: RopeSlice, cols: usize, tab: usize) -> u32 {
    let mut n = 1;
    // most lines lie in one piece of the rope and need no copy
    let text = line.as_str().map_or_else(|| Cow::Owned(line.to_string()), Cow::Borrowed);
    each_wrap_point(text.strip_suffix('\n').unwrap_or(&text), cols, tab, |_| n += 1);
    n
}

fn all_rows(rope: &Rope, widths: &[u32], cols: usize, tab: usize) -> Vec<u32> {
    rope.lines().zip(widths).map(|(l, w)| if *w as usize <= cols { 1 } else { count_rows(l, cols, tab) }).collect()
}

fn width_of(rope: &Rope, line: usize, tab: usize) -> u32 {
    rope.line(line).chars().filter(|c| *c != '\n').fold(0, |w, c| w + cell(c, w, tab)) as u32
}

fn all_widths(rope: &Rope, tab: usize) -> Vec<u32> {
    let mut out = Vec::with_capacity(rope.len_lines());
    let mut w = 0;
    for chunk in rope.chunks() {
        if chunk.is_ascii() && !chunk.as_bytes().contains(&b'\t') {
            let mut pieces = chunk.split('\n');
            w += pieces.next().map_or(0, str::len);
            for p in pieces {
                out.push(w as u32);
                w = p.len();
            }
            continue;
        }
        for c in chunk.chars() {
            if c == '\n' {
                out.push(w as u32);
                w = 0;
            } else {
                w += cell(c, w, tab);
            }
        }
    }
    out.push(w as u32);
    out
}

#[cfg(test)]
#[path = "display_tests.rs"]
mod tests;
