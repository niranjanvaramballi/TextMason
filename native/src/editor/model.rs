//! The editor model: a rope, a set of selections and an undo history. It knows nothing about drawing, so every
//! editing command can be unit-tested. Text is kept with `\n` line breaks only; the document remembers the file's own
//! line ending and converts on save.
use super::find::{self, FindOptions};
use super::selection::{normalize, Selection};
use super::text::{self, class, CharClass};
use ropey::Rope;
use std::ops::Range;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edit {
    pub range: Range<usize>,
    pub text: String,
}

impl Edit {
    pub fn new(range: Range<usize>, text: impl Into<String>) -> Self {
        Self { range, text: text.into() }
    }
    fn delta(&self) -> isize {
        self.text.chars().count() as isize - self.range.len() as isize
    }
}

/// A change described the way tree-sitter wants it (bytes plus row/byte-column points), in the order applied.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ByteEdit {
    pub start_byte: usize,
    pub old_end_byte: usize,
    pub new_end_byte: usize,
    pub start: (usize, usize),
    pub old_end: (usize, usize),
    pub new_end: (usize, usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Typing,
    Other,
}

#[derive(Clone, Debug)]
struct Change {
    edits: Vec<Edit>,
    inverse: Vec<Edit>,
}

#[derive(Clone, Debug)]
struct Entry {
    id: u64,
    changes: Vec<Change>,
    before: Vec<Selection>,
    after: Vec<Selection>,
    kind: Kind,
}

/// Oldest undo steps are dropped past this many.
const HISTORY_LIMIT: usize = 5_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Motion {
    Left,
    Right,
    Up,
    Down,
    WordLeft,
    WordRight,
    LineStart,
    LineEnd,
    DocStart,
    DocEnd,
    PageUp(usize),
    PageDown(usize),
}

pub struct EditorModel {
    rope: Rope,
    sels: Vec<Selection>,
    primary: usize,
    undo: Vec<Entry>,
    redo: Vec<Entry>,
    next_id: u64,
    saved_id: u64,
    /// Breaks typing-merge in the undo history after a caret move.
    seal: bool,
    byte_edits: Vec<ByteEdit>,
    pub tab_size: usize,
    pub insert_spaces: bool,
}

impl Default for EditorModel {
    fn default() -> Self {
        Self::new("")
    }
}

impl EditorModel {
    pub fn new(text: &str) -> Self {
        Self {
            rope: Rope::from_str(&normalize_eol(text)),
            sels: vec![Selection::caret(0)],
            primary: 0,
            undo: vec![],
            redo: vec![],
            next_id: 1,
            saved_id: 0,
            seal: true,
            byte_edits: vec![],
            tab_size: 4,
            insert_spaces: true,
        }
    }

    // ---- reading

    pub fn rope(&self) -> &Rope {
        &self.rope
    }
    pub fn text(&self) -> String {
        self.rope.to_string()
    }
    pub fn len_chars(&self) -> usize {
        self.rope.len_chars()
    }
    pub fn line_count(&self) -> usize {
        self.rope.len_lines()
    }
    pub fn line(&self, i: usize) -> String {
        text::line_text(&self.rope, i)
    }
    pub fn selections(&self) -> &[Selection] {
        &self.sels
    }
    pub fn primary(&self) -> Selection {
        self.sels[self.primary]
    }
    pub fn primary_index(&self) -> usize {
        self.primary
    }
    /// Zero-based line and character column of a position.
    pub fn line_col(&self, pos: usize) -> (usize, usize) {
        let pos = pos.min(self.len_chars());
        let line = self.rope.char_to_line(pos);
        (line, pos - self.rope.line_to_char(line))
    }
    pub fn pos(&self, line: usize, col: usize) -> usize {
        let line = line.min(self.line_count() - 1);
        self.rope.line_to_char(line) + col.min(text::line_len(&self.rope, line))
    }
    /// Screen column of a position (tabs expanded).
    pub fn display_col(&self, pos: usize) -> usize {
        let (l, c) = self.line_col(pos);
        text::display_col(&self.line(l), c, self.tab_size)
    }
    pub fn pos_for_display(&self, line: usize, display_col: usize) -> usize {
        let line = line.min(self.line_count() - 1);
        self.pos(line, text::char_col_for_display(&self.line(line), display_col, self.tab_size))
    }
    pub fn slice(&self, r: Range<usize>) -> String {
        let end = r.end.min(self.len_chars());
        self.rope.slice(r.start.min(end)..end).to_string()
    }
    pub fn is_dirty(&self) -> bool {
        self.state_id() != self.saved_id
    }
    pub fn mark_saved(&mut self) {
        self.saved_id = self.state_id();
    }
    /// Identifies the current text state; pass it to [`Self::mark_saved_version`] when an async save completes so
    /// edits typed while it ran stay dirty.
    pub fn version(&self) -> u64 {
        self.state_id()
    }
    pub fn mark_saved_version(&mut self, v: u64) {
        self.saved_id = v;
    }
    fn state_id(&self) -> u64 {
        self.undo.last().map_or(0, |e| e.id)
    }
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
    /// Changes since the last call, for incremental re-parsing.
    pub fn take_byte_edits(&mut self) -> Vec<ByteEdit> {
        std::mem::take(&mut self.byte_edits)
    }

