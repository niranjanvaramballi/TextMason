//! What the File, Edit, Search, View, Text, Language, Tools and Help commands share in the workbench: the settings in
//! effect, saving the small stores in order, and the upkeep before every frame. The commands are in `files`,
//! `text_commands`, `navigate`, `view_commands`, `macros_view`, `user_tools` and their neighbours.
use super::workbench::Workbench;
use crate::services::Services;
use futures::channel::mpsc::{unbounded, UnboundedSender};
use futures::StreamExt;
use crate::theme::Theme;
use gpui::{Context, FocusHandle, Task};
use crate::udl::Udl;
use serde_json::{json, Value};
use std::sync::Arc;

pub struct EditorUi {
    /// The settings as last loaded or changed.
    pub settings: Value,
    saves: UnboundedSender<(&'static str, Value)>,
    _saver: Task<()>,
    pub files: super::files::Files,
    pub places: super::navigate::Places,
    /// Ends of line counts that overtook the answer with the file's id (ui::large_view).
    pub large_events: Vec<Value>,
    pub macros: super::macros_view::Macros,
    pub tool_runs: super::user_tools::ToolRuns,
    pub on_top: bool,
    pub panels: super::view_commands::Panels,
    pub outline: super::side_views::OutlineUi,
    pub crumbs: super::breadcrumbs::Crumbs,
    pub clips: super::clips::Clips,
    pub find: super::find_panel::FindPanel,
    pub spelling: super::spell_view::Spelling,
    pub stores: super::stores::Stores,
    pub menu: super::menu_bar::MenuBar,
    /// Of each editor group: how far its tabs are scrolled, and the tab in front (with the number of tabs) at the last frame.
    pub(super) tab_scroll: [(gpui::ScrollHandle, std::cell::Cell<(Option<usize>, usize)>); 2],
    pub java: super::java_view::JavaUi,
}

impl EditorUi {
    pub fn new(services: &Services, workbench_focus: &FocusHandle, theme: Theme, cx: &mut Context<Workbench>) -> Self {
        // one writer, in order: an older list must never land on top of a newer one
        let (saves, mut queue) = unbounded::<(&'static str, Value)>();
        let svc = services.clone();
        let saver = cx.spawn(async move |this, cx| {
            while let Some((name, value)) = queue.next().await {
                if let Err(e) = svc.call("store:set", vec![json!(name), value]).await {
                    let _ = this.update(cx, |w, cx| w.report(format!("Could not save {name}.json: {e}"), true, cx));
                }
            }
        });
        Self {
            settings: tm_files::settings(services.host()),
            saves,
            _saver: saver,
            files: super::files::Files::new(services),
            places: Default::default(),
            large_events: vec![],
            macros: Default::default(),
            tool_runs: Default::default(),
            on_top: false,
            panels: Default::default(),
            outline: super::side_views::OutlineUi::new(workbench_focus, theme, cx),
            crumbs: Default::default(),
            clips: super::clips::Clips::new(workbench_focus, theme, cx),
            find: super::find_panel::FindPanel::new(workbench_focus, theme, load_store(services, "history"), cx),
            spelling: Default::default(),
            stores: super::stores::Stores::new(load_store(services, "keybindings")),
            menu: Default::default(),
            tab_scroll: Default::default(),
            java: Default::default(),
        }
    }

    /// Write a store in the background.
    pub fn save(&self, name: &'static str, value: Value) {
        // the writer lives as long as the workbench
        let _ = self.saves.unbounded_send((name, value));
    }
}

/// A store's content, read at once: these are small files that the service keeps in memory.
pub fn load_store(svc: &Services, name: &str) -> Value {
    svc.call_blocking("store:get", vec![json!(name)]).unwrap_or(Value::Null)
}

/// The user-defined languages that can be used, and what is wrong with the others.
pub fn user_languages(svc: &Services) -> (Vec<Arc<Udl>>, Vec<String>) {
    let (mut good, mut bad) = (vec![], vec![]);
    for def in load_store(svc, "languages")["languages"].as_array().into_iter().flatten() {
        match crate::udl::parse(def) {
            Ok(u) => good.push(Arc::new(u)),
            Err(e) => bad.push(e),
        }
    }
    // ---- languages of extensions come after the user's own (ui::ext_host)
    good.extend(svc.languages());
    (good, bad)
}

impl Workbench {
    /// New settings are in effect.
    pub(super) fn editing_settings(&mut self, values: &Value) {
        self.ed.settings = values.clone();
        self.state.look.apply(values);
    }

    /// Upkeep before every frame.
    pub(super) fn editing_sync(&mut self, cx: &mut Context<Self>) {
        self.state.settle_groups();
        if self.state.is_split() {
            self.state.follow_scroll(self.state.groups.focused);
        } else {
            self.other_layout = None;
        }
        self.panel_sync(cx);
        self.files_sync(cx);
        self.java_sync(cx);
        self.stores_sync(cx);
        self.side_views_sync(cx);
        self.spelling_sync(cx);
        let t = self.state.theme;
        for f in [&self.ed.find.find, &self.ed.find.with] {
            f.update(cx, |f, _| f.theme = t);
        }
    }

    /// Events of the services behind these commands; false when the event belongs to another part of the workbench.
    pub(super) fn on_editing_event(&mut self, channel: &str, payload: &Value, cx: &mut Context<Self>) -> bool {
        match channel {
            "large:event" => self.on_large_event(payload, cx),
            "tool:output" | "tool:exit" => self.on_tool_event(channel, payload, cx),
            "java:event" => self.on_java_event(payload, cx),
            _ => return false,
        }
        true
    }

    /// Run `f` on the active document as an editing command.
    pub(super) fn change(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut crate::document::Document)) {
        self.state.change_doc(f);
        self.close_completion();
        cx.notify();
    }
}
