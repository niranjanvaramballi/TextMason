//! Finding one's way: go to a line or symbol, back and forward, the last edit, and bookmarks.
use super::flow::Flow;
use super::quick_pick::PickItem;
use super::workbench::Workbench;
use crate::editor::Selection;
use gpui::{ClipboardItem, Context};
use regex::RegexBuilder;
use std::path::PathBuf;

const MAX_PLACES: usize = 100;

#[derive(Clone, Debug, PartialEq)]
struct Place {
    doc: u64,
    path: Option<PathBuf>,
    /// Character position, which stays valid enough while the text is edited elsewhere.
    pos: usize,
    line: usize,
}

#[derive(Default)]
pub struct Places {
    back: Vec<Place>,
    forward: Vec<Place>,
}

/// "120", "120:5", "120,5"
pub fn parse_line_col(text: &str) -> Option<(usize, usize)> {
    let mut n = text.trim().split([':', ',', ' ']).filter(|p| !p.is_empty()).map(|p| p.parse::<usize>().ok());
    let line = n.next()??;
    (line > 0).then_some((line, n.next().flatten().unwrap_or(1).max(1)))
}

impl Workbench {
    // ---- going to places

    /// Put the caret at a 0-based line and character column, with the line in the middle of the window.
    pub fn go_to(&mut self, line: usize, col: usize, cx: &mut Context<Self>) {
        let rows = self.state.viewport_lines;
        if let Some(d) = self.state.doc_mut() {
            let pos = d.doc.model.pos(line, col);
            d.doc.model.set_caret(pos);
        }
        self.state.settle_carets(None);
        if let Some(d) = self.state.doc_mut() {
            let line = line.min(d.doc.model.line_count() - 1);
            d.center_line(line, rows);
        }
        self.state.reveal_caret();
        self.state.focus = crate::state::Focus::Editor;
        cx.notify();
    }

    fn here(&self) -> Option<Place> {
        let d = self.state.doc()?;
        let pos = d.doc.model.primary().head;
        Some(Place { doc: d.id, path: d.doc.path.clone(), pos, line: d.doc.model.line_col(pos).0 })
    }

    /// Remember where the caret is before it jumps away.
    pub fn remember_place(&mut self) {
        let Some(p) = self.here() else { return };
        let places = &mut self.ed.places;
        if places.back.last().is_some_and(|l| l.doc == p.doc && l.line.abs_diff(p.line) < 3) {
            return;
        }
        places.back.push(p);
        places.forward.clear();
        if places.back.len() > MAX_PLACES {
            places.back.remove(0);
        }
    }

    pub fn navigate(&mut self, forward: bool, cx: &mut Context<Self>) {
        let here = self.here();
        let places = &mut self.ed.places;
        let (from, to) = if forward { (&mut places.forward, &mut places.back) } else { (&mut places.back, &mut places.forward) };
        let Some(p) = from.pop() else { return };
        to.extend(here);
        if let Some(i) = self.state.index_of(p.doc).or_else(|| p.path.as_ref().and_then(|x| self.state.find_open_path(x))) {
            self.state.activate(i);
            self.show_position(p.pos, cx);
        } else if let Some(path) = p.path {
            self.open_at(path, p.line, 0, 0, cx);
        }
    }

    fn show_position(&mut self, pos: usize, cx: &mut Context<Self>) {
        if let Some((l, c)) = self.state.doc().map(|d| d.doc.model.line_col(pos)) {
            self.go_to(l, c, cx);
        }
    }

    pub fn go_to_last_edit(&mut self, cx: &mut Context<Self>) {
        if let Some(pos) = self.state.doc().and_then(|d| d.doc.last_edit) {
            self.show_position(pos, cx);
        }
    }

    pub fn go_to_line(&mut self, cx: &mut Context<Self>) {
        // ---- the large file viewer has its own lines (ui::large_view)
        if let Some(large) = self.front::<super::large_view::LargeView>() {
            return large.update(cx, |l, cx| l.focus_line_field(cx));
        }
        let Some(n) = self.state.doc().map(|d| d.doc.model.line_count()) else { return };
        self.flow(cx, move |f| async move {
            let (line, col) = parse_line_col(&f.input(format!("Go to line[:column] (1–{n})"), "").await?)?;
            f.update(|w, cx| {
                w.remember_place();
                w.go_to(line - 1, col - 1, cx);
            })
        });
    }

