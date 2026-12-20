//! The text editor as a custom GPUI element. Only the lines inside the viewport are shaped and painted, so a file
//! with millions of lines costs the same per frame as a short one. Geometry from the last paint is kept so mouse
//! events can be mapped back to text positions.
use super::workbench::Workbench;
use crate::syntax::{Span, Token};
use crate::theme::Theme;
use gpui::{
    fill, point, px, relative, size, App, Bounds, ContentMask, Element, ElementId, ElementInputHandler, Entity, Font, FontFallbacks, GlobalElementId, Hsla, InspectorElementId,
    LayoutId, Pixels, Point, ShapedLine, SharedString, Style, TextAlign, TextRun, Window,
};

/// Lines longer than this are cut for display (minified files); editing still sees the whole line.
pub const MAX_DISPLAY_CHARS: usize = 20_000;
pub const FONT_SIZE: f32 = 14.0;
pub const LINE_HEIGHT: f32 = 20.0;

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

pub struct LaidLine {
    pub line: usize,
    pub shaped: ShapedLine,
    pub map: Vec<usize>,
}

/// Geometry of the last painted frame.
pub struct EditorLayout {
    pub bounds: Bounds<Pixels>,
    pub text_left: Pixels,
    pub line_height: Pixels,
    pub char_width: Pixels,
    pub scroll_top: f32,
    pub scroll_left_px: Pixels,
    pub lines: Vec<LaidLine>,
}

impl EditorLayout {
    /// Text position (line, character column) under a window point.
    pub fn position_at(&self, p: Point<Pixels>, line_count: usize) -> (usize, usize) {
        let rel_y = (p.y - self.bounds.top()) / self.line_height + self.scroll_top;
        let line = (rel_y.max(0.0) as usize).min(line_count.saturating_sub(1));
        let x = p.x - self.text_left + self.scroll_left_px;
        match self.lines.iter().find(|l| l.line == line) {
            Some(l) => (line, col_for_display_byte(&l.map, l.shaped.closest_index_for_x(x.max(px(0.))))),
            None => (line, ((x / self.char_width).max(0.0)).round() as usize),
        }
    }

    pub fn caret_bounds(&self, line: usize, col: usize) -> Option<Bounds<Pixels>> {
        let l = self.lines.iter().find(|l| l.line == line)?;
        let x = l.shaped.x_for_index(*l.map.get(col).unwrap_or(l.map.last()?));
        let top = self.bounds.top() + self.line_height * (line as f32 - self.scroll_top);
        Some(Bounds::new(point(self.text_left + x - self.scroll_left_px, top), size(px(2.), self.line_height)))
    }
}

pub struct EditorElement {
    pub workbench: Entity<Workbench>,
}

