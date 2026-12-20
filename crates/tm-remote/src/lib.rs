//! Remote editing: FTP / FTPS / SFTP file access, SSH terminals and terminals inside local Docker / Podman containers.
//!
//! Channels: `remote:connect`, `remote:connections`, `remote:disconnect`, `remote:list`, `remote:stat`, `remote:read`,
//! `remote:write`, `remote:mkdir`, `remote:rename`, `remote:delete`; shells: `remote:shell`, `remote:containers`,
//! `remote:containerShell`, `remote:shellWrite`, `remote:shellResize`, `remote:shellAck`, `remote:shellKill`; saved
//! sites: `remote:sites`, `remote:saveSite`, `remote:deleteSite`. Events: `remote:data {id, data}`,
//! `remote:exit {id, code, signal}`.
//!
//! Errors the UI acts on start with a bracketed code: `[needs-password]`, `[needs-passphrase]`, `[bad-passphrase]`,
//! `[auth-failed]`, `[hostkey-rejected]`, `[hostkey-changed]`, `[cert-rejected]`.
mod containers;
mod ftp;
mod hostkeys;
mod paths;
pub mod secrets;
mod shells;
mod sites;
mod ssh;
mod tls;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use tm_core::{bytes, ok, Args, Host, Res};

/// One row of a remote folder listing.
#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Entry {
    pub name: String,
    pub path: String,
    /// "file", "dir", or "symlink" (a link whose target type is unknown)
    #[serde(rename = "type")]
    pub kind: &'static str,
    pub size: u64,
    /// Milliseconds since 1970, when the server says.
    pub mtime: Option<u64>,
    pub link: bool,
}

impl Entry {
    fn dir(name: &str, path: &str) -> Entry {
        Entry { name: name.into(), path: path.into(), kind: "dir", size: 0, mtime: None, link: false }
    }
}

/// Folders first, then by name ignoring case, like the local Explorer.
pub fn sort_entries(v: &mut [Entry]) {
    v.sort_by(|a, b| (a.kind != "dir").cmp(&(b.kind != "dir")).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())).then_with(|| a.name.cmp(&b.name)));
}

/// What the service needs from the machine: the credential store, container engines, the home folder.
pub struct Ctx {
    pub persistent: Arc<dyn secrets::SecretStore>,
    pub session: secrets::MemoryStore,
    pub engines: Vec<containers::Engine>,
    pub home: Option<PathBuf>,
    pub timeout: Duration,
}

impl Ctx {
    pub fn system() -> Ctx {
        let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from);
        Ctx { persistent: Arc::new(secrets::KeyringStore), session: Default::default(), engines: containers::default_engines(), home, timeout: Duration::from_secs(20) }
    }
    fn secrets(&self) -> secrets::Secrets<'_> {
        secrets::Secrets { session: &self.session, persistent: &*self.persistent }
    }
}

enum Backend {
    Ftp(ftp::FtpConn),
    Ssh(ssh::SshConn),
}

struct Conn {
    backend: Backend,
    info: Value,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn conns() -> &'static Mutex<HashMap<u64, Arc<Conn>>> {
    static C: OnceLock<Mutex<HashMap<u64, Arc<Conn>>>> = OnceLock::new();
    C.get_or_init(Default::default)
}

static SEQ: AtomicU64 = AtomicU64::new(0);

fn conn(id: &Value) -> Result<Arc<Conn>, String> {
    id.as_u64().and_then(|i| lock(conns()).get(&i).cloned()).ok_or_else(|| "Not connected (the connection was closed)".to_string())
}

/// Ends container shells (local processes). Call when the window closes or the app quits.
pub fn kill_all() {
    shells::kill_all();
}

pub async fn handle<H: Host + Clone + 'static>(host: &H, channel: &str, args: &[Value]) -> Option<Res> {
    static SYSTEM: OnceLock<Ctx> = OnceLock::new();
    if !channel.starts_with("remote:") {
        return None;
    }
    handle_with(host, SYSTEM.get_or_init(Ctx::system), channel, args).await
}