    pub fn go_to_symbol(&mut self, cx: &mut Context<Self>) {
        if self.state.doc().is_none() {
            return;
        }
        let answer = self.document_symbols(cx);
        self.flow(cx, |f| async move {
            // what the language server knows, else what the patterns for the language find
            let known = answer.await.ok().flatten().filter(|s| !s.is_empty());
            let rows = f.update(|w, _| known.map_or_else(|| w.own_symbols(), |s| w.rows_of(s)))?;
            if rows.is_empty() {
                f.note("No symbols found in this file.");
                return None;
            }
            let items = rows.iter().enumerate().map(|(i, s)| PickItem::new(s.name.clone(), format!("{} · line {}", s.kind, s.line + 1), i as u64)).collect();
            let at = f.pick("Go to symbol", items).await?.value.as_u64()? as usize;
            f.update(|w, cx| {
                w.remember_place();
                w.go_to(rows[at].line, rows[at].col, cx);
            })
        });
    }

    /// The documents by when they were last in front.
    pub fn switch_document(&mut self, back: bool, cx: &mut Context<Self>) {
        self.state.settle_groups();
        let mut ids = self.state.groups.recent.clone();
        ids.extend(self.state.docs.iter().map(|d| d.id).filter(|id| !self.state.groups.recent.contains(id)).collect::<Vec<_>>());
        if ids.len() > 1 {
            // the first choice is the one to switch to, the active document comes last
            ids.rotate_left(1);
            if back {
                ids[..].reverse();
                ids.rotate_left(1);
            }
        }
        let items: Vec<PickItem> = ids
            .iter()
            .filter_map(|id| self.state.docs.get(self.state.index_of(*id)?))
            .map(|d| PickItem::new(format!("{}{}", if d.doc.is_dirty() { "● " } else { "" }, d.doc.title()), d.doc.path.as_ref().map_or(String::new(), |p| p.to_string_lossy().into_owned()), d.id))
            .collect();
        if items.is_empty() {
            return;
        }
        self.flow(cx, |f| async move {
            let id = f.pick("Switch to document", items).await?.value.as_u64()?;
            f.update(|w, _| {
                if let Some(i) = w.state.index_of(id) {
                    w.state.activate(i);
                }
            })
        });
    }

    // ---- bookmarks

    pub fn toggle_bookmarks(&mut self, cx: &mut Context<Self>) {
        let Some(d) = self.state.doc_mut() else { return };
        let mut lines: Vec<usize> = d.doc.model.selections().iter().map(|s| d.doc.model.line_col(s.head).0).collect();
        lines.dedup();
        lines.into_iter().for_each(|l| d.doc.toggle_bookmark(l));
        cx.notify();
    }

    pub fn step_bookmark(&mut self, forward: bool, cx: &mut Context<Self>) {
        let Some(d) = self.state.doc() else { return };
        let here = d.doc.model.line_col(d.doc.model.primary().head).0;
        let b = &d.doc.bookmarks;
        let next = if forward { b.iter().find(|l| **l > here).or(b.first()) } else { b.iter().rev().find(|l| **l < here).or(b.last()) };
        match next.copied() {
            Some(l) => self.go_to(l, 0, cx),
            None => self.report("No bookmarks", false, cx),
        }
    }

    pub fn clear_bookmarks(&mut self, cx: &mut Context<Self>) {
        self.state.doc_mut().into_iter().for_each(|d| d.doc.bookmarks.clear());
        cx.notify();
    }

    pub fn invert_bookmarks(&mut self, cx: &mut Context<Self>) {
        if let Some(d) = self.state.doc_mut() {
            let old = std::mem::take(&mut d.doc.bookmarks);
            d.doc.bookmarks = (0..d.doc.model.line_count()).filter(|l| old.binary_search(l).is_err()).collect();
        }
        cx.notify();
    }

