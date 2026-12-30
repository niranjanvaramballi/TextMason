//! The settings screen: search, groups with typed controls, the keyboard shortcut list and a button for the file
//! itself. It takes the editor's place while it is open. The view-model is [`crate::settings`].
use super::editor_element::hex;
use super::features::{action_button, note};
use super::text_field::{FieldEvent, TextField};
use super::workbench::Workbench;
use crate::settings::{self, contains_words, parse, Control, Page, Setting, SettingsModel, SETTINGS};
use crate::state::Focus;
use crate::theme::Theme;
use gpui::prelude::*;
use gpui::{div, px, Context, Div, Entity, FocusHandle, Stateful, Subscription, Window};
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

pub struct SettingsUi {
    pub model: SettingsModel,
    pub search: Entity<TextField>,
    /// Text boxes of the number, text and list settings.
    pub inputs: HashMap<&'static str, Entity<TextField>>,
    /// Boxes with typed text that is not saved yet; reloading the settings leaves them alone.
    typing: HashSet<&'static str>,
    /// (document, version) of settings.json as last seen saved in a tab.
    file_seen: Option<(u64, u64)>,
    /// The tab that was active when the screen opened; switching tabs closes the screen.
    over: Option<u64>,
    _events: Vec<Subscription>,
}

impl SettingsUi {
    pub fn new(workbench_focus: &FocusHandle, theme: Theme, cx: &mut Context<Workbench>) -> Self {
        let back = workbench_focus.clone();
        let search = cx.new(|cx| {
            let mut f = TextField::new(Some(back), theme, cx);
            f.placeholder = "Search settings".into();
            f.cols = 90;
            f
        });
        let events = vec![cx.subscribe(&search, |this, _, e: &FieldEvent, cx| {
            if *e == FieldEvent::Cancel {
                this.close_settings(cx);
            }
            cx.notify();
        })];
        Self { model: SettingsModel::default(), search, inputs: HashMap::new(), typing: HashSet::new(), file_seen: None, over: None, _events: events }
    }
}

impl Workbench {
    pub fn show_settings(&mut self, page: Page, cx: &mut Context<Self>) {
        let focus = self.focus_handle.clone();
        let theme = self.state.theme;
        let ui = &mut self.features.settings;
        ui.model.open = true;
        ui.model.page = page;
        ui.over = self.state.doc().map(|d| d.id);
        ui.search.update(cx, |s, cx| s.focus_soon(cx));
        if ui.inputs.is_empty() {
            for s in SETTINGS.iter().filter(|s| matches!(s.control, Control::Number(..) | Control::Text | Control::List | Control::Columns)) {
                let back = focus.clone();
                let field = cx.new(|cx| {
                    let mut f = TextField::new(Some(back), theme, cx);
                    f.cols = 44;
                    f
                });
                ui._events.push(cx.subscribe(&field, move |this, f, e: &FieldEvent, cx| this.setting_typed(s, &f, *e, cx)));
                ui.inputs.insert(s.key, field);
            }
        }
        let svc = self.services.clone();
        cx.spawn(async move |this, cx| {
            let defaults = svc.call("store:defaults", vec![json!("settings")]).await;
            let values = svc.call("store:get", vec![json!("settings")]).await;
            let _ = this.update(cx, |this, cx| match (defaults, values) {
                (Ok(d), Ok(v)) => {
                    this.features.settings.model.defaults = d;
                    this.settings_loaded(v, cx);
                    cx.notify();
                }
                (Err(e), _) | (_, Err(e)) => this.report(e, true, cx),
            });
        })
        .detach();
        cx.notify();
    }

    pub fn close_settings(&mut self, cx: &mut Context<Self>) {
        if self.features.settings.model.open {
            self.end_capture();
            self.features.settings.model.open = false;
            self.features.dialog.update(cx, |d, cx| d.return_focus(cx));
            cx.notify();
        }
    }