    // ---- selections

    pub fn set_selections(&mut self, sels: Vec<Selection>, primary: usize) {
        let len = self.len_chars();
        self.sels = sels.into_iter().map(|s| Selection { anchor: s.anchor.min(len), head: s.head.min(len), goal: s.goal }).collect();
        self.primary = normalize(&mut self.sels, primary);
        self.seal = true;
    }
    pub fn set_caret(&mut self, pos: usize) {
        self.set_selections(vec![Selection::caret(pos)], 0);
    }
    /// Shift-click / drag: extend the primary selection to `pos`.
    pub fn extend_primary_to(&mut self, pos: usize) {
        let mut s = self.primary();
        s.head = pos.min(self.len_chars());
        s.goal = None;
        let mut v = self.sels.clone();
        v[self.primary] = s;
        let p = self.primary;
        self.set_selections(v, p);
    }
    /// Alt-click: add a caret (or remove the one already there when other carets remain).
    pub fn toggle_caret(&mut self, pos: usize) {
        let pos = pos.min(self.len_chars());
        if let Some(i) = self.sels.iter().position(|s| s.is_empty() && s.head == pos) {
            if self.sels.len() > 1 {
                self.sels.remove(i);
                self.primary = self.sels.len() - 1;
            }
            return;
        }
        let mut v = self.sels.clone();
        v.push(Selection::caret(pos));
        let n = v.len() - 1;
        self.set_selections(v, n);
    }
    pub fn select_all(&mut self) {
        let len = self.len_chars();
        self.set_selections(vec![Selection::new(0, len)], 0);
    }
    /// Escape: back to the primary caret only.
    pub fn collapse_to_primary(&mut self) {
        let p = self.primary();
        self.set_selections(vec![p], 0);
    }

    pub fn move_carets(&mut self, motion: Motion, extend: bool) {
        let sels: Vec<Selection> = self.sels.iter().map(|s| self.moved(*s, motion, extend)).collect();
        let p = self.primary;
        self.set_selections(sels, p);
    }

    fn moved(&self, s: Selection, motion: Motion, extend: bool) -> Selection {
        let len = self.len_chars();
        let collapse = !extend && !s.is_empty();
        match motion {
            Motion::Left if collapse => Selection::caret(s.start()),
            Motion::Right if collapse => Selection::caret(s.end()),
            Motion::Left => s.moved(s.head.saturating_sub(1), extend),
            Motion::Right => s.moved((s.head + 1).min(len), extend),
            Motion::Up | Motion::Down | Motion::PageUp(_) | Motion::PageDown(_) => {
                let n = match motion {
                    Motion::Up => -1,
                    Motion::Down => 1,
                    Motion::PageUp(n) => -(n.max(1) as isize),
                    Motion::PageDown(n) => n.max(1) as isize,
                    _ => 0,
                };
                self.vertical(s, n, extend)
            }
            Motion::WordLeft => s.moved(self.word_left(s.head), extend),
            Motion::WordRight => s.moved(self.word_right(s.head), extend),
            Motion::LineStart => {
                let (l, c) = self.line_col(s.head);
                let first = text::indent_of(&self.line(l)).chars().count();
                let col = if c == first { 0 } else { first };
                s.moved(self.pos(l, col), extend)
            }
            Motion::LineEnd => {
                let (l, _) = self.line_col(s.head);
                s.moved(self.pos(l, usize::MAX), extend)
            }
            Motion::DocStart => s.moved(0, extend),
            Motion::DocEnd => s.moved(len, extend),
        }
    }

