//! Editing commands beyond typing: transforming selections, whole lines, columns and boxes. Each is one undo step.
use super::model::{map_pos, Edit, EditorModel, Kind};
use super::selection::Selection;
use super::text::{self, class, CharClass};
use std::ops::Range;

/// What a text command works on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reach {
    /// The selected text.
    Selection,
    /// The whole lines the selections touch.
    Lines,
}

impl EditorModel {
    // ---- transforming

    pub fn has_selection(&self) -> bool {
        self.sels.iter().any(|s| !s.is_empty())
    }

    /// The selected ranges, widened to whole lines for [`Reach::Lines`]; empty without a selection.
    pub fn reach(&self, reach: Reach) -> Vec<Range<usize>> {
        let mut out: Vec<Range<usize>> = vec![];
        for s in self.sels.iter().filter(|s| !s.is_empty()) {
            let r = match reach {
                Reach::Selection => s.range(),
                Reach::Lines => {
                    let ((a, _), (b, c)) = (self.line_col(s.start()), self.line_col(s.end()));
                    // a selection ending at column 0 does not include that line
                    self.pos(a, 0)..self.pos(if c == 0 && b > a { b - 1 } else { b }, usize::MAX)
                }
            };
            match out.last_mut() {
                Some(last) if r.start <= last.end && reach == Reach::Lines => last.end = last.end.max(r.end),
                _ => out.push(r),
            }
        }
        out
    }

    /// Replace ranges (ascending, not overlapping) and select what replaced them.
    pub fn replace_ranges(&mut self, new: Vec<(Range<usize>, String)>) {
        let (mut delta, mut after) = (0isize, vec![]);
        for (r, t) in &new {
            let start = (r.start as isize + delta) as usize;
            let n = t.chars().count();
            after.push(Selection::new(start, start + n));
            delta += n as isize - r.len() as isize;
        }
        self.transact(new.into_iter().map(|(r, t)| Edit::new(r, t)).collect(), Some(after), Kind::Other);
        self.seal = true;
    }

    /// Replace every selection with the same text (or one text per selection) and put the carets behind it.
    pub fn insert_each(&mut self, mut text: impl FnMut(&str) -> String) {
        let edits = self
            .sels
            .iter()
            .map(|s| {
                let t = super::model::normalize_eol(&text(&self.slice(s.range())));
                let n = t.chars().count();
                (s.range(), t, n)
            })
            .collect();
        self.edit_with_carets(edits, Kind::Other);
        self.seal = true;
    }

    /// Typing in overtype mode: carets inside a line replace the next character.
    pub fn type_over(&mut self, s: &str) {
        let one = s.chars().count() == 1 && s != "\n";
        let edits = self
            .sels
            .iter()
            .map(|sel| {
                let (l, c) = self.line_col(sel.head);
                let over = one && sel.is_empty() && c < text::line_len(&self.rope, l);
                (sel.start()..sel.end() + usize::from(over), s.to_string(), s.chars().count())
            })
            .collect();
        self.edit_with_carets(edits, if one { Kind::Typing } else { Kind::Other });
    }

    // ---- lines

    /// The lines with a caret or a selection.
    pub fn selected_lines(&self) -> Vec<usize> {
        self.touched_lines()
    }

    /// Duplicate the selections in place, or the line of every caret.
    pub fn duplicate(&mut self) {
        if !self.has_selection() {
            return self.copy_lines(true);
        }
        let edits: Vec<Edit> = self.sels.iter().filter(|s| !s.is_empty()).map(|s| Edit::new(s.end()..s.end(), self.slice(s.range()))).collect();
        let after = self.sels.iter().map(|s| Selection::new(self.keep(s.anchor, &edits), self.keep(s.head, &edits))).collect();
        self.transact(edits, Some(after), Kind::Other);
    }

    fn keep(&self, pos: usize, edits: &[Edit]) -> usize {
        super::model::map_pos_before(pos, edits)
    }

