//! The bar above the text (FR-WS-009, FR-CODE-014): the folders and name of the file, then the symbols around the caret.
//! A folder or the name shows its place in the explorer; a symbol opens the list of all symbols.
use super::editor_element::hex;
use super::workbench::Workbench;
use crate::document::Document;
use crate::outline::{outline, Symbol};
use crate::theme::Theme;
use crate::workspace::{is_inside, relative};
use gpui::prelude::*;
use gpui::{div, px, Context, Div, SharedString, Stateful, Task};
use std::collections::HashMap;
use std::time::Duration;

/// Typing goes on before the symbols are looked for again; until then the last ones are shown.
const PAUSE: Duration = Duration::from_millis(500);
/// Longer texts have no symbols in the bar.
const MAX_CHARS: usize = 3_000_000;

struct Known {
    version: u64,
    language: String,
    symbols: Vec<Symbol>,
}

#[derive(Default)]
pub struct Crumbs {
    known: HashMap<u64, Known>,
    timer: Option<Task<()>>,
}

/// The symbols around a line (0-based), outermost first: going up, each one that stands further left.
fn chain(symbols: &[Symbol], line: usize) -> Vec<&Symbol> {
    let mut out: Vec<&Symbol> = vec![];
    for s in symbols.iter().rev().filter(|s| s.line <= line) {
        if out.last().is_none_or(|o| s.indent < o.indent) {
            out.push(s);
        }
    }
    out.reverse();
    out
}

/// The names in a path and the path up to each: from the open folder if the file is in it, else from the top.
fn steps(path: &str, root: Option<&str>) -> Vec<(String, String)> {
    let start = path.len() - root.filter(|r| is_inside(path, r)).map_or(path, |r| relative(path, r)).len();
    let mut out = vec![];
    let mut from = start;
    for (i, c) in path.char_indices().skip_while(|(i, _)| *i < start).chain([(path.len(), '/')]) {
        // on Linux and macOS a name can hold a backslash
        if c == '/' || (c == '\\' && cfg!(windows)) {
            if i > from {
                out.push((path[from..i].to_string(), path[..i].to_string()));
            }
            from = i + c.len_utf8();
        }
    }
    out
}

fn symbols_of(d: &Document) -> Known {
    let symbols = if d.model.len_chars() > MAX_CHARS { vec![] } else { outline(&d.model.text(), &d.mode.id) };
    Known { version: d.model.version(), language: d.mode.id.to_string(), symbols }
}

impl Workbench {
    fn crumbs_on(&self) -> bool {
        self.ed.settings["breadcrumbs.enabled"] != false
    }

