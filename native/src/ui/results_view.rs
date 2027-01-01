//! The panel under the editor that commands print to: results that open a place in a file (references, problems) and
//! plain output (Git commands, the language server log).
use super::editor_element::{hex, mono_font};
use super::workbench::{button, Workbench};
use crate::theme::Theme;
use gpui::prelude::*;
use gpui::{div, px, uniform_list, ClipboardItem, Context, Div};
use std::ops::Range;
use std::path::PathBuf;

const MAX_LINES: usize = 5000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowKind {
    Header,
    File,
    Line,
    Error,
    Meta,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub path: PathBuf,
    /// 0-based line and UTF-16 column, and the UTF-16 length to select.
    pub line: usize,
    pub col16: usize,
    pub len16: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResultRow {
    pub text: String,
    pub kind: RowKind,
    pub target: Option<Target>,
}

#[derive(Default)]
pub struct Results {
    pub open: bool,
    pub title: String,
    pub rows: Vec<ResultRow>,
}

impl Results {
    pub fn start(&mut self, title: impl Into<String>) {
        self.open = true;
        self.title = title.into();
        self.rows.clear();
    }

    /// Text of any number of lines.
    pub fn print(&mut self, text: &str, kind: RowKind) {
        self.rows.extend(text.trim_end_matches(['\r', '\n']).lines().map(|l| ResultRow { text: l.replace('\t', "    "), kind, target: None }));
        let extra = self.rows.len().saturating_sub(MAX_LINES);
        self.rows.drain(..extra);
    }

    /// A file and its places: (0-based line, UTF-16 column, UTF-16 length, text of the row).
    pub fn file(&mut self, path: PathBuf, label: String, places: Vec<(usize, usize, usize, String)>) {
        self.rows.push(ResultRow { text: format!("{label} ({})", places.len()), kind: RowKind::File, target: places.first().map(|p| Target { path: path.clone(), line: p.0, col16: p.1, len16: p.2 }) });
        self.rows.extend(places.into_iter().map(|(line, col16, len16, text)| ResultRow { text: format!("{:>5}:{:<4} {}", line + 1, col16 + 1, text.trim()), kind: RowKind::Line, target: Some(Target { path: path.clone(), line, col16, len16 }) }));
    }

    pub fn text(&self) -> String {
        self.rows.iter().map(|r| r.text.as_str()).collect::<Vec<_>>().join("\n")
    }
}

impl Workbench {
    pub(super) fn results_panel(&self, t: &Theme, cx: &mut Context<Self>) -> Option<Div> {
        let r = &self.tools.results;
        if !r.open {
            return None;
        }
        let theme = *t;
        let header = div()
            .h(px(28.))
            .flex_none()
            .flex()
            .items_center()
            .gap_2()
            .px_2()
            .border_b_1()
            .border_color(hex(t.border))
            .text_size(px(12.))
            .text_color(hex(t.muted))
            .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().child(r.title.clone()))
            .child(button("results-copy", "Copy", t).on_click(cx.listener(|this, _, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(this.tools.results.text())))))
            .child(button("results-close", "×", t).on_click(cx.listener(|this, _, _, cx| {
                this.tools.results.open = false;
                cx.notify();
            })));
        let rows = uniform_list("results-rows", r.rows.len(), cx.processor(move |this, range: Range<usize>, _, cx| {
            let rows = &this.tools.results.rows;
            (range.start.min(rows.len())..range.end.min(rows.len()))
                .map(|i| {
                    let r = &rows[i];
                    let color = match r.kind {
                        RowKind::Error => theme.error,
                        RowKind::Meta => theme.muted,
                        RowKind::File => theme.accent,
                        RowKind::Header | RowKind::Line => theme.fg,
                    };
                    div()
                        .id(("result", i))
                        .debug_selector(|| format!("result-{i}"))
                        .h(px(18.))
                        .w_full()
                        .px_2()
                        .whitespace_nowrap()
                        .font(mono_font())
                        .text_size(px(12.))
                        .text_color(hex(color))
                        .child(r.text.clone())
                        .when_some(r.target.clone(), |d, to| d.cursor_pointer().hover(|s| s.bg(hex(theme.hover))).on_click(cx.listener(move |this, _, _, cx| this.open_at(to.path.clone(), to.line, to.col16, to.len16, cx))))
                })
                .collect::<Vec<_>>()
        }))
        .flex_1();
        Some(div().h(px(200.)).flex_none().flex().flex_col().bg(hex(t.bg)).border_t_1().border_color(hex(t.border)).child(header).child(rows))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_for_places_and_output() {
        let mut r = Results::default();
        r.start("References");
        r.file("/w/a.rs".into(), "a.rs".into(), vec![(2, 4, 3, "  let abc;".into())]);
        assert_eq!(r.text(), "a.rs (1)\n    3:5    let abc;");
        assert_eq!(r.rows[1].target, Some(Target { path: "/w/a.rs".into(), line: 2, col16: 4, len16: 3 }));
        assert_eq!(r.rows[0].target, r.rows[1].target);
        r.start("Output");
        r.print("a\r\n\tb\n\n", RowKind::Line);
        assert_eq!(r.text(), "a\n    b");
        (0..MAX_LINES).for_each(|i| r.print(&i.to_string(), RowKind::Line));
        assert_eq!((r.rows.len(), r.rows[0].text.as_str()), (MAX_LINES, "0"));
    }
}