pub async fn handle_with<H: Host + Clone + 'static>(host: &H, ctx: &Ctx, channel: &str, args: &[Value]) -> Option<Res> {
    let a = Args(args);
    Some(match channel {
        "remote:connect" => connect(host, ctx, a.val(0)).await,
        "remote:connections" => ok(lock(conns()).iter().map(|(id, c)| with_id(&c.info, *id)).collect::<Vec<_>>()),
        "remote:disconnect" => disconnect(a.val(0)).await,
        "remote:list" => list(a).await,
        "remote:stat" => stat(a).await,
        "remote:read" => read(a).await,
        "remote:write" => write(a).await,
        "remote:mkdir" => mkdir(a).await,
        "remote:rename" => rename(a).await,
        "remote:delete" => delete(a).await,
        "remote:shell" => shell(host, a).await,
        "remote:containers" => Ok(containers::list(&ctx.engines, ctx.timeout).await),
        "remote:containerShell" => container_shell(host, ctx, a.val(0)),
        "remote:shellWrite" => shells::write(a.val(0), a.val(1)).await,
        "remote:shellResize" => shells::resize(a.val(0), a.val(1), a.val(2)).await,
        "remote:shellAck" => shells::ack(a.val(0), a.val(1)),
        "remote:shellKill" => shells::kill(a.val(0)).await,
        "remote:sites" => ok(sites::load(&host.user_data())),
        "remote:saveSite" => a.de::<sites::Site>(0).and_then(|s| sites::save(&host.user_data(), s)).and_then(ok),
        "remote:deleteSite" => a.str(0).and_then(|id| delete_site(host, ctx, id)),
        _ => return None,
    })
}

