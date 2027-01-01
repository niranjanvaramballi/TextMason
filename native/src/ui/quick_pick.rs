//! The list to choose from at the top of the window: type to filter, arrows and Enter to choose, Escape to cancel.
//! Commands ask through [`super::flow::Flow::pick`]; a live list asks its source again whenever the text changes.
use super::actions;
use super::editor_element::hex;
use super::text_field::{FieldEvent, TextField};
use super::text_input::field_keeps;
use crate::theme::Theme;
use crate::workspace;
use futures::channel::oneshot;
use futures::future::LocalBoxFuture;
use gpui::prelude::*;
use gpui::{div, px, Context, Entity, FocusHandle, Focusable, MouseButton, Pixels, Subscription, Task, Window};
use serde_json::Value;
use std::rc::Rc;

const VISIBLE: usize = 14;
/// Where the list usually is, below the title bar.
const TOP: f32 = 48.;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PickItem {
    pub label: String,
    pub detail: String,
    /// What the choice means to the caller.
    pub value: Value,
}

impl PickItem {
    pub fn new(label: impl Into<String>, detail: impl Into<String>, value: impl Into<Value>) -> Self {
        Self { label: label.into(), detail: detail.into(), value: value.into() }
    }

    pub fn text(&self) -> String {
        self.value.as_str().unwrap_or_default().to_string()
    }
}

pub type Source = Rc<dyn Fn(String) -> LocalBoxFuture<'static, Vec<PickItem>>>;

struct Open {
    items: Vec<PickItem>,
    shown: Vec<usize>,
    selected: usize,
    source: Option<Source>,
    loading: Option<Task<()>>,
    /// Top and bottom of the line of text the question is about.
    about: Option<(Pixels, Pixels)>,
    reply: oneshot::Sender<Option<PickItem>>,
}

pub struct QuickPick {
    pub theme: Theme,
    field: Entity<TextField>,
    open: Option<Open>,
    workbench_focus: FocusHandle,
    back: Option<FocusHandle>,
    needs_focus: bool,
    _events: Subscription,
    _intercept: Subscription,
}

/// Items whose label matches, best first, then those that match only in their detail.
pub fn filter(items: &[PickItem], query: &str) -> Vec<usize> {
    let mut out = workspace::filter(&items.iter().map(|i| i.label.as_str()).collect::<Vec<_>>(), query);
    let q = query.trim().to_lowercase();
    if !q.is_empty() {
        let more: Vec<usize> = (0..items.len()).filter(|i| !out.contains(i) && items[*i].detail.to_lowercase().contains(&q)).collect();
        out.extend(more);
    }
    out
}

/// The top of a list of `items` that leaves the line `about` uncovered: below the line when the usual place would
/// hide it and there is room in the window.
fn top_for(about: Option<(Pixels, Pixels)>, items: usize, window: Pixels) -> Pixels {
    // the field, the rows with their gaps, and the padding
    let height = px(46. + 28. * items.clamp(1, VISIBLE) as f32);
    match about {
        Some((top, bottom)) if bottom > px(TOP) && top < px(TOP) + height && bottom + px(4.) + height <= window => bottom + px(4.),
        _ => px(TOP),
    }
}

impl QuickPick {
    pub fn new(workbench_focus: FocusHandle, theme: Theme, cx: &mut Context<Self>) -> Self {
        let field = cx.new(|cx| {
            let mut f = TextField::new(None, theme, cx);
            f.cols = 76;
            f.mono = false;
            f
        });
        let events = cx.subscribe(&field, |p: &mut Self, _, e: &FieldEvent, cx| match e {
            FieldEvent::Submit => p.finish(true, cx),
            FieldEvent::Cancel => p.finish(false, cx),
            FieldEvent::Changed => p.changed(cx),
            FieldEvent::Next => p.step(1, cx),
            FieldEvent::Previous => p.step(-1, cx),
            FieldEvent::Up | FieldEvent::Down | FieldEvent::Blur => {}
        });
        let me = field.clone();
        let intercept = cx.intercept_keystrokes(move |e, window, cx| {
            // like a dialog: workbench shortcuts wait until the list is answered
            if me.focus_handle(cx).is_focused(window) && !field_keeps(&e.keystroke, crate::keymap::MAC) {
                cx.stop_propagation();
            }
        });
        Self { theme, field, open: None, workbench_focus, back: None, needs_focus: false, _events: events, _intercept: intercept }
    }

    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    /// Labels in the order they are shown.
    pub fn labels(&self) -> Vec<&str> {
        self.open.iter().flat_map(|o| o.shown.iter().map(|i| o.items[*i].label.as_str())).collect()
    }

    pub fn ask(&mut self, placeholder: String, items: Vec<PickItem>, cx: &mut Context<Self>) -> oneshot::Receiver<Option<PickItem>> {
        self.show(placeholder, items, None, cx)
    }

    /// Keep the line between these two heights of the window in sight while the list is open.
    pub fn keep_visible(&mut self, about: Option<(Pixels, Pixels)>) {
        if let Some(o) = self.open.as_mut() {
            o.about = about;
        }
    }

    /// A list that `source` fills for the typed text.
    pub fn ask_live(&mut self, placeholder: String, source: Source, cx: &mut Context<Self>) -> oneshot::Receiver<Option<PickItem>> {
        let rx = self.show(placeholder, vec![], Some(source), cx);
        self.changed(cx);
        rx
    }

