//! The clip library (the `clips` store) and Paste from History.
use super::editor_element::hex;
use super::features::action_button;
use super::quick_pick::PickItem;
use super::side_views::{filter_field, row, title};
use super::text_field::TextField;
use super::workbench::Workbench;
use crate::theme::Theme;
use gpui::prelude::*;
use gpui::{div, px, ClipboardItem, Context, Div, Entity, FocusHandle, MouseButton, Subscription};
use serde_json::{json, Value};
use std::collections::HashSet;

const HISTORY: usize = 30;

pub struct Clips {
    pub filter: Entity<TextField>,
    collapsed: HashSet<String>,
    /// What was copied, newest first.
    pub history: Vec<String>,
    _events: Subscription,
}

impl Clips {
    pub fn new(workbench_focus: &FocusHandle, theme: Theme, cx: &mut Context<Workbench>) -> Self {
        let (filter, events) = filter_field("Filter clips", workbench_focus, theme, cx);
        Self { filter, collapsed: HashSet::new(), history: vec![], _events: events }
    }
}

/// A clip's text around `selected`, and where the caret goes.
pub fn expand(clip: &str, selected: &str) -> (String, Option<usize>) {
    let text = clip.replace("\r\n", "\n").replace("$SEL$", selected);
    let caret = text.find("$CARET$").map(|i| text[..i].chars().count());
    (text.replace("$CARET$", ""), caret)
}

/// (group, name, text) of every clip.
fn all(store: &Value) -> Vec<(String, String, String)> {
    let s = |v: &Value| v.as_str().unwrap_or_default().to_string();
    store["groups"].as_array().into_iter().flatten().flat_map(|g| g["clips"].as_array().into_iter().flatten().map(|c| (s(&g["name"]), s(&c["name"]), s(&c["text"]))).collect::<Vec<_>>()).collect()
}

impl Workbench {
    // ---- clipboard history

    pub(super) fn remember_copied(&mut self, text: &str) {
        if text.trim().is_empty() {
            return;
        }
        let h = &mut self.ed.clips.history;
        h.retain(|t| t != text);
        h.insert(0, text.to_string());
        h.truncate(HISTORY);
    }

    /// Text copied in another program is part of the history once the window is used again.
    pub(super) fn remember_clipboard(&mut self, cx: &mut Context<Self>) {
        if let Some(t) = cx.read_from_clipboard().and_then(|c| c.text()) {
            self.remember_copied(&t);
        }
    }

    pub fn paste_from_history(&mut self, cx: &mut Context<Self>) {
        self.remember_clipboard(cx);
        let history = self.ed.clips.history.clone();
        if history.is_empty() {
            return self.report("Clipboard history is empty", false, cx);
        }
        let short = |t: &str| t.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(120).collect::<String>();
        let items = history.iter().map(|t| PickItem::new(short(t), format!("{} characters", t.chars().count()), t.clone())).collect();
        self.flow(cx, |f| async move {
            let text = f.pick("Paste from clipboard history", items).await?.text();
            f.update(|w, cx| w.insert_text(&text, cx))
        });
    }

    // ---- clips

    pub fn insert_clip(&mut self, text: &str, cx: &mut Context<Self>) {
        self.change(cx, |d| {
            let m = &mut d.model;
            let s = m.primary();
            // with several carets each of them stays behind its clip
            let caret = expand(text, &m.slice(s.range())).1.filter(|_| m.selections().len() == 1 && !m.read_only);
            m.insert_each(|old| expand(text, old).0);
            if let Some(c) = caret {
                m.set_caret(s.start() + c);
            }
        });
    }

    pub fn pick_clip(&mut self, cx: &mut Context<Self>) {
        let items = all(&super::editing::load_store(&self.services, "clips")).into_iter().map(|(g, n, t)| PickItem::new(n, g, t)).collect();
        self.flow(cx, |f| async move {
            let text = f.pick("Insert clip", items).await?.text();
            f.update(|w, cx| w.insert_clip(&text, cx))
        });
    }