    fn vertical(&self, s: Selection, lines: isize, extend: bool) -> Selection {
        let start = s.head;
        let goal = s.goal.unwrap_or_else(|| self.display_col(start));
        let (l, _) = self.line_col(start);
        let target = l as isize + lines;
        let head = if target < 0 {
            0
        } else if target as usize >= self.line_count() {
            self.len_chars()
        } else {
            self.pos_for_display(target as usize, goal)
        };
        Selection { anchor: if extend { s.anchor } else { head }, head, goal: Some(goal) }
    }

    fn char_at(&self, pos: usize) -> Option<char> {
        (pos < self.len_chars()).then(|| self.rope.char(pos))
    }

    fn word_left(&self, mut p: usize) -> usize {
        while p > 0 && self.char_at(p - 1).is_some_and(|c| class(c) == CharClass::Space) {
            p -= 1;
        }
        if p > 0 && self.char_at(p - 1) == Some('\n') {
            return p - 1;
        }
        let Some(k) = p.checked_sub(1).and_then(|i| self.char_at(i)).map(class) else { return p };
        while p > 0 && self.char_at(p - 1).map(class) == Some(k) {
            p -= 1;
        }
        p
    }

    fn word_right(&self, mut p: usize) -> usize {
        let len = self.len_chars();
        while p < len && self.char_at(p).is_some_and(|c| class(c) == CharClass::Space) {
            p += 1;
        }
        if self.char_at(p) == Some('\n') {
            return p + 1;
        }
        let Some(k) = self.char_at(p).map(class) else { return p };
        while p < len && self.char_at(p).map(class) == Some(k) {
            p += 1;
        }
        p
    }

    /// Range of the word touching `pos` (empty when there is none).
    pub fn word_at(&self, pos: usize) -> Range<usize> {
        let is_word = |p: usize| self.char_at(p).is_some_and(|c| class(c) == CharClass::Word);
        let (mut a, mut b) = (pos, pos);
        if !is_word(pos) && !(pos > 0 && is_word(pos - 1)) {
            return pos..pos;
        }
        while a > 0 && is_word(a - 1) {
            a -= 1;
        }
        while is_word(b) {
            b += 1;
        }
        a..b
    }

    /// Ctrl+Alt+Up / Down: a caret on the neighbouring line of every selection, at the same screen column.
    pub fn add_caret_vertical(&mut self, down: bool) {
        let mut v = self.sels.clone();
        let mut added = None;
        for s in &self.sels {
            let goal = s.goal.unwrap_or_else(|| self.display_col(s.head));
            let (l, _) = self.line_col(s.head);
            let target = if down { l + 1 } else { match l.checked_sub(1) { Some(t) => t, None => continue } };
            if target >= self.line_count() {
                continue;
            }
            let p = self.pos_for_display(target, goal);
            v.push(Selection { anchor: p, head: p, goal: Some(goal) });
            added = Some(v.len() - 1);
        }
        let p = added.unwrap_or(self.primary);
        self.set_selections(v, p);
    }

    /// Ctrl+D: select the word under an empty caret, otherwise add the next occurrence of the primary selection.
    pub fn select_next_occurrence(&mut self) {
        let prim = self.primary();
        if prim.is_empty() {
            let w = self.word_at(prim.head);
            if !w.is_empty() {
                let mut v = self.sels.clone();
                v[self.primary] = Selection::new(w.start, w.end);
                let p = self.primary;
                self.set_selections(v, p);
            }
            return;
        }
        let needle = self.slice(prim.range());
        let opts = FindOptions { case_sensitive: true, ..Default::default() };
        let Ok(matches) = find::find_all(&self.rope, &needle, opts) else { return };
        let after = self.sels.iter().map(|s| s.end()).max().unwrap_or(0);
        let fresh = |m: &Range<usize>| !self.sels.iter().any(|s| s.range() == *m);
        let next = matches.iter().find(|m| m.start >= after && fresh(m)).or_else(|| matches.iter().find(|m| fresh(m)));
        if let Some(m) = next {
            let mut v = self.sels.clone();
            v.push(Selection::new(m.start, m.end));
            let n = v.len() - 1;
            self.set_selections(v, n);
        }
    }

