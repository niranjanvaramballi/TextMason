//! The extension manager: installed extensions and their state, install / uninstall / enable, declarative
//! contributions, and the requests the UI makes. The extension host process itself is in `hostproc`.
use crate::fsx::{self, contained_path, copy_extension, list_workspace, random_hex, remove_tree};
use crate::jsonc::parse_jsonc;
use crate::manifest::{
    builtin_command, match_workspace, merge_contributions, permission_description, permission_list, show, validate_manifest, workspace_globs,
    Manifest,
};
use crate::zip::{mb, read_zip, MAX_EXTENSION_BYTES};
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use tokio::sync::oneshot;

const RISKY_PERMISSIONS: [&str; 2] = ["process.spawn", "network"];
/// Methods that wait for the user (no timeout) versus editor operations that must answer quickly.
const UI_METHODS: [&str; 4] = ["message.show", "quickPick", "inputBox", "command.execute"];

/// Tunables; tests shorten the delays and point `node` at a specific binary (or at nothing).
#[derive(Clone, Debug)]
pub struct Ctx {
    pub app_version: String,
    /// Node binary to use instead of the `node.path` setting and PATH; a path that is not a file means "no Node".
    pub node: Option<PathBuf>,
    /// Extra Node arguments before the host script.
    pub node_args: Vec<String>,
    pub restart_delay: Duration,
    pub max_restart_delay: Duration,
    pub renderer_timeout: Duration,
    /// How long the host may take to load before it counts as failed.
    pub start_timeout: Duration,
    /// Lets the marketplace use plain http, so tests can serve it from localhost. Never set in the app.
    pub(crate) allow_plain_http: bool,
}

impl Ctx {
    pub fn system() -> Self {
        Ctx {
            app_version: env!("CARGO_PKG_VERSION").into(),
            node: None,
            node_args: vec![],
            restart_delay: Duration::from_millis(1000),
            max_restart_delay: Duration::from_millis(30_000),
            renderer_timeout: Duration::from_millis(10_000),
            start_timeout: Duration::from_secs(30),
            allow_plain_http: false,
        }
    }
}

/// A native message box: title, detail, buttons -> index of the clicked button.
pub(crate) type AskFn = Box<dyn Fn(&str, &str, &[&str]) -> usize + Send + Sync>;

/// What the service needs from the application, captured from the `Host` when the service is created.
pub(crate) struct Hooks {
    pub emit: Box<dyn Fn(Value) + Send + Sync>,
    pub ask: AskFn,
    pub settings: Box<dyn Fn() -> Value + Send + Sync>,
    pub platform: &'static str,
}

pub(crate) struct Record {
    pub id: String,
    pub dir: PathBuf,
    pub manifest: Option<Manifest>,
    pub pkg: Value,
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
    pub enabled: bool,
    pub granted: Vec<String>,
    pub state: String,
    pub error: Option<String>,
}

struct Staged {
    root: PathBuf,
    temp: PathBuf,
    manifest: Manifest,
}

pub(crate) struct HostConn {
    pub gen: u64,
    #[cfg_attr(not(test), allow(dead_code))] // read by tests that crash the host on purpose
    pub pid: Option<u32>,
    pub tx: tokio::sync::mpsc::UnboundedSender<String>,
    pub kill: Option<oneshot::Sender<()>>,
    pub exited: tokio::sync::watch::Receiver<bool>,
}

pub(crate) type Waiter = oneshot::Sender<Result<Value, String>>;

#[derive(Default)]
pub(crate) struct State {
    pub prefs: Map<String, Value>,
    pub installed: HashMap<String, Record>,
    staged: HashMap<String, Staged>,
    pub scanned: bool,
    pub crashed: HashSet<String>,
    pub registered: HashMap<String, HashSet<String>>,
    pub fired: Vec<String>,
    pub docs: Vec<(String, Value)>,
    pub active: Option<Value>,
    pub root_path: Option<PathBuf>,
    pub host: Option<HostConn>,
    pub host_key: String,
    pub stopping: bool,
    pub crashes: u32,
    pub host_started: Option<Instant>,
    pub restart: Option<tokio::task::JoinHandle<()>>,
    pub waiters: HashMap<u64, Waiter>,
    pub renderer_waiters: HashMap<u64, Waiter>,
    /// Node binary and the outcome of its version check, so it runs once per binary.
    pub node_checked: Option<(PathBuf, Result<(), String>)>,
}

