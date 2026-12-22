//! The Remote side bar view over tm-remote's `remote:*` channels: saved sites, connecting (secrets are asked for in
//! masked fields and go only into the `remote:connect` call), the folder tree of each connection, remote files in
//! ordinary tabs, and SSH / container terminals in the terminal panel. View-model: [`crate::remote`].
use super::editor_element::hex;
use super::features::{action_button, note};
use super::terminal_view::RemoteShell;
use super::workbench::{apply_settings, Workbench};
use crate::document::Document;
use crate::form::Form;
use crate::remote::{
    check_name, connect_args, container_options, decode, encode, eol_of, error_code, join, parent_of, parse_entries, plain_error, secret_question, Conn, Entry, Listing, RemoteModel, Row, Secret, Site,
};
use crate::state::SideView;
use crate::theme::Theme;
use gpui::prelude::*;
use gpui::{div, px, svg, AsyncApp, ClipboardItem, Context, Div, SharedString, Stateful, Task, WeakEntity};
use serde_json::{json, Value};
use std::path::PathBuf;

#[derive(Default)]
pub struct RemoteUi {
    pub model: RemoteModel,
}

const MAX_ATTEMPTS: usize = 5;

impl Workbench {
    pub fn show_remote(&mut self, cx: &mut Context<Self>) {
        self.state.sidebar = true;
        self.state.side_view = SideView::Remote;
        self.remote_load_sites(cx);
        cx.notify();
    }

    fn remote_load_sites(&mut self, cx: &mut Context<Self>) {
        let svc = self.services.clone();
        cx.spawn(async move |this, cx| {
            let sites = svc.call("remote:sites", vec![]).await;
            let _ = this.update(cx, |this, cx| match sites {
                Ok(v) => {
                    this.features.remote.model.set_sites(&v);
                    cx.notify();
                }
                Err(e) => this.report(e, true, cx),
            });
        })
        .detach();
    }

    // ---- connecting

    /// Fill in a site, save it if wanted, and connect (then open a terminal when `shell` is set).
    pub fn remote_new_connection(&mut self, shell: bool, cx: &mut Context<Self>) {
        let site = Site { kind: "sftp".into(), ..Site::default() };
        let rx = self.ask(site.form(), cx);
        let svc = self.services.clone();
        cx.spawn(async move |this, cx| {
            let Ok(Some(a)) = rx.await else { return };
            let mut target = match site.from_answers(&a) {
                Ok(s) => s,
                Err(e) => return say(&this, cx, e, true),
            };
            if a.checked("save") {
                match svc.call("remote:saveSite", vec![target.to_json()]).await {
                    Ok(v) => target = Site::parse(&v),
                    Err(e) => return say(&this, cx, e, true),
                }
            }
            let secret = Some(a.text("secret")).filter(|s| !s.is_empty()).map(|s| Secret { text: s.into(), remember: a.checked("remember") });
            let _ = this.update(cx, |this, cx| {
                this.remote_load_sites(cx);
                this.remote_connect(target, secret, shell, cx);
            });
        })
        .detach();
    }

