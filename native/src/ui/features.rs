//! What the Settings, AI, Remote and Extensions screens share: their place in the workbench, the modal dialog, saving
//! settings in order, and a few small elements.
use super::ai_view::AiUi;
use super::dialog_view::DialogView;
use super::editor_element::hex;
use super::extensions_view::ExtUi;
use super::remote_view::RemoteUi;
use super::settings_view::SettingsUi;
use super::workbench::{apply_settings, Workbench};
use crate::form::{Answers, Form};
use crate::services::Services;
use crate::settings::{merged, wants_dark};
use crate::state::SideView;
use crate::theme::Theme;
use futures::channel::mpsc::{unbounded, UnboundedSender};
use futures::channel::oneshot;
use futures::StreamExt;
use gpui::prelude::*;
use gpui::{div, px, Context, Div, Entity, FocusHandle, SharedString, Stateful, Subscription, Task, Window, WindowAppearance};
use serde_json::{json, Map, Value};

pub struct Features {
    pub dialog: Entity<DialogView>,
    pub settings: SettingsUi,
    pub ai: AiUi,
    pub remote: RemoteUi,
    pub ext: ExtUi,
    os_dark: bool,
    saves: UnboundedSender<Map<String, Value>>,
    _saver: Task<()>,
    appearance: Option<Subscription>,
    focus_lost: Option<Subscription>,
}

impl Features {
    pub fn new(services: &Services, workbench_focus: &FocusHandle, theme: Theme, cx: &mut Context<Workbench>) -> Self {
        // one writer, in order: two quick changes must not both start from the same old file
        let (saves, mut queue) = unbounded::<Map<String, Value>>();
        let svc = services.clone();
        let saver = cx.spawn(async move |this, cx| {
            while let Some(patch) = queue.next().await {
                let saved = match svc.call("store:get", vec![json!("settings")]).await {
                    Ok(cur) => svc.call("store:set", vec![json!("settings"), merged(&cur, &patch)]).await,
                    Err(e) => Err(e),
                };
                let gone = this.update(cx, |this, cx| {
                    match saved {
                        Ok(v) => this.settings_changed(v, cx),
                        Err(e) => this.state.set_status(format!("Could not save the settings: {e}"), true),
                    }
                    cx.notify();
                });
                if gone.is_err() {
                    break;
                }
            }
        });
        let wf = workbench_focus.clone();
        Self {
            dialog: cx.new(|cx| DialogView::new(wf, theme, cx)),
            settings: SettingsUi::new(workbench_focus, theme, cx),
            ai: AiUi::new(workbench_focus, theme, cx),
            remote: RemoteUi::default(),
            ext: ExtUi::new(workbench_focus, theme, cx),
            os_dark: true,
            saves,
            _saver: saver,
            appearance: None,
            focus_lost: None,
        }
    }
}

impl Workbench {
    pub fn save_settings(&mut self, patch: Value) {
        if let Value::Object(m) = patch {
            // the writer task lives as long as the workbench
            let _ = self.features.saves.unbounded_send(m);
        }
    }

    /// New settings are in effect: apply what the native app uses to everything that is already open.
    pub(super) fn settings_changed(&mut self, values: Value, cx: &mut Context<Self>) {
        // ---- view settings and what the editor commands read (ui::editing)
        let hidden = self.ed.settings["files.exclude"] != values["files.exclude"];
        self.editing_settings(&values);
        if hidden {
            self.refresh_explorer(cx);
        }
        self.apply_theme_setting(&values);
        self.state.font_size = crate::view::font_size(&values);
        self.lsp_setting_changed(values["lsp.enabled"].as_bool().unwrap_or(true), cx);
        let svc = self.services.clone();
        for d in &mut self.state.docs {
            apply_settings(&svc, &mut d.doc);
        }
        let scrollback = crate::terminal::panel::Panel::scrollback_setting(&values["terminal.scrollback"]);
        self.terminal.update(cx, |t, _| t.panel.scrollback = scrollback);
        self.features.ai.enabled = values["ai.enabled"] != json!(false);
        if self.features.ext.model.loaded {
            // running extensions read settings too
            drop(self.services.call("ext:configChanged", vec![]));
        }
        self.settings_loaded(values, cx);
        cx.notify();
    }

    pub(super) fn apply_theme_setting(&mut self, values: &Value) {
        // ---- a colour theme of an extension (ui::ext_host)
        if let Some(t) = values["workbench.theme"].as_str().and_then(|id| self.ext_theme(id)) {
            self.state.theme = t;
            return;
        }
        let dark = wants_dark(values["workbench.theme"].as_str().unwrap_or("textmason-dark"), self.features.os_dark);
        if dark != self.state.theme.dark || self.state.theme.name == "extension" {
            self.state.theme = if dark { Theme::dark() } else { Theme::light() };
        }
    }