pub struct Service {
    pub(crate) root: PathBuf,
    pub(crate) staging: PathBuf,
    state_file: PathBuf,
    pub(crate) market_cache: PathBuf,
    pub(crate) ctx: Ctx,
    pub(crate) hooks: Hooks,
    st: Mutex<State>,
    /// install / uninstall / enable / reload run one at a time, like the JavaScript `serial` queue
    ops: tokio::sync::Mutex<()>,
    /// held while the host starts: a second start waits, and stopping waits for a start in flight
    pub(crate) start_gate: tokio::sync::Mutex<()>,
    scan_gate: tokio::sync::Mutex<()>,
    pub(crate) host_seq: AtomicU64,
    renderer_seq: AtomicU64,
    pub(crate) gen_seq: AtomicU64,
}

pub(crate) fn read_json(file: &Path) -> Result<Value, String> {
    let text = fs::read_to_string(file).map_err(|e| e.to_string())?;
    parse_jsonc(&text)
}

fn pkg_str<'a>(pkg: &'a Value, key: &str) -> Option<&'a str> {
    pkg.get(key).and_then(Value::as_str).filter(|s| !s.is_empty())
}

pub(crate) async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T, String> {
    tokio::task::spawn_blocking(f).await.map_err(|e| e.to_string())
}

impl Service {
    pub(crate) fn new(root: PathBuf, ctx: Ctx, hooks: Hooks) -> Self {
        let _ = fs::create_dir_all(&root);
        let state_file = root.join("extensions.json");
        let staging = root.join(".staging");
        let market_cache = root.parent().map_or_else(|| root.join(crate::market::CACHE_FILE), |p| p.join(crate::market::CACHE_FILE));
        // copies left behind by an earlier run that stopped between inspect and install
        remove_tree(&staging);
        let prefs = read_json(&state_file).ok().and_then(|v| v.get("extensions").and_then(Value::as_object).cloned()).unwrap_or_default();
        Service {
            root,
            staging,
            state_file,
            market_cache,
            ctx,
            hooks,
            st: Mutex::new(State { prefs, ..Default::default() }),
            ops: tokio::sync::Mutex::new(()),
            start_gate: tokio::sync::Mutex::new(()),
            scan_gate: tokio::sync::Mutex::new(()),
            host_seq: AtomicU64::new(0),
            renderer_seq: AtomicU64::new(0),
            gen_seq: AtomicU64::new(0),
        }
    }

    pub(crate) fn st(&self) -> MutexGuard<'_, State> {
        self.st.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn emit(&self, payload: Value) {
        (self.hooks.emit)(payload);
    }

    pub(crate) fn log(&self, text: &str, level: &str, ext: Option<&str>) {
        let prefix = if level == "error" { "[error] " } else { "" };
        let ext = ext.map(|e| format!("[{e}] ")).unwrap_or_default();
        self.emit(json!({ "type": "log", "level": level, "text": format!("{prefix}{ext}{text}") }));
    }

    fn save_prefs(&self) -> Result<(), String> {
        let text = serde_json::to_string_pretty(&json!({ "extensions": self.st().prefs })).map_err(|e| e.to_string())?;
        let tmp = self.state_file.with_extension("json.tmp");
        fs::write(&tmp, text).and_then(|_| fs::rename(&tmp, &self.state_file)).map_err(|e| format!("cannot save extension state: {e}"))
    }

    // ------------------------------------------------------------------ discovery

    pub async fn loaded(self: &Arc<Self>) -> Result<(), String> {
        let _g = self.scan_gate.lock().await;
        if !self.st().scanned {
            self.scan().await?;
        }
        Ok(())
    }

    pub async fn scan(self: &Arc<Self>) -> Result<Value, String> {
        let svc = self.clone();
        blocking(move || svc.scan_blocking()).await
    }

