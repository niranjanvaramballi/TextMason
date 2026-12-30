//! Running extensions in the editor: their commands, keys, menu entries, languages, snippets, themes, status bar items
//! and suggestions, and the questions they ask. The extensions themselves run in tm-ext's host process; documents are
//! mirrored to it, and everything goes through one queue so that it arrives in the order it happened.
use super::actions;
use super::compare_view::with_eol;
use super::editor_element::hex;
use super::flow::Flow;
use super::quick_pick::PickItem;
use super::results_view::RowKind;
use super::workbench::Workbench;
use crate::menu;
use crate::editor::EditorModel;
use crate::ext_points::{read, Contributions};
use crate::form::Form;
use crate::markdown::{self, Block};
use crate::theme::Theme;
use futures::channel::{mpsc, oneshot};
use futures::StreamExt;
use gpui::prelude::*;
use gpui::{div, Action, AnyElement, ClipboardItem, Context, KeyBinding};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;
use std::time::Duration;
use tm_core::Res;

/// Larger documents are not copied to the extension host.
const MAX_MIRROR: usize = 5 << 20;
const CHANNEL_LINES: usize = 5000;

/// Run a command of an extension.
#[derive(Clone, Debug, PartialEq, Action)]
#[action(namespace = textmason, no_json)]
pub struct RunExtensionCommand(pub String);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatusItem {
    pub text: String,
    pub tooltip: String,
    pub command: Option<String>,
    pub left: bool,
    pub visible: bool,
}

struct Provider {
    kind: String,
    languages: Vec<String>,
    triggers: Vec<String>,
}

enum Msg {
    Doc(&'static str, Value),
    Run(String, Value, oneshot::Sender<Res>),
    /// A question about a document, asked after its latest changes.
    Provide(i64, Value, oneshot::Sender<Res>),
}

#[derive(Default)]
pub struct ExtHost {
    pub contributions: Contributions,
    /// Commands running extensions registered without naming them in their manifest.
    dynamic: HashSet<String>,
    pub status: BTreeMap<String, StatusItem>,
    providers: HashMap<i64, Provider>,
    channels: BTreeMap<String, Vec<String>>,
    queue: Option<mpsc::UnboundedSender<Msg>>,
    /// Document id to the address and version the host has.
    mirrored: HashMap<u64, (String, u64)>,
    /// Documents whose newest text is sent in a moment.
    waiting: HashSet<u64>,
    active: Value,
    languages: HashSet<String>,
    /// The folder the host was told about; `None` before the first time.
    folder: Option<Option<String>>,
}

impl Workbench {
    /// Read the installed extensions and start those that run code. Called once when the app starts.
    pub fn start_extensions(&mut self, cx: &mut Context<Self>) {
        self.ext_refresh(cx);
    }

    /// The contributions changed: put them where the editor looks for them.
    pub(super) fn ext_apply(&mut self, answer: &Value, cx: &mut Context<Self>) {
        let mac = cfg!(target_os = "macos");
        let own: Vec<String> = actions::table().iter().flat_map(|c| c.1).filter_map(|k| actions::key_for_platform(k, mac)).collect();
        let c = read(answer, &own, mac);
        for p in &c.problems {
            self.ext_log("Extensions", &format!("[error] {p}"));
        }
        let host = &mut self.tools.ext;
        let languages_changed = host.contributions.languages.iter().map(|l| &l.id).ne(c.languages.iter().map(|l| &l.id)) || !c.languages.is_empty();
        self.services.set_languages(c.languages.clone());
        let bindings = extension_bindings(&c, cx);
        let keys_changed = !bindings.is_empty() || host.contributions.commands.iter().any(|x| !x.keys.is_empty());
        host.contributions = c;
        if keys_changed {
            // GPUI cannot take single bindings away
            self.rebind_keys(bindings, cx);
        }
        self.update_palette();
        if languages_changed {
            let svc = self.services.clone();
            for d in &mut self.state.docs {
                super::workbench::apply_settings(&svc, &mut d.doc);
            }
        }
        let settings = tm_files::settings(self.services.host());
        self.apply_theme_setting(&settings);
        cx.notify();
    }

