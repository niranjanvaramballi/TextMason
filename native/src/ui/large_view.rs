//! The large file viewer: a file too big for memory, read a few lines at a time through the `large:*` channels while
//! its lines are counted in the background.
use super::changes_pane::size_text;
use super::diff_pane::bar;
use super::editor_element::{hex, mono_font};
use super::features::action_button;
use super::files::group_digits;
use super::panes;
use super::results_view::RowKind;
use super::text_field::{FieldEvent, TextField};
use super::text_input::{field_keys, FieldKey};
use super::workbench::Workbench;
use crate::editor::Motion;
use crate::services::Services;
use crate::state::EditCmd;
use gpui::prelude::*;
use gpui::{canvas, div, px, App, Context, Entity, FocusHandle, Focusable, MouseButton, MouseDownEvent, ScrollEvent, Subscription, WeakEntity, Window};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;

const ROW: f32 = 20.0;
/// Lines fetched before and after the ones on screen, so that slow scrolling shows no gaps.
const MARGIN: u64 = 100;
const KEPT_LINES: usize = 20_000;
/// Longer lines are cut on screen.
const MAX_CHARS: usize = 2_000;

pub struct LargeView {
    wb: WeakEntity<Workbench>,
    services: Services,
    pub path: PathBuf,
    /// Id in the service, once it is open.
    pub doc: Option<u64>,
    size: u64,
    encoding: String,
    pub total: u64,
    pub indexed: bool,
    pub error: Option<String>,
    /// First line on screen and the current one, from 1.
    pub top: u64,
    pub current: u64,
    rows: u64,
    /// Where the lines begin on screen.
    body_top: gpui::Pixels,
    pub lines: HashMap<u64, String>,
    /// Goes up with every request; only the answer to the last one counts.
    asked: u64,
    fetching: Option<(u64, u64)>,
    search: Option<u64>,
    line_field: Entity<TextField>,
    find_field: Entity<TextField>,
    focus_handle: FocusHandle,
    _events: Vec<Subscription>,
}

impl LargeView {
    pub fn new(wb: WeakEntity<Workbench>, services: Services, path: PathBuf, at: Option<u64>, cx: &mut Context<Self>) -> Self {
        let field = |hint: &str, cols: usize, cx: &mut Context<Self>| {
            let theme = panes::theme(cx);
            cx.new(|cx| {
                let mut f = TextField::new(None, theme, cx);
                f.placeholder = hint.to_string().into();
                f.cols = cols;
                f
            })
        };
        let (line_field, find_field) = (field("Go to line", 12, cx), field("Search (Enter)", 28, cx));
        let events = vec![
            cx.subscribe(&line_field, |v: &mut Self, f, e: &FieldEvent, cx| {
                if let (FieldEvent::Submit, Some((line, _))) = (e, super::navigate::parse_line_col(&f.read(cx).text())) {
                    v.reveal(line as u64, cx);
                }
            }),
            cx.subscribe(&find_field, |v: &mut Self, f, e: &FieldEvent, cx| {
                if *e == FieldEvent::Submit {
                    let q = f.read(cx).text();
                    v.start_search(q, cx);
                }
            }),
        ];
        let (svc, file) = (services.clone(), path.to_string_lossy().into_owned());
        cx.spawn(async move |this, cx| {
            let opened = svc.call("large:open", vec![json!(file)]).await;
            let id = opened.as_ref().ok().and_then(|v| v["doc"].as_u64());
            // the tab was closed while the file was being opened
            if let (Err(_), Some(id)) = (this.update(cx, |v, cx| v.opened(opened, cx)), id) {
                drop(svc.call("large:close", vec![json!(id)]));
            }
        })
        .detach();
        Self {
            wb, services, path, doc: None, size: 0, encoding: String::new(), total: 1, indexed: false, error: None, top: 1, current: at.unwrap_or(1).max(1), rows: 30, body_top: px(0.), lines: HashMap::new(), asked: 0, fetching: None, search: None, line_field, find_field,
            focus_handle: cx.focus_handle(), _events: events,
        }
    }

