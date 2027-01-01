//! Find in Files side bar view, Go to File overlay, and opening a file at a position. State lives in
//! [`crate::search::SearchState`] and [`crate::quick_open::QuickOpen`]; this file draws them and runs the service calls
//! (`search:start`, `search:cancel`, `search:files`, `fs:read`, `fs:write`).
use super::editor_element::hex;
use super::workbench::{apply_settings, button, field_view, load_document, Workbench};
use crate::document::{parse_write, SaveAnswer};
use crate::editor::Selection;
use crate::fields::Act;
use crate::quick_open::relative;
use crate::search::{char_col, plan_file, FilePlan, SearchField, SearchRow};
use crate::state::{FindToggle, Focus, SideView};
use crate::theme::Theme;
use gpui::prelude::*;
use gpui::{div, px, svg, uniform_list, Context, Div, HighlightStyle, MouseButton, PromptLevel, SharedString, Stateful, StyledText, Window};
use serde_json::{json, Value};
use std::ops::Range;
use std::path::{Path, PathBuf};

impl Workbench {
    /// Show the Find in Files view with the query field focused, seeded from a one-line selection.
    pub fn show_search(&mut self, replace: bool, window: &mut Window, cx: &mut Context<Self>) {
        let seed = self.state.doc().map(|d| d.doc.model.slice(d.doc.model.primary().range())).filter(|s| !s.is_empty() && !s.contains('\n'));
        if let Some(s) = seed {
            self.state.search.query = crate::editor::EditorModel::new(&s);
        }
        self.state.search.query.select_all();
        self.state.sidebar = true;
        self.state.side_view = SideView::Search;
        self.state.focus = Focus::Search(if replace { SearchField::Replace } else { SearchField::Query });
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    pub fn run_act(&mut self, act: Act, cx: &mut Context<Self>) {
        match act {
            Act::StartSearch => self.start_search(cx),
            Act::OpenChosen => {
                if let Some(p) = self.state.quick_open.chosen() {
                    self.open_path(PathBuf::from(p), cx);
                }
            }
            Act::AddWatch => self.debug_add_watch(cx),
            Act::Evaluate => self.debug_evaluate(cx),
            Act::AddFunctionBreakpoint => self.debug_add_function_breakpoint(cx),
        }
        cx.notify();
    }

    pub fn start_search(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.state.explorer.root.clone() else {
            self.state.search.error = Some("Open a folder to search in its files.".into());
            cx.notify();
            return;
        };
        let Some(args) = self.state.search.start_args(&root) else { return };
        let (generation, old) = self.state.search.begin();
        if let Some(id) = old {
            drop(self.services.call("search:cancel", vec![json!(id)]));
        }
        let svc = self.services.clone();
        cx.spawn(async move |this, cx| {
            let answer = svc.call("search:start", vec![args]).await.and_then(|v| v.as_u64().ok_or_else(|| "The search service returned no id".to_string()));
            let _ = this.update(cx, |this, cx| {
                if let Some(id) = this.state.search.started(generation, answer) {
                    drop(this.services.call("search:cancel", vec![json!(id)]));
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn cancel_search(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.state.search.cancel() {
            drop(self.services.call("search:cancel", vec![json!(id)]));
        }
        cx.notify();
    }

    pub(super) fn on_search_event(&mut self, payload: &Value, cx: &mut Context<Self>) {
        if self.state.search.on_event(payload) {
            cx.notify();
        }
    }

    /// Replace every match of the last search, after asking. Open files change as one undo step each; the others are
    /// written through the file service with their encoding, BOM and line ending.
    pub fn search_replace_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let s = &self.state.search;
        if s.running.is_some() || s.pending {
            self.state.set_status("Wait for the search to finish (or cancel it) before replacing", true);
            cx.notify();
            return;
        }
        let Some(msg) = s.replace_prompt() else {
            self.state.set_status("Nothing to replace: run the search first", false);
            cx.notify();
            return;
        };
        let detail = "Open files are changed as undoable edits; save them afterwards. Other files are written with their encoding and line endings, and the previous version is kept in the Backups folder.";
        let answer = window.prompt(PromptLevel::Warning, &msg, Some(detail), &["Replace All", "Cancel"], cx);
        cx.spawn(async move |this, cx| {
            if answer.await == Ok(0) {
                let _ = this.update(cx, |this, cx| this.apply_replace_all(cx));
            }
        })
        .detach();
    }

    fn apply_replace_all(&mut self, cx: &mut Context<Self>) {
        let s = &self.state.search;
        let (query, with, opts) = (s.query.text(), s.replacement.text(), s.opts);
        let paths: Vec<String> = s.files.iter().map(|f| f.path.clone()).collect();
        let (mut changed, mut skipped, mut closed) = (0usize, 0usize, vec![]);
        for p in paths {
            let Some(i) = self.state.find_open_path(Path::new(&p)) else {
                closed.push(p);
                continue;
            };
            let d = &mut self.state.docs[i].doc;
            if d.model.read_only {
                skipped += 1;
                continue;
            }
            match d.model.replace_all(&query, &with, opts) {
                Ok(0) => {}
                Ok(_) => {
                    d.sync_syntax();
                    changed += 1;
                }
                Err(_) => skipped += 1,
            }
        }
        self.state.search.files.clear();
        self.state.search.total = 0;
        self.state.search.summary = Some("Replacing…".into());
        let svc = self.services.clone();
        cx.spawn(async move |this, cx| {
            for p in closed {
                let plan = svc.call("fs:read", vec![json!(p), json!({})]).await.and_then(|r| plan_file(&p, &r, &query, &with, opts));
                match plan {
                    Ok(FilePlan::Write(args, _)) => match svc.call("fs:write", args).await.as_ref().map(parse_write) {
                        Ok(SaveAnswer::Saved) => changed += 1,
                        _ => skipped += 1,
                    },
                    Ok(FilePlan::Unchanged) => {}
                    Ok(FilePlan::Skip) | Err(_) => skipped += 1,
                }
            }
            let _ = this.update(cx, |this, cx| {
                let mut msg = format!("Replaced in {changed} file{}", if changed == 1 { "" } else { "s" });
                if skipped > 0 {
                    msg.push_str(&format!("; {skipped} skipped (read-only, binary, lossy encoding or write error)"));
                }
                this.state.search.summary = Some(msg.clone());
                this.state.set_status(msg, skipped > 0);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Open `path` (or switch to its tab) and select `len16` UTF-16 units at a 0-based line and UTF-16 column.
    pub fn open_at(&mut self, path: PathBuf, line: usize, col16: usize, len16: usize, cx: &mut Context<Self>) {
        // ---- Navigate Back, and files in the large file viewer (ui::navigate, ui::large_view)
        self.remember_place();
        if self.large_view_of(&path, cx) {
            return self.open_large(path, Some(line as u64 + 1), cx);
        }
        // a document that was never saved goes by its title
        let untitled = || self.state.docs.iter().position(|d| d.doc.path.is_none() && path.to_str() == Some(&d.doc.title()));
        if let Some(i) = self.state.find_open_path(&path).or_else(untitled) {
            self.state.activate(i);
            self.select_at(line, col16, len16);
            cx.notify();
            return;
        }
        let svc = self.services.clone();
        cx.spawn(async move |this, cx| {
            let loaded = load_document(&svc, path).await;
            let _ = this.update(cx, |this, cx| {
                match loaded {
                    Ok(mut doc) => {
                        apply_settings(&this.services, &mut doc);
                        this.state.add(doc);
                        this.watch_open_files();
                        this.select_at(line, col16, len16);
                    }
                    Err(e) => this.state.set_status(e, true),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn select_at(&mut self, line: usize, col16: usize, len16: usize) {
        let Some(d) = self.state.doc_mut() else { return };
        let m = &mut d.doc.model;
        let line = line.min(m.line_count().saturating_sub(1));
        let text = m.line(line);
        let (a, b) = (char_col(&text, col16), char_col(&text, col16 + len16));
        let (start, end) = (m.pos(line, a), m.pos(line, b));
        m.set_selections(vec![Selection::new(start, end)], 0);
        // ---- a folded region around the result is opened first, then rows can be counted (crate::view)
        self.state.settle_carets(None);
        let rows = self.state.viewport_lines;
        self.state.doc_mut().into_iter().for_each(|d| d.center_line(line, rows));
        self.state.reveal_caret();
    }

    pub fn open_quick_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.state.open_quick_open();
        window.focus(&self.focus_handle, cx);
        if let Some(root) = self.state.quick_open.root.clone() {
            let svc = self.services.clone();
            cx.spawn(async move |this, cx| {
                let listed = svc.call("search:files", vec![json!(root)]).await;
                let _ = this.update(cx, |this, cx| {
                    match listed {
                        Ok(v) => {
                            let files = v["files"].as_array().into_iter().flatten().filter_map(|f| f.as_str().map(String::from)).collect();
                            this.state.quick_open.set_files(files, v["truncated"] == true);
                        }
                        Err(e) => {
                            this.state.quick_open.loading = false;
                            this.state.set_status(e, true);
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
        }
        cx.notify();
    }

    // ---- drawing

    fn search_field(&self, id: &'static str, f: SearchField, placeholder: &str, t: &Theme, cx: &mut Context<Self>) -> Stateful<Div> {
        field_view(self.state.search.field(f), self.state.focus == Focus::Search(f), placeholder, t).id(id).flex_1().min_w_0().on_click(cx.listener(move |this, _, w, cx| {
            this.state.focus = Focus::Search(f);
            w.focus(&this.focus_handle, cx);
            cx.notify();
        }))
    }

    pub(super) fn search_panel(&self, t: &Theme, cx: &mut Context<Self>) -> Div {
        let s = &self.state.search;
        let fields = [
            self.search_field("search-query", SearchField::Query, "Search", t, cx),
            self.search_field("search-replace", SearchField::Replace, "Replace", t, cx),
            self.search_field("search-include", SearchField::Include, "e.g. *.rs, src/**", t, cx),
            self.search_field("search-exclude", SearchField::Exclude, "e.g. target/**", t, cx),
        ];
        let [query, replace, include, exclude] = fields;
        let toggle = |id: &'static str, label: &'static str, on: bool, which: FindToggle| {
            div()
                .id(id)
                .debug_selector(|| id.into())
                .px_1()
                .h(px(20.))
                .flex()
                .items_center()
                .rounded_sm()
                .text_size(px(11.))
                .border_1()
                .border_color(if on { hex(t.accent) } else { hex(t.input_bg) })
                .bg(if on { hex(t.hover) } else { hex(t.input_bg) })
                .cursor_pointer()
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    let o = &mut this.state.search.opts;
                    match which {
                        FindToggle::Case => o.case_sensitive = !o.case_sensitive,
                        FindToggle::Word => o.whole_word = !o.whole_word,
                        FindToggle::Regex => o.regex = !o.regex,
                    }
                    cx.notify();
                }))
        };
        let busy = s.running.is_some() || s.pending;
        let header = div()
            .h(px(32.))
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .px_3()
            .text_size(px(11.))
            .text_color(hex(t.muted))
            .child("SEARCH")
            .child(if busy {
                button("search-cancel", "Cancel", t).on_click(cx.listener(|this, _, _, cx| this.cancel_search(cx)))
            } else {
                button("search-run", "Search", t).on_click(cx.listener(|this, _, _, cx| this.start_search(cx)))
            });
        let row = || div().flex().items_center().gap_1().px_2();
        let label = |text: &'static str| div().px_2().pt_1().text_size(px(11.)).text_color(hex(t.muted)).child(text);
        let mut panel = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap_1()
            .child(header)
            .child(row().child(query).child(toggle("search-case", "Aa", s.opts.case_sensitive, FindToggle::Case)).child(toggle("search-word", "ab|", s.opts.whole_word, FindToggle::Word)).child(toggle("search-regex", ".*", s.opts.regex, FindToggle::Regex)))
            .child(row().child(replace).child(button("search-replace-all", "Replace All", t).on_click(cx.listener(|this, _, w, cx| this.search_replace_all(w, cx)))))
            .child(label("files to include"))
            .child(row().child(include))
            .child(label("files to exclude"))
            .child(row().child(exclude));
        if let Some(e) = &s.error {
            panel = panel.child(div().px_3().py_1().text_size(px(12.)).text_color(hex(t.error)).child(e.clone()));
        } else if let Some(m) = &s.summary {
            panel = panel.child(div().id("search-summary").px_3().py_1().text_size(px(12.)).text_color(hex(t.muted)).child(m.clone()));
        }
        let rows = s.rows();
        let theme = *t;
        panel.child(
            uniform_list("search-results", rows.len(), cx.processor(move |this, range: Range<usize>, _w, cx| {
                let rows = this.state.search.rows();
                rows[range.start.min(rows.len())..range.end.min(rows.len())].iter().enumerate().map(|(k, r)| this.search_row(range.start + k, *r, &theme, cx)).collect::<Vec<_>>()
            }))
            .flex_1(),
        )
    }

    fn search_row(&self, ix: usize, row: SearchRow, t: &Theme, cx: &mut Context<Self>) -> Stateful<Div> {
        let base = div().id(("search-row", ix)).debug_selector(|| format!("search-row-{ix}")).h(px(22.)).w_full().flex().items_center().gap_1().text_size(px(12.)).whitespace_nowrap().overflow_hidden().cursor_pointer().hover(|s| s.bg(hex(t.hover)));
        let s = &self.state.search;
        match row {
            SearchRow::File(i) => {
                let f = &s.files[i];
                let rel = relative(self.state.explorer.root.as_deref(), &f.path);
                let (dir, name) = rel.rsplit_once('/').map_or((String::new(), rel.clone()), |(d, n)| (d.to_string(), n.to_string()));
                base.pl_2()
                    .child(svg().path(if f.collapsed { "icons/chevron-right.svg" } else { "icons/chevron-down.svg" }).size(px(14.)).flex_none().text_color(hex(t.muted)))
                    .child(svg().path("icons/file.svg").size(px(14.)).flex_none().text_color(hex(t.muted)))
                    .child(div().text_color(hex(t.fg)).child(SharedString::from(name)))
                    .child(div().flex_1().min_w_0().overflow_hidden().text_color(hex(t.muted)).text_size(px(11.)).child(SharedString::from(dir)))
                    .child(div().flex_none().px_1().mr_2().rounded_sm().bg(hex(t.input_bg)).text_size(px(10.)).child(f.hits.len().to_string()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.state.search.toggle_collapsed(i);
                        cx.notify();
                    }))
            }
            SearchRow::Hit(i, k) => {
                let h = &s.files[i].hits[k];
                let (before, hit, after) = h.parts();
                let mark = HighlightStyle { color: Some(hex(t.fg)), background_color: Some(hex(t.find_match)), ..Default::default() };
                let (path, line, col, len) = (PathBuf::from(&s.files[i].path), h.line.saturating_sub(1), h.column.saturating_sub(1), h.length);
                base.pl(px(40.))
                    .text_color(hex(t.muted))
                    // one piece of text, so nothing comes between the match and the letters beside it
                    .child(StyledText::new(format!("{before}{hit}{after}")).with_highlights([(before.len()..before.len() + hit.len(), mark)]))
                    .on_click(cx.listener(move |this, _, _, cx| this.open_at(path.clone(), line, col, len, cx)))
            }
        }
    }

    pub(super) fn quick_open_overlay(&self, t: &Theme, cx: &mut Context<Self>) -> Div {
        let q = &self.state.quick_open;
        const VISIBLE: usize = 12;
        let start = q.selected.saturating_sub(VISIBLE - 1);
        let rows = q.items.iter().enumerate().skip(start).take(VISIBLE).map(|(k, &i)| {
            let rel = q.rel(i);
            let (dir, name) = rel.rsplit_once('/').map_or((String::new(), rel.clone()), |(d, n)| (d.to_string(), n.to_string()));
            div()
                .id(("quick-open-item", i))
                .h(px(26.))
                .px_3()
                .flex()
                .items_center()
                .gap_2()
                .rounded_sm()
                .whitespace_nowrap()
                .overflow_hidden()
                .when(k == q.selected, |s| s.bg(hex(t.selection)))
                .hover(|s| s.bg(hex(t.hover)))
                .child(svg().path("icons/file.svg").size(px(14.)).flex_none().text_color(hex(t.muted)))
                .child(div().text_color(hex(t.fg)).child(SharedString::from(name)))
                .child(div().text_size(px(11.)).text_color(hex(if k == q.selected { t.on_selection(t.muted) } else { t.muted })).child(SharedString::from(dir)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.state.quick_open.selected = k;
                    this.state.close_quick_open();
                    this.run_act(Act::OpenChosen, cx);
                }))
        });
        let note = if q.loading {
            Some("Listing files…".to_string())
        } else if q.items.is_empty() {
            Some(if q.root.is_none() && q.files.is_empty() { "Open a folder to search its files".into() } else { "No matching files".into() })
        } else {
            q.truncated.then(|| "Only the first 50,000 files are listed".into())
        };
        let panel = div()
            .id("quick-open")
            .w(px(600.))
            .mt(px(48.))
            .p_2()
            .flex()
            .flex_col()
            .gap_1()
            .bg(hex(t.sidebar_bg))
            .border_1()
            .border_color(hex(t.border))
            .rounded_md()
            .shadow_lg()
            .text_size(px(13.))
            .child(field_view(&q.query, true, "Search files by name", t))
            .children(rows)
            .when_some(note, |s, n| s.child(div().px_3().py_1().text_color(hex(t.muted)).child(n)))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .justify_center()
            .items_start()
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                this.state.close_quick_open();
                cx.notify();
            }))
            .child(panel)
    }
}

#[cfg(all(test, feature = "test-support"))]
#[path = "search_view_tests.rs"]
mod tests;