    pub(super) fn rebind_keys(&mut self, extra: Vec<KeyBinding>, cx: &mut Context<Self>) {
        // ---- with the shortcuts of the user's own (ui::stores)
        let own = actions::bindings(&self.ed.stores.keys, cfg!(target_os = "macos"), cx);
        cx.clear_key_bindings();
        cx.bind_keys(own);
        cx.bind_keys(extra);
    }

    pub(super) fn ext_bindings(&self, cx: &gpui::App) -> Vec<KeyBinding> {
        extension_bindings(&self.tools.ext.contributions, cx)
    }

    /// The command palette lists TextMason's commands and then those of extensions.
    pub(super) fn update_palette(&mut self) {
        let mac = cfg!(target_os = "macos");
        let extra = self.tools.ext.contributions.commands.iter().filter(|c| c.in_palette).map(|c| (c.title.clone(), c.keys.first().map(|k| actions::pretty_key(k, mac)).unwrap_or_default(), c.id.clone())).collect();
        self.set_extension_commands(extra);
    }

    /// The colour theme of an extension with this id.
    pub(super) fn ext_theme(&self, id: &str) -> Option<Theme> {
        self.tools.ext.contributions.themes.iter().find(|t| t.id == id).map(|t| t.theme)
    }

    /// (label, keys, action) of the entries extensions add to the editor's menu.
    pub(super) fn ext_menu(&self) -> Vec<(String, String, Box<dyn Action>)> {
        let c = &self.tools.ext.contributions;
        let mac = cfg!(target_os = "macos");
        c.editor_menu
            .iter()
            .filter_map(|(_, id)| {
                let x = c.commands.iter().find(|x| x.id == *id)?;
                let label = x.title.split_once(": ").map_or(x.title.clone(), |t| t.1.to_string());
                Some((label, x.keys.first().map(|k| actions::pretty_key(k, mac)).unwrap_or_default(), Box::new(RunExtensionCommand(id.clone())) as Box<dyn Action>))
            })
            .collect()
    }

    // ---- the queue to the host

    fn ext_send(&mut self, m: Msg, cx: &mut Context<Self>) {
        let queue = self.tools.ext.queue.get_or_insert_with(|| {
            let (tx, mut rx) = mpsc::unbounded::<Msg>();
            let svc = self.services.clone();
            cx.spawn(async move |_, cx| {
                while let Some(m) = rx.next().await {
                    // document events are waited for; questions only start in order, their answers may take long
                    let (call, reply) = match m {
                        Msg::Doc(name, data) => {
                            let _ = svc.call("ext:docEvent", vec![json!(name), data]).await;
                            continue;
                        }
                        Msg::Run(id, args, reply) => (svc.call("ext:executeCommand", vec![json!(id), args]), reply),
                        Msg::Provide(handle, params, reply) => (svc.call("ext:provide", vec![json!(handle), params]), reply),
                    };
                    cx.spawn(async move |_| reply.send(call.await)).detach();
                }
            })
            .detach();
            tx
        });
        // the queue lives as long as the workbench
        let _ = queue.unbounded_send(m);
    }

    /// Run a command an extension registered; the documents it may look at are brought up to date first.
    pub fn ext_run(&mut self, id: &str, args: Value, cx: &mut Context<Self>) -> oneshot::Receiver<Res> {
        self.ext_mirror(true, cx);
        let (tx, rx) = oneshot::channel();
        self.ext_send(Msg::Run(id.to_string(), args, tx), cx);
        rx
    }

    pub(super) fn ext_command(&mut self, id: String, cx: &mut Context<Self>) {
        let answer = self.ext_run(&id, json!([]), cx);
        cx.spawn(async move |this, cx| {
            if let Ok(Err(e)) = answer.await {
                let _ = this.update(cx, |w, cx| {
                    w.ext_log("Extensions", &format!("[error] {e}"));
                    w.report(e, true, cx);
                });
            }
        })
        .detach();
    }

