//! The commit graph: newest first, with a lane for every line of history. A click shows what a commit changed; the
//! right button (or the space bar) offers what can be done with it.
use super::diff_pane::{bar, tool};
use super::editor_element::{hex, mono_font};
use super::panes;
use super::quick_pick::PickItem;
use super::text_input::{field_keys, FieldKey};
use super::workbench::Workbench;
use crate::editor::Motion;
use crate::services::Services;
use crate::state::EditCmd;
use gpui::prelude::*;
use gpui::{canvas, div, point, px, quad, uniform_list, App, ClipboardItem, Context, FocusHandle, Focusable, FontWeight, KeyDownEvent, MouseButton, PathBuilder, ScrollStrategy, UniformListScrollHandle, WeakEntity, Window};
use serde_json::{json, Value};
use std::ops::Range;

const ROW: f32 = 24.0;
const LANE: f32 = 14.0;
const COLOURS: [u32; 8] = [0xe8743b, 0x3e9fe0, 0x6fc28b, 0xc678dd, 0xe6c25a, 0xf0605a, 0x56b6c2, 0xd19a66];

#[derive(Clone, Debug, PartialEq)]
pub struct Commit {
    pub hash: String,
    pub short: String,
    pub parent: String,
    pub refs: Vec<String>,
    pub author: String,
    pub date: String,
    pub subject: String,
    lane: usize,
    colour: usize,
    /// (from lane, from y, to lane, to y, colour); y goes from 0 to 1 over the row.
    segments: Vec<(f32, f32, f32, f32, usize)>,
}

pub fn parse(answer: &Value) -> (Vec<Commit>, usize) {
    let mut width = 1;
    let list = answer.as_array().into_iter().flatten();
    let commits = list
        .map(|c| {
            let s = |k: &str| c[k].as_str().unwrap_or_default().to_string();
            let n = |v: &Value| v.as_f64().unwrap_or(0.) as f32;
            width = width.max(c["width"].as_u64().unwrap_or(1) as usize);
            Commit {
                hash: s("hash"),
                short: s("short"),
                parent: c["parents"][0].as_str().unwrap_or_default().into(),
                refs: c["refs"].as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from).collect(),
                author: s("author"),
                date: s("date").chars().take(10).collect(),
                subject: s("subject"),
                lane: c["lane"].as_u64().unwrap_or(0) as usize,
                colour: c["colour"].as_u64().unwrap_or(0) as usize,
                segments: c["segments"].as_array().into_iter().flatten().map(|g| (n(&g[0]), n(&g[1]), n(&g[2]), n(&g[3]), g[4].as_u64().unwrap_or(0) as usize)).collect(),
            }
        })
        .collect();
    (commits, width)
}

pub struct GraphPane {
    wb: WeakEntity<Workbench>,
    services: Services,
    pub root: String,
    pub commits: Vec<Commit>,
    width: usize,
    pub all: bool,
    loaded: bool,
    error: Option<String>,
    selected: usize,
    /// Answers for an older request are dropped.
    generation: u64,
    scroll: UniformListScrollHandle,
    focus_handle: FocusHandle,
}

