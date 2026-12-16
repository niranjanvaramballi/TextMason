//! All language servers of the window: which server serves which document, workspace trust before starting a server
//! from the workspace, configuration changes and the requests of the editor.
use crate::config::{lsp_language_id, server_configs, ServerConfig};
use crate::exec::{find_root, global_tsserver, is_executable, which, workspace_tsserver};
use crate::pathx::{basename, is_absolute, resolve};
use crate::server::{DocInit, RpcErr, Server};
use crate::shared::{Options, Shared};
use crate::text::Change;
use crate::uri::{path_to_uri, uri_to_path};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use tokio::sync::OnceCell;

/// Editor requests the UI may forward to a server (anything else could make the server act outside the editor).
pub const REQUEST_METHODS: [&str; 18] = [
    "textDocument/completion", "completionItem/resolve", "textDocument/hover", "textDocument/signatureHelp",
    "textDocument/definition", "textDocument/declaration", "textDocument/typeDefinition", "textDocument/implementation",
    "textDocument/references", "textDocument/documentHighlight", "textDocument/documentSymbol", "textDocument/prepareRename", "textDocument/rename",
    "textDocument/formatting", "textDocument/rangeFormatting", "textDocument/codeAction", "codeAction/resolve", "workspace/executeCommand",
];

type Gate = Arc<OnceCell<Option<ServerConfig>>>;

pub struct Manager {
    /// For the idle timer, which must not keep a dropped manager alive.
    me: std::sync::Weak<Manager>,
    sh: Arc<Shared>,
    servers: Mutex<Vec<Arc<Server>>>,
    /// Trust/preparation outcome per (server id, root): the user is asked once per session, again after `configure`.
    gates: Mutex<HashMap<String, Gate>>,
    /// Opens still waiting for trust, by document key; a close or re-open replaces the ticket.
    opening: Mutex<HashMap<String, u64>>,
    ticket_seq: AtomicU64,
    tokens: Mutex<HashMap<i64, (Arc<Server>, u64)>>,
    resolved: Mutex<HashMap<String, Option<String>>>,
}

fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub struct OpenArgs {
    pub path: String,
    pub language_id: String,
    pub text: String,
    pub version: i64,
    pub folder: Option<String>,
}

impl Manager {
    pub fn new(opts: Options) -> Arc<Self> {
        Arc::new_cyclic(|me| Self {
            me: me.clone(),
            sh: Shared::new(opts),
            servers: Default::default(),
            gates: Default::default(),
            opening: Default::default(),
            ticket_seq: AtomicU64::new(0),
            tokens: Default::default(),
            resolved: Default::default(),
        })
    }

    fn win(&self) -> bool {
        self.sh.win()
    }
    fn platform(&self) -> &str {
        &self.sh.opts.platform
    }

    fn find(&self, key: &str) -> Option<Arc<Server>> {
        locked(&self.servers).iter().find(|s| s.key == key).cloned()
    }

    // ---- servers
    pub fn configs(&self) -> Vec<ServerConfig> {
        let all = server_configs(&self.sh.setting("lsp.servers").unwrap_or(Value::Null));
        let platform = self.platform().to_string();
        let exists = |p: &str| is_executable(p, &platform);
        all.into_iter()
            .map(|mut c| {
                let cached = locked(&self.resolved).get(&c.command).cloned();
                c.resolved = cached.unwrap_or_else(|| {
                    let r = which(&c.command, &platform, &self.sh.opts.env, &exists);
                    locked(&self.resolved).insert(c.command.clone(), r.clone());
                    r
                });
                c.relative = !is_absolute(&c.command, self.win()) && c.command.contains(['/', '\\']);
                c
            })
            .collect()
    }

    pub fn available(&self) -> Value {
        Value::Array(self.configs().into_iter().map(|c| json!({ "id": c.id, "command": c.command, "languages": c.languages, "path": c.resolved })).collect())
    }

    pub fn list(&self) -> Vec<Value> {
        locked(&self.servers)
            .iter()
            .map(|s| {
                let mut v = s.info();
                v["documents"] = json!(s.doc_count());
                v
            })
            .collect()
    }

