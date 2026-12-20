//! Our own VT/ANSI terminal model. The `vte` crate only splits the byte stream into actions (print, control,
//! CSI/ESC/OSC sequences, split UTF-8 and split sequences included); the grid, scrollback, modes and every action's
//! meaning are implemented here. The main screen keeps scrollback and the screen in one deque (the screen is its
//! last `rows` lines), so scrolling the whole screen is a push at the back and reflow sees one list of lines.
use std::collections::VecDeque;
use unicode_width::UnicodeWidthChar;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Color {
    #[default]
    Default,
    /// 0..=15 are the ANSI colours, 16..=255 the xterm cube and grey ramp.
    Indexed(u8),
    Rgb(u8, u8, u8),
}

pub const BOLD: u16 = 1;
pub const DIM: u16 = 1 << 1;
pub const ITALIC: u16 = 1 << 2;
pub const UNDERLINE: u16 = 1 << 3;
pub const INVERSE: u16 = 1 << 4;
pub const HIDDEN: u16 = 1 << 5;
pub const STRIKE: u16 = 1 << 6;
/// First cell of a two-column character.
pub const WIDE: u16 = 1 << 7;
/// Second cell of a two-column character; it draws nothing.
pub const SPACER: u16 = 1 << 8;
/// The blank left in the last column when a wide character wrapped to the next row (not part of the text).
pub const FILLER: u16 = 1 << 9;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cell {
    pub c: char,
    pub fg: Color,
    pub bg: Color,
    pub flags: u16,
}

impl Default for Cell {
    fn default() -> Self {
        Self { c: ' ', fg: Color::Default, bg: Color::Default, flags: 0 }
    }
}