    fn scan_blocking(&self) -> Value {
        let mut found: Vec<(String, PathBuf, Result<Value, String>)> = vec![];
        if let Ok(rd) = fs::read_dir(&self.root) {
            for e in rd.filter_map(Result::ok) {
                let name = e.file_name().to_string_lossy().into_owned();
                if !e.file_type().is_ok_and(|t| t.is_dir()) || name.starts_with('.') {
                    continue;
                }
                let dir = e.path();
                let pkg = read_json(&dir.join("package.json"));
                found.push((name, dir, pkg));
            }
        }
        found.sort_by(|a, b| a.0.cmp(&b.0));
        let mut logs = vec![];
        {
            let mut st = self.st();
            let mut before: HashMap<String, Record> = std::mem::take(&mut st.installed);
            for (name, dir, pkg) in found {
                let pkg = match pkg {
                    Ok(p) => p,
                    Err(e) => {
                        logs.push(format!("{name}: cannot read package.json ({e})"));
                        continue;
                    }
                };
                let v = validate_manifest(&pkg, Some(&self.ctx.app_version));
                let id = v.manifest.as_ref().map(|m| m.id.clone()).unwrap_or_else(|| format!("{}.{}", show(pkg.get("publisher")), show(pkg.get("name"))));
                if let Some(prev) = st.installed.get(&id) {
                    let prev_name = prev.dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    logs.push(format!("{id}: ignoring {name}, {prev_name} is also installed"));
                    continue;
                }
                let pref = st.prefs.get(&id).cloned().unwrap_or(Value::Null);
                let declared = v.manifest.as_ref().map(|m| m.permissions.clone()).unwrap_or_default();
                let granted = match pref.get("permissions").and_then(Value::as_array) {
                    Some(a) => a.iter().filter_map(Value::as_str).filter(|p| permission_description(p).is_some()).map(String::from).collect(),
                    None => declared,
                };
                let prev = before.remove(&id);
                let state = if !v.errors.is_empty() {
                    "invalid".to_string()
                } else if st.crashed.contains(&id) {
                    "crashed".to_string()
                } else {
                    prev.as_ref().map_or("inactive".to_string(), |p| p.state.clone())
                };
                let error = if v.errors.is_empty() { prev.and_then(|p| p.error) } else { Some(v.errors.join("; ")) };
                let rec = Record {
                    id: id.clone(),
                    dir,
                    enabled: pref.get("enabled") != Some(&Value::Bool(false)) && v.errors.is_empty(),
                    manifest: v.manifest,
                    pkg,
                    errors: v.errors,
                    warnings: v.warnings,
                    granted,
                    state,
                    error,
                };
                st.installed.insert(id, rec);
            }
            st.scanned = true;
        }
        for l in logs {
            self.log(&l, "error", None);
        }
        self.list()
    }