    // ---- documents

    fn ext_address(&self, i: usize) -> String {
        let d = &self.state.docs[i].doc;
        d.path.as_ref().map_or_else(|| format!("untitled:{}", d.title()), |p| tm_lsp::path_to_uri(&p.to_string_lossy()))
    }

    fn ext_payload(&self, i: usize) -> Value {
        let d = &self.state.docs[i].doc;
        let text = if d.model.len_chars() > MAX_MIRROR { String::new() } else { with_eol(d.model.text(), d.eol) };
        json!({ "uri": self.ext_address(i), "path": d.path.as_ref().map(|p| p.to_string_lossy()), "languageId": d.mode.id, "version": d.model.version(), "text": text })
    }

    /// Tell the host about documents that opened, closed or changed and about the selection. Changes wait a moment
    /// unless `now`.
    fn ext_mirror(&mut self, now: bool, cx: &mut Context<Self>) {
        let gone: Vec<u64> = self.tools.ext.mirrored.keys().copied().filter(|id| self.state.index_of(*id).is_none()).collect();
        for id in gone {
            if let Some((uri, _)) = self.tools.ext.mirrored.remove(&id) {
                self.ext_send(Msg::Doc("docClose", json!({ "uri": uri })), cx);
            }
        }
        for i in 0..self.state.docs.len() {
            let (id, version, uri) = (self.state.docs[i].id, self.state.docs[i].doc.model.version(), self.ext_address(i));
            let known = self.tools.ext.mirrored.get(&id).cloned();
            let event = match known {
                Some((u, v)) if u == uri && v == version => continue,
                Some((u, _)) if u == uri => {
                    if !now {
                        self.ext_change_soon(id, cx);
                        continue;
                    }
                    "docChange"
                }
                // Save As gave the document another address
                Some((u, _)) => {
                    self.ext_send(Msg::Doc("docClose", json!({ "uri": u })), cx);
                    "docOpen"
                }
                None => "docOpen",
            };
            let payload = self.ext_payload(i);
            self.ext_send(Msg::Doc(event, payload), cx);
            self.tools.ext.mirrored.insert(id, (uri, version));
        }
        let active = match self.state.active {
            Some(i) => json!({ "uri": self.ext_address(i), "selections": self.state.docs[i].doc.model.selections().iter().map(|s| wire_range(&self.state.docs[i].doc.model, s.range())).collect::<Vec<_>>() }),
            None => json!({ "uri": null, "selections": [] }),
        };
        if active != self.tools.ext.active {
            self.tools.ext.active = active.clone();
            self.ext_send(Msg::Doc("active", active), cx);
        }
    }