    /// Ctrl+Shift+L: a selection on every occurrence of the primary selection (or the word under the caret).
    pub fn select_all_occurrences(&mut self) {
        let prim = self.primary();
        let range = if prim.is_empty() { self.word_at(prim.head) } else { prim.range() };
        if range.is_empty() {
            return;
        }
        let needle = self.slice(range.clone());
        let opts = FindOptions { case_sensitive: true, whole_word: prim.is_empty(), regex: false };
        let Ok(matches) = find::find_all(&self.rope, &needle, opts) else { return };
        let primary = matches.iter().position(|m| *m == range).unwrap_or(0);
        self.set_selections(matches.into_iter().map(|m| Selection::new(m.start, m.end)).collect(), primary);
    }

    // ---- editing

    /// Typed text replaces every selection; single characters merge into one undo step.
    pub fn type_text(&mut self, s: &str) {
        let kind = if s.chars().count() == 1 && s != "\n" { Kind::Typing } else { Kind::Other };
        let edits: Vec<(Range<usize>, String, usize)> = self.sels.iter().map(|sel| (sel.range(), s.to_string(), s.chars().count())).collect();
        self.edit_with_carets(edits, kind);
    }

    /// Paste: with several carets and as many lines as carets, each caret gets one line (like VS Code).
    pub fn paste(&mut self, s: &str) {
        let s = normalize_eol(s);
        let lines: Vec<&str> = s.strip_suffix('\n').unwrap_or(&s).split('\n').collect();
        if self.sels.len() > 1 && lines.len() == self.sels.len() {
            let edits = self.sels.iter().zip(lines).map(|(sel, l)| (sel.range(), l.to_string(), l.chars().count())).collect();
            self.edit_with_carets(edits, Kind::Other);
        } else {
            self.type_text(&s);
            self.seal = true;
        }
    }

    /// Enter: a line break keeping the current indentation, one level more after an opening bracket.
    pub fn newline(&mut self) {
        let unit = self.indent_unit();
        let edits = self
            .sels
            .iter()
            .map(|sel| {
                let (l, c) = self.line_col(sel.start());
                let line = self.line(l);
                let indent: String = text::indent_of(&line).chars().take(c).collect();
                let before = line.chars().take(c).collect::<String>();
                let after = self.char_at(sel.end());
                let opener = before.trim_end().chars().last().filter(|ch| matches!(ch, '{' | '[' | '('));
                match (opener, after) {
                    (Some(o), Some(a)) if closer(o) == a => {
                        let inner = format!("\n{indent}{unit}");
                        let caret = inner.chars().count();
                        (sel.range(), format!("{inner}\n{indent}"), caret)
                    }
                    (Some(_), _) => {
                        let t = format!("\n{indent}{unit}");
                        let n = t.chars().count();
                        (sel.range(), t, n)
                    }
                    _ => {
                        let t = format!("\n{indent}");
                        let n = t.chars().count();
                        (sel.range(), t, n)
                    }
                }
            })
            .collect();
        self.edit_with_carets(edits, Kind::Other);
    }

    pub fn backspace(&mut self) {
        self.delete_by(|_, s| if s.is_empty() { s.head.saturating_sub(1)..s.head } else { s.range() });
    }
    pub fn delete_forward(&mut self) {
        self.delete_by(|m, s| if s.is_empty() { s.head..(s.head + 1).min(m.len_chars()) } else { s.range() });
    }
    pub fn delete_word_left(&mut self) {
        self.delete_by(|m, s| if s.is_empty() { m.word_left(s.head)..s.head } else { s.range() });
    }
    pub fn delete_word_right(&mut self) {
        self.delete_by(|m, s| if s.is_empty() { s.head..m.word_right(s.head) } else { s.range() });
    }
    /// Ctrl+Shift+K: remove every line touched by a selection.
    pub fn delete_lines(&mut self) {
        self.delete_by(|m, s| {
            let (a, _) = m.line_col(s.start());
            let (b, _) = m.line_col(s.end());
            let start = m.rope.line_to_char(a);
            let end = if b + 1 < m.line_count() { m.rope.line_to_char(b + 1) } else { m.len_chars() };
            // the last line has no break after it: take the one before it instead
            if end == m.len_chars() && start > 0 && b + 1 >= m.line_count() { start - 1..end } else { start..end }
        });
    }