    pub(super) fn settings_loaded(&mut self, values: Value, cx: &mut Context<Self>) {
        let ui = &mut self.features.settings;
        ui.model.values = values;
        for (key, field) in &ui.inputs {
            let shown = ui.model.shown(key);
            if !ui.typing.contains(key) && field.read(cx).text() != shown {
                field.update(cx, |f, cx| f.set_text(&shown, cx));
            }
        }
    }

    fn setting_typed(&mut self, s: &'static Setting, field: &Entity<TextField>, e: FieldEvent, cx: &mut Context<Self>) {
        let ui = &mut self.features.settings;
        match e {
            FieldEvent::Changed => {
                ui.typing.insert(s.key);
                ui.model.errors.remove(s.key);
            }
            FieldEvent::Cancel => {
                ui.typing.remove(s.key);
                ui.model.errors.remove(s.key);
                let shown = ui.model.shown(s.key);
                field.update(cx, |f, cx| f.set_text(&shown, cx));
            }
            _ => {
                if ui.typing.contains(s.key) {
                    match parse(s.control, &field.read(cx).text()) {
                        Ok(v) => {
                            ui.typing.remove(s.key);
                            self.set_setting(s.key, v, cx);
                        }
                        Err(m) => {
                            ui.model.errors.insert(s.key.into(), json!(m));
                        }
                    }
                }
            }
        }
        cx.notify();
    }

    /// Save one setting; `Value::Null` goes back to the default.
    pub fn set_setting(&mut self, key: &str, value: Value, cx: &mut Context<Self>) {
        let ui = &mut self.features.settings;
        // show the change at once; the store's answer replaces it a moment later
        let mut patch = Map::new();
        patch.insert(key.into(), value.clone());
        ui.model.values = settings::merged(&ui.model.values, &patch);
        // stores fill missing keys from their defaults, but not keys they do not know
        self.save_settings(Value::Object(patch));
        cx.notify();
    }

    fn settings_file(&self) -> PathBuf {
        tm_core::Host::user_data(self.services.host()).join("User").join("settings.json")
    }

    pub fn open_settings_file(&mut self, cx: &mut Context<Self>) {
        let (file, svc) = (self.settings_file(), self.services.clone());
        cx.spawn(async move |this, cx| {
            if !file.is_file() {
                let current = tm_files::settings(svc.host());
                if let Err(e) = svc.call("store:set", vec![json!("settings"), current]).await {
                    let _ = this.update(cx, |this, cx| this.report(format!("Could not create settings.json: {e}"), true, cx));
                    return;
                }
            }
            let _ = this.update(cx, |this, cx| {
                this.features.settings.model.open = false;
                this.open_path(file, cx);
            });
        })
        .detach();
    }

    /// An edited settings.json takes effect when it is saved: the document is clean again at a version not seen yet.
    fn watch_settings_file(&mut self, cx: &mut Context<Self>) {
        let Some(i) = self.state.docs.iter().position(|d| d.doc.path.as_deref().is_some_and(|p| p.ends_with("User/settings.json"))) else { return };
        let d = &self.state.docs[i];
        let now = (d.id, d.doc.model.version());
        let seen = self.features.settings.file_seen;
        if d.doc.is_dirty() || seen == Some(now) || d.doc.path.as_deref() != Some(&self.settings_file()) {
            return;
        }
        self.features.settings.file_seen = Some(now);
        // the first sight of a document is its opening, not an edit
        if seen.is_none_or(|(id, _)| id != now.0) {
            return;
        }
        let parsed = settings::parse_file(&self.state.docs[i].doc.model.text());
        if parsed.as_ref().is_ok_and(|v| *v == tm_files::settings(self.services.host())) {
            return;
        }
        let svc = self.services.clone();
        cx.spawn(async move |this, cx| {
            let stored = match parsed {
                Ok(v) => svc.call("store:set", vec![json!("settings"), v]).await,
                Err(e) => Err(e),
            };
            let _ = this.update(cx, |this, cx| match stored {
                Ok(v) => {
                    this.settings_changed(v, cx);
                    // the store wrote the file again, with every setting in it
                    this.changed_on_disk(this.settings_file(), true, cx);
                }
                Err(e) => this.report(e, true, cx),
            });
        })
        .detach();
    }