    fn ext_change_soon(&mut self, id: u64, cx: &mut Context<Self>) {
        if !self.tools.ext.waiting.insert(id) {
            return;
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(250)).await;
            let _ = this.update(cx, |w, cx| {
                w.tools.ext.waiting.remove(&id);
                w.ext_mirror(true, cx);
            });
        })
        .detach();
    }

    /// Per frame, while an extension that runs code is enabled.
    pub(super) fn ext_sync(&mut self, cx: &mut Context<Self>) {
        if !self.tools.ext.contributions.has_code {
            return;
        }
        let folder = &self.state.explorer.root;
        if self.tools.ext.folder.as_ref() != Some(folder) {
            self.tools.ext.folder = Some(folder.clone());
            // fire and forget: a failure is in the extension log
            drop(self.services.call("ext:setWorkspace", vec![json!(folder)]));
        }
        self.ext_mirror(false, cx);
        for i in 0..self.state.docs.len() {
            let language = self.state.docs[i].doc.mode.id.clone();
            if !self.tools.ext.languages.contains(&language) {
                self.tools.ext.languages.insert(language.clone());
                // fire and forget: extensions waiting for this language start
                drop(self.services.call("ext:activate", vec![json!(format!("onLanguage:{language}"))]));
            }
        }
    }

    pub(super) fn ext_saved(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some((uri, _)) = self.tools.ext.mirrored.get(&id).cloned() {
            self.ext_mirror(true, cx);
            self.ext_send(Msg::Doc("docSave", json!({ "uri": uri })), cx);
        }
    }

    // ---- what the host tells

    pub(super) fn ext_log(&mut self, channel: &str, text: &str) {
        let lines = self.tools.ext.channels.entry(channel.to_string()).or_default();
        lines.extend(text.replace("\r\n", "\n").trim_end_matches('\n').lines().map(String::from));
        let extra = lines.len().saturating_sub(CHANNEL_LINES);
        lines.drain(..extra);
    }

    pub fn ext_show_output(&mut self, channel: Option<&str>, cx: &mut Context<Self>) {
        let channel = channel.unwrap_or("Extensions");
        let text = self.tools.ext.channels.get(channel).map(|l| l.join("\n")).unwrap_or_default();
        self.tools.results.start(format!("Extension Output: {channel}"));
        self.tools.results.print(&text, RowKind::Line);
        cx.notify();
    }

    pub(super) fn ext_host_reset(&mut self) {
        let e = &mut self.tools.ext;
        e.dynamic.clear();
        e.status.clear();
        e.providers.clear();
        // the new host process knows no documents
        e.mirrored.clear();
        e.active = Value::Null;
        e.languages.clear();
        e.folder = None;
    }

    pub(super) fn ext_notify(&mut self, method: &str, p: &Value, cx: &mut Context<Self>) {
        let text = |k: &str| p[k].as_str().unwrap_or_default().to_string();
        let words = |v: &Value| v.as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from).collect::<Vec<_>>();
        let e = &mut self.tools.ext;
        match method {
            "command.register" => {
                e.dynamic.insert(text("command"));
            }
            "command.unregister" => {
                e.dynamic.remove(&text("command"));
            }
            "provider.register" => {
                if let Some(handle) = p["handle"].as_i64() {
                    e.providers.insert(handle, Provider { kind: text("kind"), languages: words(&p["languages"]), triggers: words(&p["triggerCharacters"]) });
                }
            }
            "provider.unregister" => {
                p["handle"].as_i64().map(|h| e.providers.remove(&h));
            }
            "status.update" => {
                let item = StatusItem { text: text("text"), tooltip: text("tooltip"), command: p["command"].as_str().map(String::from), left: p["alignment"] == "left", visible: p["visible"] == true };
                e.status.insert(text("key"), item);
            }
            "status.dispose" => {
                e.status.remove(&text("key"));
            }
            "output.append" => self.ext_log(&text("channel"), &text("text")),
            "output.clear" => {
                e.channels.remove(&text("channel"));
            }
            "output.show" => self.ext_show_output(p["channel"].as_str(), cx),
            _ => {}
        }
        cx.notify();
    }

    /// Something a running extension asks. Every question gets an answer, or the extension would wait for ever.
    pub(super) fn ext_request(&mut self, ev: &Value, cx: &mut Context<Self>) {
        let (rid, ext, method, p) = (ev["rid"].clone(), ev["ext"].as_str().unwrap_or_default().to_string(), ev["method"].as_str().unwrap_or_default().to_string(), ev["params"].clone());
        self.flow(cx, move |f| async move {
            let answer = match f.ext_answer(&ext, &method, &p).await {
                Ok(v) => json!({ "result": v }),
                Err(e) => json!({ "error": e }),
            };
            f.call("ext:respond", vec![rid, answer]).await.ok().map(|_| ())
        });
    }

    fn doc_at(&self, uri: &str) -> Option<usize> {
        (0..self.state.docs.len()).find(|i| self.ext_address(*i) == uri)
    }

    fn ext_edit(&mut self, p: &Value) -> Result<(), String> {
        let i = p["uri"].as_str().and_then(|u| self.doc_at(u)).ok_or("the document is no longer open")?;
        let d = &mut self.state.docs[i].doc;
        let mut edits: Vec<(Range<usize>, String)> = p["edits"].as_array().into_iter().flatten().filter_map(|e| Some((range_of(&d.model, &e["range"])?, e["text"].as_str()?.replace("\r\n", "\n")))).collect();
        edits.sort_by_key(|(r, _)| (r.start, r.end));
        if edits.windows(2).any(|w| w[1].0.start < w[0].0.end) {
            return Err("the edits overlap".into());
        }
        d.model.apply_edits(edits);
        d.sync_syntax();
        if self.state.active == Some(i) {
            self.state.document_edited();
        }
        Ok(())
    }

    fn ext_insert_snippet(&mut self, p: &Value) -> Result<(), String> {
        let i = p["uri"].as_str().and_then(|u| self.doc_at(u)).filter(|i| self.state.active == Some(*i)).ok_or("the document is not in the active editor")?;
        let d = &mut self.state.docs[i].doc;
        if let Some(r) = range_of(&d.model, &p["range"]) {
            d.model.set_selections(vec![crate::editor::Selection::new(r.start, r.end)], 0);
        }
        let s = d.model.primary();
        // typed over the selection: the text before the end of it is what the snippet replaces
        d.model.set_caret(s.end());
        let (text, select) = crate::lsp::expand_snippet(&p["snippet"].as_str().unwrap_or_default().replace("\r\n", "\n"));
        d.model.complete(s.range().len(), 0, &text, select);
        self.state.document_edited();
        Ok(())
    }

    // ---- suggestions, hover and formatting

    /// Handles of the providers of this kind for a language.
    fn ext_providers(&self, kind: &str, language: &str) -> Vec<i64> {
        let mut out: Vec<i64> = self.tools.ext.providers.iter().filter(|(_, p)| p.kind == kind && p.languages.iter().any(|l| l == language || l == "*")).map(|(h, _)| *h).collect();
        out.sort_unstable();
        out
    }

    pub(super) fn ext_triggers(&self, typed: &str) -> bool {
        let Some(d) = self.state.doc() else { return false };
        self.tools.ext.providers.values().any(|p| p.kind == "completion" && p.languages.contains(&d.doc.mode.id) && p.triggers.iter().any(|t| t == typed))
    }

    /// Ask every provider about the active document. The answers come in the order of the providers.
    fn ext_ask(&mut self, kind: &str, extra: Value, cx: &mut Context<Self>) -> Vec<oneshot::Receiver<Res>> {
        let Some(i) = self.state.active else { return vec![] };
        let handles = self.ext_providers(kind, &self.state.docs[i].doc.mode.id.clone());
        if handles.is_empty() {
            return vec![];
        }
        self.ext_mirror(true, cx);
        let mut params = json!({ "kind": kind, "uri": self.ext_address(i), "document": self.ext_payload(i) });
        if let (Some(p), Some(x)) = (params.as_object_mut(), extra.as_object()) {
            p.extend(x.clone());
        }
        handles
            .into_iter()
            .map(|h| {
                let (tx, rx) = oneshot::channel();
                self.ext_send(Msg::Provide(h, params.clone(), tx), cx);
                rx
            })
            .collect()
    }

    fn ext_position(&self) -> Value {
        self.state.doc().map_or(Value::Null, |d| wire_position(&d.doc.model, d.doc.model.primary().head))
    }

    /// Snippets for the active document as completion items: the user's own and those of extensions.
    pub(super) fn snippet_items(&self) -> Vec<Value> {
        let Some(d) = self.state.doc() else { return vec![] };
        let language = &d.doc.mode.id;
        let mine = super::editing::load_store(&self.services, "snippets");
        let mine = mine["snippets"].as_array().into_iter().flatten().filter(|s| matches!(s["language"].as_str(), None | Some("" | "*")) || s["language"] == language.as_str());
        let mine = mine.filter_map(|s| Some((s["prefix"].as_str()?.to_string(), s["body"].as_str()?.to_string(), s["description"].as_str().unwrap_or("Snippet").to_string())));
        let theirs = self.tools.ext.contributions.snippets.iter().filter(|s| s.language == *language).map(|s| (s.prefix.clone(), s.body.clone(), s.description.clone()));
        mine.chain(theirs).map(|(prefix, body, description)| json!({ "label": prefix, "kind": 15, "detail": description, "insertText": body, "insertTextFormat": 2, "textmason": true })).collect()
    }

    pub(super) fn ext_completions(&mut self, cx: &mut Context<Self>) -> Vec<oneshot::Receiver<Res>> {
        let at = self.ext_position();
        self.ext_ask("completion", json!({ "position": at }), cx)
    }

    pub(super) fn ext_hovers(&mut self, pos: usize, cx: &mut Context<Self>) -> Vec<oneshot::Receiver<Res>> {
        let at = self.state.doc().map_or(Value::Null, |d| wire_position(&d.doc.model, pos));
        self.ext_ask("hover", json!({ "position": at }), cx)
    }

    /// Format the active document with an extension's formatter. False when there is none for its language.
    pub(super) fn ext_format(&mut self, cx: &mut Context<Self>) -> bool {
        let Some((id, version, options)) = self.state.doc().map(|d| (d.id, d.doc.model.version(), json!({ "tabSize": d.doc.model.tab_size, "insertSpaces": d.doc.model.insert_spaces }))) else { return false };
        let mut answers = self.ext_ask("formatting", json!({ "options": options }), cx);
        if answers.is_empty() {
            return false;
        }
        let first = answers.remove(0);
        self.flow(cx, move |f| async move {
            let edits = match first.await.ok()? {
                Ok(v) => v,
                Err(e) => {
                    f.fail(e);
                    return None;
                }
            };
            f.update(|w, _| {
                let Some(i) = w.state.index_of(id).filter(|i| w.state.docs[*i].doc.model.version() == version) else { return };
                let uri = w.ext_address(i);
                if let Err(e) = w.ext_edit(&json!({ "uri": uri, "edits": edits })) {
                    w.state.set_status(e, true);
                }
            })
        });
        true
    }

    // ---- status bar

    pub(super) fn ext_status_items(&self, left: bool, cx: &mut Context<Self>) -> Vec<AnyElement> {
        self.tools
            .ext
            .status
            .iter()
            .filter(|(_, s)| s.visible && !s.text.is_empty() && s.left == left)
            .map(|(key, s)| {
                let (selector, tip) = (format!("ext-status-{key}"), s.tooltip.clone());
                let el = div().id(gpui::SharedString::from(selector.clone())).debug_selector(move || selector).child(s.text.clone());
                let el = if tip.is_empty() { el } else { el.tooltip(move |_, cx| cx.new(|_| Tip(tip.clone())).into()) };
                match s.command.clone() {
                    Some(c) => el.cursor_pointer().on_click(cx.listener(move |w, _, _, cx| w.ext_command(c.clone(), cx))).into_any_element(),
                    None => el.into_any_element(),
                }
            })
            .collect()
    }

    pub fn ext_choose_theme(&mut self, cx: &mut Context<Self>) {
        let items: Vec<PickItem> = self.tools.ext.contributions.themes.iter().map(|t| PickItem::new(t.label.clone(), t.extension.clone(), t.id.clone())).collect();
        if items.is_empty() {
            return self.report("No installed extension contributes a color theme.", false, cx);
        }
        self.flow(cx, |f| async move {
            let id = f.pick("Select color theme", items).await?.text();
            f.update(|w, _| w.save_settings(json!({ "workbench.theme": id })))
        });
    }

    /// Enable, disable or uninstall an extension chosen from a list.
    pub fn ext_manage(&mut self, what: &'static str, cx: &mut Context<Self>) {
        self.flow(cx, move |f| async move {
            let list = f.call("ext:list", vec![]).await.ok()?;
            let fits = |x: &Value| match what {
                "Enable" => x["enabled"] != true && x["state"] != "invalid",
                "Disable" => x["enabled"] == true,
                _ => true,
            };
            let s = |x: &Value, k: &str| x[k].as_str().unwrap_or_default().to_string();
            let items = list.as_array().into_iter().flatten().filter(|x| fits(x)).map(|x| PickItem::new(s(x, "displayName"), format!("{} {}", s(x, "id"), s(x, "version")), x["id"].clone())).collect();
            let id = f.pick(format!("{what} which extension?"), items).await?.text();
            f.update(|w, cx| match what {
                "Uninstall" => w.ext_uninstall(id, cx),
                _ => w.ext_set_enabled(id, what == "Enable", cx),
            })
        });
    }
}