    fn delete_by(&mut self, f: impl Fn(&Self, &Selection) -> Range<usize>) {
        let edits: Vec<(Range<usize>, String, usize)> = self.sels.iter().map(|s| (f(self, s), String::new(), 0)).collect();
        if edits.iter().all(|(r, _, _)| r.is_empty()) {
            return;
        }
        self.edit_with_carets(edits, Kind::Other);
    }

    fn indent_unit(&self) -> String {
        if self.insert_spaces { " ".repeat(self.tab_size.max(1)) } else { "\t".into() }
    }

    /// Tab: with a caret, pad to the next tab stop; with a multi-line selection, indent every touched line.
    pub fn indent(&mut self) {
        if self.sels.iter().all(|s| self.line_col(s.start()).0 == self.line_col(s.end()).0) {
            let edits = self
                .sels
                .iter()
                .map(|s| {
                    let t = if self.insert_spaces {
                        let d = self.display_col(s.start());
                        " ".repeat(self.tab_size.max(1) - d % self.tab_size.max(1))
                    } else {
                        "\t".into()
                    };
                    let n = t.chars().count();
                    (s.range(), t, n)
                })
                .collect();
            self.edit_with_carets(edits, Kind::Other);
            return;
        }
        let unit = self.indent_unit();
        let edits: Vec<Edit> = self.touched_lines().into_iter().filter(|&l| text::line_len(&self.rope, l) > 0).map(|l| Edit::new(self.pos(l, 0)..self.pos(l, 0), unit.clone())).collect();
        // an end at column 0 stays at the line start so whole-line selections keep covering the new indentation
        let keep = |p: usize, e: &[Edit]| if self.line_col(p).1 == 0 { map_pos_before(p, e) } else { map_pos(p, e) };
        let after = self.sels.iter().map(|s| Selection::new(keep(s.anchor, &edits), keep(s.head, &edits))).collect();
        self.transact(edits, Some(after), Kind::Other);
    }

    /// Shift+Tab: remove one indentation level from every touched line.
    pub fn outdent(&mut self) {
        let tab = self.tab_size.max(1);
        let edits: Vec<Edit> = self
            .touched_lines()
            .into_iter()
            .filter_map(|l| {
                let line = self.line(l);
                let n = if line.starts_with('\t') { 1 } else { line.chars().take(tab).take_while(|c| *c == ' ').count() };
                (n > 0).then(|| Edit::new(self.pos(l, 0)..self.pos(l, n), ""))
            })
            .collect();
        self.transact(edits, None, Kind::Other);
    }

    fn touched_lines(&self) -> Vec<usize> {
        let mut lines = vec![];
        for s in &self.sels {
            let (a, _) = self.line_col(s.start());
            let (b, c) = self.line_col(s.end());
            // a selection ending at column 0 does not include that line
            let b = if c == 0 && b > a { b - 1 } else { b };
            lines.extend(a..=b);
        }
        lines.sort_unstable();
        lines.dedup();
        lines
    }

    /// Text for the clipboard: selections joined by line breaks; carets copy their whole line.
    pub fn copy_text(&self) -> String {
        if self.sels.iter().all(Selection::is_empty) {
            let mut lines: Vec<usize> = self.sels.iter().map(|s| self.line_col(s.head).0).collect();
            lines.dedup();
            return lines.into_iter().map(|l| format!("{}\n", self.line(l))).collect();
        }
        self.sels.iter().filter(|s| !s.is_empty()).map(|s| self.slice(s.range())).collect::<Vec<_>>().join("\n")
    }

    pub fn cut(&mut self) -> String {
        let t = self.copy_text();
        if self.sels.iter().all(Selection::is_empty) {
            self.delete_lines();
        } else {
            self.delete_by(|_, s| s.range());
        }
        t
    }