    /// One level more for every touched line, also without a selection.
    pub fn indent_lines(&mut self) {
        let unit = if self.insert_spaces { " ".repeat(self.tab_size.max(1)) } else { "\t".into() };
        let edits = self.touched_lines().into_iter().map(|l| Edit::new(self.pos(l, 0)..self.pos(l, 0), unit.clone())).collect();
        self.transact(edits, None, Kind::Other);
    }

    /// A new line above or below every caret's line, with its indentation.
    pub fn insert_line(&mut self, below: bool) {
        let mut lines: Vec<usize> = self.sels.iter().map(|s| self.line_col(s.head).0).collect();
        lines.dedup();
        let edits = lines
            .into_iter()
            .map(|l| {
                let indent = text::indent_of(&self.line(l)).to_string();
                let n = indent.chars().count();
                let at = self.pos(l, if below { usize::MAX } else { 0 });
                if below { (at..at, format!("\n{indent}"), n + 1) } else { (at..at, format!("{indent}\n"), n) }
            })
            .collect();
        self.edit_with_carets(edits, Kind::Other);
    }

    /// Without a selection: append the next line to the line of every caret, with one blank between them.
    pub fn join_next_line(&mut self) {
        let mut lines: Vec<usize> = self.sels.iter().map(|s| self.line_col(s.head).0).filter(|l| l + 1 < self.line_count()).collect();
        lines.dedup();
        let mut after = vec![];
        let mut delta = 0isize;
        let mut edits = vec![];
        for l in lines {
            let (line, next) = (self.line(l), self.line(l + 1));
            let kept = line.trim_end().chars().count();
            let indent = next.chars().count() - next.trim_start().chars().count();
            let gap = if kept == 0 || next.trim().is_empty() { "" } else { " " };
            let r = self.pos(l, kept)..self.pos(l + 1, indent);
            after.push(Selection::caret((r.start as isize + delta) as usize));
            delta += gap.len() as isize - r.len() as isize;
            edits.push(Edit::new(r, gap));
        }
        if !edits.is_empty() {
            self.transact(edits, Some(after), Kind::Other);
        }
    }

    /// Remove whole lines (ascending) with their line breaks.
    pub fn remove_lines(&mut self, lines: &[usize]) {
        let mut edits: Vec<Edit> = vec![];
        let mut i = 0;
        while i < lines.len() {
            let start = lines[i];
            while i + 1 < lines.len() && lines[i + 1] == lines[i] + 1 {
                i += 1;
            }
            let (from, to) = (self.pos(start, 0), self.pos(lines[i], usize::MAX));
            // the last line has no break after it: take the one before the block
            let r = if lines[i] + 1 < self.line_count() { from..to + 1 } else { from.saturating_sub(1)..to };
            edits.push(Edit::new(r, ""));
            i += 1;
        }
        self.transact(edits, None, Kind::Other);
        self.seal = true;
    }

    /// Ctrl+L: the whole lines of the selections; again for one line more.
    pub fn select_lines(&mut self) {
        let sels = self
            .sels
            .iter()
            .map(|s| {
                let (a, b) = (self.line_col(s.start()).0, self.line_col(s.end()).0);
                let end = if b + 1 < self.line_count() { self.pos(b + 1, 0) } else { self.len_chars() };
                Selection::new(self.pos(a, 0), end)
            })
            .collect();
        let p = self.primary;
        self.set_selections(sels, p);
    }

    // ---- transposing

    /// `f` gets the line and the caret's column of every caret; `None` leaves that line alone.
    pub fn transpose_on_lines(&mut self, f: impl Fn(&str, usize) -> Option<(String, usize)>) {
        let (mut edits, mut after, mut delta) = (vec![], vec![], 0isize);
        for s in &self.sels {
            let (l, c) = self.line_col(s.head);
            let r = self.pos(l, 0)..self.pos(l, usize::MAX);
            if edits.last().is_some_and(|e: &Edit| e.range.start == r.start) {
                continue;
            }
            let start = (r.start as isize + delta) as usize;
            match f(&self.line(l), c) {
                Some((line, col)) => {
                    after.push(Selection::caret(start + col));
                    delta += line.chars().count() as isize - r.len() as isize;
                    edits.push(Edit::new(r, line));
                }
                None => after.push(Selection::caret(start + c)),
            }
        }
        if !edits.is_empty() {
            self.transact(edits, Some(after), Kind::Other);
        }
    }