/// The explanation shown while the pointer rests on a status bar item.
struct Tip(String);
impl Render for Tip {
    fn render(&mut self, _: &mut gpui::Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = super::panes::theme(cx);
        div().max_w(gpui::px(420.)).px_2().py_1().rounded_sm().bg(hex(t.sidebar_bg)).border_1().border_color(hex(t.border)).text_size(gpui::px(12.)).text_color(hex(t.fg)).child(self.0.clone())
    }
}

impl Flow {
    async fn ext_answer(&self, ext: &str, method: &str, p: &Value) -> Res {
        const GONE: &str = "the window was closed";
        let text = |k: &str| p[k].as_str().unwrap_or_default().to_string();
        match method {
            "clipboard.read" => self.update(|_, cx| json!(cx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default())).ok_or(GONE.into()),
            "clipboard.write" => self.update(|_, cx| cx.write_to_clipboard(ClipboardItem::new_string(text("text")))).map(|_| Value::Null).ok_or(GONE.into()),
            "message.show" => {
                let buttons: Vec<String> = p["items"].as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from).collect();
                let error = p["severity"] == "error";
                let name = self.update(|w, _| w.features.ext.model.list.iter().find(|x| x.id == ext).map(|x| x.name.clone())).flatten().unwrap_or_else(|| ext.to_string());
                let message = format!("{name}: {}", text("message"));
                if buttons.is_empty() {
                    if error { self.fail(message) } else { self.note(message) }
                    return Ok(Value::Null);
                }
                let answer = self.update(|w, cx| w.notice(message, error, buttons.clone(), cx)).ok_or(GONE)?;
                Ok(json!(answer.await.ok().flatten().and_then(|i| buttons.get(i))))
            }
            "quickPick" => {
                let s = |x: &Value, k: &str| x[k].as_str().unwrap_or_default().to_string();
                let items = p["items"].as_array().into_iter().flatten().enumerate();
                let items = items.map(|(i, x)| PickItem::new(s(x, "label"), [s(x, "description"), s(x, "detail")].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" · "), i)).collect();
                Ok(self.pick(text("placeholder"), items).await.map_or(Value::Null, |i| i.value))
            }
            "inputBox" => {
                let title = [text("prompt"), text("placeholder")].into_iter().find(|t| !t.is_empty()).unwrap_or_else(|| ext.to_string());
                let form = Form::new(title, "OK").text("value", "", text("value")).placeholder(text("placeholder"));
                Ok(self.form(form).await.map_or(Value::Null, |a| json!(a.text("value"))))
            }
            "command.execute" => {
                let id = text("command");
                let own = self.update(|w, _| w.tools.ext.dynamic.contains(&id) || w.tools.ext.contributions.commands.iter().any(|c| c.id == id)).ok_or(GONE)?;
                if own {
                    let args = if p["args"].is_array() { p["args"].clone() } else { json!([]) };
                    return self.update(|w, cx| w.ext_run(&id, args, cx)).ok_or(GONE)?.await.unwrap_or_else(|_| Err(GONE.into()));
                }
                let make = title_of_command(&id).and_then(|t| actions::table().into_iter().find(|c| c.0 == t)).map(|c| c.2);
                let make = make.ok_or_else(|| format!("unknown command {id}"))?;
                self.update(|w, cx| {
                    w.in_window(cx, move |w, window, cx| {
                        window.focus(&w.focus_handle, cx);
                        window.dispatch_action(make(), cx);
                    });
                });
                Ok(Value::Null)
            }
            "editor.edit" => self.update(|w, _| w.ext_edit(p)).ok_or(GONE)?.map(|_| json!(true)),
            "editor.insertSnippet" => self.update(|w, _| w.ext_insert_snippet(p)).ok_or(GONE)?.map(|_| json!(true)),
            other => Err(format!("{other} is not available")),
        }
    }
}