    /// Connect, asking for the password or key passphrase when the server wants one.
    pub fn remote_connect(&mut self, site: Site, first: Option<Secret>, shell: bool, cx: &mut Context<Self>) {
        self.features.remote.model.connecting = Some(site.label());
        let svc = self.services.clone();
        cx.spawn(async move |this, cx| {
            let mut secret = first;
            let mut connected = None;
            for _ in 0..MAX_ATTEMPTS {
                let error = match svc.call("remote:connect", vec![connect_args(&site, secret.as_ref())]).await {
                    Ok(v) => {
                        connected = Conn::parse(&v, &site);
                        break;
                    }
                    Err(e) => e,
                };
                let Some(question) = secret_question(&site, &error) else {
                    // the user already said no to the host key or certificate question
                    if !matches!(error_code(&error), Some("hostkey-rejected" | "cert-rejected")) {
                        say(&this, cx, format!("Cannot connect to {}: {}", site.host, plain_error(&error)), true);
                    }
                    break;
                };
                let Ok(rx) = this.update(cx, |this, cx| this.ask(question, cx)) else { return };
                let Ok(Some(a)) = rx.await else { break };
                secret = Some(Secret { text: a.text("secret").into(), remember: a.checked("remember") });
            }
            let _ = this.update(cx, |this, cx| {
                this.features.remote.model.connecting = None;
                if let Some(c) = connected {
                    this.adopt_remote_docs();
                    let (id, root, label) = (c.id, c.root.clone(), c.label());
                    this.features.remote.model.connected(c);
                    this.remote_list(id, root, cx);
                    this.report(format!("Connected to {label}"), false, cx);
                    if shell {
                        this.remote_shell(id, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn remote_edit_site(&mut self, site: Site, cx: &mut Context<Self>) {
        let rx = self.ask(site.form(), cx);
        let svc = self.services.clone();
        cx.spawn(async move |this, cx| {
            let Ok(Some(a)) = rx.await else { return };
            let saved = match site.from_answers(&a) {
                Ok(s) => svc.call("remote:saveSite", vec![s.to_json()]).await,
                Err(e) => Err(e),
            };
            let _ = this.update(cx, |this, cx| match saved {
                Ok(_) => this.remote_load_sites(cx),
                Err(e) => this.report(e, true, cx),
            });
        })
        .detach();
    }

    fn remote_delete_site(&mut self, site: Site, cx: &mut Context<Self>) {
        let rx = self.ask(Form::new(format!("Delete the saved site {}?", site.name), "Delete").detail("Its remembered password or passphrase is removed from the credential store too."), cx);
        self.after_yes(rx, "remote:deleteSite", vec![json!(site.id)], cx, |this, cx| this.remote_load_sites(cx));
    }

    pub fn remote_disconnect(&mut self, id: u64, cx: &mut Context<Self>) {
        let m = &self.features.remote.model;
        let Some(label) = m.conn(id).map(Conn::label) else { return };
        let dirty = self.state.docs.iter().any(|d| d.doc.is_dirty() && m.docs.get(&d.id).is_some_and(|r| r.conn == id));
        let done = move |this: &mut Self, cx: &mut Context<Self>| {
            this.features.remote.model.disconnected(id);
            cx.notify();
        };
        if dirty {
            let form = Form::new(format!("Disconnect from {label}?"), "Disconnect").detail("Open remote files have unsaved changes; they can no longer be saved to the server until you connect again.");
            let rx = self.ask(form, cx);
            self.after_yes(rx, "remote:disconnect", vec![json!(id)], cx, done);
        } else {
            drop(self.services.call("remote:disconnect", vec![json!(id)]));
            done(self, cx);
        }
    }

    /// Once the dialog is accepted, call a channel and then update the workbench.
    fn after_yes(&mut self, rx: futures::channel::oneshot::Receiver<Option<crate::form::Answers>>, channel: &'static str, args: Vec<Value>, cx: &mut Context<Self>, done: impl FnOnce(&mut Self, &mut Context<Self>) + 'static) {
        let svc = self.services.clone();
        cx.spawn(async move |this, cx| {
            if !matches!(rx.await, Ok(Some(_))) {
                return;
            }
            let r = svc.call(channel, args).await;
            let _ = this.update(cx, |this, cx| match r {
                Ok(_) => done(this, cx),
                Err(e) => this.report(plain_error(&e), true, cx),
            });
        })
        .detach();
    }

    // ---- the tree

    fn remote_list(&mut self, conn: u64, dir: String, cx: &mut Context<Self>) {
        let Some(c) = self.features.remote.model.conn_mut(conn) else { return };
        // a refresh keeps the old rows until the new ones are there
        c.listings.entry(dir.clone()).or_insert(Listing::Loading);
        let svc = self.services.clone();
        cx.spawn(async move |this, cx| {
            let r = svc.call("remote:list", vec![json!(conn), json!(dir)]).await;
            let _ = this.update(cx, |this, cx| {
                let Some(c) = this.features.remote.model.conn_mut(conn) else { return };
                match r {
                    Ok(v) => {
                        c.listings.insert(dir, Listing::Entries(parse_entries(&v)));
                    }
                    Err(e) => {
                        let link = c.rows().iter().any(|r| matches!(r, Row::Entry { entry, .. } if entry.symlink && entry.path == dir));
                        if link {
                            // a link that cannot be listed is a link to a file
                            c.expanded.remove(&dir);
                            c.listings.remove(&dir);
                            this.open_remote(conn, dir, cx);
                        } else {
                            c.listings.insert(dir, Listing::Failed(plain_error(&e).into()));
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn remote_refresh(&mut self, conn: u64, cx: &mut Context<Self>) {
        for d in self.features.remote.model.conn(conn).map(Conn::shown_dirs).unwrap_or_default() {
            self.remote_list(conn, d, cx);
        }
    }

    fn remote_set_root(&mut self, conn: u64, root: String, cx: &mut Context<Self>) {
        if let Some(c) = self.features.remote.model.conn_mut(conn) {
            c.root = root.clone();
            self.remote_list(conn, root, cx);
        }
    }

    pub fn remote_click(&mut self, conn: u64, e: &Entry, cx: &mut Context<Self>) {
        self.features.remote.model.selected = Some((conn, e.path.clone()));
        if !e.dir && !e.symlink {
            return self.open_remote(conn, e.path.clone(), cx);
        }
        let Some(c) = self.features.remote.model.conn_mut(conn) else { return };
        if !c.expanded.remove(&e.path) {
            c.expanded.insert(e.path.clone());
            self.remote_list(conn, e.path.clone(), cx);
        }
        cx.notify();
    }

    pub fn remote_new_entry(&mut self, conn: u64, dir: String, folder: bool, cx: &mut Context<Self>) {
        let rx = self.ask(Form::new(if folder { "New Folder" } else { "New File" }, "Create").text("name", format!("Name in {dir}"), ""), cx);
        let svc = self.services.clone();
        cx.spawn(async move |this, cx| {
            let Ok(Some(a)) = rx.await else { return };
            let path = match check_name(a.text("name")) {
                Ok(n) => join(&dir, &n),
                Err(e) => return say(&this, cx, e, true),
            };
            let r = if folder {
                svc.call("remote:mkdir", vec![json!(conn), json!(path)]).await
            } else {
                match svc.call("remote:stat", vec![json!(conn), json!(path)]).await {
                    // writing would empty the existing file
                    Ok(v) if !v.is_null() => Err(format!("{path} already exists")),
                    Err(e) => Err(e),
                    Ok(_) => svc.call("remote:write", vec![json!(conn), json!(path), tm_core::bytes::encode(&[])]).await,
                }
            };
            let _ = this.update(cx, |this, cx| match r {
                Ok(_) => {
                    if let Some(c) = this.features.remote.model.conn_mut(conn).filter(|c| c.root != dir) {
                        c.expanded.insert(dir.clone());
                    }
                    this.remote_list(conn, dir, cx);
                    if !folder {
                        this.open_remote(conn, path, cx);
                    }
                }
                Err(e) => this.report(plain_error(&e), true, cx),
            });
        })
        .detach();
    }

    pub fn remote_rename(&mut self, conn: u64, e: Entry, cx: &mut Context<Self>) {
        let rx = self.ask(Form::new(format!("Rename {}", e.name), "Rename").text("name", "New name", e.name.clone()), cx);
        let svc = self.services.clone();
        cx.spawn(async move |this, cx| {
            let Ok(Some(a)) = rx.await else { return };
            let to = match check_name(a.text("name")) {
                Ok(n) if n == e.name => return,
                Ok(n) => join(&parent_of(&e.path), &n),
                Err(m) => return say(&this, cx, m, true),
            };
            let r = svc.call("remote:rename", vec![json!(conn), json!(e.path), json!(to)]).await;
            let _ = this.update(cx, |this, cx| match r {
                Ok(_) => {
                    this.remote_moved(conn, &e.path, &to);
                    this.remote_list(conn, parent_of(&to), cx);
                }
                Err(m) => this.report(plain_error(&m), true, cx),
            });
        })
        .detach();
    }

    /// Tabs of a renamed file, or of files in a renamed folder, follow it.
    fn remote_moved(&mut self, conn: u64, from: &str, to: &str) {
        let m = &mut self.features.remote.model;
        let Some(c) = m.conn(conn).cloned() else { return };
        for d in &mut self.state.docs {
            let Some(r) = m.docs.get_mut(&d.id).filter(|r| r.conn == conn) else { continue };
            let Some(rest) = r.path.strip_prefix(from).filter(|rest| rest.is_empty() || rest.starts_with('/')) else { continue };
            r.path = format!("{to}{rest}");
            d.doc.path = Some(PathBuf::from(c.url(&r.path)));
        }
    }

    pub fn remote_delete(&mut self, conn: u64, e: Entry, cx: &mut Context<Self>) {
        let Some(host) = self.features.remote.model.conn(conn).map(|c| c.host.clone()) else { return };
        let form = Form::new(format!("Delete {} on {host}?", e.path), "Delete").detail(if e.dir { "Only an empty folder can be deleted." } else { "This cannot be undone." });
        let rx = self.ask(form, cx);
        self.after_yes(rx, "remote:delete", vec![json!(conn), json!(e.path)], cx, move |this, cx| {
            this.features.remote.model.selected = None;
            this.remote_list(conn, parent_of(&e.path), cx);
        });
    }

    // ---- files

    pub fn open_remote(&mut self, conn: u64, path: String, cx: &mut Context<Self>) {
        let Some(url) = self.features.remote.model.conn(conn).map(|c| PathBuf::from(c.url(&path))) else { return };
        self.scm.update(cx, |s, cx| s.close_diff(cx));
        self.features.settings.model.open = false;
        if let Some(i) = self.state.find_open_path(&url) {
            self.state.activate(i);
            return cx.notify();
        }
        let svc = self.services.clone();
        cx.spawn(async move |this, cx| {
            let read = svc.call("remote:read", vec![json!(conn), json!(path)]).await;
            let name = url.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let decoded = read.map_err(|e| format!("Cannot open {name}: {}", plain_error(&e))).and_then(|v| {
                let bytes = tm_core::bytes::decode(&v).ok_or("The remote service returned no data")?;
                decode(&bytes).ok_or_else(|| format!("{name} looks like a binary file; remote files open as text only"))
            });
            let _ = this.update(cx, |this, cx| {
                match decoded {
                    // a second click while the file was loading must not open it twice
                    Ok(_) if this.state.find_open_path(&url).is_some() => {}
                    Ok(d) => {
                        let mut doc = Document::open(url, &d.text, "utf8".into(), d.bom, eol_of(&d.text));
                        doc.lossless = d.lossless;
                        apply_settings(&this.services, &mut doc);
                        this.state.add(doc);
                        if let Some(id) = this.state.doc().map(|d| d.id) {
                            this.features.remote.model.attach(id, conn, &path, !d.lossless);
                        }
                        if !d.lossless {
                            this.report(format!("{name} is not UTF-8; it is shown read-only to protect its bytes"), true, cx);
                        }
                    }
                    Err(e) => this.report(e, true, cx),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn adopt_remote_docs(&mut self) {
        for d in &self.state.docs {
            if let Some(p) = &d.doc.path {
                self.features.remote.model.adopt(d.id, &p.to_string_lossy(), !d.doc.lossless);
            }
        }
    }

    /// Save a document to its server. `None` when it is not a remote one; otherwise the task tells whether it worked.
    pub fn save_remote_doc(&mut self, id: u64, save_as: bool, cx: &mut Context<Self>) -> Option<Task<bool>> {
        self.adopt_remote_docs();
        let m = &self.features.remote.model;
        let r = m.docs.get(&id).cloned()?;
        if let Some(problem) = m.save_problem(id) {
            self.report(problem, true, cx);
            return Some(Task::ready(false));
        }
        let question = save_as.then(|| self.ask(Form::new(format!("Save on {}", r.host), "Save").text("path", "Remote path", r.path.clone()), cx));
        let svc = self.services.clone();
        Some(cx.spawn(async move |this, cx| {
            let mut path = r.path.clone();
            if let Some(rx) = question {
                let Ok(Some(a)) = rx.await else { return false };
                path = a.trimmed("path");
                if !path.starts_with('/') || path.ends_with('/') {
                    say(&this, cx, "Enter a full path such as /srv/file.txt".into(), true);
                    return false;
                }
            }
            let Ok(Some((bytes, version))) = this.update(cx, |this, _| {
                let d = &this.state.docs[this.state.index_of(id)?].doc;
                Some((encode(&d.model.text(), d.bom, d.eol), d.model.version()))
            }) else {
                return false;
            };
            let saved = svc.call("remote:write", vec![json!(r.conn), json!(path), tm_core::bytes::encode(&bytes)]).await;
            this.update(cx, |this, cx| {
                if let Err(e) = saved {
                    this.report(format!("Save to {} failed: {}", r.host, plain_error(&e)), true, cx);
                    return false;
                }
                let m = &mut this.features.remote.model;
                let url = m.conn(r.conn).map(|c| c.url(&path));
                if let Some(d) = m.docs.get_mut(&id) {
                    d.path = path.clone();
                }
                if let (Some(i), Some(url)) = (this.state.index_of(id), url) {
                    this.state.docs[i].doc.saved_as(PathBuf::from(url), &Value::Null, version);
                }
                if path != r.path {
                    this.remote_list(r.conn, parent_of(&path), cx);
                }
                this.report(format!("Saved to {}", r.host), false, cx);
                true
            })
            .unwrap_or(false)
        }))
    }

    // ---- terminals

    pub fn remote_shell(&mut self, conn: u64, cx: &mut Context<Self>) {
        self.terminal.update(cx, |t, cx| t.new_remote(RemoteShell::Ssh(conn), cx));
        cx.notify();
    }

    /// SSH terminal on a connection, a saved site, or a new server.
    pub fn remote_open_ssh(&mut self, cx: &mut Context<Self>) {
        let svc = self.services.clone();
        cx.spawn(async move |this, cx| {
            let sites = svc.call("remote:sites", vec![]).await.unwrap_or(Value::Null);
            let Ok(rx) = this.update(cx, |this, cx| {
                let m = &mut this.features.remote.model;
                m.set_sites(&sites);
                let mut options: Vec<(String, String)> = m.conns.iter().filter(|c| c.kind == "sftp").map(|c| (format!("c{}", c.id), format!("{} (connected)", c.label()))).collect();
                options.extend(m.sites.iter().filter(|s| s.kind == "sftp").map(|s| (format!("s{}", s.id), format!("{} · {}", s.name, s.label()))));
                options.push(("new".into(), "New SSH connection…".into()));
                this.ask(Form::new("Open an SSH Terminal", "Open").choice("on", "", "", options), cx)
            }) else {
                return;
            };
            let Ok(Some(a)) = rx.await else { return };
            let _ = this.update(cx, |this, cx| {
                let pick = a.text("on");
                if let Some(id) = pick.strip_prefix('c').and_then(|i| i.parse().ok()) {
                    this.remote_shell(id, cx);
                } else if let Some(site) = pick.strip_prefix('s').and_then(|i| this.features.remote.model.sites.iter().find(|s| s.id == i)).cloned() {
                    this.remote_site_shell(site, cx);
                } else {
                    this.remote_new_connection(true, cx);
                }
            });
        })
        .detach();
    }

    fn remote_site_shell(&mut self, site: Site, cx: &mut Context<Self>) {
        let open = self.features.remote.model.conns.iter().find(|c| !site.id.is_empty() && c.site_id == site.id).map(|c| c.id);
        match open {
            Some(id) => self.remote_shell(id, cx),
            None => self.remote_connect(site, None, true, cx),
        }
    }

    pub fn remote_attach_container(&mut self, cx: &mut Context<Self>) {
        let svc = self.services.clone();
        cx.spawn(async move |this, cx| {
            let found = svc.call("remote:containers", vec![]).await;
            let options = match found.as_ref().map_err(Clone::clone).and_then(container_options) {
                Ok(o) => o,
                Err(e) => return say(&this, cx, e, true),
            };
            let Ok(rx) = this.update(cx, |this, cx| this.ask(Form::new("Open a Terminal in a Container", "Open").choice("container", "", "", options), cx)) else { return };
            let Ok(Some(a)) = rx.await else { return };
            let picked = a.text("container").parse::<usize>().ok().map(|i| found.unwrap_or(Value::Null)["containers"][i].clone());
            let _ = this.update(cx, |this, cx| {
                if let Some(c) = picked {
                    this.terminal.update(cx, |t, cx| t.new_remote(RemoteShell::Container(c), cx));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    // ---- drawing

    pub(super) fn remote_panel(&self, t: &Theme, cx: &mut Context<Self>) -> Div {
        let m = &self.features.remote.model;
        let mut body = div()
            .id("remote-body")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_1()
                    .px_3()
                    .child(action_button("remote-connect", "Connect to Server…", true, t).on_click(cx.listener(|this, _, _, cx| this.remote_new_connection(false, cx))))
                    .child(action_button("remote-container", "Attach to Container…", false, t).on_click(cx.listener(|this, _, _, cx| this.remote_attach_container(cx)))),
            )
            .child(section(format!("SAVED SITES ({})", m.sites.len())));
        if m.sites.is_empty() {
            body = body.child(note("No saved sites yet.", t.muted));
        }
        body = body.children(m.sites.iter().enumerate().map(|(i, s)| self.site_row(i, s, t, cx)));
        if let Some(c) = &m.connecting {
            body = body.child(note(format!("Connecting to {c}…"), t.accent));
        }
        for c in &m.conns {
            body = body.child(self.conn_header(c, t, cx));
            body = body.children(c.rows().into_iter().enumerate().map(|(i, r)| match r {
                Row::Note { text, depth, error } => div().flex_none().pl(px(24. + 12. * depth as f32)).pr_2().text_size(px(12.)).text_color(hex(if error { t.error } else { t.muted })).child(text),
                Row::Entry { entry, depth, expanded } => self.entry_row(c.id, i, entry, depth, expanded, t, cx),
            }));
        }
        div().flex().flex_col().flex_1().min_h_0().child(div().h(px(32.)).flex_none().flex().items_center().px_3().text_size(px(11.)).text_color(hex(t.muted)).child("REMOTE")).child(body)
    }

    fn site_row(&self, i: usize, s: &Site, t: &Theme, cx: &mut Context<Self>) -> Div {
        let act = |what: &str, label: &'static str| action_button(format!("site-{what}-{i}"), label, false, t);
        let (connect, shell, edit, delete) = (s.clone(), s.clone(), s.clone(), s.clone());
        div()
            .flex_none()
            .flex()
            .flex_col()
            .gap_1()
            .px_3()
            .py_1()
            .child(div().overflow_hidden().whitespace_nowrap().child(s.name.clone()))
            .child(div().overflow_hidden().whitespace_nowrap().text_size(px(11.)).text_color(hex(t.muted)).child(s.label()))
            .child(
                div()
                    .flex()
                    .gap_1()
                    .child(act("connect", "Connect").on_click(cx.listener(move |this, _, _, cx| this.remote_connect(connect.clone(), None, false, cx))))
                    .when(s.kind == "sftp", |d| d.child(act("shell", "Terminal").on_click(cx.listener(move |this, _, _, cx| this.remote_site_shell(shell.clone(), cx)))))
                    .child(act("edit", "Edit…").on_click(cx.listener(move |this, _, _, cx| this.remote_edit_site(edit.clone(), cx))))
                    .child(act("delete", "Delete").on_click(cx.listener(move |this, _, _, cx| this.remote_delete_site(delete.clone(), cx)))),
            )
    }

    fn conn_header(&self, c: &Conn, t: &Theme, cx: &mut Context<Self>) -> Div {
        let id = c.id;
        let act = |what: &str, label: &'static str| action_button(format!("conn-{what}-{id}"), label, false, t);
        let (up, file, folder) = (parent_of(&c.root), c.root.clone(), c.root.clone());
        div()
            .flex_none()
            .flex()
            .flex_col()
            .gap_1()
            .pb_1()
            .child(section(format!("{} · {}", c.label(), c.kind.to_uppercase())))
            .child(
                div()
                    .px_3()
                    .flex()
                    .flex_wrap()
                    .gap_1()
                    .child(act("up", "Up").on_click(cx.listener(move |this, _, _, cx| this.remote_set_root(id, up.clone(), cx))))
                    .child(act("file", "New File").on_click(cx.listener(move |this, _, _, cx| this.remote_new_entry(id, file.clone(), false, cx))))
                    .child(act("folder", "New Folder").on_click(cx.listener(move |this, _, _, cx| this.remote_new_entry(id, folder.clone(), true, cx))))
                    .when(c.kind == "sftp", |d| d.child(act("shell", "Terminal").on_click(cx.listener(move |this, _, _, cx| this.remote_shell(id, cx)))))
                    .child(act("refresh", "Refresh").on_click(cx.listener(move |this, _, _, cx| this.remote_refresh(id, cx))))
                    .child(act("close", "Disconnect").on_click(cx.listener(move |this, _, _, cx| this.remote_disconnect(id, cx)))),
            )
            .child(div().px_3().text_size(px(11.)).text_color(hex(t.muted)).child(c.root.clone()))
    }

    #[allow(clippy::too_many_arguments)]
    fn entry_row(&self, conn: u64, i: usize, e: Entry, depth: usize, expanded: bool, t: &Theme, cx: &mut Context<Self>) -> Div {
        let folder = e.dir || e.symlink;
        let selected = self.features.remote.model.selected.as_ref().is_some_and(|(c, p)| *c == conn && *p == e.path);
        let chevron = if folder {
            svg().path(if expanded { "icons/chevron-down.svg" } else { "icons/chevron-right.svg" }).size(px(14.)).text_color(hex(t.muted)).into_any_element()
        } else {
            div().w(px(14.)).into_any_element()
        };
        let selector = format!("remote-{}", e.path);
        let clicked = e.clone();
        let row: Stateful<Div> = div()
            .id(SharedString::from(format!("remote-row-{conn}-{i}")))
            .debug_selector(move || selector)
            .h(px(22.))
            .pl(px(8. + 12. * depth as f32))
            .pr_2()
            .flex()
            .items_center()
            .gap_1()
            .whitespace_nowrap()
            .overflow_hidden()
            .cursor_pointer()
            .when(selected, |d| d.bg(hex(t.hover)))
            .hover(|d| d.bg(hex(t.hover)))
            .child(chevron)
            .child(svg().path(if folder { "icons/folder.svg" } else { "icons/file.svg" }).size(px(15.)).text_color(hex(if folder { t.accent } else { t.muted })))
            .child(e.name.clone())
            .when(e.symlink, |d| d.child(div().text_size(px(11.)).text_color(hex(t.muted)).child("link")))
            .on_click(cx.listener(move |this, _, _, cx| this.remote_click(conn, &clicked, cx)));
        let mut el = div().flex_none().flex().flex_col().child(row);
        if selected {
            let act = |what: &str, label: &'static str| action_button(format!("entry-{what}"), label, false, t);
            let mut bar = div().flex().flex_wrap().gap_1().pl(px(24. + 12. * depth as f32)).pb_1();
            if folder {
                let (root, file, sub) = (e.path.clone(), e.path.clone(), e.path.clone());
                bar = bar
                    .child(act("root", "Open as Root").on_click(cx.listener(move |this, _, _, cx| this.remote_set_root(conn, root.clone(), cx))))
                    .child(act("file", "New File").on_click(cx.listener(move |this, _, _, cx| this.remote_new_entry(conn, file.clone(), false, cx))))
                    .child(act("folder", "New Folder").on_click(cx.listener(move |this, _, _, cx| this.remote_new_entry(conn, sub.clone(), true, cx))));
            }
            let (path, renamed, deleted) = (e.path.clone(), e.clone(), e);
            el = el.child(
                bar.child(act("copy", "Copy Path").on_click(cx.listener(move |_, _, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(path.clone())))))
                    .child(act("rename", "Rename…").on_click(cx.listener(move |this, _, _, cx| this.remote_rename(conn, renamed.clone(), cx))))
                    .child(act("delete", "Delete").on_click(cx.listener(move |this, _, _, cx| this.remote_delete(conn, deleted.clone(), cx)))),
            );
        }
        el
    }
}

fn section(title: String) -> Div {
    div().flex_none().px_3().pt_2().text_size(px(11.)).font_weight(gpui::FontWeight::BOLD).child(title)
}

/// Report from a background task; does nothing once the window is gone.
fn say(this: &WeakEntity<Workbench>, cx: &mut AsyncApp, text: String, error: bool) {
    let _ = this.update(cx, |this, cx| this.report(text, error, cx));
}

#[cfg(all(test, feature = "test-support"))]
#[path = "remote_tests.rs"]
mod tests;