fn with_id(info: &Value, id: u64) -> Value {
    let mut v = info.clone();
    v["id"] = json!(id);
    v
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct AuthOpts {
    #[serde(rename = "type")]
    method: Option<String>,
    password: Option<String>,
    key_path: Option<String>,
    passphrase: Option<String>,
    remember: Option<bool>,
}

#[derive(Deserialize)]
struct ConnectOpts {
    kind: String,
    host: String,
    port: Option<u16>,
    #[serde(default)]
    user: String,
    #[serde(default)]
    auth: Option<AuthOpts>,
}

/// The first of the usual OpenSSH key files that exists.
fn default_key(home: Option<&PathBuf>) -> Option<PathBuf> {
    let dir = home?.join(".ssh");
    ["id_ed25519", "id_ecdsa", "id_rsa"].iter().map(|n| dir.join(n)).find(|p| p.is_file())
}

async fn ask_off_thread<H: Host + Clone + 'static>(host: &H, title: String, detail: String, buttons: &'static [&'static str]) -> usize {
    let h = host.clone();
    tokio::task::spawn_blocking(move || h.ask(&title, &detail, buttons)).await.unwrap_or(buttons.len().saturating_sub(1))
}

async fn connect<H: Host + Clone + 'static>(host: &H, ctx: &Ctx, opts: &Value) -> Res {
    let o: ConnectOpts = serde_json::from_value(opts.clone()).map_err(|e| format!("Bad connection options: {e}"))?;
    let port = o.port.filter(|p| *p > 0).unwrap_or_else(|| sites::default_port(&o.kind));
    let site = sites::Site { id: String::new(), name: String::new(), kind: o.kind.clone(), host: o.host.trim().to_string(), port: Some(port), user: o.user.clone(), auth: None, key_path: None, path: None };
    sites::validate(&site)?;
    let (kind, h, user) = (site.kind.as_str(), site.host.as_str(), site.user.as_str());
    let auth = o.auth.unwrap_or_default();
    let sec = ctx.secrets();
    let pw_key = secrets::key(kind, user, h, port, "password");
    let ud = host.user_data();
    let backend = match kind {
        "ftp" | "ftps" => {
            let typed = auth.password.is_some();
            let password = auth.password.clone().or_else(|| sec.get(&pw_key));
            if password.is_none() && !user.is_empty() {
                return Err(format!("[needs-password] Enter the password for {user}@{h}"));
            }
            // The password goes into a PASS command line; a line break would start another command.
            if password.as_deref().is_some_and(|p| p.contains(['\r', '\n'])) {
                return Err("The password contains a line break".into());
            }
            let mut params = ftp::Params { host: h.into(), port, user: user.into(), password: password.clone().unwrap_or_default(), secure: kind == "ftps", pinned: tls::pinned(&ud, h, port), timeout: ctx.timeout };
            let mut attempt = ftp::FtpConn::connect(params.clone()).await;
            if let Err(ftp::OpenError::Untrusted(fp, why)) = &attempt {
                let (t, d) = tls::untrusted_prompt(h, port, fp, why);
                if ask_off_thread(host, t, d, &["Connect", "Cancel"]).await != 0 {
                    return Err("[cert-rejected] Not connected: the server's certificate was not accepted".into());
                }
                tls::pin(&ud, h, port, fp)?;
                params.pinned = Some(fp.clone());
                attempt = ftp::FtpConn::connect(params).await;
            }
            match attempt {
                Ok(c) => {
                    if let (Some(pw), false) = (&password, user.is_empty()) {
                        sec.keep(&pw_key, pw, auth.remember)?;
                    }
                    Backend::Ftp(c)
                }
                Err(ftp::OpenError::Other(m)) | Err(ftp::OpenError::Untrusted(_, m)) => {
                    if m.starts_with("[auth-failed]") && !typed {
                        sec.forget(&pw_key);
                    }
                    return Err(m);
                }
            }
        }
        _ => {
            let use_key = auth.method.as_deref() == Some("key") || (auth.method.is_none() && auth.key_path.is_some());
            let pp_key = secrets::key(kind, user, h, port, "passphrase");
            let (ssh_auth, secret) = if use_key {
                let path = match auth.key_path.as_deref().filter(|p| !p.is_empty()) {
                    Some(p) => PathBuf::from(p),
                    None => default_key(ctx.home.as_ref()).ok_or("Choose a private key file (none found in ~/.ssh)")?,
                };
                let pp = auth.passphrase.clone().or_else(|| sec.get(&pp_key));
                (ssh::Auth::Key { path, passphrase: pp.clone() }, pp.map(|p| (pp_key.clone(), p)))
            } else {
                let pw = auth.password.clone().or_else(|| sec.get(&pw_key)).ok_or_else(|| format!("[needs-password] Enter the password for {user}@{h}"))?;
                (ssh::Auth::Password(pw.clone()), Some((pw_key.clone(), pw)))
            };
            if user.is_empty() {
                return Err("Enter a user name for SFTP".into());
            }
            let params = ssh::Params { host: h.into(), port, user: user.into(), auth: ssh_auth, user_data: ud.clone(), home: ctx.home.clone(), timeout: ctx.timeout };
            let hc = host.clone();
            let ask: ssh::Ask = Arc::new(move |t, d, b| hc.ask(t, d, b));
            match ssh::SshConn::connect(&params, ask).await {
                Ok(c) => {
                    if let Some((k, s)) = &secret {
                        sec.keep(k, s, auth.remember)?;
                    }
                    Backend::Ssh(c)
                }
                Err(m) => {
                    let typed = if use_key { auth.passphrase.is_some() } else { auth.password.is_some() };
                    let bad_secret = m.starts_with("[auth-failed]") || m.starts_with("[bad-passphrase]") || m.starts_with("[needs-passphrase]");
                    if bad_secret && !typed {
                        sec.forget(if use_key { &pp_key } else { &pw_key });
                    }
                    return Err(m);
                }
            }
        }
    };
    let home = match &backend {
        Backend::Ftp(c) => c.home.clone(),
        Backend::Ssh(c) => c.home.clone(),
    };
    let id = SEQ.fetch_add(1, Ordering::Relaxed) + 1;
    let info = json!({"kind": kind, "host": h, "port": port, "user": user, "home": home});
    lock(conns()).insert(id, Arc::new(Conn { backend, info: info.clone() }));
    Ok(with_id(&info, id))
}

async fn disconnect(id: &Value) -> Res {
    let Some(c) = id.as_u64().and_then(|i| lock(conns()).remove(&i)) else { return ok(false) };
    if let Some(i) = id.as_u64() {
        shells::kill_for_conn(i).await;
    }
    match &c.backend {
        Backend::Ftp(f) => f.close().await,
        Backend::Ssh(s) => s.close().await,
    }
    ok(true)
}

macro_rules! on_backend {
    ($c:expr, $b:ident => $e:expr) => {
        match &$c.backend {
            Backend::Ftp($b) => $e,
            Backend::Ssh($b) => $e,
        }
    };
}