/// Completion items of an extension's answer in the form language servers use.
pub(super) fn completion_items(answer: &Value) -> Vec<Value> {
    const KINDS: [&str; 25] = [
        "text", "method", "function", "constructor", "field", "variable", "class", "interface", "module", "property", "unit", "value", "enum", "keyword", "snippet", "color", "file", "reference", "folder", "enumMember", "constant",
        "struct", "event", "operator", "typeParameter",
    ];
    let one = |i: &Value| {
        let kind = KINDS.iter().position(|k| i["kind"] == *k).map_or(1, |k| k + 1);
        json!({ "label": i["label"], "kind": kind, "detail": i["detail"], "sortText": i["sortText"], "insertText": i["insertText"], "insertTextFormat": if i["snippet"] == true { 2 } else { 1 }, "textmason": true })
    };
    answer.as_array().into_iter().flatten().map(one).collect()
}

/// Hover text of an extension: a list of Markdown texts.
pub(super) fn hover_blocks(answer: &Value) -> Vec<Block> {
    answer["contents"].as_array().into_iter().flatten().filter_map(Value::as_str).flat_map(markdown::parse).collect()
}

/// Extensions count lines and UTF-16 columns from 1.
fn wire_position(m: &EditorModel, pos: usize) -> Value {
    let (line, col) = m.utf16_pos(pos);
    json!({ "lineNumber": line + 1, "column": col + 1 })
}

