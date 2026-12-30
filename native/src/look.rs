//! How the editor looks and behaves: the view settings, zoom, and the overtype and block select modes. Also the keys
//! that work differently in block select mode and while a snippet is filled in.
use crate::editor::{Motion, Selection};
use crate::state::{EditCmd, State};
use serde_json::Value;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Whitespace {
    #[default]
    None,
    /// Blanks other than single ones between words.
    Boundary,
    Selection,
    Trailing,
    All,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LineNumbers {
    #[default]
    On,
    Off,
    /// Distance from the caret's line.
    Relative,
}

type Corner = (usize, usize);

#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    pub whitespace: Whitespace,
    pub eol: bool,
    pub guides: bool,
    pub line_numbers: LineNumbers,
    pub minimap: bool,
    pub rulers: Vec<usize>,
    pub status_bar: bool,
    /// Steps of text size on top of the setting.
    pub zoom: i32,
    pub overtype: bool,
    pub block_select: bool,
    /// The corners of the box being selected, as (line, screen column).
    corners: Option<(Corner, Corner)>,
}

impl Default for Look {
    /// Without settings the editor is plain; the settings turn things on.
    fn default() -> Self {
        Self { whitespace: Whitespace::None, eol: false, guides: false, line_numbers: LineNumbers::On, minimap: false, rulers: vec![], status_bar: true, zoom: 0, overtype: false, block_select: false, corners: None }
    }
}

impl Look {
    pub fn apply(&mut self, s: &Value) {
        self.whitespace = match s["editor.renderWhitespace"].as_str() {
            Some("all") => Whitespace::All,
            Some("boundary") => Whitespace::Boundary,
            Some("selection") => Whitespace::Selection,
            Some("trailing") => Whitespace::Trailing,
            _ => Whitespace::None,
        };
        self.eol = s["editor.showEol"] == true;
        self.guides = s["editor.guides.indentation"] == true;
        self.line_numbers = match s["editor.lineNumbers"].as_str() {
            Some("off") => LineNumbers::Off,
            Some("relative") => LineNumbers::Relative,
            _ => LineNumbers::On,
        };
        self.minimap = s["editor.minimap"] == true;
        self.rulers = s["editor.rulers"].as_array().into_iter().flatten().filter_map(Value::as_u64).filter(|n| (1..=1000).contains(n)).take(20).map(|n| n as usize).collect();
        self.status_bar = s["workbench.statusBar.visible"] != false;
    }

    pub(crate) fn end_box(&mut self) {
        self.corners = None;
    }

    /// The text size with zoom.
    pub fn font_size(&self, setting: f32) -> f32 {
        (setting + self.zoom as f32).clamp(6.0, 100.0)
    }
}

/// Typed column numbers for the rulers ("80, 120").
pub fn parse_rulers(text: &str) -> Vec<u64> {
    text.split([',', ' ', '\t']).filter_map(|n| n.trim().parse().ok()).filter(|n| (1..=1000).contains(n)).take(20).collect()
}

/// Which blanks of a line are drawn as marks. `selected` tells about a character column.
pub fn marked_blanks(line: &[char], mode: Whitespace, selected: impl Fn(usize) -> bool) -> Vec<usize> {
    let blank = |i: usize| line.get(i).is_some_and(|c| *c == ' ' || *c == '\t');
    let end = line.iter().rposition(|c| *c != ' ' && *c != '\t').map_or(0, |i| i + 1);
    (0..line.len())
        .filter(|&i| {
            blank(i)
                && match mode {
                    Whitespace::None => false,
                    Whitespace::All => true,
                    Whitespace::Selection => selected(i),
                    Whitespace::Trailing => i >= end,
                    // a single blank between two words is no news
                    Whitespace::Boundary => i >= end || i == 0 || blank(i - 1) || blank(i + 1) || line[i] == '\t',
                }
        })
        .collect()
}

impl State {
    /// Text size in use.
    pub fn text_size(&self) -> f32 {
        self.look.font_size(self.font_size)
    }

    // ---- block select mode

    /// Start (`from`) or move a box selection to a (line, screen column).
    pub fn drag_box(&mut self, from: Option<Corner>, to: Corner) {
        let from = from.or(self.look.corners.map(|c| c.0)).unwrap_or(to);
        self.look.corners = Some((from, to));
        if let Some(d) = self.doc_mut() {
            d.doc.model.select_box(from, to);
        }
    }

    pub(crate) fn edit_box(&mut self, cmd: EditCmd) -> bool {
        let EditCmd::Move(motion, true) = cmd else {
            self.look.corners = None;
            return false;
        };
        if !self.look.block_select {
            return false;
        }
        let Some(m) = self.doc().map(|d| &d.doc.model) else { return false };
        let place = |pos: usize| (m.line_col(pos).0, m.display_col(pos));
        let (from, mut to) = self.look.corners.unwrap_or_else(|| (place(m.primary().anchor), place(m.primary().head)));
        let page = self.viewport_lines.max(2) - 1;
        let last = m.line_count() - 1;
        match motion {
            Motion::Left => to.1 = to.1.saturating_sub(1),
            Motion::Right => to.1 += 1,
            Motion::Up => to.0 = to.0.saturating_sub(1),
            Motion::Down => to.0 = (to.0 + 1).min(last),
            Motion::PageUp(_) => to.0 = to.0.saturating_sub(page),
            Motion::PageDown(_) => to.0 = (to.0 + page).min(last),
            Motion::LineStart => to.1 = 0,
            Motion::LineEnd => to.1 = (from.0.min(to.0)..=from.0.max(to.0)).map(|l| m.display_col(m.pos(l, usize::MAX))).max().unwrap_or(0),
            _ => return false,
        }
        self.drag_box(Some(from), to);
        self.reveal_caret();
        true
    }