    /// Change the stored clips; `f` gets the list of groups.
    fn change_clips(&mut self, f: impl FnOnce(&mut Vec<Value>), cx: &mut Context<Self>) {
        let mut store = super::editing::load_store(&self.services, "clips");
        let mut groups = store["groups"].as_array().cloned().unwrap_or_default();
        f(&mut groups);
        store = if store.is_object() { store } else { json!({}) };
        store["groups"] = Value::Array(groups);
        // at once, so that the next read sees it
        if let Err(e) = self.services.call_blocking("store:set", vec![json!("clips"), store]) {
            self.report(format!("Could not save the clips: {e}"), true, cx);
        }
        cx.notify();
    }

    pub fn add_clip(&mut self, cx: &mut Context<Self>) {
        let text = self.state.doc().filter(|d| d.doc.model.has_selection()).map(|d| d.doc.model.selections().iter().map(|s| d.doc.model.slice(s.range())).collect::<Vec<_>>().join("\n"));
        let Some(text) = text else { return self.report("Select some text first.", true, cx) };
        let store = super::editing::load_store(&self.services, "clips");
        let mut items: Vec<PickItem> = store["groups"].as_array().into_iter().flatten().filter_map(|g| g["name"].as_str()).map(|n| PickItem::new(n, "", n)).collect();
        items.push(PickItem::new("+ New group…", "", Value::Null));
        self.flow(cx, |f| async move {
            let mut group = f.pick("Add to which clip group?", items).await?.text();
            if group.is_empty() {
                group = f.input("Group name", "").await?;
            }
            let first: String = text.lines().next().unwrap_or_default().chars().take(40).collect();
            let name = f.input("Clip name", first).await?;
            f.update(|w, cx| {
                let clip = json!({ "name": name, "text": text });
                w.change_clips(
                    |groups| match groups.iter_mut().find(|g| g["name"] == *group) {
                        Some(g) => match g["clips"].as_array_mut() {
                            Some(c) => c.push(clip),
                            None => g["clips"] = json!([clip]),
                        },
                        None => groups.push(json!({ "name": group, "clips": [clip] })),
                    },
                    cx,
                );
                w.report(format!("Added clip “{name}”"), false, cx);
            })
        });
    }

    fn clip_menu(&mut self, group: usize, clip: usize, name: String, text: String, cx: &mut Context<Self>) {
        self.flow(cx, move |f| async move {
            let items = [("Insert", "insert"), ("Copy to Clipboard", "copy"), ("Rename…", "rename"), ("Edit Text (JSON)", "edit"), ("Delete", "delete")];
            let what = f.pick(name.clone(), items.map(|(l, id)| PickItem::new(l, "", id)).to_vec()).await?.text();
            let new = if what == "rename" { f.input("New name", name).await? } else { String::new() };
            f.update(|w, cx| match what.as_str() {
                "insert" => w.insert_clip(&text, cx),
                "copy" => cx.write_to_clipboard(ClipboardItem::new_string(text)),
                "edit" => w.open_store_file("clips", cx),
                _ => w.change_clips(
                    |groups| {
                        let Some(list) = groups.get_mut(group).and_then(|g| g["clips"].as_array_mut()).filter(|l| clip < l.len()) else { return };
                        if what == "delete" {
                            list.remove(clip);
                        } else {
                            list[clip]["name"] = json!(new);
                        }
                    },
                    cx,
                ),
            })
        });
    }

    fn clip_group_menu(&mut self, group: usize, name: String, cx: &mut Context<Self>) {
        self.flow(cx, move |f| async move {
            let what = f.pick(name.clone(), vec![PickItem::new("Rename Group…", "", "rename"), PickItem::new("Delete Group", "", "delete")]).await?.text();
            let new = if what == "rename" { f.input("New name", name).await? } else if f.confirm(format!("Delete clip group “{name}”?"), "Delete", "Its clips are deleted with it.").await { String::new() } else { return None };
            f.update(|w, cx| {
                w.change_clips(
                    |groups| {
                        if group < groups.len() {
                            if what == "rename" { groups[group]["name"] = json!(new) } else { drop(groups.remove(group)) }
                        }
                    },
                    cx,
                )
            })
        });
    }

