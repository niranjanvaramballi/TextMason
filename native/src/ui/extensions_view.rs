//! The Extensions side bar view over tm-ext's `ext:*` channels: installed extensions, the marketplace, and installing
//! with the permissions shown first. View-model: [`crate::extensions`].
use super::editor_element::hex;
use super::features::{action_button, note};
use super::text_field::{FieldEvent, TextField};
use super::workbench::Workbench;
use crate::extensions::{install_form, is_risky, Card, CardAction, ExtModel, Extension, Market, Tab};
use crate::form::Form;
use crate::settings::Page;
use crate::state::SideView;
use crate::theme::Theme;
use gpui::prelude::*;
use gpui::{div, px, Context, Div, Entity, FocusHandle, FontWeight, PathPromptOptions, SharedString, Stateful, Subscription};
use serde_json::{json, Value};

pub const WIDTH: f32 = 340.0;

pub struct ExtUi {
    pub model: ExtModel,
    pub search: Entity<TextField>,
    _events: Vec<Subscription>,
}

impl ExtUi {
    pub fn new(workbench_focus: &FocusHandle, theme: Theme, cx: &mut Context<Workbench>) -> Self {
        let back = workbench_focus.clone();
        let search = cx.new(|cx| {
            let mut f = TextField::new(Some(back), theme, cx);
            f.placeholder = "Search the marketplace".into();
            f.cols = 32;
            f
        });
        let events = vec![cx.subscribe(&search, |this, _, e: &FieldEvent, cx| {
            if *e == FieldEvent::Cancel {
                this.features.dialog.update(cx, |d, cx| d.return_focus(cx));
            }
            cx.notify();
        })];
        Self { model: ExtModel::default(), search, _events: events }
    }
}

impl Workbench {
    pub fn show_extensions(&mut self, tab: Tab, cx: &mut Context<Self>) {
        self.state.sidebar = true;
        self.state.side_view = SideView::Extensions;
        let m = &mut self.features.ext.model;
        m.tab = tab;
        let load_market = tab == Tab::Marketplace && m.market.is_none();
        self.ext_refresh(cx);
        if load_market {
            self.ext_load_market(false, cx);
        }
        cx.notify();
    }