    /// Swap every caret's line with the one above it and go to the line below.
    pub fn transpose_lines(&mut self) {
        let mut lines: Vec<usize> = self.sels.iter().map(|s| self.line_col(s.head).0).filter(|l| *l > 0).collect();
        // two carets on neighbouring lines would move the same line twice
        lines.dedup_by(|b, a| *b <= *a + 1);
        if lines.is_empty() {
            return;
        }
        let edits = lines.iter().map(|l| Edit::new(self.pos(l - 1, 0)..self.pos(*l, usize::MAX), format!("{}\n{}", self.line(*l), self.line(l - 1)))).collect();
        let last = self.line_count() - 1;
        let after = lines.iter().map(|l| Selection::caret(self.pos((l + 1).min(last), 0))).collect();
        self.transact(edits, Some(after), Kind::Other);
    }

    // ---- paragraphs

    /// The selected lines, or the lines around the caret up to the next blank ones; `None` on a blank line.
    pub fn paragraph(&self) -> Option<Range<usize>> {
        let s = self.primary();
        let (mut a, mut b) = (self.line_col(s.start()).0, self.line_col(s.end()).0);
        if s.is_empty() {
            let blank = |l: usize| self.line(l).trim().is_empty();
            if blank(a) {
                return None;
            }
            while a > 0 && !blank(a - 1) {
                a -= 1;
            }
            while b + 1 < self.line_count() && !blank(b + 1) {
                b += 1;
            }
        }
        Some(self.pos(a, 0)..self.pos(b, usize::MAX))
    }

    // ---- comments

    /// Put `open … close` around every selection, or take them away when they are there already.
    pub fn toggle_block_comment(&mut self, open: &str, close: &str) {
        let n = |s: &str| s.chars().count();
        let (mut edits, mut after) = (vec![], vec![]);
        for s in self.sels.clone() {
            let r = s.range();
            let inner = self.slice(r.clone());
            let (first, last) = (self.line_col(r.start).0, self.line_col(r.end).0);
            let (before, behind) = (self.slice(self.pos(first, 0)..r.start), self.slice(r.end..self.pos(last, usize::MAX)));
            // where the marks around or inside the selection start, if there are any
            let marks = if n(inner.trim()) >= n(open) + n(close) && inner.trim().starts_with(open) && inner.trim().ends_with(close) {
                Some((r.start + n(&inner[..inner.len() - inner.trim_start().len()]), r.start + n(inner.trim_end()) - n(close)))
            } else {
                let o = before.rfind(open).filter(|o| !before[o + open.len()..].contains(close));
                let c = behind.find(close).filter(|c| !behind[..*c].contains(open));
                o.zip(c).filter(|_| !inner.contains(close)).map(|(o, c)| (r.start - n(&before[o..]), r.end + n(&behind[..c])))
            };
            let start = edits.len();
            match marks {
                Some((o, c)) => {
                    let (from, mut to) = (o + n(open), c);
                    let lead = usize::from(to > from && self.slice(from..from + 1) == " ");
                    let tail = usize::from(to > from + lead && self.slice(to - 1..to) == " ");
                    to -= tail;
                    edits.push(Edit::new(o..from + lead, ""));
                    edits.push(Edit::new(to..c + n(close), ""));
                }
                None if r.is_empty() => edits.push(Edit::new(r, format!("{open}  {close}"))),
                None => {
                    edits.push(Edit::new(r.start..r.start, format!("{open} ")));
                    edits.push(Edit::new(r.end..r.end, format!(" {close}")));
                }
            }
            after.push((s, start, marks.is_some()));
        }
        let sels = after
            .into_iter()
            .map(|(s, _, removed)| {
                if s.is_empty() && !removed {
                    // between the two marks
                    return Selection::caret(map_pos(s.head, &edits) - n(close) - 1);
                }
                let end = super::model::map_pos_before(s.end(), &edits);
                let start = map_pos(s.start(), &edits).min(end);
                if s.reversed() { Selection::new(end, start) } else { Selection::new(start, end) }
            })
            .collect();
        self.transact(edits, Some(sels), Kind::Other);
    }