    fn show(&mut self, placeholder: String, items: Vec<PickItem>, source: Option<Source>, cx: &mut Context<Self>) -> oneshot::Receiver<Option<PickItem>> {
        let (reply, rx) = oneshot::channel();
        // a second question replaces the first, whose flow ends as if it had been cancelled
        self.open = Some(Open { shown: (0..items.len()).collect(), items, selected: 0, source, loading: None, about: None, reply });
        self.field.update(cx, |f, cx| {
            f.placeholder = placeholder.into();
            f.set_text("", cx);
        });
        self.needs_focus = true;
        cx.notify();
        rx
    }

    pub fn set_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.field.update(cx, |f, cx| f.set_text(text, cx));
        self.changed(cx);
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        let query = self.field.read(cx).text();
        let Some(o) = self.open.as_mut() else { return };
        o.selected = 0;
        match o.source.clone() {
            None => o.shown = filter(&o.items, &query),
            // the answer for older text is dropped with its task
            Some(source) => {
                o.loading = Some(cx.spawn(async move |this, cx| {
                    let items = source(query).await;
                    let _ = this.update(cx, |p, cx| {
                        if let Some(o) = p.open.as_mut() {
                            o.shown = (0..items.len()).collect();
                            (o.items, o.selected, o.loading) = (items, 0, None);
                        }
                        cx.notify();
                    });
                }));
            }
        }
        cx.notify();
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        if let Some(o) = self.open.as_mut().filter(|o| !o.shown.is_empty()) {
            o.selected = (o.selected as isize + by).rem_euclid(o.shown.len() as isize) as usize;
            cx.notify();
        }
    }

    /// Enter with nothing that matches keeps the list open.
    pub fn finish(&mut self, accept: bool, cx: &mut Context<Self>) {
        let chosen = self.open.as_ref().and_then(|o| o.shown.get(o.selected).map(|i| o.items[*i].clone())).filter(|_| accept);
        if accept && chosen.is_none() {
            return;
        }
        if let Some(o) = self.open.take() {
            // the flow may have ended with its window
            let _ = o.reply.send(chosen);
        }
        self.needs_focus = true;
        cx.notify();
    }
}

impl Render for QuickPick {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if std::mem::take(&mut self.needs_focus) {
            if self.open.is_some() && self.back.is_none() {
                self.back = window.focused(cx);
            }
            let target = if self.open.is_some() { self.field.focus_handle(cx) } else { self.back.take().unwrap_or_else(|| self.workbench_focus.clone()) };
            window.defer(cx, move |w, cx| w.focus(&target, cx));
        }
        let t = self.theme;
        self.field.update(cx, |f, _| f.theme = t);
        let Some(o) = &self.open else { return div() };
        let first = o.selected.saturating_sub(VISIBLE - 1);
        let rows = o.shown.iter().enumerate().skip(first).take(VISIBLE).map(|(k, i)| {
            let it = &o.items[*i];
            div()
                .id(("pick", k))
                .debug_selector(|| format!("pick-{k}"))
                .h(px(24.))
                .px_2()
                .flex()
                .items_center()
                .gap_3()
                .rounded_sm()
                .whitespace_nowrap()
                .overflow_hidden()
                .cursor_pointer()
                .when(k == o.selected, |d| d.bg(hex(t.selection)))
                .hover(|d| d.bg(hex(t.hover)))
                .child(div().flex_none().child(it.label.clone()))
                .child(div().flex_1().min_w_0().overflow_hidden().text_size(px(11.)).text_color(hex(if k == o.selected { t.on_selection(t.muted) } else { t.muted })).child(it.detail.clone()))
                .on_click(cx.listener(move |p, _, _, cx| {
                    if let Some(o) = p.open.as_mut() {
                        o.selected = k;
                    }
                    p.finish(true, cx);
                }))
        });
        let empty = if o.loading.is_some() { "Searching…" } else { "Nothing matches" };
        let panel = div()
            .id("quick-pick")
            .w(px(640.))
            .mt(top_for(o.about, o.items.len(), window.viewport_size().height))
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
            .text_color(hex(t.fg))
            .child(self.field.clone())
            .children(rows)
            .when(o.shown.is_empty(), |d| d.child(div().px_2().py_1().text_color(hex(t.muted)).child(empty)))
            .capture_action(cx.listener(|p, _: &actions::MoveUp, _, cx| {
                cx.stop_propagation();
                p.step(-1, cx);
            }))
            .capture_action(cx.listener(|p, _: &actions::MoveDown, _, cx| {
                cx.stop_propagation();
                p.step(1, cx);
            }))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .justify_center()
            .items_start()
            .occlude()
            .on_mouse_down(MouseButton::Left, cx.listener(|p, _, _, cx| p.finish(false, cx)))
            .child(panel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_line_it_is_about_stays_in_sight() {
        let line = |y: f32| Some((px(y), px(y + 20.)));
        assert_eq!(top_for(None, 5, px(800.)), px(TOP));
        assert_eq!(top_for(line(100.), 5, px(800.)), px(124.), "below the line");
        assert_eq!(top_for(line(600.), 5, px(800.)), px(TOP), "not in the way");
        assert_eq!(top_for(line(100.), 5, px(250.)), px(TOP), "no room below");
        assert_eq!(top_for(line(300.), 500, px(800.)), px(324.), "a long list shows some of its rows only");
    }

    #[test]
    fn labels_match_before_details() {
        let items = [PickItem::new("main", "current", "a"), PickItem::new("topic", "from main", "b"), PickItem::new("other", "", "c")];
        assert_eq!(filter(&items, ""), [0, 1, 2]);
        assert_eq!(filter(&items, "main"), [0, 1]);
        assert_eq!(filter(&items, "zzz"), [0usize; 0]);
        assert_eq!(items[1].text(), "b");
    }
}
