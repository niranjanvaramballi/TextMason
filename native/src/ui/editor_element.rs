//! The text editor as a custom GPUI element. Only the lines inside the viewport are shaped and painted, so a file
//! with millions of lines costs the same per frame as a short one. Geometry from the last paint is kept so mouse
//! events can be mapped back to text positions.
use super::workbench::Workbench;
use crate::document::{Document, Severity};
use crate::editor::display::RowSpan;
use crate::editor::EditorModel;
use crate::syntax::{Span, Token};
use crate::theme::Theme;
use crate::look::{marked_blanks, LineNumbers, Whitespace};
use crate::udl::clip;
use crate::view::line_height;
use gpui::{
    fill, point, px, relative, size, App, Bounds, ContentMask, Element, ElementId, ElementInputHandler, Entity, Font, FontFallbacks, GlobalElementId, Hsla, InspectorElementId,
    LayoutId, MouseMoveEvent, Pixels, Point, ShapedLine, SharedString, Style, TextAlign, TextRun, TransformationMatrix, UnderlineStyle, Window,
};

/// Lines longer than this are cut for display (minified files); editing still sees the whole line.
pub const MAX_DISPLAY_CHARS: usize = 20_000;

pub fn mono_font() -> Font {
    let primary = if cfg!(target_os = "macos") {
        "Menlo"
    } else if cfg!(windows) {
        "Consolas"
    } else {
        "DejaVu Sans Mono"
    };
    let fallbacks = ["Cascadia Mono", "Consolas", "Menlo", "SF Mono", "DejaVu Sans Mono", "Liberation Mono", "Noto Sans Mono", "Ubuntu Mono", "monospace"];
    Font { fallbacks: Some(FontFallbacks::from_fonts(fallbacks.iter().map(|s| s.to_string()).collect())), ..gpui::font(primary) }
}

pub fn hex(c: u32) -> Hsla {
    gpui::rgb(c).into()
}

/// A line prepared for drawing: tabs expanded, `map[c]` is the display byte offset of character `c`.
#[derive(Debug, PartialEq)]
pub struct DisplayLine {
    pub text: String,
    pub map: Vec<usize>,
    pub runs: Vec<(usize, Option<Token>)>,
}

pub fn display_line(raw: &str, spans: &[Span], tab: usize, max_chars: usize) -> DisplayLine {
    let tab = tab.max(1);
    let (mut text, mut map, mut runs) = (String::new(), vec![], Vec::<(usize, Option<Token>)>::new());
    let mut col = 0;
    let mut si = 0;
    for (n, (b, c)) in raw.char_indices().enumerate() {
        if n >= max_chars {
            break;
        }
        while si < spans.len() && spans[si].0.end <= b {
            si += 1;
        }
        let tok = spans.get(si).filter(|(r, _)| r.start <= b).map(|(_, t)| *t);
        map.push(text.len());
        let before = text.len();
        if c == '\t' {
            let w = tab - col % tab;
            text.extend(std::iter::repeat_n(' ', w));
            col += w;
        } else {
            text.push(c);
            col += 1;
        }
        let len = text.len() - before;
        match runs.last_mut() {
            Some((l, t)) if *t == tok => *l += len,
            _ => runs.push((len, tok)),
        }
    }
    map.push(text.len());
    DisplayLine { text, map, runs }
}

/// Character column for a display byte offset (the nearest character start).
pub fn col_for_display_byte(map: &[usize], byte: usize) -> usize {
    match map.binary_search(&byte) {
        Ok(i) => i,
        Err(i) => {
            let (a, b) = (map[i.saturating_sub(1)], map.get(i).copied().unwrap_or(usize::MAX));
            if byte - a <= b.saturating_sub(byte) { i.saturating_sub(1) } else { i }
        }
    }
}

/// One painted screen row: a whole line, or a part of a wrapped one.
pub struct LaidLine {
    pub line: usize,
    pub row: usize,
    /// First character of the line on this row, and whether the line ends here.
    pub from: usize,
    pub last: bool,
    pub shaped: ShapedLine,
    pub map: Vec<usize>,
}