    /// Before every frame: the symbols of the documents on screen.
    pub(super) fn crumbs_sync(&mut self, cx: &mut Context<Self>) {
        if !self.crumbs_on() {
            return;
        }
        let state = &self.state;
        let crumbs = &mut self.ed.crumbs;
        crumbs.known.retain(|id, _| state.index_of(*id).is_some());
        let mut late = false;
        for (d, _) in (0..state.groups.list.len()).filter_map(|g| state.shown_in(g)) {
            match crumbs.known.get(&d.id) {
                Some(k) if k.language == *d.doc.mode.id => late |= k.version != d.doc.model.version(),
                _ => {
                    crumbs.known.insert(d.id, symbols_of(&d.doc));
                }
            }
        }
        if late && crumbs.timer.is_none() {
            crumbs.timer = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(PAUSE).await;
                let _ = this.update(cx, |w, cx| {
                    w.ed.crumbs.timer = None;
                    let (state, known) = (&w.state, &mut w.ed.crumbs.known);
                    for (id, k) in known.iter_mut() {
                        if let Some(d) = state.index_of(*id).map(|i| &state.docs[i].doc).filter(|d| d.model.version() != k.version) {
                            *k = symbols_of(d);
                        }
                    }
                    cx.notify();
                });
            }));
        }
    }

    /// The names of the bar over a group: folders and file with their paths, and the symbols.
    fn crumbs_in(&self, group: usize) -> Option<(Vec<(String, Option<String>)>, Vec<&Symbol>)> {
        let (d, view) = self.state.shown_in(group).filter(|_| self.crumbs_on())?;
        let names = match &d.doc.path {
            Some(p) => steps(&p.to_string_lossy(), self.state.explorer.root.as_deref()).into_iter().map(|(n, p)| (n, Some(p))).collect(),
            None => vec![(d.doc.title(), None)],
        };
        let line = d.doc.model.line_col(view.primary.head.min(d.doc.model.len_chars())).0;
        Some((names, self.ed.crumbs.known.get(&d.id).map(|k| chain(&k.symbols, line)).unwrap_or_default()))
    }

    /// The bar over the active document as text, for tests.
    pub fn crumbs_text(&self) -> Option<String> {
        let (names, symbols) = self.crumbs_in(self.state.groups.focused)?;
        Some(names.into_iter().map(|n| n.0).chain(symbols.into_iter().map(|s| s.name.clone())).collect::<Vec<_>>().join("›"))
    }

    pub(super) fn crumbs_bar(&self, group: usize, t: &Theme, cx: &mut Context<Self>) -> Option<Div> {
        let (names, symbols) = self.crumbs_in(group)?;
        let muted = hex(t.muted);
        let item = |kind: &'static str, i: usize, name: &str| -> Stateful<Div> {
            let selector = format!("crumb-{name}");
            div().id(SharedString::from(format!("crumb-{kind}-{group}-{i}"))).debug_selector(move || selector).flex_none().cursor_pointer().hover(|s| s.text_color(hex(t.fg)).underline()).child(name.to_string())
        };
        let gap = || div().flex_none().text_color(muted).child("›");
        let last = names.len() - 1;
        // when there is not enough room, the folders give way and not the name or the symbols
        let mut folders = div().flex().items_center().gap_1().min_w_0().overflow_hidden();
        let mut rest = div().flex().items_center().gap_1().flex_none();
        for (i, (name, path)) in names.into_iter().enumerate() {
            let el = item("name", i, &name).on_click(cx.listener(move |w, _, _, cx| {
                w.enter_group(group);
                if let Some(p) = &path {
                    w.reveal_in_explorer(p.clone(), i < last, cx);
                }
            }));
            if i < last {
                folders = folders.child(el).child(gap());
            } else {
                rest = rest.child(el.text_color(hex(t.fg)));
            }
        }
        for (i, s) in symbols.into_iter().enumerate() {
            rest = rest.child(gap()).child(item("symbol", i, &s.name).text_color(hex(t.accent)).on_click(cx.listener(move |w, _, _, cx| {
                w.enter_group(group);
                w.go_to_symbol(cx);
            })));
        }
        Some(div().h(px(22.)).flex_none().flex().items_center().gap_1().px_3().overflow_hidden().whitespace_nowrap().text_size(px(12.)).text_color(muted).bg(hex(t.bg)).border_b_1().border_color(hex(t.border)).child(folders).child(rest))
    }
}

#[cfg(test)]
mod chain_tests {
    use super::*;

    #[test]
    fn the_symbols_around_a_line() {
        let s = |name: &str, line, indent| Symbol { name: name.into(), kind: "x", line, indent };
        let all = [s("A", 0, 0), s("m1", 2, 2), s("B", 7, 0), s("m2", 9, 2), s("inner", 11, 4)];
        let at = |line| chain(&all, line).into_iter().map(|s| s.name.as_str()).collect::<Vec<_>>();
        assert_eq!((at(12), at(4), at(0)), (vec!["B", "m2", "inner"], vec!["A", "m1"], vec!["A"]));
        assert!(chain(&all[1..], 1).is_empty());
    }

    #[test]
    fn the_steps_of_a_path() {
        let pairs = |p, r| steps(p, r).into_iter().map(|(n, p)| format!("{n}={p}")).collect::<Vec<_>>();
        assert_eq!(pairs("/w/src/é/a.rs", Some("/w")), ["src=/w/src", "é=/w/src/é", "a.rs=/w/src/é/a.rs"]);
        assert_eq!(pairs("/x/a.rs", Some("/w")), ["x=/x", "a.rs=/x/a.rs"]);
        assert_eq!(pairs("/x/a.rs", None).len(), 2);
        if cfg!(windows) {
            assert_eq!(pairs(r"C:\w\src\a.rs", Some(r"C:\w")), [r"src=C:\w\src", r"a.rs=C:\w\src\a.rs"]);
        }
    }
}

#[cfg(all(test, feature = "test-support"))]
#[path = "breadcrumbs_tests.rs"]
mod tests;