    pub(super) fn clips_panel(&self, t: &Theme, cx: &mut Context<Self>) -> Div {
        let store = super::editing::load_store(&self.services, "clips");
        let query = self.ed.clips.filter.read(cx).text().to_lowercase();
        let mut list = div().id("clips-list").flex_1().min_h_0().overflow_y_scroll();
        for (gi, g) in store["groups"].as_array().into_iter().flatten().enumerate() {
            let name = g["name"].as_str().unwrap_or_default().to_string();
            let clips: Vec<(usize, String, String)> = g["clips"]
                .as_array()
                .into_iter()
                .flatten()
                .enumerate()
                .map(|(i, c)| (i, c["name"].as_str().unwrap_or_default().to_string(), c["text"].as_str().unwrap_or_default().to_string()))
                .filter(|(_, n, x)| n.to_lowercase().contains(&query) || x.to_lowercase().contains(&query))
                .collect();
            if clips.is_empty() && !query.is_empty() {
                continue;
            }
            let closed = self.ed.clips.collapsed.contains(&name) && query.is_empty();
            let (toggled, menu) = (name.clone(), name.clone());
            list = list.child(
                row(("clip-group", gi), t)
                    .debug_selector(|| format!("clip-group-{name}"))
                    .child(if closed { "▸" } else { "▾" })
                    .child(name.clone())
                    .child(div().text_color(hex(t.muted)).child(clips.len().to_string()))
                    .on_click(cx.listener(move |w, _, _, cx| {
                        if !w.ed.clips.collapsed.remove(&toggled) {
                            w.ed.clips.collapsed.insert(toggled.clone());
                        }
                        cx.notify();
                    }))
                    .on_mouse_down(MouseButton::Right, cx.listener(move |w, _, _, cx| w.clip_group_menu(gi, menu.clone(), cx))),
            );
            for (ci, name, text) in clips.into_iter().filter(|_| !closed) {
                let (insert, menu) = (text.clone(), name.clone());
                list = list.child(
                    row(gpui::SharedString::from(format!("clip-{gi}-{ci}")), t)
                        .debug_selector(|| format!("clip-{name}"))
                        .pl(px(28.))
                        .child(name.clone())
                        .on_click(cx.listener(move |w, e: &gpui::ClickEvent, _, cx| {
                            if e.click_count() == 2 {
                                w.insert_clip(&insert, cx);
                            }
                        }))
                        .on_mouse_down(MouseButton::Right, cx.listener(move |w, _, _, cx| w.clip_menu(gi, ci, menu.clone(), text.clone(), cx))),
                );
            }
        }
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .text_size(px(12.))
            .child(
                title("CLIP LIBRARY", t).child(
                    div()
                        .flex()
                        .gap_1()
                        .child(action_button("clips-add", "Add", false, t).on_click(cx.listener(|w, _, _, cx| w.add_clip(cx))))
                        .child(action_button("clips-edit", "Edit", false, t).on_click(cx.listener(|w, _, _, cx| w.open_store_file("clips", cx)))),
                ),
            )
            .child(div().px_3().pb_2().child(self.ed.clips.filter.clone()))
            .child(list)
            .child(div().flex_none().p_3().text_color(hex(t.muted)).child("Double-click to insert. $SEL$ stands for the selection, $CARET$ for the caret."))
    }
}

#[cfg(test)]
mod unit {
    use super::*;

    #[test]
    fn clips_wrap_the_selection_and_place_the_caret() {
        assert_eq!(expand("<b>$SEL$</b>", "é x"), ("<b>é x</b>".into(), None));
        assert_eq!(expand("<a href=\"$CARET$\">$SEL$</a>", "é"), ("<a href=\"\">é</a>".into(), Some(9)));
        assert_eq!(expand("$SEL$$CARET$!", "é"), ("é!".into(), Some(1)));
        assert_eq!(all(&json!({ "groups": [{ "name": "G", "clips": [{ "name": "a", "text": "b" }] }, {}] })), [("G".into(), "a".into(), "b".into())]);
    }
}

#[cfg(all(test, feature = "test-support"))]
#[path = "clips_tests.rs"]
mod tests;