    pub(super) fn settings_sync(&mut self, t: Theme, window: &mut Window, cx: &mut Context<Self>) {
        self.watch_settings_file(cx);
        let active = self.state.doc().map(|d| d.id);
        if !self.features.settings.model.open {
            // the screen can be closed by opening a file; the keyboard must not stay with it
            return self.end_capture();
        }
        let ui = &mut self.features.settings;
        if ui.over != active {
            ui.model.open = false;
            self.end_capture();
            return;
        }
        for f in ui.inputs.values().chain(std::iter::once(&ui.search)) {
            f.update(cx, |f, _| f.theme = t);
        }
        // the document behind the screen must not receive typing
        if self.focus_handle.is_focused(window) && self.state.focus == Focus::Editor && !self.features.dialog.read(cx).is_open() {
            self.features.settings.search.update(cx, |s, cx| s.focus_soon(cx));
        }
    }

    // ---- drawing

    pub(super) fn settings_screen(&self, t: &Theme, cx: &mut Context<Self>) -> Option<Div> {
        let ui = &self.features.settings;
        if !ui.model.open {
            return None;
        }
        let query = ui.search.read(cx).text();
        let page = ui.model.page;
        let tab = |id: &'static str, label: &'static str, p: Page| {
            action_button(id, label, page == p, t).on_click(cx.listener(move |this, _, _, cx| {
                this.features.settings.model.page = p;
                cx.notify();
            }))
        };
        let header = div()
            .flex_none()
            .p_3()
            .flex()
            .flex_col()
            .gap_2()
            .border_b_1()
            .border_color(hex(t.border))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().text_size(px(18.)).child("Settings"))
                    .child(div().flex_1())
                    .child(tab("settings-page", "Settings", Page::Settings))
                    .child(tab("settings-shortcuts", "Keyboard Shortcuts", Page::Shortcuts))
                    .child(action_button("settings-json", "Open settings.json", false, t).on_click(cx.listener(|this, _, _, cx| this.open_settings_file(cx))))
                    .child(action_button("settings-close", "×", false, t).on_click(cx.listener(|this, _, _, cx| this.close_settings(cx)))),
            )
            .child(ui.search.clone());
        let mut list = div().id("settings-list").flex_1().min_h_0().overflow_y_scroll().p_3().flex().flex_col().gap_3();
        match page {
            Page::Settings => {
                let groups = SettingsModel::matching(&query);
                if groups.is_empty() {
                    list = list.child(note("No setting matches the search. All settings are in settings.json.", t.muted));
                }
                for (group, items) in groups {
                    list = list.child(div().pt_2().text_size(px(15.)).font_weight(gpui::FontWeight::BOLD).child(group)).children(items.into_iter().map(|s| self.setting_row(s, t, cx)));
                }
            }
            Page::Shortcuts => {
                // ---- shortcuts of the user's own (ui::stores)
                let mac = cfg!(target_os = "macos");
                let standard = crate::keymap::effective(&Value::Null, mac);
                let own = crate::keymap::effective(&self.ed.stores.keys, mac);
                let changed = |title: &str| standard.iter().zip(&own).any(|(a, b)| a.0 == title && a.1 != b.1);
                list = list
                    .child(div().flex().items_center().gap_2().child(note("Click a command to give it another shortcut.", t.muted)).child(action_button("shortcuts-json", "Open keybindings.json", false, t).on_click(cx.listener(|this, _, _, cx| {
                        this.features.settings.model.open = false;
                        this.open_store_file("keybindings", cx);
                    }))))
                    .children(shortcut_rows(self.shortcuts(), &query).into_iter().map(|(title, keys)| {
                        let pressed = self.ed.stores.capture.as_ref().filter(|c| c.0 == title).map(|c| if c.1.is_empty() { "Press the new keys …".to_string() } else { format!("{} — Enter to use, Escape to cancel", c.1.iter().map(|k| super::actions::pretty_key(k, mac)).collect::<Vec<_>>().join(" ")) });
                        div()
                            .id(title)
                            .debug_selector(|| format!("shortcut-{title}"))
                            .flex()
                            .items_center()
                            .justify_between()
                            .max_w(px(760.))
                            .cursor_pointer()
                            .hover(|s| s.bg(hex(t.hover)))
                            .child(title)
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(div().text_color(hex(if pressed.is_some() { t.accent } else { t.muted })).child(pressed.unwrap_or(keys)))
                                    .when(changed(title), |d| d.child(action_button(format!("shortcut-reset-{title}"), "Reset", false, t).on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.reset_shortcut(title, cx);
                                    })))),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| this.capture_shortcut(title, cx)))
                    }));
            }
        }
        Some(div().flex_1().min_h_0().flex().flex_col().bg(hex(t.bg)).child(header).child(list))
    }

    fn setting_row(&self, s: &'static Setting, t: &Theme, cx: &mut Context<Self>) -> Div {
        let ui = &self.features.settings;
        let m = &ui.model;
        let control = match s.control {
            Control::Toggle => {
                let on = m.value(s.key) == json!(true);
                action_button(format!("set-{}", s.key), if on { "On" } else { "Off" }, on, t).on_click(cx.listener(move |this, _, _, cx| this.set_setting(s.key, json!(!on), cx))).into_any_element()
            }
            Control::Choice(options) => {
                let current = m.shown(s.key);
                div()
                    .flex()
                    .flex_wrap()
                    .gap_1()
                    .children(options.iter().map(|(v, label)| {
                        let v: &'static str = v;
                        action_button(format!("set-{}-{v}", s.key), *label, v == current, t).on_click(cx.listener(move |this, _, _, cx| this.set_setting(s.key, json!(v), cx)))
                    }))
                    .into_any_element()
            }
            Control::Number(..) | Control::Text | Control::List | Control::Columns => div().w(px(360.)).children(ui.inputs.get(s.key).cloned()).into_any_element(),
        };
        let head = div()
            .flex()
            .items_center()
            .gap_2()
            .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(s.title))
            .child(div().text_size(px(11.)).text_color(hex(t.muted)).child(s.key))
            .when(m.is_modified(s.key), |d| d.child(reset(s, t).on_click(cx.listener(move |this, _, _, cx| this.set_setting(s.key, Value::Null, cx)))));
        let error = m.errors.get(s.key).and_then(Value::as_str).map(String::from);
        div()
            .flex()
            .flex_col()
            .items_start()
            .gap_1()
            .child(head)
            .when(!s.help.is_empty(), |d| d.child(div().text_size(px(12.)).text_color(hex(t.muted)).child(s.help)))
            .child(control)
            .when(!s.native, |d| d.child(div().text_size(px(11.)).text_color(hex(t.muted)).child("Saved, but this native preview does not use it yet; the current TextMason app does.")))
            .when_some(error, |d, e| d.child(div().text_size(px(12.)).text_color(hex(t.error)).child(e)))
    }
}

fn reset(s: &Setting, t: &Theme) -> Stateful<Div> {
    action_button(format!("reset-{}", s.key), "Reset", false, t)
}

/// (command, keys) of the commands the search finds; without one, of those that have keys.
pub fn shortcut_rows(all: Vec<(&'static str, String)>, query: &str) -> Vec<(&'static str, String)> {
    all.into_iter().filter(|(title, keys)| if query.trim().is_empty() { !keys.is_empty() } else { contains_words(&format!("{title} {keys}"), query) }).collect()
}

#[cfg(all(test, feature = "test-support"))]
#[path = "settings_tests.rs"]
mod tests;