    pub fn bookmark_matching(&mut self, cx: &mut Context<Self>) {
        if self.state.doc().is_none() {
            return;
        }
        self.flow(cx, |f| async move {
            let q = f.input("Bookmark lines matching a regular expression (text:… for plain text)", "").await?;
            f.update(|w, cx| w.mark_matching(&q, cx))
        });
    }

    fn mark_matching(&mut self, query: &str, cx: &mut Context<Self>) {
        let (pattern, plain) = query.strip_prefix("text:").map_or((query.to_string(), false), |t| (regex::escape(t), true));
        let re = match RegexBuilder::new(&pattern).case_insensitive(plain).build() {
            Ok(re) => re,
            Err(e) => return self.report(format!("Invalid regular expression: {}", e.to_string().lines().last().unwrap_or("")), true, cx),
        };
        let Some(d) = self.state.doc_mut() else { return };
        let hits: Vec<usize> = (0..d.doc.model.line_count()).filter(|l| re.is_match(&d.doc.model.line(*l))).collect();
        let n = hits.len();
        d.doc.add_bookmarks(hits);
        self.report(format!("Bookmarked {n} line{}", if n == 1 { "" } else { "s" }), false, cx);
    }

    /// Copy the bookmarked lines; returns how many there are.
    pub fn copy_bookmarked(&mut self, cx: &mut Context<Self>) -> usize {
        let Some(d) = self.state.doc() else { return 0 };
        let lines: Vec<String> = d.doc.bookmarks.iter().map(|l| d.doc.model.line(*l)).collect();
        if !lines.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(lines.join("\n")));
        }
        self.report(format!("Copied {} line{}", lines.len(), if lines.len() == 1 { "" } else { "s" }), false, cx);
        lines.len()
    }

    pub fn cut_bookmarked(&mut self, cx: &mut Context<Self>) {
        if self.copy_bookmarked(cx) > 0 {
            self.delete_bookmarked(false, cx);
        }
    }

    /// Delete the lines with a bookmark, or the ones without.
    pub fn delete_bookmarked(&mut self, unmarked: bool, cx: &mut Context<Self>) {
        let Some(d) = self.state.doc().filter(|d| unmarked || !d.doc.bookmarks.is_empty()) else { return };
        let marked = &d.doc.bookmarks;
        let lines: Vec<usize> = if unmarked { (0..d.doc.model.line_count()).filter(|l| marked.binary_search(l).is_err()).collect() } else { marked.clone() };
        let kept = marked.len();
        self.change(cx, |doc| {
            doc.model.remove_lines(&lines);
            doc.sync_syntax();
            if !doc.model.read_only {
                // what is left is exactly the lines that were marked, or none of them
                doc.bookmarks = if unmarked { (0..kept.min(doc.model.line_count())).collect() } else { vec![] };
            }
        });
        self.report(format!("Deleted {} line{}", lines.len(), if lines.len() == 1 { "" } else { "s" }), false, cx);
    }
}

impl crate::document::Document {
    pub fn toggle_bookmark(&mut self, line: usize) {
        match self.bookmarks.binary_search(&line) {
            Ok(i) => {
                self.bookmarks.remove(i);
            }
            Err(i) => self.bookmarks.insert(i, line),
        }
    }

    pub fn add_bookmarks(&mut self, lines: impl IntoIterator<Item = usize>) {
        self.bookmarks.extend(lines);
        self.bookmarks.sort_unstable();
        self.bookmarks.dedup();
    }
}

impl Flow {
    /// Go to a place and select `len` characters there.
    pub fn select(&self, id: u64, start: usize, len: usize) {
        self.update(|w, cx| {
            if let Some(i) = w.state.index_of(id) {
                w.remember_place();
                w.state.activate(i);
                w.show_position(start, cx);
                if let Some(d) = w.state.doc_mut() {
                    d.doc.model.set_selections(vec![Selection::new(start, start + len)], 0);
                }
            }
        });
    }
}

#[cfg(all(test, feature = "test-support"))]
#[path = "navigate_tests.rs"]
mod tests;