impl GraphPane {
    pub fn new(wb: WeakEntity<Workbench>, services: Services, root: String, cx: &mut Context<Self>) -> Self {
        let mut p = Self { wb, services, root, commits: vec![], width: 1, all: true, loaded: false, error: None, selected: 0, generation: 0, scroll: UniformListScrollHandle::new(), focus_handle: cx.focus_handle() };
        p.reload(cx);
        p
    }

    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.generation += 1;
        let generation = self.generation;
        let answer = self.services.call("git:op", vec![json!("graph"), json!(self.root), json!({ "max": 1000, "all": self.all })]);
        cx.spawn(async move |this, cx| {
            let r = answer.await;
            let _ = this.update(cx, |p, cx| {
                if p.generation != generation {
                    return;
                }
                p.loaded = true;
                match r {
                    Ok(v) => ((p.commits, p.width), p.error) = (parse(&v), None),
                    Err(e) => p.error = Some(crate::scm::refs::clean_error(&e)),
                }
                p.selected = p.selected.min(p.commits.len().saturating_sub(1));
                cx.notify();
            });
        })
        .detach();
    }

    fn tell(&self, cx: &mut Context<Self>, f: impl FnOnce(&mut Workbench, &mut Context<Workbench>) + 'static) {
        let wb = self.wb.clone();
        // the workbench may be drawing this view right now
        cx.defer(move |cx| {
            let _ = wb.update(cx, f);
        });
    }

    fn show(&mut self, i: usize, cx: &mut Context<Self>) {
        self.selected = i;
        if let Some(c) = self.commits.get(i).cloned() {
            self.tell(cx, move |w, cx| w.git_show_commit(c.hash, c.parent, c.subject, cx));
        }
        cx.notify();
    }

    /// What can be done with a commit.
    pub fn menu(&mut self, i: usize, cx: &mut Context<Self>) {
        self.selected = i;
        cx.notify();
        let Some(c) = self.commits.get(i).cloned() else { return };
        self.tell(cx, move |w, cx| {
            let entries = ["Show Changes", "Checkout (Detached)", "Create Branch Here…", "Create Tag Here…", "Cherry-Pick", "Revert", "Reset Current Branch to Here…", "Interactive Rebase from Here…", "Copy Commit Hash"];
            w.flow(cx, move |f| async move {
                let chosen = f.pick(format!("{} {}", c.short, c.subject), entries.iter().map(|e| PickItem::new(*e, "", *e)).collect()).await?;
                let hash = c.hash.clone();
                f.update(|w, cx| match chosen.label.as_str() {
                    "Show Changes" => w.git_show_commit(hash, c.parent, c.subject, cx),
                    "Checkout (Detached)" => w.git_checkout(Some(hash), cx),
                    "Create Branch Here…" => w.git_new_branch(Some(hash), false, cx),
                    "Create Tag Here…" => w.git_create_tag(Some(hash), cx),
                    "Cherry-Pick" => w.git_cherry_pick(Some(hash), cx),
                    "Revert" => w.git_revert(Some(hash), cx),
                    "Reset Current Branch to Here…" => w.git_reset(Some(hash), cx),
                    "Interactive Rebase from Here…" => w.git_rebase_interactive(Some(hash), cx),
                    _ => cx.write_to_clipboard(ClipboardItem::new_string(hash)),
                })
            });
        });
    }

    fn key(&mut self, key: FieldKey, _: &mut Window, cx: &mut Context<Self>) {
        let last = self.commits.len().saturating_sub(1);
        self.selected = match key {
            FieldKey::Edit(EditCmd::Enter) => return self.show(self.selected, cx),
            FieldKey::Edit(EditCmd::Move(Motion::Up, _)) => self.selected.saturating_sub(1),
            FieldKey::Edit(EditCmd::Move(Motion::Down, _)) => self.selected + 1,
            FieldKey::Edit(EditCmd::Move(Motion::PageUp(_), _)) => self.selected.saturating_sub(20),
            FieldKey::Edit(EditCmd::Move(Motion::PageDown(_), _)) => self.selected + 20,
            FieldKey::Edit(EditCmd::Move(Motion::DocStart | Motion::LineStart, _)) => 0,
            FieldKey::Edit(EditCmd::Move(Motion::DocEnd | Motion::LineEnd, _)) => last,
            FieldKey::Copy => {
                if let Some(c) = self.commits.get(self.selected) {
                    cx.write_to_clipboard(ClipboardItem::new_string(c.hash.clone()));
                }
                return;
            }
            _ => return,
        }
        .min(last);
        self.scroll.scroll_to_item(self.selected, ScrollStrategy::Nearest);
        cx.notify();
    }
}