    pub fn list(&self) -> Value {
        let market = self.cached_entries().unwrap_or_default();
        let st = self.st();
        let mut out: Vec<(String, Value)> = st
            .installed
            .values()
            .map(|r| {
                let m = r.manifest.as_ref();
                let display = m
                    .map(|m| m.display_name.clone())
                    .filter(|s| !s.is_empty())
                    .or_else(|| pkg_str(&r.pkg, "displayName").map(String::from))
                    .or_else(|| pkg_str(&r.pkg, "name").map(String::from))
                    .unwrap_or_else(|| r.id.clone());
                let v = json!({
                    "id": r.id, "dir": r.dir.to_string_lossy(), "name": r.pkg.get("name"), "publisher": r.pkg.get("publisher"), "version": r.pkg.get("version"),
                    "displayName": display, "description": m.map_or("", |m| m.description.as_str()), "enabled": r.enabled, "state": r.state, "error": r.error,
                    "errors": r.errors, "warnings": r.warnings, "permissions": permission_list(m.map_or(&[][..], |m| &m.permissions[..])),
                    "hasCode": m.is_some_and(|m| m.main.is_some()), "activationEvents": m.map_or(vec![], |m| m.activation_events.clone()),
                    "contributes": m.map(|m| serde_json::to_value(&m.contributes).unwrap_or(Value::Null)),
                    "update": self.update_for(&market, &r.id, pkg_str(&r.pkg, "version")),
                });
                (display, v)
            })
            .collect();
        // close to localeCompare: case-insensitive first, then exact
        out.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()).then_with(|| a.0.cmp(&b.0)));
        Value::Array(out.into_iter().map(|(_, v)| v).collect())
    }

    /// Enabled extensions with a valid manifest, by id: (id, dir, manifest, granted permissions).
    pub(crate) fn valid(&self) -> Vec<(String, PathBuf, Manifest, Vec<String>)> {
        let st = self.st();
        let mut v: Vec<_> = st
            .installed
            .values()
            .filter(|r| r.enabled)
            .filter_map(|r| r.manifest.clone().map(|m| (r.id.clone(), r.dir.clone(), m, r.granted.clone())))
            .collect();
        v.sort_by(|a, b| a.0.cmp(&b.0));
        v
    }

    pub(crate) fn code_extensions(&self) -> Vec<(String, PathBuf, Manifest, Vec<String>)> {
        let crashed = self.st().crashed.clone();
        self.valid().into_iter().filter(|(id, _, m, _)| m.main.is_some() && !crashed.contains(id)).collect()
    }

    // ------------------------------------------------------------------ install / uninstall

    /// Reads and validates a folder or .zip without installing it, from a private staged copy so later changes
    /// to the source cannot slip in. Returns the details for the confirmation dialog.
    pub async fn inspect(self: &Arc<Self>, source: &str) -> Result<Value, String> {
        let svc = self.clone();
        let source = source.to_string();
        blocking(move || svc.inspect_blocking(&source)).await?
    }

    fn inspect_blocking(&self, source: &str) -> Result<Value, String> {
        let src = std::path::absolute(source).map_err(|e| e.to_string())?;
        let st = fs::metadata(&src).map_err(|_| format!("not found: {}", src.display()))?;
        let token = random_hex(8)?;
        let temp = self.staging.join(&token);
        let staged = (|| -> Result<(PathBuf, Manifest, Vec<String>), String> {
            let mut root = temp.clone();
            if st.is_file() {
                let is_zip = src.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip"));
                if !is_zip {
                    return Err("choose a folder or a .zip file".into());
                }
                if st.len() > MAX_EXTENSION_BYTES {
                    return Err(format!("archive is larger than {} MB", mb(MAX_EXTENSION_BYTES)));
                }
                let bytes = fs::read(&src).map_err(|e| format!("{}: {e}", src.display()))?;
                fs::create_dir_all(&temp).map_err(|e| e.to_string())?;
                for e in read_zip(&bytes, MAX_EXTENSION_BYTES)? {
                    let out = e.path.split('/').fold(temp.clone(), |p, part| p.join(part));
                    if !fsx::inside(&temp, &out, false) {
                        return Err(format!("path traversal in archive: {}", e.path));
                    }
                    if e.dir {
                        fs::create_dir_all(&out).map_err(|err| err.to_string())?;
                        continue;
                    }
                    if let Some(parent) = out.parent() {
                        fs::create_dir_all(parent).map_err(|err| err.to_string())?;
                    }
                    fs::OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .open(&out)
                        .and_then(|mut f| std::io::Write::write_all(&mut f, &e.data))
                        .map_err(|err| format!("{}: {err}", e.path))?;
                }
                if !temp.join("package.json").exists() {
                    // archive with a single top-level folder
                    let tops: Vec<fs::DirEntry> = fs::read_dir(&temp).map_err(|e| e.to_string())?.filter_map(Result::ok).collect();
                    if tops.len() == 1 && tops[0].file_type().is_ok_and(|t| t.is_dir()) {
                        root = tops[0].path();
                    }
                }
            } else if st.is_dir() {
                copy_extension(&src, &temp)?;
            } else {
                return Err("choose a folder or a .zip file".into());
            }
            let pkg = read_json(&root.join("package.json")).map_err(|e| format!("no readable package.json: {e}"))?;
            let v = validate_manifest(&pkg, Some(&self.ctx.app_version));
            let Some(manifest) = v.manifest else { return Err(format!("invalid extension: {}", v.errors.join("; "))) };
            if let Some(main) = &manifest.main {
                if !root.join(main).exists() {
                    return Err(format!("main file not found: {main}"));
                }
            }
            Ok((root, manifest, v.warnings))
        })();
        let (root, manifest, warnings) = match staged {
            Ok(s) => s,
            Err(e) => {
                remove_tree(&temp);
                return Err(e);
            }
        };
        let mut st = self.st();
        let replaces = st.installed.get(&manifest.id).and_then(|r| r.pkg.get("version").cloned());
        let info = json!({
            "token": token, "id": manifest.id, "displayName": manifest.display_name, "version": manifest.version, "publisher": manifest.publisher,
            "description": manifest.description, "hasCode": manifest.main.is_some(), "warnings": warnings, "replaces": replaces,
            "permissions": permission_list(&manifest.permissions), "contributes": manifest.contributes,
        });
        st.staged.insert(token, Staged { root, temp, manifest });
        Ok(info)
    }

    pub async fn discard(&self, token: &str) -> Value {
        let s = self.st().staged.remove(token);
        if let Some(s) = s {
            let _ = blocking(move || remove_tree(&s.temp)).await;
        }
        Value::Bool(true)
    }

    /// Native confirmation for extensions that ask for process.spawn or network (shown by the shell, not the UI).
    async fn confirm_risky(self: &Arc<Self>, m: &Manifest, risky: &[String]) -> bool {
        let asks: Vec<String> = risky.iter().filter_map(|p| permission_description(p)).map(|d| d.to_lowercase()).collect();
        let title = format!("Install {} {}? It asks to {}.", m.display_name, m.version, asks.join(" and "));
        let detail = format!(
            "Extension: {}\n\nExtensions run as Node.js programs on your computer. TextMason limits what they can do, but it cannot fully sandbox them. Install only extensions from authors you trust.",
            m.id
        );
        let svc = self.clone();
        blocking(move || (svc.hooks.ask)(&title, &detail, &["Install", "Cancel"]) == 0).await.unwrap_or(false)
    }

    pub async fn install(self: &Arc<Self>, token: &str) -> Result<Value, String> {
        let _op = self.ops.lock().await;
        let s = self.st().staged.remove(token).ok_or("nothing staged for this install; inspect the package again")?;
        let m = s.manifest.clone();
        let result = self.install_staged(&s).await;
        let temp = s.temp.clone();
        let _ = blocking(move || remove_tree(&temp)).await;
        result?;
        let perms = if m.permissions.is_empty() { String::new() } else { format!(" (permissions: {})", m.permissions.join(", ")) };
        self.log(&format!("installed {} {}{perms}", m.id, m.version), "info", None);
        self.changed(Some(&m.id)).await
    }

    async fn install_staged(self: &Arc<Self>, s: &Staged) -> Result<(), String> {
        let m = &s.manifest;
        let risky: Vec<String> = m.permissions.iter().filter(|p| RISKY_PERMISSIONS.contains(&p.as_str())).cloned().collect();
        if !risky.is_empty() && !self.confirm_risky(m, &risky).await {
            return Err("installation cancelled".into());
        }
        self.stop_host().await;
        let target = self.root.join(format!("{}-{}", m.id, m.version));
        let old = self.st().installed.get(&m.id).map(|r| r.dir.clone());
        let from = s.root.clone();
        let to = target.clone();
        blocking(move || {
            if let Some(old) = old {
                remove_tree(&old);
            }
            remove_tree(&to);
            fs::rename(&from, &to).map_err(|e| format!("cannot install into {}: {e}", to.display()))
        })
        .await??;
        {
            let mut st = self.st();
            st.prefs.insert(m.id.clone(), json!({ "enabled": true, "permissions": m.permissions, "installed": fsx::iso_timestamp(fsx::now_ms()) }));
            st.crashed.remove(&m.id);
        }
        self.save_prefs()
    }

    pub async fn uninstall(self: &Arc<Self>, id: &str) -> Result<Value, String> {
        let _op = self.ops.lock().await;
        let dir = self.st().installed.get(id).map(|r| r.dir.clone()).ok_or_else(|| format!("not installed: {id}"))?;
        self.stop_host().await;
        blocking(move || remove_tree(&dir)).await?;
        {
            let mut st = self.st();
            st.prefs.remove(id);
            st.crashed.remove(id);
        }
        self.save_prefs()?;
        self.log(&format!("uninstalled {id}"), "info", None);
        self.changed(Some(id)).await
    }

    pub async fn set_enabled(self: &Arc<Self>, id: &str, enabled: bool) -> Result<Value, String> {
        let _op = self.ops.lock().await;
        {
            let st = self.st();
            let r = st.installed.get(id).ok_or_else(|| format!("not installed: {id}"))?;
            if enabled && !r.errors.is_empty() {
                return Err(format!("{id} cannot be enabled: {}", r.error.clone().unwrap_or_default()));
            }
        }
        self.stop_host().await;
        {
            let mut st = self.st();
            let pref = st.prefs.entry(id.to_string()).or_insert_with(|| json!({}));
            if !pref.is_object() {
                *pref = json!({});
            }
            pref["enabled"] = Value::Bool(enabled);
            if enabled {
                st.crashed.remove(id);
            }
        }
        self.save_prefs()?;
        self.log(&format!("{} {id}", if enabled { "enabled" } else { "disabled" }), "info", None);
        self.changed(Some(id)).await
    }

    pub async fn reload(self: &Arc<Self>) -> Result<Value, String> {
        let _op = self.ops.lock().await;
        self.stop_host().await;
        self.st().crashed.clear();
        self.changed(None).await
    }

    async fn changed(self: &Arc<Self>, id: Option<&str>) -> Result<Value, String> {
        self.scan().await?;
        self.emit(json!({ "type": "changed", "id": id }));
        let fired = !self.st().fired.is_empty();
        if fired && !self.code_extensions().is_empty() {
            // a host that cannot start is already logged; the install itself succeeded
            let _ = self.ensure_host().await;
        }
        Ok(self.list())
    }

    // ------------------------------------------------------------------ declarative contributions (no extension code runs)

    pub async fn contributions(self: &Arc<Self>) -> Result<Value, String> {
        let svc = self.clone();
        blocking(move || svc.contributions_blocking()).await
    }

    fn contributions_blocking(&self) -> Value {
        let exts = self.valid();
        let manifests: Vec<&Manifest> = exts.iter().map(|(_, _, m, _)| m).collect();
        let merged = merge_contributions(&manifests, &[]);
        for c in &merged.conflicts {
            self.log(c, "error", None);
        }
        let dirs: HashMap<&str, &Path> = exts.iter().map(|(id, dir, _, _)| (id.as_str(), dir.as_path())).collect();
        // `rel` was validated as a relative path without ".."
        let load = |ext: &str, rel: &str, what: &str| -> Option<Value> {
            let dir = dirs.get(ext)?;
            match read_json(&dir.join(rel)) {
                Ok(v) => Some(v),
                Err(e) => {
                    self.log(&format!("{what}: cannot read {rel} ({e})"), "error", Some(ext));
                    None
                }
            }
        };
        let languages: Vec<Value> = merged
            .languages
            .iter()
            .map(|l| {
                let mut v = serde_json::to_value(l).unwrap_or(Value::Null);
                let cfg = l.configuration.as_ref().and_then(|c| load(&c.extension, &c.path, &format!("language {} configuration", l.id)));
                v["configuration"] = cfg.unwrap_or(Value::Null);
                v
            })
            .collect();
        let with_data = |items: &[Value], what: &dyn Fn(&Value) -> String| -> Vec<Value> {
            items
                .iter()
                .filter_map(|it| {
                    let data = load(it["extension"].as_str()?, it["path"].as_str()?, &what(it))?;
                    let mut it = it.clone();
                    it["data"] = data;
                    Some(it)
                })
                .collect()
        };
        let grammars = with_data(&merged.grammars, &|g| format!("grammar for {}", show(g.get("language"))));
        let snippets = with_data(&merged.snippets, &|s| format!("snippets for {}", show(s.get("language"))));
        let themes = with_data(&merged.themes, &|t| format!("theme {}", show(t.get("id"))));
        json!({
            "commands": merged.commands, "menus": merged.menus, "keybindings": merged.keybindings, "languages": languages,
            "grammars": grammars, "snippets": snippets, "themes": themes, "settings": merged.settings, "conflicts": merged.conflicts,
            "hasCode": !self.code_extensions().is_empty(),
        })
    }

    /// Setting defaults declared by extensions, overridden by the user's settings.
    pub(crate) fn config(&self) -> Value {
        let mut out = Map::new();
        for (_, _, m, _) in self.valid() {
            for s in m.contributes.settings {
                if let Some(d) = s.default {
                    out.insert(s.key, d);
                }
            }
        }
        if let Some(user) = (self.hooks.settings)().as_object() {
            out.extend(user.clone());
        }
        Value::Object(out)
    }

    // ------------------------------------------------------------------ requests from the extension host

    /// Commands an extension may run or attach to a status bar item: its own, plus a few harmless built-ins.
    pub(crate) fn command_allowed(&self, ext: &str, command: &str) -> bool {
        if builtin_command(command) {
            return true;
        }
        let st = self.st();
        let declared = st.installed.get(ext).and_then(|r| r.manifest.as_ref()).is_some_and(|m| m.contributes.commands.iter().any(|c| c.id == command));
        declared || st.registered.get(ext).is_some_and(|s| s.contains(command))
    }

    pub(crate) fn on_notify(&self, ext: &str, method: &str, mut params: Value) {
        let command = params.get("command").and_then(Value::as_str).map(String::from);
        if method == "command.register" {
            let command = command.clone().unwrap_or_default();
            let owner = self.valid().into_iter().find(|(id, _, m, _)| id != ext && m.contributes.commands.iter().any(|c| c.id == command));
            if let Some((owner, ..)) = owner {
                return self.log(&format!("cannot register {command}: it belongs to {owner}"), "error", Some(ext));
            }
            self.st().registered.entry(ext.to_string()).or_default().insert(command);
        }
        if method == "status.update" {
            if let Some(c) = command.filter(|c| !c.is_empty() && !self.command_allowed(ext, c)) {
                self.log(&format!("status bar item: command {c} is not allowed for this extension"), "error", Some(ext));
                params["command"] = Value::Null;
            }
        }
        self.emit(json!({ "type": "notify", "ext": ext, "method": method, "params": params }));
    }

    pub(crate) async fn handle_host_request(self: &Arc<Self>, ext: &str, method: &str, p: &Value) -> Result<Value, String> {
        let granted = self.st().installed.get(ext).map(|r| r.granted.clone()).ok_or_else(|| format!("unknown extension {ext}"))?;
        let need = |perm: &str| -> Result<(), String> {
            if granted.iter().any(|g| g == perm) { Ok(()) } else { Err(format!("{ext}: this API needs the \"{perm}\" permission")) }
        };
        let ws_path = |p: &Value| -> Result<(PathBuf, String), String> {
            let root = self.st().root_path.clone().ok_or("no workspace folder is open")?;
            let rel = show(p.get("path"));
            Ok((root, rel))
        };
        match method {
            "fs.read" => {
                need("workspace.read")?;
                let (root, rel) = ws_path(p)?;
                blocking(move || {
                    let full = contained_path(&root, &rel)?;
                    let bytes = fs::read(&full).map_err(|e| format!("{}: {e}", full.display()))?;
                    Ok(json!({ "path": full.to_string_lossy(), "text": String::from_utf8_lossy(&bytes) }))
                })
                .await?
            }
            "fs.write" => {
                need("workspace.write")?;
                let (root, rel) = ws_path(p)?;
                let text = show(p.get("text"));
                blocking(move || {
                    let full = contained_path(&root, &rel)?;
                    if let Some(parent) = full.parent() {
                        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
                    }
                    fs::write(&full, text).map_err(|e| format!("{}: {e}", full.display()))?;
                    Ok(Value::Bool(true))
                })
                .await?
            }
            // the clipboard belongs to the window, so the UI answers these like the other UI requests
            "clipboard.read" | "clipboard.write" => {
                need("clipboard")?;
                let r = self.ask_renderer(ext, method, p.clone(), Some(self.ctx.renderer_timeout)).await?;
                Ok(if method == "clipboard.write" { Value::Bool(true) } else { r })
            }
            _ => {
                if method == "command.execute" {
                    let command = show(p.get("command"));
                    if !self.command_allowed(ext, &command) {
                        return Err(format!("{ext}: command {command} is not allowed for extensions"));
                    }
                }
                let ui = UI_METHODS.contains(&method);
                if ui || method == "editor.edit" || method == "editor.insertSnippet" {
                    return self.ask_renderer(ext, method, p.clone(), if ui { None } else { Some(self.ctx.renderer_timeout) }).await;
                }
                Err(format!("unknown request {method}"))
            }
        }
    }

    pub(crate) async fn ask_renderer(&self, ext: &str, method: &str, params: Value, timeout: Option<Duration>) -> Result<Value, String> {
        let rid = self.renderer_seq.fetch_add(1, Ordering::Relaxed) + 1;
        let (tx, rx) = oneshot::channel();
        self.st().renderer_waiters.insert(rid, tx);
        self.emit(json!({ "type": "request", "rid": rid, "ext": ext, "method": method, "params": params }));
        let answer = match timeout {
            Some(d) => match tokio::time::timeout(d, rx).await {
                Ok(r) => r,
                Err(_) => {
                    self.st().renderer_waiters.remove(&rid);
                    return Err(format!("{method} timed out"));
                }
            },
            None => rx.await,
        };
        answer.unwrap_or_else(|_| Err("extension host stopped".into()))
    }

    /// The UI's answer to a request from the host.
    pub fn respond(&self, rid: u64, payload: &Value) -> bool {
        let Some(w) = self.st().renderer_waiters.remove(&rid) else { return false };
        let error = payload.get("error").filter(|e| !matches!(e, Value::Null | Value::Bool(false)) && e.as_str() != Some(""));
        let _ = w.send(match error {
            Some(e) => Err(show(Some(e))),
            None => Ok(payload.get("result").cloned().unwrap_or(Value::Null)),
        });
        true
    }

    // ------------------------------------------------------------------ UI-facing operations

    /// Fires an activation event ("onStartup", "onCommand:x", "onLanguage:y"); returns the ids it activated.
    pub async fn activate(self: &Arc<Self>, event: &str) -> Result<Value, String> {
        let already = {
            let st = self.st();
            st.fired.iter().any(|e| e == event) && st.host.is_some()
        };
        if already {
            return Ok(json!([]));
        }
        let hit: Vec<String> = self.code_extensions().into_iter().filter(|(_, _, m, _)| m.activation_events.iter().any(|e| e == event)).map(|(id, ..)| id).collect();
        if hit.is_empty() {
            return Ok(json!([]));
        }
        {
            let mut st = self.st();
            if !st.fired.iter().any(|e| e == event) {
                st.fired.push(event.to_string());
            }
        }
        let fresh = self.st().host.is_none();
        self.ensure_host().await?;
        if fresh {
            return Ok(json!(hit));
        }
        self.host_call(json!({ "t": "activate", "event": event }), None).await
    }

    pub async fn set_workspace(self: &Arc<Self>, root: Option<&str>) -> Result<Value, String> {
        let root = match root {
            Some(r) => Some(std::path::absolute(r).map_err(|e| e.to_string())?),
            None => None,
        };
        self.st().root_path = root.clone();
        self.post(json!({ "t": "event", "name": "workspace", "data": { "rootPath": root.as_ref().map(|r| r.to_string_lossy()) } }));
        let Some(root) = root else { return Ok(json!([])) };
        let mut globs: Vec<String> = vec![];
        for (_, _, m, _) in self.code_extensions() {
            for g in workspace_globs(&m.activation_events) {
                if !globs.contains(&g) {
                    globs.push(g);
                }
            }
        }
        if globs.is_empty() {
            return Ok(json!([]));
        }
        let files = blocking(move || list_workspace(&root, 20_000)).await?;
        let nocase = self.hooks.platform == "win32";
        let mut out = vec![];
        for g in globs {
            if match_workspace(std::slice::from_ref(&g), &files, nocase).is_some() {
                if let Value::Array(ids) = self.activate(&format!("workspaceContains:{g}")).await? {
                    out.extend(ids);
                }
            }
        }
        Ok(Value::Array(out))
    }

    pub async fn execute_command(self: &Arc<Self>, command: &str, args: Vec<Value>) -> Result<Value, String> {
        self.activate(&format!("onCommand:{command}")).await?;
        if self.st().host.is_none() {
            return Err(format!("no running extension provides {command}"));
        }
        self.host_call(json!({ "t": "call", "method": "executeCommand", "params": { "command": command, "args": args } }), None).await
    }

    pub async fn provide(self: &Arc<Self>, handle: i64, mut params: Map<String, Value>) -> Value {
        if self.st().host.is_none() {
            return Value::Null;
        }
        let (kind, ms) = match params.get("kind").and_then(Value::as_str) {
            Some("hover") => ("hover", 1500),
            Some("formatting") => ("formatting", 3000),
            _ => ("completion", 1500),
        };
        params.insert("handle".into(), json!(handle));
        match self.host_call(json!({ "t": "call", "method": "provide", "params": params }), Some(Duration::from_millis(ms))).await {
            Ok(v) => v,
            Err(e) => {
                self.log(&format!("{kind} provider {handle}: {e}"), "error", None);
                Value::Null
            }
        }
    }

    /// Document mirror from the UI: open / change / save / close / active.
    pub fn doc_event(&self, name: &str, data: Value) -> Result<Value, String> {
        let uri = data.get("uri").map(|u| show(Some(u))).unwrap_or_default();
        {
            let mut st = self.st();
            match name {
                "docOpen" => {
                    st.docs.retain(|(u, _)| *u != uri);
                    st.docs.push((uri, data.clone()));
                }
                "docChange" => {
                    if let Some((_, d)) = st.docs.iter_mut().find(|(u, _)| *u == uri) {
                        if let (Some(d), Some(n)) = (d.as_object_mut(), data.as_object()) {
                            d.extend(n.clone());
                        }
                    }
                }
                "docClose" => st.docs.retain(|(u, _)| *u != uri),
                "active" => st.active = Some(data.clone()),
                "docSave" => {}
                _ => return Err(format!("unknown document event {name}")),
            }
        }
        self.post(json!({ "t": "event", "name": name, "data": data }));
        Ok(Value::Bool(true))
    }

    pub fn config_changed(&self) -> Value {
        self.post(json!({ "t": "event", "name": "config", "data": { "config": self.config() } }));
        Value::Bool(true)
    }
}