    /// Replace the whole text as one undoable step (e.g. a reload from disk).
    pub fn replace_all_text(&mut self, s: &str) {
        let len = self.len_chars();
        let caret = self.primary().head;
        self.transact(vec![Edit::new(0..len, normalize_eol(s))], None, Kind::Other);
        let caret = caret.min(self.len_chars());
        self.set_caret(caret);
    }

    // ---- find / replace

    /// Select the next match after the primary selection; returns the match index and the total.
    pub fn find_next(&mut self, query: &str, opts: FindOptions, backwards: bool) -> Result<Option<(usize, usize)>, String> {
        let matches = find::find_all(&self.rope, query, opts)?;
        let p = self.primary();
        let i = if backwards { find::prev_index(&matches, p.start()) } else { find::next_index(&matches, if p.is_empty() { p.head } else { p.start() + 1 }) };
        Ok(i.map(|i| {
            let m = &matches[i];
            self.set_selections(vec![Selection::new(m.start, m.end)], 0);
            (i, matches.len())
        }))
    }

    /// Replace the primary selection if it is a match, then move to the next match.
    pub fn replace_next(&mut self, query: &str, replacement: &str, opts: FindOptions) -> Result<Option<(usize, usize)>, String> {
        let p = self.primary().range();
        let reps = find::replacements(&self.rope, query, replacement, opts)?;
        if let Some((r, with)) = reps.into_iter().find(|(r, _)| *r == p) {
            let caret = r.start + with.chars().count();
            self.transact(vec![Edit::new(r, with)], Some(vec![Selection::caret(caret)]), Kind::Other);
        }
        self.find_next(query, opts, false)
    }

    /// Replace every match in one undo step; returns how many were replaced.
    pub fn replace_all(&mut self, query: &str, replacement: &str, opts: FindOptions) -> Result<usize, String> {
        let reps = find::replacements(&self.rope, query, replacement, opts)?;
        let n = reps.len();
        if n > 0 {
            self.transact(reps.into_iter().map(|(r, t)| Edit::new(r, t)).collect(), None, Kind::Other);
        }
        Ok(n)
    }

    // ---- history

    pub fn undo(&mut self) -> bool {
        let Some(e) = self.undo.pop() else { return false };
        for c in e.changes.iter().rev() {
            self.apply_raw(&c.inverse);
        }
        self.restore(&e.before);
        self.redo.push(e);
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(e) = self.redo.pop() else { return false };
        for c in &e.changes {
            self.apply_raw(&c.edits);
        }
        self.restore(&e.after);
        self.undo.push(e);
        true
    }

    fn restore(&mut self, sels: &[Selection]) {
        self.set_selections(sels.to_vec(), sels.len().saturating_sub(1));
    }

    /// Edits given per selection as (range, text, caret offset inside text); the new carets follow the shifted text.
    fn edit_with_carets(&mut self, mut edits: Vec<(Range<usize>, String, usize)>, kind: Kind) {
        edits.sort_by_key(|e| (e.0.start, e.0.end));
        let mut merged: Vec<(Range<usize>, String, usize)> = vec![];
        for (r, t, c) in edits {
            if let Some(last) = merged.last_mut() {
                if r.start < last.0.end || (r == last.0 && r.is_empty()) {
                    last.0.end = last.0.end.max(r.end);
                    last.2 = last.1.chars().count() + c;
                    last.1.push_str(&t);
                    continue;
                }
            }
            merged.push((r, t, c));
        }
        let mut delta: isize = 0;
        let mut carets = vec![];
        for (r, t, c) in &merged {
            carets.push(Selection::caret((r.start as isize + delta) as usize + c));
            delta += t.chars().count() as isize - r.len() as isize;
        }
        let edits = merged.into_iter().map(|(r, t, _)| Edit::new(r, t)).collect();
        self.transact(edits, Some(carets), kind);
    }