    fn opened(&mut self, answer: tm_core::Res, cx: &mut Context<Self>) {
        match answer {
            Ok(v) if v["type"] != "error" => {
                self.doc = v["doc"].as_u64();
                self.size = v["size"].as_u64().unwrap_or(0);
                self.encoding = v["encoding"].as_str().unwrap_or_default().to_string();
                if !self.indexed {
                    self.total = v["estimatedLines"].as_u64().unwrap_or(1).max(1);
                }
                // counting may have ended before the id was known
                let early = self.wb.update(cx, |w, _| std::mem::take(&mut w.ed.large_events)).unwrap_or_default();
                for e in &early {
                    self.on_event(e, cx);
                }
                self.reveal(self.current, cx);
            }
            Ok(v) => self.error = Some(v["message"].as_str().unwrap_or("The file could not be opened").to_string()),
            Err(e) => self.error = Some(e),
        }
        cx.notify();
    }

    /// True when the event belongs to this file.
    pub fn on_event(&mut self, e: &Value, cx: &mut Context<Self>) -> bool {
        let id = e["id"].as_u64();
        if id.is_some() && id == self.search {
            if matches!(e["type"].as_str(), Some("done" | "error")) {
                self.search = None;
                self.found(e, cx);
            }
            return true;
        }
        if id.is_none() || id != self.doc {
            return false;
        }
        if e["type"] == "progress" || e["type"] == "indexed" {
            self.total = e["lines"].as_u64().unwrap_or(self.total).max(1);
            if e["type"] == "indexed" {
                self.indexed = true;
                // lines shown so far were guesses once they were past what had been counted
                self.lines.clear();
                self.scroll_to(self.top, cx);
            }
            cx.notify();
        }
        true
    }

    fn last_top(&self) -> u64 {
        (self.total + 1).saturating_sub(self.rows).max(1)
    }

    pub fn scroll_to(&mut self, line: u64, cx: &mut Context<Self>) {
        self.top = line.clamp(1, self.last_top());
        self.fetch(cx);
        cx.notify();
    }

    /// Make a line the current one, and scroll when it is not on screen.
    pub fn reveal(&mut self, line: u64, cx: &mut Context<Self>) {
        self.current = line.clamp(1, self.total);
        let top = if self.current < self.top || self.current >= self.top + self.rows { self.current.saturating_sub(self.rows / 3) } else { self.top };
        self.scroll_to(top, cx);
    }