/// The document map at the right edge, with rows of [`MAP_ROW`].
pub struct MapLayout {
    pub bounds: Bounds<Pixels>,
    /// The screen row at its top.
    pub first: usize,
}

/// Geometry of the last painted frame.
pub struct EditorLayout {
    pub map: Option<MapLayout>,
    pub bounds: Bounds<Pixels>,
    pub text_left: Pixels,
    /// Left edge of the fold arrows, between the breakpoints and the text.
    pub fold_left: Pixels,
    pub line_height: Pixels,
    pub char_width: Pixels,
    /// First visible screen row (fractional while scrolling).
    pub scroll_top: f32,
    pub scroll_left_px: Pixels,
    pub lines: Vec<LaidLine>,
    /// The "…" after folded lines; a click opens the fold.
    pub fold_marks: Vec<(usize, Bounds<Pixels>)>,
    /// Room kept free under a row for a panel between the lines (ui::peek).
    pub gap: Option<Gap>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gap {
    /// The screen row above the free room.
    pub row: usize,
    pub height: Pixels,
}

impl EditorLayout {
    /// The upper edge of a screen row.
    pub fn row_top(&self, row: usize) -> Pixels {
        let gap = self.gap.filter(|g| row > g.row).map_or(px(0.), |g| g.height);
        self.bounds.top() + self.line_height * (row as f32 - self.scroll_top) + gap
    }

    /// The screen row at a height of the window, and whether that is in the room under the row and not on it.
    pub fn row_at(&self, y: Pixels) -> (usize, bool) {
        let row = |y: Pixels| ((y - self.bounds.top()) / self.line_height + self.scroll_top).max(0.0) as usize;
        match self.gap {
            Some(g) if row(y) > g.row => {
                let above = row(y - g.height);
                (above.max(g.row), above <= g.row)
            }
            _ => (row(y), false),
        }
    }

    /// Text position (line, character column) under a window point; outside the text, the nearest one.
    pub fn position_at(&self, p: Point<Pixels>, line_count: usize) -> (usize, usize) {
        let row = self.row_at(p.y).0;
        let (Some(first), Some(last)) = (self.lines.first(), self.lines.last()) else { return (0, 0) };
        let l = &self.lines[row.clamp(first.row, last.row) - first.row];
        let x = (p.x - self.text_left + self.scroll_left_px).max(px(0.));
        let col = col_for_display_byte(&l.map, l.shaped.closest_index_for_x(x));
        // the position after a wrapped row's last character is drawn on the next row
        let most = if l.last { l.map.len() - 1 } else { l.map.len().saturating_sub(2) };
        (l.line.min(line_count.saturating_sub(1)), l.from + col.min(most))
    }

