//! The text editor as a custom GPUI element. Only the lines inside the viewport are shaped and painted, so a file
//! with millions of lines costs the same per frame as a short one. Geometry from the last paint is kept so mouse
//! events can be mapped back to text positions.
use super::workbench::Workbench;
use crate::document::{Document, Severity};
use crate::editor::display::RowSpan;
use crate::editor::fold::is_foldable;
use crate::syntax::{Span, Token};
use crate::theme::Theme;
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

/// Geometry of the last painted frame.
pub struct EditorLayout {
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
}

impl EditorLayout {
    /// Text position (line, character column) under a window point; outside the text, the nearest one.
    pub fn position_at(&self, p: Point<Pixels>, line_count: usize) -> (usize, usize) {
        let row = ((p.y - self.bounds.top()) / self.line_height + self.scroll_top).max(0.0) as usize;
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
        let top = self.bounds.top() + self.line_height * (l.row as f32 - self.scroll_top);
        Some(Bounds::new(point(self.text_left + x - self.scroll_left_px, top), size(px(2.), self.line_height)))
    }
}

pub struct EditorElement {
    pub workbench: Entity<Workbench>,
}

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
fn row_spans(doc: &Document, rows: &[RowSpan]) -> Vec<Vec<Span>> {
    let Some(syntax) = doc.syntax.as_ref().filter(|s| s.has_tree()) else { return vec![vec![]; rows.len()] };
    let rope = doc.model.rope();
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
        let font_size = px(self.workbench.read(cx).state.font_size);
        let line_height = px(line_height(font_size.into()));
        let ts = window.text_system().clone();
        let char_width = ts.advance(ts.resolve_font(&font), font_size, '0').map(|s| s.width).unwrap_or(px(8.4));
        let line_count = self.workbench.read(cx).state.doc().map_or(1, |d| d.doc.model.line_count());
        let digits = line_count.to_string().len().max(3);
        let gutter = char_width * (digits as f32 + GUTTER_EXTRA);
        let visible_rows = ((bounds.size.height / line_height).floor() as usize).max(1);
        // the size decides where lines wrap, so it has to be known before anything is laid out
        let columns = (((bounds.size.width - gutter) / char_width).max(1.0) as usize).max(1);
        self.workbench.update(cx, |wb, _| wb.state.set_viewport(visible_rows, columns));

        let wb = self.workbench.read(cx);
        let theme = wb.state.theme;
        let focused = wb.focus_handle.is_focused(window) && wb.state.focus == crate::state::Focus::Editor;
        let mut frame =
            Frame { quads: vec![fill(bounds, hex(theme.bg))], code: vec![], squiggles: vec![], numbers: vec![], carets: vec![], marks: vec![], arrows: vec![], layout: None };
        let Some(open) = wb.state.doc() else { return frame };
        let doc = &open.doc;
        let (model, rope) = (&doc.model, doc.model.rope());
        let text_left = bounds.left() + gutter;
        let fold_left = text_left - char_width * 2.0;
        let scroll_left_px = char_width * open.scroll_left;
        let first = open.scroll_top.floor() as usize;
        let offset = line_height * (open.scroll_top - first as f32);
        let mut rows = doc.view.rows(rope, first, visible_rows + 2);
        for r in &mut rows {
            r.to = r.to.min(r.from + MAX_DISPLAY_CHARS);
        }
        let spans = row_spans(doc, &rows);
        let sels = model.selections();
        let primary = model.primary();
        let primary_line = model.line_col(primary.head).0;
        let brackets = if focused && primary.is_empty() { model.matching_bracket(primary.head, |b| doc.syntax.as_ref().is_some_and(|s| s.is_literal(b))) } else { None };
        // ---- debugger hook (ui::debug_view): breakpoint dots and the line where execution is paused
        let line_range = rows.first().map_or(0, |r| r.line)..rows.last().map_or(0, |r| r.line + 1);
        let debug_marks = super::debug_view::gutter_marks(&wb.state, line_range);
        let run_for = |len: usize, color: u32| TextRun { len, font: font.clone(), color: hex(color), background_color: None, underline: None, strikethrough: None };
        let (mut laid, mut fold_marks) = (vec![], vec![]);
        for (k, (row, spans)) in rows.iter().zip(&spans).enumerate() {
            let line = row.line;
            let top = bounds.top() - offset + line_height * k as f32;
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
            let lo = wb.state.find.matches.partition_point(|m| m.end < start);
            for (x0, x1) in wb.state.find.matches[lo..].iter().take_while(|m| m.start <= end).filter_map(part) {
                frame.quads.push(fill(Bounds::from_corners(point(x0, top), point(x1, top + line_height)), hex(theme.find_match)));
            }
            for s in sels {
                if let Some((x0, x1)) = part(&s.range()) {
                    frame.quads.push(fill(Bounds::from_corners(point(x0, top), point(x1, top + line_height)), hex(theme.selection)));
                }
                if focused && s.head >= start && (s.head < end || (row.last && s.head == end)) {
                    let x = x_of(s.head);
                    if x >= text_left {
                        frame.carets.push(fill(Bounds::new(point(x, top), size(px(2.), line_height)), hex(theme.cursor)));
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
            if row.last && doc.view.is_folded(line) {
                let mark = ts.shape_line("⋯".into(), font_size, &[run_for("⋯".len(), theme.muted)], None);
                let b = Bounds::new(point(x_of(end) + char_width * 0.5, top + px(3.)), size(mark.width().max(char_width) + char_width, line_height - px(6.)));
                frame.quads.push(fill(b, hex(theme.input_bg)).corner_radii(px(3.)));
                frame.code.push((point(b.left() + char_width * 0.5, top), mark));
                fold_marks.push((line, b));
            }
            frame.code.push((point(text_left - scroll_left_px, top), shaped.clone()));
            if row.from == 0 {
                let num = format!("{:>w$}", line + 1, w = digits);
                let color = if line == primary_line { theme.gutter_active_fg } else { theme.gutter_fg };
                let n = ts.shape_line(SharedString::from(num.clone()), font_size, &[run_for(num.len(), color)], None);
                frame.numbers.push((point(bounds.left() + char_width, top), n));
                let folded = doc.view.is_folded(line);
                if folded || is_foldable(rope, line, model.tab_size) {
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
        frame.layout = Some(EditorLayout { bounds, text_left, fold_left, line_height, char_width, scroll_top: open.scroll_top, scroll_left_px, lines: laid, fold_marks });
        frame
    }

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, _: &mut (), frame: &mut Frame, window: &mut Window, cx: &mut App) {
        let (theme, row_height): (Theme, Pixels) = {
            let s = &self.workbench.read(cx).state;
            (s.theme, px(line_height(s.font_size)))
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
            for q in frame.carets.drain(..) {
                window.paint_quad(q);
            }
        });
        let layout = frame.layout.take();
        self.workbench.update(cx, |wb, _| wb.layout = layout);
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