    pub fn running(&self) -> bool {
        locked(&self.servers).iter().any(|s| s.running())
    }

    /// Settings changed: re-resolve commands, forget trust answers, restart servers whose command changed and push
    /// new settings to the others.
    pub async fn configure(&self) -> bool {
        locked(&self.resolved).clear();
        locked(&self.gates).clear();
        if !self.sh.flag("lsp.enabled", true) {
            self.dispose().await;
            return true;
        }
        let by_id: HashMap<String, ServerConfig> = self.configs().into_iter().map(|c| (c.id.clone(), c)).collect();
        let servers: Vec<Arc<Server>> = locked(&self.servers).clone();
        for s in servers {
            let cur = s.config();
            match by_id.get(&cur.id) {
                Some(c) if c.resolved == cur.resolved && c.args == cur.args => {
                    let mut next = c.clone();
                    // keep the tsserver path `prepare` chose, so a later restart uses the same TypeScript
                    next.initialization_options = next.initialization_options.or(cur.initialization_options.clone());
                    s.set_config(next.clone());
                    if s.state() == "ready" {
                        s.notify("workspace/didChangeConfiguration", Some(json!({ "settings": next.settings })));
                    }
                }
                _ => {
                    if let Some(s) = self.detach(&s.key) {
                        tokio::spawn(async move { s.stop().await });
                    }
                }
            }
        }
        true
    }

    pub async fn restart(&self, key: &str) -> bool {
        let Some(s) = self.find(key) else { return false };
        s.stop().await;
        s.reset_restarts();
        s.start();
        true
    }

    /// Remove a server from the tables (documents included); the caller stops it.
    fn detach(&self, key: &str) -> Option<Arc<Server>> {
        let s = {
            let mut list = locked(&self.servers);
            let i = list.iter().position(|s| s.key == key)?;
            list.remove(i)
        };
        s.set_idle(None);
        locked(&self.sh.docs).retain(|_, srv| !Arc::ptr_eq(srv, &s));
        Some(s)
    }

    pub async fn stop_server(&self, key: &str) -> bool {
        match self.detach(key) {
            Some(s) => {
                s.stop().await;
                true
            }
            None => false,
        }
    }

    pub async fn dispose(&self) {
        let keys: Vec<String> = locked(&self.servers).iter().map(|s| s.key.clone()).collect();
        let mut set = tokio::task::JoinSet::new();
        for k in keys {
            if let Some(s) = self.detach(&k) {
                set.spawn(async move { s.stop().await });
            }
        }
        while set.join_next().await.is_some() {}
    }

    // ---- workspace boundary and trust
    pub fn outside(&self, paths: &[String]) -> Vec<String> {
        let roots: Vec<String> = locked(&self.servers).iter().map(|s| s.root.clone()).collect();
        self.sh.outside(paths, &roots)
    }

    async fn trusted(&self, dir: &str) -> bool {
        let (t, d) = (self.sh.opts.trust.clone(), PathBuf::from(dir));
        tokio::task::spawn_blocking(move || t.is_trusted(&d)).await.unwrap_or(false)
    }

    async fn ask_trust(&self, dir: &str, reason: String) -> bool {
        let (t, d) = (self.sh.opts.trust.clone(), PathBuf::from(dir));
        // a dialog that fails counts as refused
        tokio::task::spawn_blocking(move || t.request(&d, &reason)).await.unwrap_or(false)
    }