    fn ext_refresh(&mut self, cx: &mut Context<Self>) {
        let svc = self.services.clone();
        cx.spawn(async move |this, cx| {
            let list = svc.call("ext:list", vec![]).await;
            let Ok(runs_code) = this.update(cx, |this, cx| {
                match &list {
                    Ok(v) => this.features.ext.model.set_list(v),
                    Err(e) => this.report(e.clone(), true, cx),
                }
                cx.notify();
                this.features.ext.model.runs_code()
            }) else {
                return;
            };
            if runs_code {
                // starts the extension host if it is not running, which is also what notices a missing Node.js
                let started = svc.call("ext:activate", vec![json!("onStartup")]).await;
                let _ = this.update(cx, |this, cx| {
                    this.features.ext.model.host_started(started);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn ext_load_market(&mut self, refresh: bool, cx: &mut Context<Self>) {
        let m = &mut self.features.ext.model;
        if m.market_busy {
            return;
        }
        m.market_busy = true;
        m.market_error = None;
        let svc = self.services.clone();
        cx.spawn(async move |this, cx| {
            let r = svc.call("ext:marketplace", vec![json!({ "refresh": refresh })]).await;
            let _ = this.update(cx, |this, cx| {
                let m = &mut this.features.ext.model;
                m.market_busy = false;
                match r {
                    Ok(v) => m.market = Some(Market::parse(&v)),
                    Err(e) => m.market_error = Some(e),
                }
                // the index also tells which installed extensions have an update
                this.ext_refresh(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Download from the marketplace, show what it asks for, and install when the user agrees.
    pub fn ext_install_from_market(&mut self, id: String, cx: &mut Context<Self>) {
        if self.features.ext.model.installing.insert(id.clone()) {
            self.ext_install("ext:marketplaceInstall", id, cx);
        }
    }

    /// Install a local folder or .zip file.
    pub fn ext_install_from_disk(&mut self, folder: bool, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions { files: !folder, directories: folder, multiple: false, prompt: Some("Choose Extension".into()) });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else { return };
            let Some(path) = paths.into_iter().next() else { return };
            let _ = this.update(cx, |this, cx| this.ext_install("ext:inspect", path.to_string_lossy().into_owned(), cx));
        })
        .detach();
    }

    fn ext_install(&mut self, stage: &'static str, what: String, cx: &mut Context<Self>) {
        let svc = self.services.clone();
        cx.spawn(async move |this, cx| {
            let info = match svc.call(stage, vec![json!(what)]).await {
                Ok(i) => i,
                Err(e) => return finish(&this, cx, &what, Some((e, true))),
            };
            let Ok(rx) = this.update(cx, |this, cx| this.ask(install_form(&info), cx)) else { return };
            let token = info["token"].clone();
            if !matches!(rx.await, Ok(Some(_))) {
                let _ = svc.call("ext:discard", vec![token]).await;
                return finish(&this, cx, &what, None);
            }
            let name = format!("{} {}", info["displayName"].as_str().unwrap_or(""), info["version"].as_str().unwrap_or(""));
            let done = match svc.call("ext:install", vec![token]).await {
                Ok(_) => (format!("Installed {name}"), false),
                // the second question, about programs and the network, was answered with Cancel
                Err(e) if e == "installation cancelled" => ("Installation cancelled".into(), false),
                Err(e) => (e, true),
            };
            finish(&this, cx, &what, Some(done));
        })
        .detach();
        cx.notify();
    }

    pub fn ext_set_enabled(&mut self, id: String, on: bool, cx: &mut Context<Self>) {
        self.ext_call("ext:setEnabled", vec![json!(id), json!(on)], format!("{} {id}", if on { "Enabled" } else { "Disabled" }), cx);
    }

    pub fn ext_uninstall(&mut self, id: String, cx: &mut Context<Self>) {
        let rx = self.ask(Form::new(format!("Uninstall {id}?"), "Uninstall").detail("Its files are deleted. You can install it again later."), cx);
        cx.spawn(async move |this, cx| {
            if matches!(rx.await, Ok(Some(_))) {
                let _ = this.update(cx, |this, cx| this.ext_call("ext:uninstall", vec![json!(id)], format!("Uninstalled {id}"), cx));
            }
        })
        .detach();
    }

    pub fn ext_reload(&mut self, cx: &mut Context<Self>) {
        self.ext_call("ext:reload", vec![], "Extensions reloaded".into(), cx);
    }

    fn ext_call(&mut self, channel: &'static str, args: Vec<Value>, done: String, cx: &mut Context<Self>) {
        let svc = self.services.clone();
        cx.spawn(async move |this, cx| {
            let r = svc.call(channel, args).await;
            let _ = this.update(cx, |this, cx| {
                match r {
                    Ok(_) => this.report(done, false, cx),
                    Err(e) => this.report(e, true, cx),
                }
                this.ext_after_change(cx);
            });
        })
        .detach();
    }

    /// The installed list and the marketplace's "installed" marks follow every change.
    fn ext_after_change(&mut self, cx: &mut Context<Self>) {
        if self.features.ext.model.market.is_some() {
            self.ext_load_market(false, cx);
        } else {
            self.ext_refresh(cx);
        }
    }

    pub(super) fn on_ext_event(&mut self, ev: &Value, cx: &mut Context<Self>) {
        let m = &mut self.features.ext.model;
        match ev["type"].as_str() {
            Some("log") => m.add_log(ev["text"].as_str().unwrap_or("")),
            Some("state") => {
                if let Some(problem) = m.on_state(ev) {
                    self.report(problem, true, cx);
                }
            }
            Some("notify") if ev["method"] == "output.append" => m.add_log(ev["params"]["text"].as_str().unwrap_or("")),
            Some("request") => self.ext_request(ev, cx),
            _ => return,
        }
        cx.notify();
    }

    /// Something a running extension asks the editor to do. Every request gets an answer, or the extension would wait
    /// for ever.
    fn ext_request(&mut self, ev: &Value, cx: &mut Context<Self>) {
        let p = &ev["params"];
        let answer = match ev["method"].as_str().unwrap_or("") {
            "clipboard.read" => json!({ "result": cx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default() }),
            "clipboard.write" => {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(p["text"].as_str().unwrap_or("").into()));
                json!({ "result": null })
            }
            "message.show" => {
                let from = ev["ext"].as_str().unwrap_or("");
                self.report(format!("{from}: {}", p["message"].as_str().unwrap_or("")), p["severity"] == "error", cx);
                json!({ "result": null })
            }
            other => json!({ "error": format!("{other} is not available in the native preview of TextMason") }),
        };
        drop(self.services.call("ext:respond", vec![ev["rid"].clone(), answer]));
    }

    // ---- drawing

    pub(super) fn extensions_panel(&self, t: &Theme, cx: &mut Context<Self>) -> Div {
        let m = &self.features.ext.model;
        let tab = |id: &'static str, label: String, which: Tab| action_button(id, label, m.tab == which, t).on_click(cx.listener(move |this, _, _, cx| this.show_extensions(which, cx)));
        let installed = match m.updates() {
            0 => "Installed".into(),
            1 => "Installed (1 update)".into(),
            n => format!("Installed ({n} updates)"),
        };
        let header = div()
            .flex_none()
            .px_3()
            .py_1()
            .flex()
            .flex_col()
            .gap_1()
            .child(div().h(px(24.)).flex().items_center().text_size(px(11.)).text_color(hex(t.muted)).child("EXTENSIONS"))
            .child(div().flex().gap_1().child(tab("ext-tab-installed", installed, Tab::Installed)).child(tab("ext-tab-market", "Marketplace".into(), Tab::Marketplace)));
        let mut body = div().id("ext-body").flex_1().min_h_0().overflow_y_scroll().flex().flex_col().gap_1();
        if let Some(problem) = &m.node_problem {
            body = body.child(node_banner(problem, t).child(div().flex().child(action_button("ext-node", "Set Node.js Path…", false, t).on_click(cx.listener(|this, _, _, cx| {
                this.show_settings(Page::Settings, cx);
                this.features.settings.search.update(cx, |f, cx| f.set_text("node.path", cx));
            })))));
        }
        body = match m.tab {
            Tab::Installed => self.installed_tab(body, t, cx),
            Tab::Marketplace => self.market_tab(body, t, cx),
        };
        div().flex().flex_col().flex_1().min_h_0().child(header).child(body)
    }

    fn installed_tab(&self, mut body: Stateful<Div>, t: &Theme, cx: &mut Context<Self>) -> Stateful<Div> {
        let m = &self.features.ext.model;
        if m.list.is_empty() {
            body = body.child(note(if m.loaded { "No extensions installed." } else { "Loading…" }, t.muted));
        }
        body = body.children(m.list.iter().map(|x| self.extension_row(x, m.selected.as_ref() == Some(&x.id), t, cx)));
        body = body.child(
            div()
                .flex_none()
                .px_3()
                .pt_2()
                .flex()
                .flex_wrap()
                .gap_1()
                .child(action_button("ext-folder", "Install from Folder…", false, t).on_click(cx.listener(|this, _, _, cx| this.ext_install_from_disk(true, cx))))
                .child(action_button("ext-zip", "Install from .zip…", false, t).on_click(cx.listener(|this, _, _, cx| this.ext_install_from_disk(false, cx))))
                .child(action_button("ext-reload", "Reload", false, t).on_click(cx.listener(|this, _, _, cx| this.ext_reload(cx)))),
        );
        body = body.child(note("Install only extensions you trust.", t.muted));
        if !m.log.is_empty() {
            let tail = m.log[m.log.len().saturating_sub(12)..].join("\n");
            body = body.child(note("Log", t.muted)).child(div().flex_none().px_3().text_size(px(11.)).text_color(hex(t.muted)).child(tail));
        }
        body
    }

    fn extension_row(&self, x: &Extension, selected: bool, t: &Theme, cx: &mut Context<Self>) -> Div {
        let id = x.id.clone();
        let small = |s: String| div().text_size(px(11.)).text_color(hex(t.muted)).child(s);
        let row = div()
            .id(SharedString::from(format!("ext-{}", x.id)))
            .px_3()
            .py_1()
            .flex()
            .flex_col()
            .cursor_pointer()
            .hover(|d| d.bg(hex(t.hover)))
            .when(selected, |d| d.bg(hex(t.hover)))
            .child(div().flex().justify_between().child(div().font_weight(FontWeight::BOLD).child(x.name.clone())).child(small(x.status().to_string())))
            .child(small(format!("{} · {}{}", x.version, x.publisher, x.update.as_ref().map(|u| format!(" · update {u}")).unwrap_or_default())))
            .on_click(cx.listener(move |this, _, _, cx| {
                let m = &mut this.features.ext.model;
                m.selected = if m.selected.as_ref() == Some(&id) { None } else { Some(id.clone()) };
                cx.notify();
            }));
        let mut el = div().flex_none().flex().flex_col().child(row);
        if !selected {
            return el;
        }
        let line = |k: &str, v: String| div().text_size(px(12.)).child(format!("{k}: {v}"));
        let (update, toggle, remove, on) = (x.id.clone(), x.id.clone(), x.id.clone(), !x.enabled);
        el = el.child(
            div()
                .px_3()
                .pb_2()
                .flex()
                .flex_col()
                .gap_1()
                .when(!x.description.is_empty(), |d| d.child(small(x.description.clone())))
                .children(x.contributes.iter().map(|(k, v)| line(k, v.clone())))
                .child(line("Permissions", if x.permissions.is_empty() { "none".into() } else { x.permissions.join(", ") }))
                .when(!x.error.is_empty(), |d| d.child(line("Error", x.error.clone()).text_color(hex(t.error))))
                .when(!x.warnings.is_empty(), |d| d.child(line("Warnings", x.warnings.join("; "))))
                .child(line("Folder", x.dir.clone()))
                .child(
                    div()
                        .flex()
                        .gap_1()
                        .when_some(x.update.clone(), |d, u| {
                            d.child(action_button(format!("ext-update-{}", x.id), format!("Update to {u}"), true, t).on_click(cx.listener(move |this, _, _, cx| this.ext_install_from_market(update.clone(), cx))))
                        })
                        .when(!x.invalid(), |d| {
                            d.child(action_button(format!("ext-toggle-{}", x.id), if on { "Enable" } else { "Disable" }, false, t).on_click(cx.listener(move |this, _, _, cx| this.ext_set_enabled(toggle.clone(), on, cx))))
                        })
                        .child(action_button(format!("ext-uninstall-{}", x.id), "Uninstall", false, t).on_click(cx.listener(move |this, _, _, cx| this.ext_uninstall(remove.clone(), cx)))),
                ),
        );
        el
    }

    fn market_tab(&self, mut body: Stateful<Div>, t: &Theme, cx: &mut Context<Self>) -> Stateful<Div> {
        let ui = &self.features.ext;
        let m = &ui.model;
        body = body.child(
            div()
                .flex_none()
                .px_3()
                .flex()
                .items_center()
                .gap_1()
                .child(div().flex_1().min_w_0().child(ui.search.clone()))
                .child(action_button("ext-market-refresh", "Refresh", false, t).on_click(cx.listener(|this, _, _, cx| this.ext_load_market(true, cx)))),
        );
        if let Some(e) = &m.market_error {
            body = body.child(note(e.clone(), t.error));
        }
        let Some(market) = &m.market else {
            return if m.market_busy { body.child(note("Loading the marketplace…", t.muted)) } else { body };
        };
        if let Some(why) = &market.offline {
            body = body.child(note(format!("Offline: showing the saved list. {why}"), t.error));
        }
        let query = ui.search.read(cx).text();
        let cards: Vec<&Card> = market.matching(&query).collect();
        if cards.is_empty() {
            body = body.child(note(if query.is_empty() { "The marketplace lists no extensions yet." } else { "No extension matches the search." }, t.muted));
        }
        body = body.children(cards.into_iter().map(|c| self.market_card(c, t, cx)));
        if market.skipped > 0 {
            body = body.child(note(format!("{} invalid entries of the index were left out.", market.skipped), t.muted));
        }
        body.child(note(format!("Index: {}", market.url), t.muted))
    }

    fn market_card(&self, c: &Card, t: &Theme, cx: &mut Context<Self>) -> Div {
        let small = |s: String| div().text_size(px(11.)).text_color(hex(t.muted)).child(s);
        let busy = self.features.ext.model.installing.contains(&c.id);
        let install = |label: String| {
            let id = c.id.clone();
            action_button(format!("ext-install-{}", c.id), label, true, t).on_click(cx.listener(move |this, _, _, cx| this.ext_install_from_market(id.clone(), cx))).into_any_element()
        };
        let action = match c.action() {
            CardAction::Incompatible => small(format!("Needs TextMason {}", c.engine)).into_any_element(),
            CardAction::Installed => small("Installed".into()).into_any_element(),
            CardAction::Update => install(if busy { "Updating…".into() } else { format!("Update to {}", c.version) }),
            CardAction::Install => install(if busy { "Installing…".into() } else { "Install".into() }),
        };
        let permissions = c.permissions.iter().map(|(id, _)| div().px_1().rounded_sm().border_1().border_color(hex(if is_risky(id) { t.error } else { t.border })).text_size(px(11.)).child(id.clone()));
        let home = c.homepage.clone();
        div()
            .flex_none()
            .px_3()
            .py_2()
            .flex()
            .flex_col()
            .gap_1()
            .border_b_1()
            .border_color(hex(t.border))
            .child(div().flex().items_center().justify_between().child(div().font_weight(FontWeight::BOLD).child(format!("{} {}", c.name, c.version))).child(action))
            .child(small(format!("{}{}", c.publisher, c.installed.as_ref().map(|v| format!(" · installed {v}")).unwrap_or_default())))
            .when(!c.description.is_empty(), |d| d.child(div().text_size(px(12.)).child(c.description.clone())))
            .child(if c.permissions.is_empty() { small("No special permissions".into()) } else { div().flex().flex_wrap().gap_1().children(permissions) })
            .when(home.starts_with("https://"), |d| {
                d.child(div().flex().child(
                    div().id(SharedString::from(format!("ext-home-{}", c.id))).text_size(px(12.)).text_color(hex(t.accent)).cursor_pointer().child("Homepage").on_click(cx.listener(move |_, _, _, cx| cx.open_url(&home))),
                ))
            })
    }
}

fn node_banner(problem: &str, t: &Theme) -> Div {
    div()
        .flex_none()
        .mx_3()
        .my_1()
        .p_2()
        .flex()
        .flex_col()
        .gap_1()
        .border_1()
        .border_color(hex(t.error))
        .rounded_sm()
        .text_size(px(12.))
        .child(problem.to_string())
        .child(div().text_color(hex(t.muted)).child("Extensions without code (themes, languages, snippets) work without it."))
}

/// An install ended: clear its "Installing…" mark, say how it went and refresh the lists.
fn finish(this: &gpui::WeakEntity<Workbench>, cx: &mut gpui::AsyncApp, what: &str, message: Option<(String, bool)>) {
    let _ = this.update(cx, |this, cx| {
        this.features.ext.model.installing.remove(what);
        if let Some((text, error)) = message {
            this.report(text, error, cx);
        }
        this.ext_after_change(cx);
    });
}

#[cfg(all(test, feature = "test-support"))]
#[path = "extensions_tests.rs"]
mod tests;