    fn fetch(&mut self, cx: &mut Context<Self>) {
        let Some(doc) = self.doc else { return };
        let (from, to) = (self.top, (self.top + self.rows).min(self.total + 1));
        if (from..to).all(|l| self.lines.contains_key(&l)) || self.fetching.is_some_and(|(a, b)| a <= from && to <= b) {
            return;
        }
        let (start, end) = (from.saturating_sub(MARGIN).max(1), to + MARGIN);
        self.fetching = Some((start, end));
        self.asked += 1;
        let (svc, asked) = (self.services.clone(), self.asked);
        cx.spawn(async move |this, cx| {
            let answer = svc.call("large:lines", vec![json!(doc), json!(start), json!(end - start)]).await;
            let _ = this.update(cx, |v, cx| {
                if v.asked != asked {
                    return;
                }
                v.fetching = None;
                if let Ok(a) = answer {
                    if v.lines.len() > KEPT_LINES {
                        v.lines.clear();
                    }
                    let lines = a["lines"].as_array().into_iter().flatten().filter_map(Value::as_str);
                    v.lines.extend(lines.enumerate().map(|(i, l)| (start + i as u64, l.chars().take(MAX_CHARS).collect::<String>().replace('\t', "    "))));
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn start_search(&mut self, query: String, cx: &mut Context<Self>) {
        let Some(doc) = self.doc.filter(|_| !query.is_empty()) else { return };
        let name = self.name();
        let _ = self.wb.update(cx, |w, cx| {
            w.tools.results.start(format!("Searching “{query}” in {name}…"));
            cx.notify();
        });
        let svc = self.services.clone();
        cx.spawn(async move |this, cx| {
            let id = svc.call("large:search", vec![json!(doc), json!({ "query": query, "isRegex": false, "matchCase": false })]).await;
            let _ = this.update(cx, |v, _| v.search = id.ok().and_then(|i| i.as_u64()));
        })
        .detach();
    }

    fn found(&mut self, e: &Value, cx: &mut Context<Self>) {
        let hits: Vec<(u64, String)> = e["hits"].as_array().into_iter().flatten().filter_map(|h| Some((h["line"].as_u64()?, h["text"].as_str()?.to_string()))).collect();
        let first = hits.first().map(|h| h.0);
        let title = match e["message"].as_str() {
            Some(m) if e["type"] == "error" => format!("Search failed: {m}"),
            _ => format!("{} hit(s){} in {}", hits.len(), if e["truncated"] == true { " (first 1000)" } else { "" }, self.name()),
        };
        let (path, wb) = (self.path.clone(), self.wb.clone());
        // the workbench is handing out the event right now
        cx.defer(move |cx| {
            let _ = wb.update(cx, |w, cx| {
                w.tools.results.start(title);
                w.tools.results.rows.extend(hits.into_iter().map(|(line, text)| super::results_view::ResultRow {
                    text: format!("{line:>9}  {}", text.trim()),
                    kind: RowKind::Line,
                    target: Some(super::results_view::Target { path: path.clone(), line: line as usize - 1, col16: 0, len16: 0 }),
                }));
                cx.notify();
            });
        });
        if let Some(l) = first {
            self.reveal(l, cx);
        }
    }

    pub fn focus_line_field(&mut self, cx: &mut Context<Self>) {
        self.line_field.update(cx, |f, cx| f.focus_soon(cx));
    }

    fn name(&self) -> String {
        self.path.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned())
    }

    fn key(&mut self, key: FieldKey, _: &mut Window, cx: &mut Context<Self>) {
        let page = self.rows.saturating_sub(1).max(1);
        let FieldKey::Edit(EditCmd::Move(m, _)) = key else { return };
        let to = match m {
            Motion::Up => self.current.saturating_sub(1),
            Motion::Down => self.current + 1,
            Motion::PageUp(_) => self.current.saturating_sub(page),
            Motion::PageDown(_) => self.current + page,
            Motion::DocStart => 1,
            Motion::DocEnd => self.total,
            _ => return,
        };
        self.reveal(to, cx);
    }

    fn status(&self) -> String {
        let lines = group_digits(self.total);
        if self.doc.is_none() {
            return "Opening…".into();
        }
        format!("{} · {} · {}", size_text(self.size), self.encoding, if self.indexed { format!("{lines} lines") } else { format!("counting lines… {lines}") })
    }
}

impl Focusable for LargeView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for LargeView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = panes::theme(cx);
        for f in [&self.line_field, &self.find_field] {
            f.update(cx, |f, _| f.theme = t);
        }
        let head = bar(&t)
            .child("Large File Viewer")
            .child(div().px_2().text_color(hex(t.muted)).child(self.status()))
            .child(div().w(px(110.)).child(self.line_field.clone()))
            .child(div().w(px(230.)).debug_selector(|| "large-find".into()).child(self.find_field.clone()))
            .child(div().flex_1())
            .child(action_button("large-as-text", "Open as Text", false, &t).on_click(cx.listener(|v, _, _, cx| {
                let path = v.path.clone();
                let _ = v.wb.update(cx, |w, cx| w.open_large_as_text(path, cx));
            })));
        let root = div().id("large-view").track_focus(&self.focus_handle).flex_1().min_h_0().flex().flex_col().text_size(px(13.));
        if let Some(e) = &self.error {
            return root.child(head).child(div().p_3().text_color(hex(t.error)).child(format!("Cannot open: {e}")));
        }
        let digits = self.total.to_string().len().max(4) + 1;
        let rows = (self.top..(self.top + self.rows + 1).min(self.total + 1)).map(|i| {
            let number = format!("{:>digits$}  ", format!("{}{i}", if self.indexed { "" } else { "~" }));
            div()
                .h(px(ROW))
                .flex()
                .items_center()
                .whitespace_nowrap()
                .when(i == self.current, |d| d.bg(hex(t.line_highlight)))
                .child(div().flex_none().text_color(hex(t.gutter_fg)).child(number))
                .child(self.lines.get(&i).cloned().unwrap_or_default())
        });
        let me = cx.entity().downgrade();
        let measure = canvas(
            move |bounds, _, cx| {
                let rows = ((bounds.size.height / px(ROW)).floor() as u64).max(1);
                let _ = me.update(cx, |v, cx| {
                    v.body_top = bounds.top();
                    if v.rows != rows {
                        v.rows = rows;
                        v.scroll_to(v.top, cx);
                    }
                });
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();
        let body = div()
            .id("large-lines")
            .debug_selector(|| "large-lines".into())
            .relative()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .font(mono_font())
            .on_scroll(cx.listener(|v, e: &ScrollEvent, _, cx| {
                let rows = -(e.delta.pixel_delta(px(ROW)).y / px(ROW));
                let step = if rows.abs() < 1. { rows.signum() } else { rows.round() } as i64;
                v.scroll_to(v.top.saturating_add_signed(step), cx);
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(|v, e: &MouseDownEvent, w, cx| {
                w.focus(&v.focus_handle, cx);
                let row = ((e.position.y - v.body_top) / px(ROW)).max(0.) as u64;
                v.current = (v.top + row).min(v.total);
                cx.notify();
            }))
            .child(measure)
            .children(rows);
        // the slider's place says how far into the file the first line is
        let part = (self.top - 1) as f32 / (self.last_top() - 1).max(1) as f32;
        let slider = div()
            .id("large-slider")
            .w(px(12.))
            .flex_none()
            .h_full()
            .relative()
            .bg(hex(t.sidebar_bg))
            .child(div().absolute().left(px(2.)).w(px(8.)).h(px(28.)).rounded_sm().bg(hex(t.muted)).top(gpui::relative(part * 0.94)));
        field_keys(root, cx, Self::key).child(head).child(div().flex_1().min_h_0().flex().child(body).child(slider))
    }
}

impl Workbench {
    /// Files at least this big open in the viewer.
    pub(super) fn large_threshold(&self) -> u64 {
        self.ed.settings["files.largeFileThresholdMB"].as_u64().unwrap_or(32).max(1) << 20
    }

    pub fn open_large(&mut self, path: PathBuf, at: Option<u64>, cx: &mut Context<Self>) {
        if let Some((id, v)) = self.panes_of::<LargeView>().into_iter().find(|(_, v)| v.read(cx).path == path) {
            self.show_pane(id, cx);
            if let Some(l) = at {
                v.update(cx, |v, cx| v.reveal(l, cx));
            }
            return;
        }
        let (wb, svc) = (cx.entity().downgrade(), self.services.clone());
        let title = format!("{} [large]", path.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned()));
        let view = cx.new(|cx| LargeView::new(wb, svc.clone(), path, at, cx));
        cx.observe_release(&view, move |_, v, _| {
            if let Some(doc) = v.doc {
                drop(svc.call("large:close", vec![json!(doc)]));
            }
        })
        .detach();
        self.open_pane(title, view, cx);
    }

    /// Load the whole file into the editor all the same.
    fn open_large_as_text(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let ids: Vec<u64> = self.panes_of::<LargeView>().into_iter().filter(|(_, v)| v.read(cx).path == path).map(|(id, _)| id).collect();
        ids.into_iter().for_each(|id| self.drop_pane(id, cx));
        self.open_text(path, cx);
    }

    /// The viewer tab of a file, if it has one.
    pub(super) fn large_view_of(&self, path: &std::path::Path, cx: &App) -> bool {
        self.panes_of::<LargeView>().iter().any(|(_, v)| v.read(cx).path == path)
    }

    pub(super) fn on_large_event(&mut self, e: &Value, cx: &mut Context<Self>) {
        let mut taken = false;
        for (_, v) in self.panes_of::<LargeView>() {
            taken |= v.update(cx, |v, cx| v.on_event(e, cx));
        }
        // the end of counting can overtake the answer that carries the file's id
        if !taken && e["type"] == "indexed" {
            self.ed.large_events.push(e.clone());
            let extra = self.ed.large_events.len().saturating_sub(16);
            self.ed.large_events.drain(..extra);
        }
    }
}

#[cfg(all(test, feature = "test-support"))]
#[path = "large_tests.rs"]
mod tests;