fn wire_range(m: &EditorModel, r: Range<usize>) -> Value {
    let (a, b) = (m.utf16_pos(r.start), m.utf16_pos(r.end));
    json!({ "startLineNumber": a.0 + 1, "startColumn": a.1 + 1, "endLineNumber": b.0 + 1, "endColumn": b.1 + 1 })
}

fn range_of(m: &EditorModel, v: &Value) -> Option<Range<usize>> {
    let n = |k: &str| v[k].as_u64().map(|n| (n as usize).saturating_sub(1));
    let (a, b) = (m.pos_from_utf16(n("startLineNumber")?, n("startColumn")?), m.pos_from_utf16(n("endLineNumber")?, n("endColumn")?));
    Some(a.min(b)..a.max(b))
}

/// Extensions may use the web UI's second name of Commit; a title has only one id in the menus.
fn title_of_command(id: &str) -> Option<&'static str> {
    menu::title_of(if id == "git.commitStaged" { "git.commit" } else { id })
}

/// The shortcuts extensions ask for.
fn extension_bindings(c: &Contributions, cx: &gpui::App) -> Vec<KeyBinding> {
    c.commands.iter().flat_map(|x| x.keys.iter().filter_map(move |k| extension_key(k, &x.id, cx))).collect()
}

pub(super) fn register(el: gpui::Div, cx: &mut Context<Workbench>) -> gpui::Div {
    el.on_action(cx.listener(|w, a: &RunExtensionCommand, _, cx| w.ext_command(a.0.clone(), cx)))
}

#[cfg(all(test, feature = "test-support"))]
#[path = "ext_host_tests.rs"]
mod tests;

/// A key from a manifest is not known when the program is built, and a wrong one must not stop the program.
fn extension_key(key: &str, command: &str, cx: &gpui::App) -> Option<KeyBinding> {
    let context = gpui::KeyBindingContextPredicate::parse(actions::CONTEXT).ok()?;
    KeyBinding::load(key, Box::new(RunExtensionCommand(command.into())), Some(context.into()), false, None, cx).ok()
}