    // ---- snippets being filled in

    /// Tab and Shift+Tab go from stop to stop; Escape ends it.
    pub(crate) fn edit_stops(&mut self, cmd: EditCmd) -> bool {
        let Some(d) = self.doc_mut() else { return false };
        let Some((stops, at)) = d.doc.stops.take() else { return false };
        let caret = d.doc.model.primary();
        let inside = stops.get(at).is_some_and(|r| r.start <= caret.start() && caret.end() <= r.end);
        let next = match cmd {
            EditCmd::Tab if inside => Some(at + 1),
            EditCmd::Outdent if inside => Some(at.saturating_sub(1)),
            EditCmd::Escape => return false,
            _ => None,
        };
        match next {
            Some(n) if n < stops.len() => {
                let r = stops[n].clone();
                d.doc.model.set_selections(vec![Selection::new(r.start, r.end)], 0);
                // the last stop is where the caret stays
                if n + 1 < stops.len() {
                    d.doc.stops = Some((stops, n));
                }
                self.reveal_caret();
                true
            }
            _ => {
                if inside {
                    d.doc.stops = Some((stops, at));
                }
                false
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::Document;
    use serde_json::json;

    fn state(text: &str) -> State {
        let mut s = State::new(vec![]);
        s.add(Document::open("/a.txt".into(), text, "utf8".into(), false, "LF"));
        s
    }
    fn sels(s: &State) -> Vec<(usize, usize)> {
        s.doc().unwrap().doc.model.selections().iter().map(|x| (x.anchor, x.head)).collect()
    }

    #[test]
    fn settings_turn_things_on() {
        let mut l = Look::default();
        l.apply(&json!({ "editor.renderWhitespace": "all", "editor.showEol": true, "editor.lineNumbers": "relative", "editor.rulers": [80, 0, "x", 120], "editor.minimap": true, "workbench.statusBar.visible": false }));
        assert_eq!((l.whitespace, l.eol, l.line_numbers, l.rulers.as_slice(), l.minimap, l.status_bar), (Whitespace::All, true, LineNumbers::Relative, &[80, 120][..], true, false));
        l.zoom = 2;
        assert_eq!(l.font_size(14.0), 16.0);
        l.zoom = -50;
        assert_eq!(l.font_size(14.0), 6.0);
        assert_eq!(parse_rulers("80, 120 0,x"), [80, 120]);
    }

    #[test]
    fn blanks_to_mark() {
        let line: Vec<char> = "  a b  c\td ".chars().collect();
        let marked = |mode| marked_blanks(&line, mode, |i| i < 4);
        assert_eq!(marked(Whitespace::All), [0, 1, 3, 5, 6, 8, 10]);
        assert_eq!((marked(Whitespace::Boundary), marked(Whitespace::Trailing), marked(Whitespace::Selection)), (vec![0, 1, 5, 6, 8, 10], vec![10], vec![0, 1, 3]));
        assert!(marked(Whitespace::None).is_empty());
    }

    #[test]
    fn overtype_and_boxes_from_the_keyboard() {
        let mut s = state("abcd\nabcd\nabcd");
        s.look.overtype = true;
        s.type_text("x");
        assert_eq!(s.doc().unwrap().doc.model.text(), "xbcd\nabcd\nabcd");
        s.look.overtype = false;
        s.look.block_select = true;
        for m in [Motion::Right, Motion::Down, Motion::Down, Motion::Up] {
            s.edit(EditCmd::Move(m, true));
        }
        assert_eq!(sels(&s), [(1, 2), (6, 7)]);
        s.type_text("-");
        assert_eq!(s.doc().unwrap().doc.model.text(), "x-cd\na-cd\nabcd");
        s.edit(EditCmd::Escape);
        s.edit(EditCmd::Move(Motion::LineEnd, true));
        assert_eq!(sels(&s).len(), 1, "a new box starts at the caret");
    }

    #[test]
    fn snippet_stops() {
        let mut s = state("f(a, b)");
        s.doc_mut().unwrap().doc.stops = Some((vec![2..3, 5..6, 7..7], 0));
        s.doc_mut().unwrap().doc.model.set_selections(vec![Selection::new(2, 3)], 0);
        s.type_text("x");
        s.type_text("yz");
        s.edit(EditCmd::Tab);
        assert_eq!(sels(&s), [(7, 8)]);
        s.edit(EditCmd::Outdent);
        assert_eq!(sels(&s), [(2, 5)], "typed text belongs to its stop");
        s.edit(EditCmd::Tab);
        s.edit(EditCmd::Tab);
        assert_eq!((sels(&s), s.doc().unwrap().doc.stops.is_none()), (vec![(9, 9)], true));
        s.edit(EditCmd::Tab);
        assert!(s.doc().unwrap().doc.model.text().starts_with("f(xyz, b) "));
        s.doc_mut().unwrap().doc.stops = Some((vec![0..0, 1..1], 0));
        s.edit(EditCmd::Move(Motion::DocStart, false));
        s.edit(EditCmd::Escape);
        assert!(s.doc().unwrap().doc.stops.is_none());
    }
}