    // ---- boxes and columns

    /// A selection on every line between two corners given as (line, screen column). Lines too short to reach into the
    /// box are left out.
    pub fn select_box(&mut self, from: (usize, usize), to: (usize, usize)) {
        let last = self.line_count() - 1;
        let (a, b) = (from.0.min(last), to.0.min(last));
        let left = from.1.min(to.1);
        let mut lines: Vec<usize> = (a.min(b)..=a.max(b)).collect();
        if b < a {
            lines.reverse();
        }
        let sels: Vec<Selection> = lines
            .into_iter()
            .filter(|l| from.1 == to.1 || self.display_col(self.pos(*l, usize::MAX)) >= left)
            .map(|l| Selection::new(self.pos_for_display(l, from.1), self.pos_for_display(l, to.1)))
            .collect();
        if !sels.is_empty() {
            let p = sels.len() - 1;
            self.set_selections(sels, p);
        }
    }

    /// How many texts [`Self::insert_column`] takes: one per selection; with a single caret, one per line down to the
    /// end of the selection or the text.
    pub fn column_len(&self) -> usize {
        if self.sels.len() > 1 { self.sels.len() } else { self.column_lines().len() }
    }

    fn column_lines(&self) -> Range<usize> {
        let s = self.primary();
        self.line_col(s.start()).0..if s.is_empty() { self.line_count() } else { self.line_col(s.end()).0 + 1 }
    }

    pub fn insert_column(&mut self, values: Vec<String>) {
        if self.sels.len() > 1 {
            let edits = self.sels.iter().zip(values).map(|(s, v)| (s.range(), v.clone(), v.chars().count())).collect();
            self.edit_with_carets(edits, Kind::Other);
        } else {
            let col = self.line_col(self.primary().head).1;
            let edits = self
                .column_lines()
                .zip(values)
                .map(|(l, v)| {
                    let have = text::line_len(&self.rope, l);
                    let at = self.pos(l, col);
                    Edit::new(at..at, format!("{}{v}", " ".repeat(col.saturating_sub(have))))
                })
                .collect();
            self.transact(edits, None, Kind::Other);
        }
        self.seal = true;
    }

    // ---- counting

    pub fn statistics(&self) -> Statistics {
        let sel: String = self.sels.iter().map(|s| self.slice(s.range())).collect();
        Statistics {
            characters: self.len_chars(),
            without_blanks: self.rope.chars().filter(|c| !c.is_whitespace()).count(),
            words: count_words(self.rope.chars()),
            lines: self.line_count(),
            filled_lines: self.rope.lines().filter(|l| l.chars().any(|c| !c.is_whitespace())).count(),
            selected: (!sel.is_empty()).then(|| (sel.chars().count(), count_words(sel.chars()), sel.split('\n').count())),
        }
    }

    /// The character class at a position decides whether a word is under the caret.
    pub fn word_under_caret(&self) -> Option<Range<usize>> {
        let r = self.word_at(self.primary().head);
        (!r.is_empty() && class(self.rope.char(r.start)) == CharClass::Word).then_some(r)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Statistics {
    pub characters: usize,
    pub without_blanks: usize,
    pub words: usize,
    pub lines: usize,
    pub filled_lines: usize,
    /// Characters, words and lines of the selections.
    pub selected: Option<(usize, usize, usize)>,
}

fn count_words(chars: impl Iterator<Item = char>) -> usize {
    let (mut n, mut inside) = (0, false);
    for c in chars {
        let word = c.is_alphanumeric() || matches!(c, '_' | '\'' | '’' | '-');
        n += usize::from(word && !inside);
        inside = word;
    }
    n
}

#[cfg(test)]
#[path = "commands_tests.rs"]
mod tests;