/// The lanes of one row, drawn as curves with a dot for the commit.
fn lanes(c: &Commit, width: usize) -> impl IntoElement {
    let (segments, lane, colour) = (c.segments.clone(), c.lane, c.colour);
    canvas(|_, _, _| {}, move |b, _, window, _| {
        let at = |x: f32, y: f32| point(b.left() + px(x * LANE + LANE / 2.), b.top() + px(y * ROW));
        for (x1, y1, x2, y2, k) in segments {
            let mut p = PathBuilder::stroke(px(2.));
            let mid = (y1 + y2) / 2.;
            p.move_to(at(x1, y1));
            p.cubic_bezier_to(at(x2, y2), at(x1, mid), at(x2, mid));
            if let Ok(path) = p.build() {
                window.paint_path(path, hex(COLOURS[k % COLOURS.len()]));
            }
        }
        let c = at(lane as f32, 0.5);
        let dot = gpui::Bounds::new(point(c.x - px(4.), c.y - px(4.)), gpui::size(px(8.), px(8.)));
        window.paint_quad(quad(dot, px(4.), hex(COLOURS[colour % COLOURS.len()]), px(0.), gpui::transparent_black(), Default::default()));
    })
    .w(px(width as f32 * LANE + 4.))
    .h(px(ROW))
    .flex_none()
}

impl Render for GraphPane {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = panes::theme(cx);
        let head = bar(&t)
            .child(div().font_weight(FontWeight::BOLD).child("History"))
            .child(div().text_color(hex(t.muted)).child(self.root.clone()))
            .child(div().flex_1())
            .child(tool("graph-all", "All branches", self.all, &t).on_click(cx.listener(|p, _, _, cx| {
                p.all = !p.all;
                p.reload(cx);
            })))
            .child(tool("graph-refresh", "Refresh", false, &t).on_click(cx.listener(|p, _, _, cx| p.reload(cx))));
        let list = uniform_list("graph-rows", self.commits.len(), cx.processor(move |p, range: Range<usize>, _, cx| {
            (range.start.min(p.commits.len())..range.end.min(p.commits.len()))
                .map(|i| {
                    let c = &p.commits[i];
                    let on = |c: u32| hex(if i == p.selected { t.on_selection(c) } else { c });
                    let label = |r: &String| {
                        let (text, color) = match r.strip_prefix("tag:") {
                            Some(tag) => (format!("⚑ {}", tag.trim()), t.amber()),
                            None => (r.clone(), if r.starts_with("HEAD") { t.accent } else { t.green() }),
                        };
                        div().flex_none().px_1().rounded_sm().border_1().border_color(on(color)).text_size(px(11.)).text_color(on(color)).child(text)
                    };
                    div()
                        .id(("commit", i))
                        .debug_selector(|| format!("commit-{i}"))
                        .h(px(ROW))
                        .w_full()
                        .px_2()
                        .flex()
                        .items_center()
                        .gap_2()
                        .whitespace_nowrap()
                        .cursor_pointer()
                        .when(i == p.selected, |d| d.bg(hex(t.selection)))
                        .hover(|d| d.bg(hex(t.hover)))
                        .child(lanes(c, p.width))
                        .children(c.refs.iter().map(label))
                        .child(div().flex_1().min_w_0().overflow_hidden().child(c.subject.clone()))
                        .child(div().flex_none().text_size(px(11.)).text_color(on(t.muted)).child(c.author.clone()))
                        .child(div().flex_none().text_size(px(11.)).text_color(on(t.muted)).child(c.date.clone()))
                        .child(div().flex_none().font(mono_font()).text_size(px(11.)).text_color(on(t.muted)).child(c.short.clone()))
                        .on_click(cx.listener(move |p, _, _, cx| p.show(i, cx)))
                        .on_mouse_down(MouseButton::Right, cx.listener(move |p, _, _, cx| p.menu(i, cx)))
                })
                .collect::<Vec<_>>()
        }))
        .track_scroll(&self.scroll)
        .flex_1();
        let note = self.error.clone().or((self.loaded && self.commits.is_empty()).then(|| "No commits yet.".into()));
        let root = div().id("graph-pane").track_focus(&self.focus_handle).flex_1().min_h_0().flex().flex_col().text_size(px(13.)).on_mouse_down(MouseButton::Left, cx.listener(|p, _, w, cx| w.focus(&p.focus_handle, cx)));
        field_keys(root, cx, Self::key)
            .on_key_down(cx.listener(|p, e: &KeyDownEvent, _, cx| {
                if e.keystroke.key == "space" {
                    p.menu(p.selected, cx);
                }
            }))
            .child(head)
            .children(note.map(|n| div().p_3().text_color(hex(t.muted)).child(n)))
            .child(list)
    }
}

impl Focusable for GraphPane {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}