    /// Apply non-overlapping edits (original coordinates) as one undo step. Without explicit selections the current
    /// ones are carried through the edits.
    fn transact(&mut self, mut edits: Vec<Edit>, after: Option<Vec<Selection>>, kind: Kind) {
        edits.retain(|e| !(e.range.is_empty() && e.text.is_empty()));
        if edits.is_empty() {
            return;
        }
        edits.sort_by_key(|e| e.range.start);
        let before = self.sels.clone();
        let sealed = self.seal_before(&before);
        let after = after.unwrap_or_else(|| {
            before.iter().map(|s| Selection { anchor: map_pos(s.anchor, &edits), head: map_pos(s.head, &edits), goal: None }).collect()
        });
        let inverse = self.apply_raw(&edits);
        let primary = if after.len() == before.len() { self.primary } else { after.len() - 1 };
        self.set_selections(after, primary);
        let change = Change { edits, inverse };
        self.redo.clear();
        let merge = kind == Kind::Typing && !sealed && self.undo.last().is_some_and(|e| e.kind == Kind::Typing && e.id != self.saved_id);
        if merge {
            if let Some(last) = self.undo.last_mut() {
                last.changes.push(change);
                last.after = self.sels.clone();
            }
        } else {
            let id = self.next_id;
            self.next_id += 1;
            self.undo.push(Entry { id, changes: vec![change], before, after: self.sels.clone(), kind });
            if self.undo.len() > HISTORY_LIMIT {
                self.undo.remove(0);
            }
        }
        self.seal = false;
    }

    fn seal_before(&self, before: &[Selection]) -> bool {
        self.seal || self.undo.last().is_none_or(|e| e.after != before)
    }

    /// Apply edits sorted ascending; returns the inverse edits (ascending, in the new coordinates).
    fn apply_raw(&mut self, edits: &[Edit]) -> Vec<Edit> {
        let mut inverse = Vec::with_capacity(edits.len());
        let mut delta: isize = 0;
        for e in edits {
            let start = (e.range.start as isize + delta) as usize;
            inverse.push(Edit::new(start..start + e.text.chars().count(), self.slice(e.range.clone())));
            delta += e.delta();
        }
        for e in edits.iter().rev() {
            let end = e.range.end.min(self.len_chars());
            let start = e.range.start.min(end);
            let be = self.byte_edit_for(start..end, &e.text);
            self.rope.remove(start..end);
            self.rope.insert(start, &e.text);
            self.byte_edits.push(be);
        }
        inverse
    }

    fn byte_edit_for(&self, r: Range<usize>, t: &str) -> ByteEdit {
        let point = |c: usize| {
            let b = self.rope.char_to_byte(c);
            let l = self.rope.char_to_line(c);
            (b, (l, b - self.rope.line_to_byte(l)))
        };
        let (start_byte, start) = point(r.start);
        let (old_end_byte, old_end) = point(r.end);
        let new_end = match t.rfind('\n') {
            Some(i) => (start.0 + t.matches('\n').count(), t.len() - i - 1),
            None => (start.0, start.1 + t.len()),
        };
        ByteEdit { start_byte, old_end_byte, new_end_byte: start_byte + t.len(), start, old_end, new_end }
    }
}

fn closer(c: char) -> char {
    match c {
        '{' => '}',
        '[' => ']',
        _ => ')',
    }
}

/// Where a position ends up after edits (ascending, original coordinates); text inserted at the position goes before it.
pub fn map_pos(pos: usize, edits: &[Edit]) -> usize {
    let mut delta: isize = 0;
    for e in edits {
        if e.range.start > pos {
            break;
        }
        if e.range.end <= pos {
            delta += e.delta();
        } else {
            // inside a replaced range: snap to the end of the new text
            return (e.range.start as isize + delta) as usize + e.text.chars().count();
        }
    }
    (pos as isize + delta) as usize
}

/// Like [`map_pos`], but text inserted exactly at the position goes after it.
pub fn map_pos_before(pos: usize, edits: &[Edit]) -> usize {
    let delta: isize = edits.iter().take_while(|e| e.range.end < pos || (e.range.end == pos && !e.range.is_empty())).map(Edit::delta).sum();
    match edits.iter().find(|e| e.range.start < pos && e.range.end > pos) {
        Some(_) => map_pos(pos, edits),
        None => (pos as isize + delta) as usize,
    }
}

pub fn normalize_eol(s: &str) -> String {
    if s.contains('\r') {
        s.replace("\r\n", "\n").replace('\r', "\n")
    } else {
        s.to_string()
    }
}

#[cfg(test)]
#[path = "model_tests.rs"]
mod tests;