    /// Final server config for a root, or None. A command or TypeScript library that lives inside the workspace only runs
    /// once the user trusts the folder; typescript-language-server gets an explicit tsserver path so it never picks up a
    /// workspace copy of TypeScript on its own.
    pub async fn prepare(&self, c: &ServerConfig, root: &str) -> Option<ServerConfig> {
        let (win, platform) = (self.win(), self.platform().to_string());
        let exec_ok = |p: &str| is_executable(p, &platform);
        let mut cfg = c.clone();
        if c.relative {
            cfg.resolved = which(&resolve(root, &c.command, win), &platform, &self.sh.opts.env, &exec_ok);
        }
        let resolved = cfg.resolved.clone()?;
        let folder = locked(&self.sh.folder).clone();
        let trust_dir = match &folder {
            Some(f) if self.sh.inside(root, std::slice::from_ref(f)) => f.clone(),
            _ => root.to_string(),
        };
        let has_ts = c.initialization_options.as_ref().is_some_and(|o| crate::server::truthy(o.get("tsserver")));
        if c.id == "typescript" && !has_ts {
            let exists = |p: &str| std::path::Path::new(p).exists();
            let local = workspace_tsserver(root, win, &exists);
            let global = global_tsserver(&resolved, win, &exists);
            let js = match (local, global) {
                (Some(l), None) => Some(l),
                (Some(l), Some(g)) => Some(if self.trusted(&trust_dir).await { l } else { g }),
                (None, g) => g,
            };
            // None: only TypeScript 7 is installed, and the tsgo preset serves these files
            let js = js?;
            let mut opts = c.initialization_options.clone().filter(Value::is_object).unwrap_or_else(|| json!({}));
            opts["tsserver"] = json!({ "path": js });
            cfg.initialization_options = Some(opts);
        }
        let mut roots = vec![root.to_string()];
        roots.extend(folder);
        let ts_path = cfg.initialization_options.as_ref().and_then(|o| o.pointer("/tsserver/path")).and_then(Value::as_str).map(str::to_string);
        let local: Vec<String> = [Some(resolved.clone()), ts_path].into_iter().flatten().filter(|p| is_absolute(p, win) && self.sh.inside(p, &roots)).collect();
        if local.is_empty() {
            return Some(cfg);
        }
        let name = basename(&resolved, win);
        let ok = self.ask_trust(&trust_dir, format!("Start language server {name} from this folder ({})", local.join(", "))).await;
        if !ok {
            self.sh.emit(json!({ "type": "message", "name": c.id, "level": 2, "text": format!("Not started: {name} comes from a folder you have not trusted.") }));
            return None;
        }
        Some(cfg)
    }

    // ---- documents
    pub async fn open(&self, a: OpenArgs) -> Value {
        if !self.sh.flag("lsp.enabled", true) {
            return Value::Null;
        }
        if let Some(f) = a.folder.as_ref().filter(|f| !f.is_empty()) {
            *locked(&self.sh.folder) = Some(f.clone());
        }
        let k = self.sh.key_of(&a.path);
        let ticket = self.ticket_seq.fetch_add(1, Ordering::Relaxed) + 1;
        locked(&self.opening).insert(k.clone(), ticket);
        let win = self.win();
        let folder = a.folder.clone().filter(|f| !f.is_empty());
        let exists = |p: &str| std::path::Path::new(p).exists();
        let mut chosen = None;
        for c in self.configs().into_iter().filter(|c| (c.resolved.is_some() || c.relative) && c.languages.contains(&a.language_id)) {
            let root = find_root(&a.path, &c.root_patterns, folder.as_deref(), win, &exists);
            let gate_key = format!("{}\u{0}{root}", c.id);
            let gate: Gate = locked(&self.gates).entry(gate_key).or_default().clone();
            if let Some(cfg) = gate.get_or_init(|| self.prepare(&c, &root)).await.clone() {
                chosen = Some((cfg, root));
                break;
            }
        }
        {
            let mut opening = locked(&self.opening);
            if opening.get(&k) != Some(&ticket) {
                return Value::Null; // closed or re-opened while waiting
            }
            opening.remove(&k);
        }
        let Some((cfg, root)) = chosen else { return Value::Null };
        let skey = format!("{}\u{0}{root}", cfg.id);
        let server = {
            let mut list = locked(&self.servers);
            match list.iter().find(|s| s.key == skey) {
                Some(s) => (s.clone(), false),
                None => {
                    let s = Server::new(cfg, root, self.sh.clone());
                    list.push(s.clone());
                    (s, true)
                }
            }
        };
        let (server, fresh) = server;
        if fresh {
            server.start();
        }
        server.set_idle(None);
        let prev = locked(&self.sh.docs).get(&k).cloned();
        if let Some(prev) = prev {
            prev.close_doc(&k);
        }
        server.open_doc(DocInit { key: k.clone(), path: a.path.clone(), uri: path_to_uri(&a.path), language_id: lsp_language_id(&a.language_id, &a.path), version: a.version, text: a.text });
        locked(&self.sh.docs).insert(k, server.clone());
        server.info()
    }