async fn list(a: Args<'_>) -> Res {
    let (c, p) = (conn(a.val(0))?, paths::check(a.str(1)?)?);
    ok(on_backend!(c, b => b.list(p).await)?)
}

async fn stat(a: Args<'_>) -> Res {
    let (c, p) = (conn(a.val(0))?, paths::check(a.str(1)?)?);
    ok(on_backend!(c, b => b.stat(p).await)?)
}

async fn read(a: Args<'_>) -> Res {
    let (c, p) = (conn(a.val(0))?, paths::check(a.str(1)?)?);
    Ok(bytes::encode(&on_backend!(c, b => b.read(p).await)?))
}

async fn write(a: Args<'_>) -> Res {
    let (c, p, data) = (conn(a.val(0))?, paths::check(a.str(1)?)?, a.bytes(2)?);
    on_backend!(c, b => b.write(p, &data).await)?;
    ok(true)
}

async fn mkdir(a: Args<'_>) -> Res {
    let (c, p) = (conn(a.val(0))?, paths::check(a.str(1)?)?);
    paths::split(p).map(|(_, n)| paths::check_name(n)).ok_or("Invalid folder path")??;
    on_backend!(c, b => b.mkdir(p).await)?;
    ok(true)
}

async fn rename(a: Args<'_>) -> Res {
    let (c, from, to) = (conn(a.val(0))?, paths::check(a.str(1)?)?, paths::check(a.str(2)?)?);
    paths::split(to).map(|(_, n)| paths::check_name(n)).ok_or("Invalid new path")??;
    on_backend!(c, b => b.rename(from, to).await)?;
    ok(true)
}

async fn delete(a: Args<'_>) -> Res {
    let (c, p) = (conn(a.val(0))?, paths::check(a.str(1)?)?);
    if paths::split(p).is_none() {
        return Err("Refusing to delete the root folder".into());
    }
    let is_dir = on_backend!(c, b => b.stat(p).await)?.ok_or("No such file or folder")?.kind == "dir";
    on_backend!(c, b => b.delete(p, is_dir).await)?;
    ok(true)
}

fn size(v: &Value) -> Result<(u16, u16), String> {
    let get = |k: &str, d: u16| if v.get(k).is_none_or(Value::is_null) { Ok(d) } else { shells::dimension(&v[k], k) };
    Ok((get("cols", 80)?, get("rows", 24)?))
}

async fn shell<H: Host + Clone + 'static>(host: &H, a: Args<'_>) -> Res {
    let c = conn(a.val(0))?;
    let (cols, rows) = size(a.val(1))?;
    let Backend::Ssh(s) = &c.backend else { return Err("A terminal needs an SFTP (SSH) connection; FTP has no shell".into()) };
    let id = s.shell(host, a.u64(0)?, cols, rows).await?;
    ok(json!({"id": id, "title": format!("{}@{}", c.info["user"].as_str().unwrap_or(""), c.info["host"].as_str().unwrap_or(""))}))
}

fn container_shell<H: Host + Clone + 'static>(host: &H, ctx: &Ctx, opts: &Value) -> Res {
    let engine = opts.get("engine").and_then(Value::as_str).ok_or("engine is required")?;
    let e = ctx.engines.iter().find(|e| e.name == engine).ok_or_else(|| format!("Unknown container engine: {engine}"))?;
    let cid = opts.get("id").and_then(Value::as_str).ok_or("container id is required")?;
    let (cols, rows) = size(opts)?;
    let id = containers::shell(host, e, cid, opts.get("shell").and_then(Value::as_str), cols, rows)?;
    let name = opts.get("name").and_then(Value::as_str).unwrap_or(cid);
    ok(json!({"id": id, "title": format!("{engine}: {name}")}))
}

fn delete_site<H: Host>(host: &H, ctx: &Ctx, id: &str) -> Res {
    let Some(s) = sites::delete(&host.user_data(), id)? else { return ok(false) };
    let port = s.port.unwrap_or_else(|| sites::default_port(&s.kind));
    for what in ["password", "passphrase"] {
        ctx.secrets().forget(&secrets::key(&s.kind, &s.user, &s.host, port, what));
    }
    ok(true)
}

#[cfg(test)]
mod tests;