    /// Per-frame upkeep before drawing: the OS light/dark mode, and the theme of the views that hold a copy.
    pub(super) fn features_sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.features.appearance.is_none() {
            self.features.os_dark = is_dark(window.appearance());
            self.features.appearance = Some(cx.observe_window_appearance(window, |this, window, cx| {
                this.features.os_dark = is_dark(window.appearance());
                this.apply_theme_setting(&tm_files::settings(this.services.host()));
                cx.notify();
            }));
            // a text box that had the keyboard can disappear with its side bar view
            self.features.focus_lost = Some(cx.on_focus_lost(window, |this, window, cx| {
                let (lost, target) = (window.focused(cx), this.focus_handle.clone());
                // after this frame, and only if nobody else took the keyboard in the meantime
                window.defer(cx, move |window, cx| {
                    if window.focused(cx) == lost {
                        window.focus(&target, cx);
                    }
                });
            }));
            let settings = tm_files::settings(self.services.host());
            if settings["workbench.theme"] == "auto" {
                self.apply_theme_setting(&settings);
            }
        }
        let t = self.state.theme;
        self.features.dialog.update(cx, |d, _| d.theme = t);
        self.features.ai.input.update(cx, |f, _| f.theme = t);
        self.features.ext.search.update(cx, |f, _| f.theme = t);
        self.settings_sync(t, window, cx);
    }

    /// Events of these features' services; false when the event belongs to another part of the workbench.
    pub(super) fn on_feature_event(&mut self, channel: &str, payload: &Value, cx: &mut Context<Self>) -> bool {
        match channel {
            "ai:event" => self.on_ai_event(payload, cx),
            "ext:event" => self.on_ext_event(payload, cx),
            "remote:data" | "remote:exit" => self.terminal.update(cx, |t, cx| t.on_event(channel, payload, cx)),
            _ => return false,
        }
        true
    }

    /// The side bar content for the views of this module, with its width.
    pub(super) fn feature_panel(&self, t: &Theme, cx: &mut Context<Self>) -> Option<(Div, f32)> {
        match self.state.side_view {
            SideView::Ai => Some((self.ai_panel(t, cx), super::ai_view::WIDTH)),
            SideView::Remote => Some((self.remote_panel(t, cx), 300.)),
            SideView::Extensions => Some((self.extensions_panel(t, cx), super::extensions_view::WIDTH)),
            _ => None,
        }
    }

    /// Activity bar buttons: a second click on the active view hides the side bar.
    pub(super) fn feature_clicked(&mut self, view: SideView, cx: &mut Context<Self>) {
        if self.state.sidebar && self.state.side_view == view {
            return self.switch_side_view(view, cx);
        }
        match view {
            SideView::Ai => self.show_ai(cx),
            SideView::Remote => self.show_remote(cx),
            SideView::Extensions => self.show_extensions(self.features.ext.model.tab, cx),
            _ => self.switch_side_view(view, cx),
        }
    }

    /// Ask something in the modal dialog; the receiver gets `None` when the user cancels.
    pub fn ask(&mut self, form: Form, cx: &mut Context<Self>) -> oneshot::Receiver<Option<Answers>> {
        cx.notify();
        self.features.dialog.update(cx, |d, cx| d.ask(form, cx))
    }

    pub fn report(&mut self, text: impl Into<String>, error: bool, cx: &mut Context<Self>) {
        self.state.set_status(text, error);
        cx.notify();
    }
}

fn is_dark(a: WindowAppearance) -> bool {
    matches!(a, WindowAppearance::Dark | WindowAppearance::VibrantDark)
}

/// A button; tests find it by its id (`debug_bounds`).
pub(crate) fn action_button(id: impl Into<SharedString>, label: impl Into<SharedString>, primary: bool, t: &Theme) -> Stateful<Div> {
    let id: SharedString = id.into();
    let selector = id.to_string();
    div()
        .id(id)
        .debug_selector(move || selector)
        .px_2()
        .h(px(22.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded_sm()
        .border_1()
        .text_size(px(12.))
        .whitespace_nowrap()
        .cursor_pointer()
        .map(|d| if primary { d.bg(hex(t.status_bg)).border_color(hex(t.status_bg)).text_color(hex(t.status_fg)) } else { d.bg(hex(t.input_bg)).border_color(hex(t.border)).text_color(hex(t.fg)) })
        .hover(|s| s.border_color(hex(t.accent)))
        .child(label.into())
}

/// Small explanatory text in a side bar view.
pub(crate) fn note(text: impl Into<SharedString>, color: u32) -> Div {
    div().px_3().py_1().text_size(px(12.)).text_color(hex(color)).child(text.into())
}