    pub fn caret_bounds(&self, line: usize, col: usize) -> Option<Bounds<Pixels>> {
        let l = self.lines.iter().find(|l| l.line == line && col >= l.from && (l.last || col < l.from + l.map.len() - 1))?;
        let x = l.shaped.x_for_index(*l.map.get(col - l.from).unwrap_or(l.map.last()?));
        let top = self.row_top(l.row);
        Some(Bounds::new(point(self.text_left + x - self.scroll_left_px, top), size(px(2.), self.line_height)))
    }
}

pub struct EditorElement {
    pub workbench: Entity<Workbench>,
    /// Which editor group it shows (crate::groups).
    pub group: usize,
}

const MAP_WIDTH: Pixels = px(90.);
pub const MAP_ROW: Pixels = px(2.);
/// Narrower editors have no map.
const MAP_MIN_EDITOR: Pixels = px(360.);
const BOOKMARK: u32 = 0xe8743b;

pub struct Frame {
    quads: Vec<gpui::PaintQuad>,
    code: Vec<(Point<Pixels>, ShapedLine)>,
    squiggles: Vec<(Point<Pixels>, Pixels, u32)>,
    numbers: Vec<(Point<Pixels>, ShapedLine)>,
    carets: Vec<gpui::PaintQuad>,
    /// Debugger marks in the gutter (breakpoints, paused line), painted over the line numbers' background.
    marks: Vec<gpui::PaintQuad>,
    /// (place, folded) of the fold arrows.
    arrows: Vec<(Bounds<Pixels>, bool)>,
    /// Marks for blanks and line ends, over the text.
    blanks: Vec<(Point<Pixels>, ShapedLine)>,
    /// The document map, painted last.
    map: Vec<gpui::PaintQuad>,
    layout: Option<EditorLayout>,
}

/// Columns between the line numbers and the text: a breakpoint, a fold arrow and some air.
const GUTTER_EXTRA: f32 = 5.0;

pub fn severity_color(s: Severity, t: &Theme) -> u32 {
    match s {
        Severity::Error => t.error,
        Severity::Warning => if t.dark { 0xcca700 } else { 0xbf8803 },
        Severity::Info => t.accent,
        Severity::Hint => t.muted,
    }
}

/// Highlight spans for each row, asking the parser once per stretch of neighbouring text.
pub(super) fn row_spans(doc: &Document, rows: &[RowSpan]) -> Vec<Vec<Span>> {
    let rope = doc.model.rope();
    let Some(syntax) = doc.syntax.as_ref().filter(|s| s.has_tree()) else {
        // ---- languages that are highlighted line by line (crate::udl)
        let Some(lines) = &doc.line_syntax else { return vec![vec![]; rows.len()] };
        return rows
            .iter()
            .map(|r| {
                let start = rope.line_to_char(r.line);
                let byte = |c: usize| rope.char_to_byte(start + c) - rope.char_to_byte(start);
                clip(&lines.highlight(rope, r.line), byte(r.from)..byte(r.to))
            })
            .collect();
    };
    let bytes: Vec<std::ops::Range<usize>> = rows
        .iter()
        .map(|r| {
            let start = rope.line_to_char(r.line);
            rope.char_to_byte(start + r.from)..rope.char_to_byte(start + r.to)
        })
        .collect();
    let mut out = Vec::with_capacity(rows.len());
    let mut i = 0;
    while i < rows.len() {
        let mut j = i + 1;
        // a line break is the only byte between neighbouring rows that is in neither
        while j < rows.len() && bytes[j].start <= bytes[j - 1].end + 1 {
            j += 1;
        }
        let base = bytes[i].start;
        let spans = syntax.highlight_bytes(rope, base..bytes[j - 1].end);
        for b in &bytes[i..j] {
            let (a, z) = (b.start - base, b.end - base);
            let from = spans.partition_point(|(r, _)| r.end <= a);
            out.push(spans[from..].iter().take_while(|(r, _)| r.start < z).map(|(r, t)| (r.start.max(a) - a..r.end.min(z) - a, *t)).collect());
        }
        i = j;
    }
    out
}

/// Columns of a line the map shows.
const MAP_COLUMNS: usize = 78;

/// Stretches of a line that are not blank, as screen columns.
fn ink(text: impl Iterator<Item = char>, tab: usize) -> Vec<(usize, usize)> {
    let (mut out, mut col) = (Vec::<(usize, usize)>::new(), 0);
    for c in text {
        let next = if c == '\t' { col + tab.max(1) - col % tab.max(1) } else { col + 1 };
        if !c.is_whitespace() {
            match out.last_mut().filter(|l| l.1 == col) {
                Some(l) => l.1 = next,
                None => out.push((col, next)),
            }
        }
        col = next;
    }
    out.retain(|(a, _)| *a < MAP_COLUMNS);
    out
}

/// Screen columns of blanks before the text of a line. A blank line has as many as the next line with text, so that
/// guides go through it.
fn indent_of(m: &EditorModel, line: usize) -> usize {
    for l in line..m.line_count().min(line + 50) {
        let mut col = 0;
        for c in m.rope().line(l).chars() {
            match c {
                ' ' => col += 1,
                '\t' => col += m.tab_size - col % m.tab_size.max(1),
                '\n' | '\r' => break,
                _ => return col,
            }
        }
    }
    0
}

impl Element for EditorElement {
    type RequestLayoutState = ();
    type PrepaintState = Frame;

    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = relative(1.).into();
        style.flex_grow = 1.0;
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) -> Frame {
        let font = mono_font();
        let group = self.group;
        let font_size = px(self.workbench.read(cx).state.text_size());
        let line_height = px(line_height(font_size.into()));
        let ts = window.text_system().clone();
        let char_width = ts.advance(ts.resolve_font(&font), font_size, '0').map(|s| s.width).unwrap_or(px(8.4));
        let look = self.workbench.read(cx).state.look.clone();
        let line_count = self.workbench.read(cx).state.shown_in(group).map_or(1, |(d, _)| d.doc.model.line_count());
        let digits = if look.line_numbers == LineNumbers::Off { 0 } else { line_count.to_string().len().max(3) };
        let map_width = if look.minimap && bounds.size.width >= MAP_MIN_EDITOR { MAP_WIDTH } else { px(0.) };
        let gutter = char_width * (digits as f32 + GUTTER_EXTRA);
        let visible_rows = ((bounds.size.height / line_height).floor() as usize).max(1);
        // the size decides where lines wrap, so it has to be known before anything is laid out
        let columns = (((bounds.size.width - gutter - map_width) / char_width).max(1.0) as usize).max(1);
        self.workbench.update(cx, |wb, _| if group == wb.state.groups.focused { wb.state.set_viewport(visible_rows, columns) } else { wb.state.set_other_viewport(visible_rows, columns) });

        let wb = self.workbench.read(cx);
        let theme = wb.state.theme;
        let focused = wb.focus_handle.is_focused(window) && wb.state.focus == crate::state::Focus::Editor && group == wb.state.groups.focused;
        let mut frame =
            Frame { quads: vec![fill(bounds, hex(theme.bg))], code: vec![], squiggles: vec![], numbers: vec![], carets: vec![], marks: vec![], arrows: vec![], blanks: vec![], map: vec![], layout: None };
        let Some((open, shown)) = wb.state.shown_in(group) else { return frame };
        let doc = &open.doc;
        let (model, rope) = (&doc.model, doc.model.rope());
        let text_left = bounds.left() + gutter;
        let fold_left = text_left - char_width * 2.0;
        let scroll_left_px = char_width * shown.scroll_left;
        let first = shown.scroll_top.floor() as usize;
        let offset = line_height * (shown.scroll_top - first as f32);
        let mut rows = shown.view.rows(rope, first, visible_rows + 2);
        for r in &mut rows {
            r.to = r.to.min(r.from + MAX_DISPLAY_CHARS);
        }
        let spans = row_spans(doc, &rows);
        let sels = shown.sels;
        let primary = shown.primary;
        let primary_line = model.line_col(primary.head).0;
        let brackets = if focused && primary.is_empty() { model.matching_bracket(primary.head, |b| doc.is_literal(b)) } else { None };
        // ---- the panel of Peek Definition stands between the lines (ui::peek)
        let gap = wb.peek_gap(group, line_height);
        // ---- debugger hook (ui::debug_view): breakpoint dots and the line where execution is paused
        let line_range = rows.first().map_or(0, |r| r.line)..rows.last().map_or(0, |r| r.line + 1);
        let debug_marks = super::debug_view::gutter_marks(&wb.state, doc, line_range);
        let run_for = |len: usize, color: u32| TextRun { len, font: font.clone(), color: hex(color), background_color: None, underline: None, strikethrough: None };
        // ---- marks for blanks and line ends (crate::look)
        let mark = |text: &'static str| ts.shape_line(text.into(), font_size, &[run_for(text.len(), theme.border)], None);
        let (space_mark, tab_mark, eol_mark) = (mark("·"), mark("→"), mark(match doc.eol { "CRLF" => "↵↓", "CR" => "↵", _ => "↓" }));
        for col in &look.rulers {
            let x = text_left - scroll_left_px + char_width * *col as f32;
            if x > text_left {
                frame.quads.push(fill(Bounds::new(point(x, bounds.top()), size(px(1.), bounds.size.height)), hex(theme.border)));
            }
        }
        // the matches belong to the active document
        let matches: &[_] = if wb.state.doc().is_some_and(|d| d.id == open.id) { &wb.state.find.matches } else { &[] };
        let (mut laid, mut fold_marks) = (vec![], vec![]);
        for (k, (row, spans)) in rows.iter().zip(&spans).enumerate() {
            let line = row.line;
            let top = bounds.top() - offset + line_height * k as f32 + gap.filter(|g| first + k > g.row).map_or(px(0.), |g| g.height);
            let start = model.pos(line, 0) + row.from;
            let end = start + (row.to - row.from);
            let dl = display_line(&model.slice(start..end), spans, model.tab_size, MAX_DISPLAY_CHARS);
            let runs: Vec<TextRun> = dl.runs.iter().map(|(len, t)| run_for(*len, t.map_or(theme.fg, |t| theme.syntax.color(t)))).collect();
            let shaped = ts.shape_line(SharedString::from(dl.text), font_size, &runs, None);
            let x_of = |pos: usize| text_left - scroll_left_px + shaped.x_for_index(dl.map[(pos - start).min(dl.map.len() - 1)]);
            let whole_row = Bounds::new(point(bounds.left(), top), size(bounds.size.width, line_height));
            if debug_marks.paused == Some(line) {
                frame.quads.push(fill(whole_row, hex(super::debug_view::paused_line_color(&theme))));
                frame.marks.push(fill(Bounds::new(point(bounds.left(), top), size(px(3.), line_height)), hex(super::debug_view::paused_mark_color())));
            } else if line == primary_line && sels.iter().all(|s| s.is_empty()) {
                frame.quads.push(fill(whole_row, hex(theme.line_highlight)));
            }
            // the part of a text range on this row, with a little extra where it goes on past the end of the line
            let part = |r: &std::ops::Range<usize>| {
                if r.end < start || r.start > end || r.is_empty() {
                    return None;
                }
                let tail = if row.last && r.end > end { char_width * 0.6 } else { px(0.) };
                let (x0, x1) = (x_of(r.start.max(start)).max(text_left), x_of(r.end.min(end)) + tail);
                (x1 > x0).then_some((x0, x1))
            };
            if look.guides {
                for k in (0..indent_of(model, line)).step_by(model.tab_size.max(1)) {
                    let x = text_left - scroll_left_px + char_width * k as f32;
                    if x >= text_left {
                        frame.quads.push(fill(Bounds::new(point(x, top), size(px(1.), line_height)), hex(theme.border)));
                    }
                }
            }
            if doc.bookmarks.binary_search(&line).is_ok() {
                frame.quads.push(fill(whole_row, Hsla { a: 0.10, ..hex(BOOKMARK) }));
                if row.from == 0 {
                    frame.marks.push(fill(Bounds::new(point(bounds.left() + px(3.), top + line_height * 0.2), size(px(4.), line_height * 0.6)), hex(BOOKMARK)).corner_radii(px(2.)));
                }
            }
            // ---- the name at the caret, wherever else it is (ui::occurrences)
            if group == wb.state.groups.focused {
                for (x0, x1) in wb.occurrences_in(open.id, start..end).iter().filter_map(part) {
                    frame.quads.push(fill(Bounds::from_corners(point(x0, top), point(x1, top + line_height)), Hsla { a: 0.22, ..hex(theme.muted) }).corner_radii(px(2.)));
                }
            }
            let lo = matches.partition_point(|m| m.end < start);
            for (x0, x1) in matches[lo..].iter().take_while(|m| m.start <= end).filter_map(part) {
                frame.quads.push(fill(Bounds::from_corners(point(x0, top), point(x1, top + line_height)), hex(theme.find_match)));
            }
            for s in sels {
                if let Some((x0, x1)) = part(&s.range()) {
                    frame.quads.push(fill(Bounds::from_corners(point(x0, top), point(x1, top + line_height)), hex(theme.selection)));
                }
                if focused && s.head >= start && (s.head < end || (row.last && s.head == end)) {
                    let x = x_of(s.head);
                    if x >= text_left {
                        // overtype shows which character the next key replaces
                        let (width, a) = if look.overtype { (char_width, 0.5) } else { (px(2.), 1.0) };
                        frame.carets.push(fill(Bounds::new(point(x, top), size(width, line_height)), Hsla { a, ..hex(theme.cursor) }));
                    }
                }
            }
            for p in brackets.into_iter().flat_map(|(a, b)| [a, b]) {
                if let Some((x0, x1)) = part(&(p..p + 1)).filter(|_| p >= start && p < end) {
                    let b = Bounds::from_corners(point(x0, top + px(1.)), point(x1, top + line_height - px(1.)));
                    frame.quads.push(gpui::outline(b, hex(theme.muted), gpui::BorderStyle::Solid));
                }
            }
            for d in &doc.diagnostics {
                // a problem at a single point still needs something to see
                let shown = if d.range.is_empty() { d.range.start.saturating_sub(usize::from(d.range.start == end && end > start))..d.range.start + 1 } else { d.range.clone() };
                if let Some((x0, x1)) = part(&shown) {
                    frame.squiggles.push((point(x0, top + line_height - px(4.)), x1 - x0, severity_color(d.severity, &theme)));
                }
            }
            for r in &doc.misspelled[doc.misspelled.partition_point(|r| r.end < start)..] {
                if r.start > end {
                    break;
                }
                if let Some((x0, x1)) = part(r) {
                    frame.squiggles.push((point(x0, top + line_height - px(4.)), x1 - x0, severity_color(Severity::Info, &theme)));
                }
            }
            if look.whitespace != Whitespace::None {
                let chars: Vec<char> = model.slice(start..end).chars().collect();
                let selected = |i: usize| sels.iter().any(|s| s.range().contains(&(start + i)));
                for i in marked_blanks(&chars, look.whitespace, selected) {
                    let x = x_of(start + i);
                    if x >= text_left {
                        frame.blanks.push((point(x, top), if chars[i] == '\t' { tab_mark.clone() } else { space_mark.clone() }));
                    }
                }
            }
            if look.eol && row.last && line + 1 < line_count && x_of(end) >= text_left {
                frame.blanks.push((point(x_of(end) + px(1.), top), eol_mark.clone()));
            }
            if row.last && shown.view.is_folded(line) {
                let mark = ts.shape_line("⋯".into(), font_size, &[run_for("⋯".len(), theme.muted)], None);
                let b = Bounds::new(point(x_of(end) + char_width * 0.5, top + px(3.)), size(mark.width().max(char_width) + char_width, line_height - px(6.)));
                frame.quads.push(fill(b, hex(theme.input_bg)).corner_radii(px(3.)));
                frame.code.push((point(b.left() + char_width * 0.5, top), mark));
                fold_marks.push((line, b));
            }
            frame.code.push((point(text_left - scroll_left_px, top), shaped.clone()));
            if row.from == 0 {
                let number = if look.line_numbers == LineNumbers::Relative && line != primary_line { line.abs_diff(primary_line) } else { line + 1 };
                let num = if digits == 0 { String::new() } else { format!("{number:>digits$}") };
                let color = if line == primary_line { theme.gutter_active_fg } else { theme.gutter_fg };
                let n = ts.shape_line(SharedString::from(num.clone()), font_size, &[run_for(num.len(), color)], None);
                frame.numbers.push((point(bounds.left() + char_width, top), n));
                let folded = shown.view.is_folded(line);
                if folded || doc.can_fold(line) {
                    let side = char_width * 1.6;
                    frame.arrows.push((Bounds::new(point(fold_left + char_width * 0.1, top + (line_height - side) / 2.0), size(side, side)), folded));
                }
                if let Some((_, color)) = debug_marks.breakpoints.iter().find(|(l, _)| *l == line) {
                    let dot = super::debug_view::breakpoint_dot(bounds.left(), fold_left + char_width * 0.2, top, line_height, char_width);
                    frame.marks.push(fill(dot, hex(*color)).corner_radii(dot.size.width / 2.0));
                }
            }
            laid.push(LaidLine { line, row: first + k, from: row.from, last: row.last, shaped, map: dl.map });
        }
        // ---- the document map
        let map = (map_width > px(0.)).then(|| {
            let area = Bounds::new(point(bounds.right() - map_width, bounds.top()), size(map_width, bounds.size.height));
            let (count, fits) = (shown.view.row_count(rope), ((area.size.height / MAP_ROW) as usize).max(1));
            // a map that is longer than the window moves along in proportion
            let part = (shown.scroll_top / (count.saturating_sub(visible_rows).max(1)) as f32).min(1.0);
            let from = (count.saturating_sub(fits) as f32 * part) as usize;
            frame.map.push(fill(area, hex(theme.bg)));
            let slider = Bounds::new(point(area.left(), area.top() + MAP_ROW * (shown.scroll_top - from as f32)), size(map_width, MAP_ROW * visible_rows as f32));
            frame.map.push(fill(slider, hex(theme.hover)));
            for (k, r) in shown.view.rows(rope, from, fits).iter().enumerate() {
                let top = area.top() + MAP_ROW * k as f32;
                let start = rope.line_to_char(r.line);
                if doc.bookmarks.binary_search(&r.line).is_ok() {
                    frame.map.push(fill(Bounds::new(point(area.left(), top), size(px(4.), MAP_ROW)), hex(BOOKMARK)));
                }
                let lo = matches.partition_point(|m| m.end <= start + r.from);
                if matches.get(lo).is_some_and(|m| m.start < start + r.to) {
                    frame.map.push(fill(Bounds::new(point(area.right() - px(6.), top), size(px(6.), MAP_ROW)), hex(theme.accent)));
                }
                let text = rope.slice(start + r.from..start + r.to.min(r.from + MAP_COLUMNS));
                for (a, b) in ink(text.chars(), model.tab_size) {
                    frame.map.push(fill(Bounds::new(point(area.left() + px(6. + a as f32), top), size(px((b - a) as f32), px(1.))), hex(theme.gutter_fg)));
                }
            }
            frame.map.push(fill(Bounds::new(area.origin, size(px(1.), area.size.height)), hex(theme.border)));
            MapLayout { bounds: area, first: from }
        });
        frame.layout = Some(EditorLayout { bounds, text_left, fold_left, line_height, char_width, scroll_top: shown.scroll_top, scroll_left_px, map, lines: laid, fold_marks, gap });
        frame
    }

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, _: &mut (), frame: &mut Frame, window: &mut Window, cx: &mut App) {
        let (theme, row_height): (Theme, Pixels) = {
            let s = &self.workbench.read(cx).state;
            (s.theme, px(line_height(s.text_size())))
        };
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            for q in frame.quads.drain(..) {
                window.paint_quad(q);
            }
            let gutter_right = frame.layout.as_ref().map(|l| l.text_left);
            // text is painted before the gutter background so long lines scrolled left slide under the line numbers
            for (origin, line) in frame.code.drain(..) {
                let _ = line.paint(origin, row_height, TextAlign::Left, None, window, cx);
            }
            for (origin, mark) in frame.blanks.drain(..) {
                let _ = mark.paint(origin, row_height, TextAlign::Left, None, window, cx);
            }
            for (origin, width, color) in frame.squiggles.drain(..) {
                window.paint_underline(origin, width, &UnderlineStyle { thickness: px(1.), color: Some(hex(color)), wavy: true });
            }
            if let Some(right) = gutter_right {
                window.paint_quad(fill(Bounds::from_corners(bounds.origin, point(right - px(4.), bounds.bottom())), hex(theme.bg)));
            }
            for (origin, line) in frame.numbers.drain(..) {
                let _ = line.paint(origin, row_height, TextAlign::Left, None, window, cx);
            }
            for q in frame.marks.drain(..) {
                window.paint_quad(q);
            }
            for (at, folded) in frame.arrows.drain(..) {
                let icon = if folded { "icons/chevron-right.svg" } else { "icons/chevron-down.svg" };
                let _ = window.paint_svg(at, icon.into(), None, TransformationMatrix::unit(), hex(if folded { theme.fg } else { theme.muted }), cx);
            }
            for q in frame.carets.drain(..).chain(frame.map.drain(..)) {
                window.paint_quad(q);
            }
        });
        let layout = frame.layout.take();
        let group = self.group;
        self.workbench.update(cx, |wb, _| if group == wb.state.groups.focused { wb.layout = layout } else { wb.other_layout = layout });
        // one of the groups is enough to follow the pointer
        if group > 0 {
            return;
        }
        // while selecting with the mouse the pointer may leave the editor, so its moves are followed in the whole window
        let workbench = self.workbench.downgrade();
        window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
            if phase.bubble() {
                let _ = workbench.update(cx, |wb, cx| wb.drag_select(e, cx));
            }
        });
    }
}