    fn doc(&self, file: &str) -> Option<(Arc<Server>, String)> {
        let k = self.sh.key_of(file);
        let s = locked(&self.sh.docs).get(&k).cloned()?;
        s.has_doc(&k).then_some((s, k))
    }

    pub fn change(&self, file: &str, version: i64, changes: &[Change]) -> Result<bool, String> {
        match self.doc(file) {
            Some((s, k)) => s.change_doc(&k, version, changes),
            None => Ok(false),
        }
    }

    pub fn save(&self, file: &str) -> bool {
        match self.doc(file) {
            Some((s, k)) => {
                s.save_doc(&k);
                true
            }
            None => false,
        }
    }

    pub fn close(&self, file: &str) -> bool {
        locked(&self.opening).remove(&self.sh.key_of(file));
        let Some((s, k)) = self.doc(file) else { return false };
        s.close_doc(&k);
        locked(&self.sh.docs).remove(&k);
        self.sh.emit(json!({ "type": "diagnostics", "key": s.key, "path": file, "diagnostics": [] }));
        if s.doc_count() == 0 {
            let (srv, idle) = (s.clone(), self.sh.opts.idle);
            let me = self.me.clone();
            let h = tokio::spawn(async move {
                tokio::time::sleep(idle).await;
                if srv.doc_count() == 0 {
                    srv.take_idle();
                    if let Some(m) = me.upgrade() {
                        m.stop_server(&srv.key).await;
                    }
                }
            });
            s.set_idle(Some(h.abort_handle()));
        }
        true
    }

    pub async fn request(&self, file: &str, method: &str, params: Value, token: Option<i64>) -> Result<Value, RpcErr> {
        let Some((s, k)) = self.doc(file) else { return Ok(Value::Null) };
        s.wait_ready().await.map_err(RpcErr::new)?;
        let full = if method.starts_with("textDocument/") {
            let mut p = if params.is_object() { params } else { json!({}) };
            p["textDocument"] = json!({ "uri": s.doc_uri(&k).unwrap_or_else(|| path_to_uri(file)) });
            p
        } else {
            params
        };
        let register = |id: u64| {
            if let Some(t) = token {
                locked(&self.tokens).insert(t, (s.clone(), id));
            }
        };
        let r = s.request(method, Some(full), Some(self.sh.opts.timeout), Some(&register)).await;
        if let Some(t) = token {
            locked(&self.tokens).remove(&t);
        }
        r
    }

    pub fn cancel(&self, token: i64) -> bool {
        let Some((s, id)) = locked(&self.tokens).remove(&token) else { return false };
        s.cancel(id)
    }

    pub async fn workspace_symbol(&self, query: &str) -> Value {
        let ready: Vec<Arc<Server>> = locked(&self.servers).iter().filter(|s| s.state() == "ready" && s.capability("workspaceSymbolProvider")).cloned().collect();
        let timeout = self.sh.opts.timeout;
        let tasks: Vec<_> = ready
            .iter()
            .map(|s| {
                let (s, q) = (s.clone(), query.to_string());
                tokio::spawn(async move { s.request("workspace/symbol", Some(json!({ "query": q })), Some(timeout), None).await.ok() })
            })
            .collect();
        let mut out = vec![];
        for (task, s) in tasks.into_iter().zip(&ready) {
            let list = task.await.ok().flatten();
            for mut sym in list.and_then(|v| v.as_array().cloned()).unwrap_or_default() {
                let Some(m) = sym.as_object_mut() else { continue };
                let path = m.get("location").and_then(|l| l.get("uri")).and_then(Value::as_str).and_then(|u| uri_to_path(u, &self.sh.opts.platform));
                m.insert("path".into(), json!(path));
                m.insert("server".into(), json!(s.name()));
                out.push(sym);
            }
        }
        Value::Array(out)
    }

    pub fn respond(&self, id: u64, result: Value) -> bool {
        self.sh.respond(id, result)
    }
}