impl Cell {
    fn blank(bg: Color) -> Self {
        Self { bg, ..Self::default() }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row {
    pub cells: Vec<Cell>,
    /// The line continues on the next row (it was wrapped, not ended by a newline).
    pub wrapped: bool,
}

impl Row {
    fn new(cols: usize, bg: Color) -> Self {
        Self { cells: vec![Cell::blank(bg); cols], wrapped: false }
    }

    fn is_blank(&self) -> bool {
        !self.wrapped && self.cells.iter().all(|c| *c == Cell::default())
    }

    /// The row's characters, without the trailing blanks.
    pub fn text(&self) -> String {
        self.text_range(0, self.cells.len())
    }

    fn text_range(&self, from: usize, to: usize) -> String {
        let to = to.min(self.cells.len());
        let s: String = self.cells.get(from..to).unwrap_or_default().iter().filter(|c| c.flags & (SPACER | FILLER) == 0).map(|c| c.c).collect();
        s.trim_end_matches(' ').to_string()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Pen {
    fg: Color,
    bg: Color,
    flags: u16,
}

#[derive(Clone, Copy, Debug, Default)]
struct Saved {
    row: usize,
    col: usize,
    pen: Pen,
    origin: bool,
    wrap_pending: bool,
    charsets: [bool; 2],
    gl: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum MouseMode {
    #[default]
    Off,
    Click,
    Drag,
    Motion,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Modes {
    pub app_cursor: bool,
    pub app_keypad: bool,
    pub bracketed_paste: bool,
    pub cursor_visible: bool,
    pub autowrap: bool,
    pub origin: bool,
    pub insert: bool,
    /// LNM: a line feed also returns the carriage.
    pub newline: bool,
    pub mouse: MouseMode,
    pub mouse_sgr: bool,
    pub focus_events: bool,
}

impl Default for Modes {
    fn default() -> Self {
        Self { app_cursor: false, app_keypad: false, bracketed_paste: false, cursor_visible: true, autowrap: true, origin: false, insert: false, newline: false, mouse: MouseMode::Off, mouse_sgr: false, focus_events: false }
    }
}

/// A position in the buffer that survives scrollback trimming: `line` counts every line ever pushed off the top.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Point {
    pub line: u64,
    pub col: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Selection {
    pub anchor: Point,
    pub head: Point,
}

impl Selection {
    pub fn ordered(&self) -> (Point, Point) {
        if self.anchor <= self.head { (self.anchor, self.head) } else { (self.head, self.anchor) }
    }
    /// Whether the cell at (line, col) is selected; the end point is exclusive.
    pub fn contains(&self, line: u64, col: usize) -> bool {
        let (a, b) = self.ordered();
        let p = Point { line, col };
        a <= p && p < b
    }
}

pub const DEFAULT_SCROLLBACK: usize = 10_000;
const MAX_TITLE: usize = 256;

pub struct Screen {
    cols: usize,
    rows: usize,
    main: VecDeque<Row>,
    alt: VecDeque<Row>,
    alt_active: bool,
    scrollback: usize,
    row: usize,
    col: usize,
    wrap_pending: bool,
    pen: Pen,
    top: usize,
    bottom: usize,
    tabs: Vec<bool>,
    saved: [Saved; 2],
    pub modes: Modes,
    pub title: String,
    /// Folder announced with OSC 7 (`file://host/path`), percent-decoded.
    pub cwd: Option<String>,
    pub bell: bool,
    responses: Vec<u8>,
    /// G0 and G1: true when the DEC line-drawing set is designated.
    charsets: [bool; 2],
    gl: usize,
    /// Lines dropped from the front of the main buffer since the start (keeps [`Point`]s stable).
    dropped: u64,
    /// How many lines the view is scrolled up into the scrollback (0 = following the output).
    pub display_offset: usize,
    pub selection: Option<Selection>,
    last_char: Option<char>,
    /// Bumped on every change, so a view can skip work when nothing changed.
    pub generation: u64,
}

pub struct Terminal {
    parser: vte::Parser,
    screen: Screen,
}

impl std::ops::Deref for Terminal {
    type Target = Screen;
    fn deref(&self) -> &Screen {
        &self.screen
    }
}

impl std::ops::DerefMut for Terminal {
    fn deref_mut(&mut self) -> &mut Screen {
        &mut self.screen
    }
}

impl Terminal {
    pub fn new(cols: usize, rows: usize, scrollback: usize) -> Self {
        Self { parser: vte::Parser::new(), screen: Screen::new(cols, rows, scrollback) }
    }

    /// Feed output from the program. Sequences and UTF-8 characters split across calls are joined by the parser.
    pub fn advance(&mut self, bytes: &[u8]) {
        self.parser.advance(&mut self.screen, bytes);
        self.screen.generation += 1;
    }
}

impl Screen {
    fn new(cols: usize, rows: usize, scrollback: usize) -> Self {
        let (cols, rows) = (cols.max(1), rows.max(1));
        let mut s = Self {
            cols,
            rows,
            main: (0..rows).map(|_| Row::new(cols, Color::Default)).collect(),
            alt: (0..rows).map(|_| Row::new(cols, Color::Default)).collect(),
            alt_active: false,
            scrollback,
            row: 0,
            col: 0,
            wrap_pending: false,
            pen: Pen::default(),
            top: 0,
            bottom: rows - 1,
            tabs: vec![],
            saved: [Saved::default(); 2],
            modes: Modes::default(),
            title: String::new(),
            cwd: None,
            bell: false,
            responses: vec![],
            charsets: [false; 2],
            gl: 0,
            dropped: 0,
            display_offset: 0,
            selection: None,
            last_char: None,
            generation: 0,
        };
        s.reset_tabs();
        s
    }

    pub fn cols(&self) -> usize {
        self.cols
    }
    pub fn rows(&self) -> usize {
        self.rows
    }
    /// Cursor (row, column) on the screen.
    pub fn cursor(&self) -> (usize, usize) {
        (self.row, self.col)
    }
    pub fn alt_screen(&self) -> bool {
        self.alt_active
    }
    /// Lines of scrollback above the screen (always 0 on the alternate screen).
    pub fn history_len(&self) -> usize {
        self.buf().len() - self.rows
    }

    /// Replies the program asked for (cursor position, device attributes); they must be written back to the pty.
    pub fn take_responses(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.responses)
    }

    fn buf(&self) -> &VecDeque<Row> {
        if self.alt_active { &self.alt } else { &self.main }
    }
    fn buf_mut(&mut self) -> &mut VecDeque<Row> {
        if self.alt_active { &mut self.alt } else { &mut self.main }
    }
    fn base(&self) -> u64 {
        if self.alt_active { 0 } else { self.dropped }
    }
    fn screen_start(&self) -> usize {
        self.buf().len() - self.rows
    }
    fn line(&mut self, r: usize) -> &mut Row {
        let i = self.screen_start() + r;
        &mut self.buf_mut()[i]
    }

    /// Screen row `r` (ignores the scrolled view).
    pub fn screen_row(&self, r: usize) -> &Row {
        &self.buf()[self.screen_start() + r.min(self.rows - 1)]
    }

    /// The rows in view, with their stable line numbers, honouring `display_offset`.
    pub fn visible(&self) -> impl Iterator<Item = (u64, &Row)> {
        let first = self.screen_start() - self.display_offset.min(self.history_len());
        let base = self.base();
        self.buf().iter().enumerate().skip(first).take(self.rows).map(move |(i, r)| (base + i as u64, r))
    }

    /// Line number of the first visible row.
    pub fn first_visible_line(&self) -> u64 {
        self.base() + (self.screen_start() - self.display_offset.min(self.history_len())) as u64
    }

    /// Scroll the view through the scrollback (positive = up, into older lines).
    pub fn scroll_view(&mut self, lines: isize) {
        let max = self.history_len() as isize;
        self.display_offset = (self.display_offset as isize + lines).clamp(0, max) as usize;
        self.generation += 1;
    }

    fn blank(&self) -> Cell {
        Cell::blank(self.pen.bg)
    }

    fn reset_tabs(&mut self) {
        self.tabs = (0..self.cols).map(|c| c % 8 == 0 && c > 0).collect();
    }

    // ---- text and selection

    /// Text between two points (end exclusive); wrapped rows are joined without a newline.
    pub fn text_between(&self, a: Point, b: Point) -> String {
        let base = self.base();
        let buf = self.buf();
        let mut out = String::new();
        let first = a.line.saturating_sub(base) as usize;
        let last = (b.line.saturating_sub(base) as usize).min(buf.len().saturating_sub(1));
        if b.line < base {
            return out;
        }
        for i in first..=last {
            let Some(row) = buf.get(i) else { break };
            let from = if i == first { a.col } else { 0 };
            let to = if i == last { b.col } else { row.cells.len() };
            out.push_str(&row.text_range(from, to));
            if i != last && !row.wrapped {
                out.push('\n');
            }
        }
        out
    }

    pub fn selection_text(&self) -> Option<String> {
        let (a, b) = self.selection?.ordered();
        Some(self.text_between(a, b)).filter(|t| !t.is_empty())
    }

    /// Every line of the buffer (scrollback and screen) as text; used by tests and "select all".
    pub fn all_text(&self) -> String {
        let base = self.base();
        let end = Point { line: base + self.buf().len() as u64 - 1, col: self.cols };
        self.text_between(Point { line: base, col: 0 }, end).trim_end_matches('\n').to_string()
    }

    /// The word (run of non-blank characters) around a cell, for double-click selection.
    pub fn word_at(&self, p: Point) -> Selection {
        let Some(row) = p.line.checked_sub(self.base()).and_then(|i| self.buf().get(i as usize)) else { return Selection { anchor: p, head: p } };
        let is_word = |c: &Cell| c.c != ' ' || c.flags & SPACER != 0;
        let col = p.col.min(row.cells.len().saturating_sub(1));
        if !row.cells.get(col).is_some_and(is_word) {
            return Selection { anchor: Point { col, ..p }, head: Point { col: col + 1, ..p } };
        }
        let mut a = col;
        while a > 0 && is_word(&row.cells[a - 1]) {
            a -= 1;
        }
        let mut b = col;
        while b < row.cells.len() && is_word(&row.cells[b]) {
            b += 1;
        }
        Selection { anchor: Point { line: p.line, col: a }, head: Point { line: p.line, col: b } }
    }

    /// "Terminal: Clear": drop the scrollback and the screen but keep the cursor's line, moved to the top.
    pub fn clear(&mut self) {
        let keep = self.screen_row(self.row).clone();
        let n = self.buf().len();
        let (rows, cols) = (self.rows, self.cols);
        let fresh: VecDeque<Row> = std::iter::once(keep).chain((1..rows).map(|_| Row::new(cols, Color::Default))).collect();
        *self.buf_mut() = fresh;
        if !self.alt_active {
            self.dropped += n as u64;
        }
        self.row = 0;
        self.display_offset = 0;
        self.selection = None;
        self.generation += 1;
    }

    // ---- scrolling

    fn trim_scrollback(&mut self) {
        let limit = self.rows + self.scrollback;
        while self.main.len() > limit {
            self.main.pop_front();
            self.dropped += 1;
        }
        self.display_offset = self.display_offset.min(self.history_len());
    }

    /// Scroll the region up by `n` (text moves up). A full-screen scroll on the main screen moves lines into the
    /// scrollback; a partial region or the alternate screen discards them.
    fn scroll_up(&mut self, n: usize) {
        let (top, bottom) = (self.top, self.bottom);
        let n = n.min(bottom - top + 1);
        let bg = self.pen.bg;
        let cols = self.cols;
        if top == 0 && bottom == self.rows - 1 && !self.alt_active {
            for _ in 0..n {
                self.main.push_back(Row::new(cols, bg));
            }
            if self.display_offset > 0 {
                self.display_offset += n;
            }
            self.trim_scrollback();
            return;
        }
        let start = self.screen_start();
        let buf = self.buf_mut();
        for _ in 0..n {
            buf.remove(start + top);
            buf.insert(start + bottom, Row::new(cols, bg));
        }
    }

    fn scroll_down(&mut self, n: usize) {
        let (top, bottom) = (self.top, self.bottom);
        let n = n.min(bottom - top + 1);
        let (bg, cols, start) = (self.pen.bg, self.cols, self.screen_start());
        let buf = self.buf_mut();
        for _ in 0..n {
            buf.remove(start + bottom);
            buf.insert(start + top, Row::new(cols, bg));
        }
    }

    fn linefeed(&mut self) {
        self.wrap_pending = false;
        if self.row == self.bottom {
            self.scroll_up(1);
        } else if self.row + 1 < self.rows {
            self.row += 1;
        }
    }

    fn reverse_index(&mut self) {
        self.wrap_pending = false;
        if self.row == self.top {
            self.scroll_down(1);
        } else if self.row > 0 {
            self.row -= 1;
        }
    }

    // ---- printing

    fn put_char(&mut self, c: char) {
        let c = if self.charsets[self.gl] { dec_graphics(c) } else { c };
        let w = match c.width() {
            Some(0) | None => return,
            Some(w) => w.min(2),
        };
        if self.wrap_pending && self.modes.autowrap {
            self.line(self.row).wrapped = true;
            self.col = 0;
            self.linefeed();
        }
        self.wrap_pending = false;
        let cols = self.cols;
        if w == 2 && self.col + 1 >= cols {
            if cols < 2 {
                return;
            }
            if !self.modes.autowrap {
                self.col = cols - 2;
            } else {
                // a wide character never splits: the last column stays blank and the line wraps
                let (r, col, blank) = (self.row, self.col, self.blank());
                self.clear_wide_at(r, col);
                self.line(r).cells[col] = Cell { flags: FILLER, ..blank };
                self.line(r).wrapped = true;
                self.col = 0;
                self.linefeed();
            }
        }
        let (r, col) = (self.row, self.col);
        if self.modes.insert {
            let blank = self.blank();
            let line = &mut self.line(r).cells;
            for _ in 0..w {
                line.insert(col, blank);
                line.pop();
            }
        }
        for x in col..(col + w).min(cols) {
            self.clear_wide_at(r, x);
        }
        let pen = self.pen;
        let cell = Cell { c, fg: pen.fg, bg: pen.bg, flags: pen.flags | if w == 2 { WIDE } else { 0 } };
        let line = &mut self.line(r).cells;
        line[col] = cell;
        if w == 2 {
            line[col + 1] = Cell { c: ' ', flags: (pen.flags & !WIDE) | SPACER, ..cell };
        }
        self.last_char = Some(c);
        if col + w >= cols {
            self.col = cols - 1;
            self.wrap_pending = self.modes.autowrap;
        } else {
            self.col = col + w;
        }
    }

    /// Overwriting half of a wide character blanks its other half.
    fn clear_wide_at(&mut self, r: usize, x: usize) {
        let blank = self.blank();
        let cols = self.cols;
        let line = &mut self.line(r).cells;
        let flags = line[x].flags;
        if flags & SPACER != 0 && x > 0 {
            line[x - 1] = blank;
        }
        if flags & WIDE != 0 && x + 1 < cols {
            line[x + 1] = blank;
        }
    }

    // ---- erasing and editing

    fn erase_cells(&mut self, r: usize, from: usize, to: usize) {
        let to = to.min(self.cols);
        if from >= to {
            return;
        }
        self.clear_wide_at(r, from);
        self.clear_wide_at(r, to - 1);
        let blank = self.blank();
        self.line(r).cells[from..to].fill(blank);
    }

    fn erase_rows(&mut self, from: usize, to: usize) {
        let (bg, cols) = (self.pen.bg, self.cols);
        for r in from..to.min(self.rows) {
            *self.line(r) = Row::new(cols, bg);
        }
    }

    fn erase_display(&mut self, mode: u16) {
        let (r, c) = (self.row, self.col);
        match mode {
            0 => {
                self.erase_cells(r, c, self.cols);
                self.line(r).wrapped = false;
                self.erase_rows(r + 1, self.rows);
            }
            1 => {
                self.erase_rows(0, r);
                self.erase_cells(r, 0, c + 1);
            }
            2 => self.erase_rows(0, self.rows),
            3 if !self.alt_active => {
                let n = self.history_len();
                self.main.drain(..n);
                self.dropped += n as u64;
                self.display_offset = 0;
            }
            _ => {}
        }
    }

    fn erase_line(&mut self, mode: u16) {
        let (r, c) = (self.row, self.col);
        match mode {
            0 => {
                self.erase_cells(r, c, self.cols);
                self.line(r).wrapped = false;
            }
            1 => self.erase_cells(r, 0, c + 1),
            2 => {
                self.erase_cells(r, 0, self.cols);
                self.line(r).wrapped = false;
            }
            _ => {}
        }
    }

    fn insert_lines(&mut self, n: usize) {
        if self.row < self.top || self.row > self.bottom {
            return;
        }
        let saved_top = self.top;
        self.top = self.row;
        self.scroll_down(n);
        self.top = saved_top;
        self.col = 0;
        self.wrap_pending = false;
    }

    fn delete_lines(&mut self, n: usize) {
        if self.row < self.top || self.row > self.bottom {
            return;
        }
        let saved_top = self.top;
        self.top = self.row;
        // a region that starts below row 0 never feeds the scrollback
        let full = self.top == 0 && self.bottom == self.rows - 1 && !self.alt_active;
        if full {
            let (bg, cols, start, bottom) = (self.pen.bg, self.cols, self.screen_start(), self.bottom);
            for _ in 0..n.min(bottom + 1) {
                self.main.remove(start);
                self.main.insert(start + bottom, Row::new(cols, bg));
            }
        } else {
            self.scroll_up(n);
        }
        self.top = saved_top;
        self.col = 0;
        self.wrap_pending = false;
    }

    fn insert_chars(&mut self, n: usize) {
        let (r, c, cols, blank) = (self.row, self.col, self.cols, self.blank());
        self.clear_wide_at(r, c);
        let line = &mut self.line(r).cells;
        for _ in 0..n.min(cols - c) {
            line.insert(c, blank);
            line.pop();
        }
        if line[cols - 1].flags & WIDE != 0 {
            line[cols - 1] = blank;
        }
        self.wrap_pending = false;
    }

    fn delete_chars(&mut self, n: usize) {
        let (r, c, cols, blank) = (self.row, self.col, self.cols, self.blank());
        self.clear_wide_at(r, c);
        let n = n.min(cols - c);
        if c + n < cols {
            self.clear_wide_at(r, c + n);
        }
        let line = &mut self.line(r).cells;
        line.drain(c..c + n);
        line.extend(std::iter::repeat_n(blank, n));
        self.wrap_pending = false;
    }

    // ---- cursor

    fn goto(&mut self, row: usize, col: usize) {
        let (lo, hi) = if self.modes.origin { (self.top, self.bottom) } else { (0, self.rows - 1) };
        let row = if self.modes.origin { row + self.top } else { row };
        self.row = row.clamp(lo, hi);
        self.col = col.min(self.cols - 1);
        self.wrap_pending = false;
    }

    fn move_up(&mut self, n: usize) {
        let lo = if self.row >= self.top { self.top } else { 0 };
        self.row = self.row.saturating_sub(n).max(lo);
        self.wrap_pending = false;
    }

    fn move_down(&mut self, n: usize) {
        let hi = if self.row <= self.bottom { self.bottom } else { self.rows - 1 };
        self.row = (self.row + n).min(hi);
        self.wrap_pending = false;
    }

    fn tab_forward(&mut self, n: usize) {
        for _ in 0..n {
            let next = (self.col + 1..self.cols).find(|&c| self.tabs[c]);
            self.col = next.unwrap_or(self.cols - 1);
        }
        self.wrap_pending = false;
    }

    fn tab_back(&mut self, n: usize) {
        for _ in 0..n {
            self.col = (0..self.col).rev().find(|&c| self.tabs[c]).unwrap_or(0);
        }
        self.wrap_pending = false;
    }

    fn save_cursor(&mut self) {
        let k = self.alt_active as usize;
        self.saved[k] = Saved { row: self.row, col: self.col, pen: self.pen, origin: self.modes.origin, wrap_pending: self.wrap_pending, charsets: self.charsets, gl: self.gl };
    }

    fn restore_cursor(&mut self) {
        let s = self.saved[self.alt_active as usize];
        self.row = s.row.min(self.rows - 1);
        self.col = s.col.min(self.cols - 1);
        self.pen = s.pen;
        self.modes.origin = s.origin;
        self.wrap_pending = s.wrap_pending;
        self.charsets = s.charsets;
        self.gl = s.gl;
    }

    fn set_alt(&mut self, on: bool, save: bool, clear: bool) {
        if on == self.alt_active {
            return;
        }
        if on {
            if save {
                self.save_cursor();
            }
            self.alt_active = true;
            if clear || save {
                let (rows, cols) = (self.rows, self.cols);
                self.alt = (0..rows).map(|_| Row::new(cols, Color::Default)).collect();
            }
        } else {
            self.alt_active = false;
            if save {
                self.restore_cursor();
            }
        }
        self.display_offset = 0;
        self.selection = None;
    }

    fn soft_reset(&mut self) {
        self.modes = Modes { mouse: self.modes.mouse, mouse_sgr: self.modes.mouse_sgr, focus_events: self.modes.focus_events, ..Modes::default() };
        self.pen = Pen::default();
        self.top = 0;
        self.bottom = self.rows - 1;
        self.charsets = [false; 2];
        self.gl = 0;
        self.saved = [Saved::default(); 2];
        self.wrap_pending = false;
    }

    fn full_reset(&mut self) {
        let fresh = Screen::new(self.cols, self.rows, self.scrollback);
        let dropped = self.dropped + self.main.len() as u64;
        *self = Screen { dropped, generation: self.generation, ..fresh };
    }

    // ---- resize

    /// Change the grid size. Column changes re-wrap the main screen's lines (scrollback included); the alternate
    /// screen is cut or padded. Lines that no longer fit above the cursor move into the scrollback.
    pub fn resize(&mut self, cols: usize, rows: usize) {
        let (cols, rows) = (cols.max(1), rows.max(1));
        if cols == self.cols && rows == self.rows {
            return;
        }
        let main_cursor = if self.alt_active { None } else { Some((self.screen_start() + self.row, self.col)) };
        let mut abs = main_cursor.map_or(self.main.len() - self.rows + self.saved[0].row.min(self.rows - 1), |c| c.0);
        let mut col = main_cursor.map_or(self.saved[0].col, |c| c.1);
        let mut pending = !self.alt_active && self.wrap_pending;
        let old_row = if self.alt_active { self.saved[0].row } else { self.row };
        if cols != self.cols {
            let (lines, a, c, p) = reflow(std::mem::take(&mut self.main), abs, col, pending, cols);
            self.main = lines;
            (abs, col, pending) = (a, c, p);
        }
        // blank rows below the cursor go first, so the prompt keeps its row when the window shrinks
        let below = rows - 1 - old_row.min(rows - 1);
        while self.main.len() - abs - 1 > below && self.main.back().is_some_and(Row::is_blank) {
            self.main.pop_back();
        }
        while self.main.len() < rows {
            self.main.push_back(Row::new(cols, Color::Default));
        }
        let start = self.main.len() - rows;
        let main_row = abs.saturating_sub(start).min(rows - 1);
        for row in self.alt.iter_mut() {
            row.cells.resize(cols, Cell::default());
        }
        let mut alt_row = if self.alt_active { self.row } else { self.saved[1].row };
        while self.alt.len() > rows {
            if alt_row + 1 < self.alt.len() {
                self.alt.pop_back();
            } else {
                self.alt.pop_front();
                alt_row = alt_row.saturating_sub(1);
            }
        }
        while self.alt.len() < rows {
            self.alt.push_back(Row::new(cols, Color::Default));
        }
        (self.cols, self.rows) = (cols, rows);
        if self.alt_active {
            self.row = alt_row.min(rows - 1);
            self.col = self.col.min(cols - 1);
            self.saved[0].row = main_row;
            self.saved[0].col = col.min(cols - 1);
        } else {
            self.row = main_row;
            self.col = col.min(cols - 1);
            self.wrap_pending = pending;
            self.saved[1].row = alt_row.min(rows - 1);
        }
        for s in self.saved.iter_mut() {
            s.row = s.row.min(rows - 1);
            s.col = s.col.min(cols - 1);
        }
        self.top = 0;
        self.bottom = rows - 1;
        let old_tabs = std::mem::take(&mut self.tabs);
        self.reset_tabs();
        for (c, t) in old_tabs.into_iter().enumerate().take(cols) {
            self.tabs[c] = t;
        }
        self.trim_scrollback();
        self.selection = None;
        self.generation += 1;
    }

    // ---- sequences

    fn set_mode(&mut self, private: bool, mode: u16, on: bool) {
        if !private {
            match mode {
                4 => self.modes.insert = on,
                20 => self.modes.newline = on,
                _ => {}
            }
            return;
        }
        match mode {
            1 => self.modes.app_cursor = on,
            6 => {
                self.modes.origin = on;
                self.goto(0, 0);
            }
            7 => self.modes.autowrap = on,
            25 => self.modes.cursor_visible = on,
            47 | 1047 => self.set_alt(on, false, mode == 1047),
            1048 => {
                if on {
                    self.save_cursor()
                } else {
                    self.restore_cursor()
                }
            }
            1049 => self.set_alt(on, true, true),
            1000 => self.modes.mouse = if on { MouseMode::Click } else { MouseMode::Off },
            1002 => self.modes.mouse = if on { MouseMode::Drag } else { MouseMode::Off },
            1003 => self.modes.mouse = if on { MouseMode::Motion } else { MouseMode::Off },
            1004 => self.modes.focus_events = on,
            1006 => self.modes.mouse_sgr = on,
            2004 => self.modes.bracketed_paste = on,
            _ => {}
        }
    }

    fn sgr(&mut self, params: &vte::Params) {
        let list: Vec<&[u16]> = params.iter().collect();
        if list.is_empty() {
            self.pen = Pen::default();
            return;
        }
        let mut i = 0;
        while i < list.len() {
            let p = list[i];
            let code = p[0];
            match code {
                0 => self.pen = Pen::default(),
                1 => self.pen.flags |= BOLD,
                2 => self.pen.flags |= DIM,
                3 => self.pen.flags |= ITALIC,
                4 => {
                    if p.get(1) == Some(&0) {
                        self.pen.flags &= !UNDERLINE
                    } else {
                        self.pen.flags |= UNDERLINE
                    }
                }
                7 => self.pen.flags |= INVERSE,
                8 => self.pen.flags |= HIDDEN,
                9 => self.pen.flags |= STRIKE,
                21 => self.pen.flags |= UNDERLINE,
                22 => self.pen.flags &= !(BOLD | DIM),
                23 => self.pen.flags &= !ITALIC,
                24 => self.pen.flags &= !UNDERLINE,
                27 => self.pen.flags &= !INVERSE,
                28 => self.pen.flags &= !HIDDEN,
                29 => self.pen.flags &= !STRIKE,
                30..=37 => self.pen.fg = Color::Indexed((code - 30) as u8),
                39 => self.pen.fg = Color::Default,
                40..=47 => self.pen.bg = Color::Indexed((code - 40) as u8),
                49 => self.pen.bg = Color::Default,
                90..=97 => self.pen.fg = Color::Indexed((code - 90 + 8) as u8),
                100..=107 => self.pen.bg = Color::Indexed((code - 100 + 8) as u8),
                38 | 48 => {
                    let (color, used) = if p.len() > 1 { (extended_color(&p[1..]), 0) } else { extended_from_list(&list[i + 1..]) };
                    i += used;
                    if let Some(c) = color {
                        if code == 38 {
                            self.pen.fg = c
                        } else {
                            self.pen.bg = c
                        }
                    }
                }
                _ => {}
            }
            i += 1;
        }
    }

    fn osc(&mut self, params: &[&[u8]]) {
        let Some(kind) = params.first().and_then(|k| std::str::from_utf8(k).ok()) else { return };
        let rest = params[1..].join(&b';');
        let text = String::from_utf8_lossy(&rest);
        match kind {
            "0" | "2" => self.title = text.chars().filter(|c| !c.is_control()).take(MAX_TITLE).collect(),
            "7" => self.cwd = osc7_path(&text),
            _ => {}
        }
    }

    fn respond(&mut self, s: &str) {
        self.responses.extend_from_slice(s.as_bytes());
    }
}

/// Width of the parameter list of `38;5;n` / `38;2;r;g;b` written with semicolons: (colour, parameters used).
fn extended_from_list(rest: &[&[u16]]) -> (Option<Color>, usize) {
    match rest.first().map(|p| p[0]) {
        Some(5) => (rest.get(1).map(|n| Color::Indexed(n[0].min(255) as u8)), 2),
        Some(2) if rest.len() >= 4 => (Some(Color::Rgb(byte(rest[1][0]), byte(rest[2][0]), byte(rest[3][0]))), 4),
        Some(_) => (None, rest.len()),
        None => (None, 0),
    }
}

/// The colon form `38:5:n` / `38:2:[colorspace:]r:g:b`.
fn extended_color(sub: &[u16]) -> Option<Color> {
    match sub.first()? {
        5 => sub.get(1).map(|n| Color::Indexed((*n).min(255) as u8)),
        2 => {
            let v = if sub.len() >= 5 { &sub[2..5] } else { sub.get(1..4)? };
            Some(Color::Rgb(byte(v[0]), byte(v[1]), byte(v[2])))
        }
        _ => None,
    }
}

fn byte(v: u16) -> u8 {
    v.min(255) as u8
}

/// The DEC special graphics set (`ESC ( 0`), used by curses programs for box drawing.
fn dec_graphics(c: char) -> char {
    match c {
        '`' => '◆',
        'a' => '▒',
        'f' => '°',
        'g' => '±',
        'j' => '┘',
        'k' => '┐',
        'l' => '┌',
        'm' => '└',
        'n' => '┼',
        'o' => '⎺',
        'p' => '⎻',
        'q' => '─',
        'r' => '⎼',
        's' => '⎽',
        't' => '├',
        'u' => '┤',
        'v' => '┴',
        'w' => '┬',
        'x' => '│',
        'y' => '≤',
        'z' => '≥',
        '{' => 'π',
        '|' => '≠',
        '}' => '£',
        '~' => '·',
        other => other,
    }
}

/// `file://host/path` from OSC 7, percent-decoded; `None` for anything else.
pub fn osc7_path(uri: &str) -> Option<String> {
    let rest = uri.strip_prefix("file://")?;
    let path = &rest[rest.find('/')?..];
    let bytes = path.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |b: u8| (b as char).to_digit(16);
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    let p = String::from_utf8(out).ok()?;
    // "/C:/Users/x" from Windows shells is a drive path
    let drive = p.len() >= 3 && p.as_bytes()[2] == b':' && p.as_bytes()[1].is_ascii_alphabetic();
    Some(if drive { p[1..].to_string() } else { p })
}

/// Re-wrap lines for a new width. Returns the lines and the cursor's new (line index, column, pending wrap).
fn reflow(lines: VecDeque<Row>, cursor: usize, cursor_col: usize, pending: bool, cols: usize) -> (VecDeque<Row>, usize, usize, bool) {
    let mut out: VecDeque<Row> = VecDeque::new();
    let mut new_cursor = (0, 0, false);
    let mut logical: Vec<Cell> = vec![];
    let mut cursor_off: Option<usize> = None;
    let n = lines.len();
    for (i, row) in lines.into_iter().enumerate() {
        if i == cursor {
            // a pending wrap means the cursor sits just past the last column
            cursor_off = Some(logical.len() + cursor_col + usize::from(pending));
        }
        let wrapped = row.wrapped && i + 1 < n;
        logical.extend(row.cells);
        if wrapped {
            continue;
        }
        let keep = cursor_off.unwrap_or(0);
        while logical.len() > keep && logical.last() == Some(&Cell::default()) {
            logical.pop();
        }
        let mut cur = Row::default();
        let mut placed = cursor_off.is_none();
        for (src, cell) in logical.iter().enumerate() {
            let spacer = cell.flags & (SPACER | FILLER) != 0;
            let wide = !spacer && cell.flags & WIDE != 0 && cols >= 2;
            let w = if spacer { 0 } else if wide { 2 } else { 1 };
            if w > 0 && cur.cells.len() + w > cols {
                cur.cells.resize(cols, Cell::default());
                cur.wrapped = true;
                out.push_back(std::mem::take(&mut cur));
            }
            if !placed && cursor_off == Some(src) {
                new_cursor = (out.len(), cur.cells.len(), false);
                placed = true;
            }
            if spacer {
                continue;
            }
            if wide {
                cur.cells.push(*cell);
                cur.cells.push(Cell { c: ' ', flags: (cell.flags & !WIDE) | SPACER, ..*cell });
            } else {
                cur.cells.push(Cell { flags: cell.flags & !WIDE, c: if cell.flags & WIDE != 0 { ' ' } else { cell.c }, ..*cell });
            }
        }
        if !placed {
            let at = cursor_off.unwrap_or(0).saturating_sub(logical.len());
            let col = cur.cells.len() + at;
            new_cursor = if col >= cols { (out.len(), cols - 1, true) } else { (out.len(), col, false) };
        }
        cur.cells.resize(cols, Cell::default());
        out.push_back(cur);
        logical.clear();
        cursor_off = None;
    }
    if out.is_empty() {
        out.push_back(Row::new(cols, Color::Default));
    }
    let (r, c, p) = new_cursor;
    let last = out.len() - 1;
    (out, r.min(last), c, p)
}

fn param(params: &vte::Params, i: usize, default: u16) -> u16 {
    params.iter().nth(i).and_then(|p| p.first().copied()).filter(|v| *v != 0).unwrap_or(default)
}

impl vte::Perform for Screen {
    fn print(&mut self, c: char) {
        self.put_char(c);
    }

    fn execute(&mut self, byte: u8) {
        match byte {
            0x07 => self.bell = true,
            0x08 => {
                self.col = self.col.saturating_sub(1);
                self.wrap_pending = false;
            }
            0x09 => self.tab_forward(1),
            0x0a..=0x0c => {
                self.linefeed();
                if self.modes.newline {
                    self.col = 0;
                }
            }
            0x0d => {
                self.col = 0;
                self.wrap_pending = false;
            }
            0x0e => self.gl = 1,
            0x0f => self.gl = 0,
            _ => {}
        }
    }

    fn csi_dispatch(&mut self, params: &vte::Params, intermediates: &[u8], ignore: bool, action: char) {
        if ignore {
            return;
        }
        let p = |i: usize, d: u16| param(params, i, d);
        let n = |i: usize| p(i, 1) as usize;
        let private = intermediates.first() == Some(&b'?');
        match (intermediates, action) {
            ([], 'A') => self.move_up(n(0)),
            ([], 'B' | 'e') => self.move_down(n(0)),
            ([], 'C' | 'a') => {
                self.col = (self.col + n(0)).min(self.cols - 1);
                self.wrap_pending = false;
            }
            ([], 'D') => {
                self.col = self.col.saturating_sub(n(0));
                self.wrap_pending = false;
            }
            ([], 'E') => {
                self.move_down(n(0));
                self.col = 0;
            }
            ([], 'F') => {
                self.move_up(n(0));
                self.col = 0;
            }
            ([], 'G' | '`') => {
                self.col = (n(0) - 1).min(self.cols - 1);
                self.wrap_pending = false;
            }
            ([], 'H' | 'f') => self.goto(n(0) - 1, n(1) - 1),
            ([], 'd') => {
                let col = self.col;
                self.goto(n(0) - 1, col);
            }
            ([], 'I') => self.tab_forward(n(0)),
            ([], 'Z') => self.tab_back(n(0)),
            ([], 'J') => self.erase_display(params.iter().next().map_or(0, |v| v[0])),
            ([b'?'], 'J') => self.erase_display(params.iter().next().map_or(0, |v| v[0])),
            ([], 'K') | ([b'?'], 'K') => self.erase_line(params.iter().next().map_or(0, |v| v[0])),
            ([], 'L') => self.insert_lines(n(0)),
            ([], 'M') => self.delete_lines(n(0)),
            ([], '@') => self.insert_chars(n(0)),
            ([], 'P') => self.delete_chars(n(0)),
            ([], 'X') => {
                let (r, c) = (self.row, self.col);
                self.erase_cells(r, c, c + n(0));
                self.wrap_pending = false;
            }
            ([], 'S') => self.scroll_up(n(0)),
            ([], 'T') => self.scroll_down(n(0)),
            ([], 'b') => {
                if let Some(c) = self.last_char {
                    for _ in 0..n(0).min(self.cols * self.rows) {
                        self.put_char(c);
                    }
                }
            }
            ([], 'm') => self.sgr(params),
            ([] | [b'?'], 'h' | 'l') => {
                for m in params.iter() {
                    self.set_mode(private, m[0], action == 'h');
                }
            }
            ([], 'r') => {
                let top = n(0) - 1;
                let bottom = (p(1, self.rows as u16) as usize).min(self.rows) - 1;
                if top < bottom {
                    self.top = top;
                    self.bottom = bottom;
                    self.goto(0, 0);
                }
            }
            ([], 's') => self.save_cursor(),
            ([], 'u') => self.restore_cursor(),
            ([], 'n') => match p(0, 0) {
                5 => self.respond("\x1b[0n"),
                6 => {
                    let row = if self.modes.origin { self.row - self.top } else { self.row };
                    let s = format!("\x1b[{};{}R", row + 1, self.col + 1);
                    self.respond(&s);
                }
                _ => {}
            },
            ([], 'c') if p(0, 0) == 0 => self.respond("\x1b[?1;2c"),
            ([b'>'], 'c') => self.respond("\x1b[>0;10;1c"),
            ([], 'g') => match p(0, 0) {
                0 => {
                    let c = self.col;
                    self.tabs[c] = false;
                }
                3 => self.tabs.iter_mut().for_each(|t| *t = false),
                _ => {}
            },
            ([b'!'], 'p') => self.soft_reset(),
            _ => {}
        }
    }

    fn esc_dispatch(&mut self, intermediates: &[u8], ignore: bool, byte: u8) {
        if ignore {
            return;
        }
        match (intermediates, byte) {
            ([], b'7') => self.save_cursor(),
            ([], b'8') => self.restore_cursor(),
            ([], b'D') => self.linefeed(),
            ([], b'E') => {
                self.linefeed();
                self.col = 0;
            }
            ([], b'H') => {
                let c = self.col;
                self.tabs[c] = true;
            }
            ([], b'M') => self.reverse_index(),
            ([], b'c') => self.full_reset(),
            ([], b'=') => self.modes.app_keypad = true,
            ([], b'>') => self.modes.app_keypad = false,
            ([b'('], set) => self.charsets[0] = set == b'0',
            ([b')'], set) => self.charsets[1] = set == b'0',
            ([b'#'], b'8') => {
                for r in 0..self.rows {
                    self.line(r).cells.iter_mut().for_each(|c| *c = Cell { c: 'E', ..Cell::default() });
                }
            }
            _ => {}
        }
    }

    fn osc_dispatch(&mut self, params: &[&[u8]], _bell_terminated: bool) {
        self.osc(params);
    }
}

#[cfg(test)]
#[path = "emulator_tests.rs"]
mod tests;