/// Registers the workbench as the window's text input handler. It is always in the tree (also when no document is
/// open), so typing reaches the command palette and the find fields too.
pub struct InputSink {
    pub workbench: Entity<Workbench>,
}

impl Element for InputSink {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }
    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        let style = Style { position: gpui::Position::Absolute, ..Style::default() };
        (window.request_layout(style, [], cx), ())
    }
    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), _: &mut Window, _: &mut App) {}
    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, _: &mut (), _: &mut (), window: &mut Window, cx: &mut App) {
        let focus = self.workbench.read(cx).focus_handle.clone();
        window.handle_input(&focus, ElementInputHandler::new(bounds, self.workbench.clone()), cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tabs_expand_and_runs_follow_tokens() {
        let spans = vec![(0..2, Token::Keyword), (3..7, Token::String)];
        let d = display_line("fn\t\"é\"", &spans, 4, 100);
        assert_eq!(d.text, "fn  \"é\"");
        assert_eq!(d.map, vec![0, 1, 2, 4, 5, 7, 8]);
        assert_eq!(d.runs, vec![(2, Some(Token::Keyword)), (2, None), (4, Some(Token::String))]);
        assert_eq!(d.runs.iter().map(|r| r.0).sum::<usize>(), d.text.len());
    }

    #[test]
    fn map_and_guides_measure_in_columns() {
        assert_eq!(ink("  ab\tc d".chars(), 4), [(2, 4), (8, 9), (10, 11)]);
        let mut m = EditorModel::new("  a\n\n\tb\nc\n\n");
        m.tab_size = 4;
        assert_eq!([0, 1, 2, 3, 4].map(|l| indent_of(&m, l)), [2, 4, 4, 0, 0]);
    }

    #[test]
    fn long_lines_are_cut_for_display() {
        let d = display_line(&"x".repeat(50), &[], 4, 10);
        assert_eq!(d.text.len(), 10);
        assert_eq!(d.map.len(), 11);
        let e = display_line("", &[], 0, 10);
        assert_eq!((e.text.as_str(), e.map.as_slice(), e.runs.len()), ("", &[0][..], 0));
    }

    #[test]
    fn display_bytes_map_back_to_nearest_column() {
        let map = [0, 1, 4, 5];
        assert_eq!(col_for_display_byte(&map, 0), 0);
        assert_eq!(col_for_display_byte(&map, 2), 1);
        assert_eq!(col_for_display_byte(&map, 3), 2);
        assert_eq!(col_for_display_byte(&map, 5), 3);
        assert_eq!(col_for_display_byte(&map, 9), 3);
    }
}