pub struct Frame {
    quads: Vec<gpui::PaintQuad>,
    code: Vec<(Point<Pixels>, ShapedLine)>,
    numbers: Vec<(Point<Pixels>, ShapedLine)>,
    carets: Vec<gpui::PaintQuad>,
    /// Debugger marks in the gutter (breakpoints, paused line), painted over the line numbers' background.
    marks: Vec<gpui::PaintQuad>,
    layout: Option<EditorLayout>,
    viewport: (usize, usize),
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
        let wb = self.workbench.read(cx);
        let theme = wb.state.theme;
        let focused = wb.focus_handle.is_focused(window) && wb.state.focus == crate::state::Focus::Editor;
        let font = mono_font();
        let font_size = px(FONT_SIZE);
        let line_height = px(LINE_HEIGHT);
        let ts = window.text_system().clone();
        let char_width = ts.advance(ts.resolve_font(&font), font_size, '0').map(|s| s.width).unwrap_or(px(8.4));
        let viewport = (((bounds.size.height / line_height).floor() as usize).max(1), ((bounds.size.width / char_width) as usize).max(1));
        let mut frame = Frame { quads: vec![fill(bounds, hex(theme.bg))], code: vec![], numbers: vec![], carets: vec![], marks: vec![], layout: None, viewport };
        let Some(open) = wb.state.doc() else { return frame };
        let doc = &open.doc;
        let model = &doc.model;
        let line_count = model.line_count();
        let digits = line_count.to_string().len().max(3);
        let gutter = char_width * (digits as f32 + 3.0);
        let text_left = bounds.left() + gutter;
        let scroll_left_px = char_width * open.scroll_left;
        let first = open.scroll_top.floor() as usize;
        let offset = line_height * (open.scroll_top - first as f32);
        let last = (first + viewport.0 + 2).min(line_count);
        let spans = doc.syntax.as_ref().map(|s| s.highlight_lines(model.rope(), first..last)).unwrap_or_default();
        let sels = model.selections();
        let primary_line = model.line_col(model.primary().head).0;
        // ---- debugger hook (ui::debug_view): breakpoint dots and the line where execution is paused
        let debug_marks = super::debug_view::gutter_marks(&wb.state, first..last);
        let run_for = |len: usize, color: u32| TextRun { len, font: font.clone(), color: hex(color), background_color: None, underline: None, strikethrough: None };
        let mut laid = vec![];
        for (k, line) in (first..last).enumerate() {
            let top = bounds.top() - offset + line_height * k as f32;
            let raw = model.line(line);
            let dl = display_line(&raw, spans.get(k).map_or(&[][..], Vec::as_slice), model.tab_size, MAX_DISPLAY_CHARS);
            let runs: Vec<TextRun> = dl.runs.iter().map(|(len, t)| run_for(*len, t.map_or(theme.fg, |t| theme.syntax.color(t)))).collect();
            let shaped = ts.shape_line(SharedString::from(dl.text), font_size, &runs, None);
            let line_start = model.pos(line, 0);
            let line_end = line_start + raw.chars().count();
            let x_of = |c: usize| text_left - scroll_left_px + shaped.x_for_index(dl.map[c.min(dl.map.len() - 1)]);
            if debug_marks.paused == Some(line) {
                frame.quads.push(fill(Bounds::new(point(bounds.left(), top), size(bounds.size.width, line_height)), hex(super::debug_view::paused_line_color(&theme))));
                frame.marks.push(fill(Bounds::new(point(bounds.left(), top), size(px(3.), line_height)), hex(super::debug_view::paused_mark_color())));
            } else if line == primary_line && sels.iter().all(|s| s.is_empty()) {
                frame.quads.push(fill(Bounds::new(point(bounds.left(), top), size(bounds.size.width, line_height)), hex(theme.line_highlight)));
            }
            let band = |r: &std::ops::Range<usize>, color: u32, quads: &mut Vec<gpui::PaintQuad>| {
                if r.end < line_start || r.start > line_end || (r.is_empty()) {
                    return;
                }
                let a = r.start.max(line_start) - line_start;
                let b = r.end.min(line_end) - line_start;
                let tail = if r.end > line_end { char_width * 0.6 } else { px(0.) };
                let (x0, x1) = (x_of(a), x_of(b) + tail);
                if x1 > x0 {
                    quads.push(fill(Bounds::from_corners(point(x0.max(text_left), top), point(x1, top + line_height)), hex(color)));
                }
            };
            let lo = wb.state.find.matches.partition_point(|m| m.end < line_start);
            for m in wb.state.find.matches[lo..].iter().take_while(|m| m.start <= line_end) {
                band(m, theme.find_match, &mut frame.quads);
            }
            for s in sels {
                band(&s.range(), theme.selection, &mut frame.quads);
                let (hl, hc) = model.line_col(s.head);
                if focused && hl == line {
                    let x = x_of(hc);
                    if x >= text_left {
                        frame.carets.push(fill(Bounds::new(point(x, top), size(px(2.), line_height)), hex(theme.cursor)));
                    }
                }
            }
            frame.code.push((point(text_left - scroll_left_px, top), shaped.clone()));
            let num = format!("{:>w$}", line + 1, w = digits);
            let color = if line == primary_line { theme.gutter_active_fg } else { theme.gutter_fg };
            let n = ts.shape_line(SharedString::from(num.clone()), font_size, &[run_for(num.len(), color)], None);
            frame.numbers.push((point(bounds.left() + char_width, top), n));
            laid.push(LaidLine { line, shaped, map: dl.map });
        }
        for (line, color) in debug_marks.breakpoints {
            let top = bounds.top() - offset + line_height * (line - first) as f32;
            let dot = super::debug_view::breakpoint_dot(bounds.left(), text_left, top, line_height, char_width);
            frame.marks.push(fill(dot, hex(color)).corner_radii(dot.size.width / 2.0));
        }
        frame.layout = Some(EditorLayout { bounds, text_left, line_height, char_width, scroll_top: open.scroll_top, scroll_left_px, lines: laid });
        frame
    }

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, _: &mut (), frame: &mut Frame, window: &mut Window, cx: &mut App) {
        let theme: Theme = self.workbench.read(cx).state.theme;
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            for q in frame.quads.drain(..) {
                window.paint_quad(q);
            }
            let gutter_right = frame.layout.as_ref().map(|l| l.text_left);
            // text is painted before the gutter background so long lines scrolled left slide under the line numbers
            for (origin, line) in frame.code.drain(..) {
                let _ = line.paint(origin, px(LINE_HEIGHT), TextAlign::Left, None, window, cx);
            }
            if let Some(right) = gutter_right {
                window.paint_quad(fill(Bounds::from_corners(bounds.origin, point(right - px(4.), bounds.bottom())), hex(theme.bg)));
            }
            for (origin, line) in frame.numbers.drain(..) {
                let _ = line.paint(origin, px(LINE_HEIGHT), TextAlign::Left, None, window, cx);
            }
            for q in frame.marks.drain(..) {
                window.paint_quad(q);
            }
            for q in frame.carets.drain(..) {
                window.paint_quad(q);
            }
        });
        let (layout, viewport) = (frame.layout.take(), frame.viewport);
        self.workbench.update(cx, |wb, _| {
            wb.layout = layout;
            wb.state.viewport_lines = viewport.0;
            wb.state.viewport_cols = viewport.1.saturating_sub(8);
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
        let mut style = Style::default();
        style.position = gpui::Position::Absolute;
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
