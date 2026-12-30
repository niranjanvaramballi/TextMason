//! Text drawn over the editor after it has painted, at the places of the same frame: blame at the end of a line.
use super::editor_element::{hex, mono_font};
use super::workbench::Workbench;
use gpui::prelude::*;
use gpui::{canvas, point, px, App, Bounds, ContentMask, Entity, FontStyle, IntoElement, Pixels, SharedString, TextAlign, TextRun, Window};

pub fn overlay(workbench: Entity<Workbench>) -> impl IntoElement {
    canvas(|_, _, _| {}, move |_, _, window, cx| paint(&workbench, window, cx)).absolute().size_0()
}

/// A note behind the text of a line.
struct Note {
    at: gpui::Point<Pixels>,
    text: String,
}

fn notes(w: &Workbench) -> Option<(Bounds<Pixels>, Pixels, f32, Vec<Note>)> {
    let (l, d) = (w.layout.as_ref()?, w.state.doc()?);
    let blame = w.blame_of(d.id)?;
    let out = l
        .lines
        .iter()
        .filter(|x| x.last)
        .filter_map(|x| {
            let text = blame.lines.get(x.line)?.0.clone()?;
            let left = l.text_left + x.shaped.width() - l.scroll_left_px + l.char_width * 4.;
            Some(Note { at: point(left, l.bounds.top() + l.line_height * (x.row as f32 - l.scroll_top)), text })
        })
        .collect();
    Some((l.bounds, l.line_height, w.state.text_size(), out))
}

fn paint(workbench: &Entity<Workbench>, window: &mut Window, cx: &mut App) {
    let w = workbench.read(cx);
    let color = hex(w.state.theme.gutter_fg);
    let Some((bounds, line_height, size, notes)) = notes(w) else { return };
    let mut font = mono_font();
    font.style = FontStyle::Italic;
    window.with_content_mask(Some(ContentMask { bounds }), |window| {
        for n in notes {
            let run = TextRun { len: n.text.len(), font: font.clone(), color, background_color: None, underline: None, strikethrough: None };
            let line = window.text_system().shape_line(SharedString::from(n.text), px(size * 0.9), &[run], None);
            // a glyph that cannot be painted is only missing from this note
            let _ = line.paint(n.at, line_height, TextAlign::Left, None, window, cx);
        }
    });
}
