//! The Remote view-model: saved sites, open connections with their folder trees, and which editor tabs hold remote
//! files. Passwords and passphrases are never part of it; they go from a dialog into one `remote:connect` call.
use crate::form::{Answers, Form};
use serde_json::{json, Value};
use std::collections::{BTreeSet, HashMap};

pub const KINDS: [(&str, &str); 3] = [("sftp", "SFTP (SSH)"), ("ftps", "FTPS (FTP over TLS)"), ("ftp", "FTP (unencrypted)")];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Site {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub host: String,
    pub port: Option<u16>,
    pub user: String,
    /// Sign in with a private key instead of a password.
    pub key: bool,
    pub key_path: String,
    /// Folder shown first; empty is the home folder.
    pub path: String,
}

fn text(v: &Value, k: &str) -> String {
    v[k].as_str().unwrap_or("").to_string()
}

fn port(v: &Value) -> Option<u16> {
    v["port"].as_u64().and_then(|p| u16::try_from(p).ok()).filter(|p| *p > 0)
}

pub fn default_port(kind: &str) -> u16 {
    if kind == "sftp" { 22 } else { 21 }
}

impl Site {
    pub fn parse(v: &Value) -> Self {
        Self {
            id: text(v, "id"),
            name: text(v, "name"),
            kind: text(v, "kind"),
            host: text(v, "host"),
            port: port(v),
            user: text(v, "user"),
            key: v["auth"] == "key",
            key_path: text(v, "keyPath"),
            path: text(v, "path"),
        }
    }

    /// The `remote:saveSite` argument.
    pub fn to_json(&self) -> Value {
        let opt = |s: &str| if s.is_empty() { Value::Null } else { json!(s) };
        json!({
            "id": self.id, "name": self.name, "kind": self.kind, "host": self.host, "port": self.port, "user": self.user,
            "auth": if self.key { "key" } else { "password" }, "keyPath": opt(&self.key_path), "path": opt(&self.path),
        })
    }

    /// `sftp://me@host:2222`
    pub fn label(&self) -> String {
        address(&self.kind, &self.user, &self.host, self.port.unwrap_or_else(|| default_port(&self.kind)))
    }

    /// The connect / edit dialog. A saved password is never shown, only replaced.
    pub fn form(&self) -> Form {
        let editing = !self.id.is_empty();
        let kinds = KINDS.iter().map(|(v, l)| (v.to_string(), l.to_string())).collect();
        let form = Form::new(if editing { "Edit Site" } else { "Connect to Server" }, if editing { "Save" } else { "Connect" })
            .text("name", "Name", &*self.name)
            .placeholder("optional")
            .choice("kind", "Protocol", &self.kind, kinds)
            .text("host", "Host", &*self.host)
            .placeholder("example.com")
            .text("port", "Port", self.port.map(|p| p.to_string()).unwrap_or_default())
            .placeholder("22 for SFTP, 21 for FTP")
            .text("user", "User", &*self.user)
            .placeholder("empty = anonymous FTP")
            .choice("auth", "Sign in with", if self.key { "key" } else { "password" }, vec![("password".into(), "Password".into()), ("key".into(), "Private key (SFTP)".into())])
            .text("keyPath", "Private key file", &*self.key_path)
            .placeholder("~/.ssh/id_ed25519")
            .hint("For key sign-in. Empty: the usual files in ~/.ssh are tried.")
            .text("path", "Start folder", &*self.path)
            .placeholder("home folder");
        if editing {
            return form;
        }
        form.secret("secret", "Password or key passphrase").hint("Leave empty to be asked when needed.").check("remember", "Remember it in the system credential store", false).check("save", "Save this site", true)
    }

    /// The site described by the dialog (the secret stays in the answers).
    pub fn from_answers(&self, a: &Answers) -> Result<Site, String> {
        let port = match a.trimmed("port").as_str() {
            "" => None,
            p => Some(p.parse::<u16>().ok().filter(|p| *p > 0).ok_or("The port must be a number from 1 to 65535")?),
        };
        let site = Site {
            id: self.id.clone(),
            name: a.trimmed("name"),
            kind: a.text("kind").into(),
            host: a.trimmed("host"),
            port,
            user: a.trimmed("user"),
            key: a.text("kind") == "sftp" && a.text("auth") == "key",
            key_path: a.trimmed("keyPath"),
            path: a.trimmed("path"),
        };
        if site.host.is_empty() { Err("Enter a host name".into()) } else { Ok(site) }
    }
}

pub fn address(kind: &str, user: &str, host: &str, port: u16) -> String {
    let user = if user.is_empty() { String::new() } else { format!("{user}@") };
    let port = if port == default_port(kind) { String::new() } else { format!(":{port}") };
    format!("{kind}://{user}{host}{port}")
}

/// The reverse of [`Conn::url`]: the account and path a tab's path stands for, for tabs restored without a connection.
pub fn parse_url(url: &str) -> Option<RemoteDoc> {
    let (kind, rest) = url.split_once("://")?;
    KINDS.iter().find(|(k, _)| *k == kind)?;
    let (account, path) = rest.split_once('/')?;
    let (user, host) = account.rsplit_once('@').unwrap_or(("", account));
    // an IPv6 address has colons of its own
    let (host, port) = match host.rsplit_once(':').and_then(|(h, p)| Some((h, p.parse().ok()?))).filter(|(h, _)| !h.contains(':') || h.ends_with(']')) {
        Some((h, p)) => (h, p),
        None => (host, default_port(kind)),
    };
    let text = |s: &str| s.to_string();
    (!host.is_empty()).then(|| RemoteDoc { conn: 0, path: format!("/{path}"), kind: text(kind), host: text(host), port, user: text(user), read_only: false, closed: true })
}

/// What the user typed for one connection attempt. No `Debug`: it holds a password or passphrase.
pub struct Secret {
    pub text: String,
    pub remember: bool,
}

/// The `remote:connect` argument.
pub fn connect_args(site: &Site, secret: Option<&Secret>) -> Value {
    let mut auth = json!({ "type": if site.key { "key" } else { "password" } });
    if !site.key_path.is_empty() {
        auth["keyPath"] = json!(site.key_path);
    }
    if let Some(s) = secret {
        auth[if site.key { "passphrase" } else { "password" }] = json!(s.text);
        auth["remember"] = json!(s.remember);
    }
    json!({ "kind": site.kind, "host": site.host, "port": site.port, "user": site.user, "auth": auth })
}

/// The code in front of an error the UI acts on: "[needs-password] …".
pub fn error_code(m: &str) -> Option<&str> {
    let (code, _) = m.strip_prefix('[')?.split_once("] ")?;
    (!code.is_empty() && code.chars().all(|c| c.is_ascii_lowercase() || c == '-')).then_some(code)
}

pub fn plain_error(m: &str) -> &str {
    if error_code(m).is_some() { m.split_once("] ").map_or(m, |(_, rest)| rest) } else { m }
}

/// The question to ask after a failed attempt, or `None` when asking again cannot help.
pub fn secret_question(site: &Site, error: &str) -> Option<Form> {
    let why = match error_code(error)? {
        "needs-password" => format!("Sign in to {}.", site.host),
        "auth-failed" if !site.key => "The server rejected the password. Try again.".into(),
        "needs-passphrase" => format!("The key {} is protected.", site.key_path),
        "bad-passphrase" => "That passphrase did not unlock the key. Try again.".into(),
        _ => return None,
    };
    let title = if site.key { "Key passphrase".into() } else { format!("Password for {}", site.label()) };
    let label = if site.key { "Passphrase of the private key" } else { "Password" };
    Some(Form::new(title, "Connect").detail(why).secret("secret", label).check("remember", "Remember in the system credential store", false))
}

pub fn parent_of(path: &str) -> String {
    match path.trim_end_matches('/').rfind('/') {
        None | Some(0) => "/".into(),
        Some(i) => path[..i].into(),
    }
}

pub fn join(dir: &str, name: &str) -> String {
    if dir.ends_with('/') { format!("{dir}{name}") } else { format!("{dir}/{name}") }
}

pub fn check_name(name: &str) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() || name.contains('/') || name == "." || name == ".." { Err("Enter a name without \"/\"".into()) } else { Ok(name.into()) }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub path: String,
    pub dir: bool,
    /// A link whose target type is unknown: shown like a folder, opened as a file when it cannot be listed.
    pub symlink: bool,
}

pub fn parse_entries(v: &Value) -> Vec<Entry> {
    v.as_array().into_iter().flatten().map(|e| Entry { name: text(e, "name"), path: text(e, "path"), dir: e["type"] == "dir", symlink: e["type"] == "symlink" }).collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Listing {
    Loading,
    Entries(Vec<Entry>),
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conn {
    pub id: u64,
    pub kind: String,
    pub host: String,
    pub port: u16,
    pub user: String,
    pub site_id: String,
    pub root: String,
    pub expanded: BTreeSet<String>,
    pub listings: HashMap<String, Listing>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Row {
    Entry { entry: Entry, depth: usize, expanded: bool },
    /// "Loading…", "Empty", or why a folder cannot be shown.
    Note { text: String, depth: usize, error: bool },
}

impl Conn {
    pub fn parse(v: &Value, site: &Site) -> Option<Self> {
        let kind = text(v, "kind");
        let home = Some(text(v, "home")).filter(|h| !h.is_empty()).unwrap_or_else(|| "/".into());
        Some(Self {
            id: v["id"].as_u64()?,
            port: port(v).unwrap_or_else(|| default_port(&kind)),
            host: text(v, "host"),
            user: text(v, "user"),
            kind,
            site_id: site.id.clone(),
            root: if site.path.is_empty() { home } else { site.path.clone() },
            expanded: BTreeSet::new(),
            listings: HashMap::new(),
        })
    }

    pub fn label(&self) -> String {
        if self.user.is_empty() { self.host.clone() } else { format!("{}@{}", self.user, self.host) }
    }

    /// The name of a remote file as an editor tab's path. It is not a local path, so nothing opens or watches a
    /// local file by it, while the file name still gives the tab its title and language.
    pub fn url(&self, path: &str) -> String {
        format!("{}/{}", address(&self.kind, &self.user, &self.host, self.port), path.trim_start_matches('/'))
    }

    fn same_account(&self, d: &RemoteDoc) -> bool {
        (&self.kind, &self.host, self.port, &self.user) == (&d.kind, &d.host, d.port, &d.user)
    }

    /// Folders that are on screen, whose listing a refresh has to fetch again.
    pub fn shown_dirs(&self) -> Vec<String> {
        let mut out = vec![self.root.clone()];
        out.extend(self.rows().into_iter().filter_map(|r| match r {
            Row::Entry { entry, expanded: true, .. } => Some(entry.path),
            _ => None,
        }));
        out
    }

    pub fn rows(&self) -> Vec<Row> {
        let mut out = vec![];
        self.add_rows(&self.root, 0, &mut out);
        out
    }

    fn add_rows(&self, dir: &str, depth: usize, out: &mut Vec<Row>) {
        // a link can point back to one of its parents
        if depth > 40 {
            return;
        }
        let note = |text: &str, error| Row::Note { text: text.into(), depth, error };
        match self.listings.get(dir) {
            None | Some(Listing::Loading) => out.push(note("Loading…", false)),
            Some(Listing::Failed(e)) => out.push(note(e, true)),
            Some(Listing::Entries(v)) if v.is_empty() => out.push(note("Empty", false)),
            Some(Listing::Entries(v)) => {
                for e in v {
                    let expanded = (e.dir || e.symlink) && self.expanded.contains(&e.path);
                    out.push(Row::Entry { entry: e.clone(), depth, expanded });
                    if expanded {
                        self.add_rows(&e.path, depth + 1, out);
                    }
                }
            }
        }
    }
}

/// An editor tab that shows a remote file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteDoc {
    pub conn: u64,
    pub path: String,
    pub kind: String,
    pub host: String,
    pub port: u16,
    pub user: String,
    /// Not UTF-8: shown, but never written back, because that would change its bytes.
    pub read_only: bool,
    /// The connection is gone; a new one to the same account takes over.
    pub closed: bool,
}

#[derive(Default)]
pub struct RemoteModel {
    pub sites: Vec<Site>,
    pub conns: Vec<Conn>,
    /// By document id.
    pub docs: HashMap<u64, RemoteDoc>,
    pub selected: Option<(u64, String)>,
    pub connecting: Option<String>,
}

impl RemoteModel {
    pub fn set_sites(&mut self, v: &Value) {
        self.sites = v.as_array().into_iter().flatten().map(Site::parse).collect();
    }

    pub fn conn(&self, id: u64) -> Option<&Conn> {
        self.conns.iter().find(|c| c.id == id)
    }

    pub fn conn_mut(&mut self, id: u64) -> Option<&mut Conn> {
        self.conns.iter_mut().find(|c| c.id == id)
    }

    /// Add a connection; tabs left from an earlier one to the same account can save again.
    pub fn connected(&mut self, c: Conn) {
        for d in self.docs.values_mut().filter(|d| d.closed && c.same_account(d)) {
            d.conn = c.id;
            d.closed = false;
        }
        self.conns.push(c);
    }

    pub fn disconnected(&mut self, id: u64) {
        self.conns.retain(|c| c.id != id);
        self.docs.values_mut().filter(|d| d.conn == id).for_each(|d| d.closed = true);
        if self.selected.as_ref().is_some_and(|(c, _)| *c == id) {
            self.selected = None;
        }
    }

    /// Remember that document `doc` shows `path`.
    pub fn attach(&mut self, doc: u64, conn: u64, path: &str, read_only: bool) {
        if let Some(c) = self.conn(conn) {
            let d = RemoteDoc { conn, path: path.into(), kind: c.kind.clone(), host: c.host.clone(), port: c.port, user: c.user.clone(), read_only, closed: false };
            self.docs.insert(doc, d);
        }
    }

    /// A tab whose path is a remote address belongs here even when it was restored from an earlier session.
    pub fn adopt(&mut self, doc: u64, path: &str, read_only: bool) {
        if !self.docs.contains_key(&doc) {
            if let Some(d) = parse_url(path) {
                self.docs.insert(doc, RemoteDoc { read_only, ..d });
            }
        }
    }

    /// Why a remote document cannot be saved right now.
    pub fn save_problem(&self, doc: u64) -> Option<String> {
        let d = self.docs.get(&doc)?;
        if d.read_only {
            return Some("This remote file is not UTF-8 text; it is shown read-only to protect its bytes".into());
        }
        (d.closed || self.conn(d.conn).is_none()).then(|| format!("Not connected to {}. Connect again from the Remote view, then save.", d.host))
    }
}

pub struct Decoded {
    pub text: String,
    pub bom: bool,
    pub lossless: bool,
}

/// Remote files open as UTF-8. Other text is shown byte by byte as Latin-1; `None` means it looks binary.
pub fn decode(bytes: &[u8]) -> Option<Decoded> {
    if bytes[..bytes.len().min(8192)].contains(&0) {
        return None;
    }
    let body = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]);
    let bom = body.is_some();
    Some(match std::str::from_utf8(body.unwrap_or(bytes)) {
        Ok(t) => Decoded { text: t.into(), bom, lossless: true },
        Err(_) => Decoded { text: bytes.iter().map(|b| *b as char).collect(), bom: false, lossless: false },
    })
}

/// The bytes to write back. The editor's text has "\n" line breaks.
pub fn encode(text: &str, bom: bool, eol: &str) -> Vec<u8> {
    let mut out = if bom { vec![0xEF, 0xBB, 0xBF] } else { vec![] };
    match eol {
        "CRLF" => out.extend_from_slice(text.replace('\n', "\r\n").as_bytes()),
        "CR" => out.extend_from_slice(text.replace('\n', "\r").as_bytes()),
        _ => out.extend_from_slice(text.as_bytes()),
    }
    out
}

pub fn eol_of(text: &str) -> &'static str {
    if text.contains("\r\n") { "CRLF" } else { "LF" }
}

/// `remote:containers` as (index, label) options, or the reason there is nothing to choose from.
pub fn container_options(v: &Value) -> Result<Vec<(String, String)>, String> {
    let list: Vec<(String, String)> = v["containers"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .map(|(i, c)| {
            let name = Some(text(c, "name")).filter(|n| !n.is_empty()).unwrap_or_else(|| text(c, "id"));
            (i.to_string(), format!("{name} · {} · {} · {}", text(c, "engine"), text(c, "image"), text(c, "status")))
        })
        .collect();
    if !list.is_empty() {
        return Ok(list);
    }
    let errors: Vec<&str> = v["errors"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    Err(if !errors.is_empty() {
        errors.join("; ")
    } else if v["engines"].as_array().is_some_and(|e| !e.is_empty()) {
        "No containers are running.".into()
    } else {
        "Neither Docker nor Podman was found on this computer.".into()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn site() -> Site {
        Site { kind: "sftp".into(), host: "h".into(), port: Some(2222), user: "me".into(), ..Site::default() }
    }

    fn conn(id: u64) -> Conn {
        Conn::parse(&json!({ "id": id, "kind": "sftp", "host": "h", "port": 2222, "user": "me", "home": "/home/me" }), &Site::default()).unwrap()
    }

    #[test]
    fn sites_round_trip_and_label() {
        let v = json!({ "id": "s1", "name": "Box", "kind": "sftp", "host": "h", "port": 22, "user": "me", "auth": "key", "keyPath": "/k", "path": null });
        let s = Site::parse(&v);
        assert_eq!(s.to_json(), v);
        assert_eq!(s.label(), "sftp://me@h");
        assert_eq!(site().label(), "sftp://me@h:2222");
        assert_eq!(address("ftp", "", "x", 21), "ftp://x");
        let mut m = RemoteModel::default();
        m.set_sites(&json!([v]));
        assert_eq!(m.sites, [s]);
    }

    #[test]
    fn the_dialog_describes_a_site_and_the_secret_stays_out_of_it() {
        let mut f = Site::default().form();
        let set = |f: &mut Form, id: &str, v: &str| f.fields.iter_mut().find(|x| x.id == id).unwrap().value = v.into();
        assert!(Site::default().from_answers(&f.answers()).unwrap_err().contains("host"));
        set(&mut f, "host", " h ");
        set(&mut f, "secret", "hunter2");
        set(&mut f, "port", "70000");
        assert!(Site::default().from_answers(&f.answers()).unwrap_err().contains("port"));
        set(&mut f, "port", "2222");
        set(&mut f, "kind", "ftp");
        set(&mut f, "auth", "key");
        let s = Site::default().from_answers(&f.answers()).unwrap();
        assert_eq!((s.host.as_str(), s.port, s.key), ("h", Some(2222), false), "keys are for SFTP only");
        assert!(!s.to_json().to_string().contains("hunter2"));
        let saved = Site { id: "s1".into(), ..site() };
        assert!(saved.form().fields.iter().all(|f| f.id != "secret"), "editing never touches the password");
        assert_eq!(saved.from_answers(&saved.form().answers()).unwrap(), saved);
    }

    #[test]
    fn connect_arguments_and_follow_up_questions() {
        assert_eq!(connect_args(&site(), None), json!({ "kind": "sftp", "host": "h", "port": 2222, "user": "me", "auth": { "type": "password" } }));
        let s = Secret { text: "pw".into(), remember: true };
        assert_eq!(connect_args(&site(), Some(&s))["auth"], json!({ "type": "password", "password": "pw", "remember": true }));
        let key = Site { key: true, key_path: "/k".into(), ..site() };
        assert_eq!(connect_args(&key, Some(&s))["auth"], json!({ "type": "key", "keyPath": "/k", "passphrase": "pw", "remember": true }));
        assert!(secret_question(&site(), "[needs-password] Enter it").unwrap().title.contains("sftp://me@h:2222"));
        assert!(secret_question(&site(), "[auth-failed] no").unwrap().detail[0].contains("rejected"));
        assert!(secret_question(&key, "[needs-passphrase] x").unwrap().detail[0].contains("/k"));
        assert!(secret_question(&key, "[bad-passphrase] x").is_some());
        assert!(secret_question(&key, "[auth-failed] no").is_none() && secret_question(&site(), "[hostkey-changed] x").is_none() && secret_question(&site(), "refused").is_none());
        assert_eq!((plain_error("[auth-failed] no"), plain_error("[::1] odd"), error_code("x")), ("no", "[::1] odd", None));
    }

    #[test]
    fn remote_paths_and_names() {
        assert_eq!([parent_of("/a/b"), parent_of("/a"), parent_of("/"), parent_of("/a/b/")], ["/a", "/", "/", "/a"]);
        assert_eq!([join("/", "x"), join("/a", "x")], ["/x", "/a/x"]);
        assert_eq!(check_name(" a ").unwrap(), "a");
        assert!(check_name("a/b").is_err() && check_name("").is_err() && check_name("..").is_err());
        let url = conn(1).url("/srv/main.rs");
        assert_eq!(url, "sftp://me@h:2222/srv/main.rs");
        let p = std::path::PathBuf::from(&url);
        assert_eq!(p.file_name().unwrap(), "main.rs");
        assert!(!p.is_absolute());
    }

    #[test]
    fn the_tree_shows_open_folders() {
        let mut c = conn(1);
        assert_eq!(c.root, "/home/me");
        assert_eq!(c.rows(), [Row::Note { text: "Loading…".into(), depth: 0, error: false }]);
        let e = parse_entries(&json!([{ "name": "d", "path": "/home/me/d", "type": "dir" }, { "name": "l", "path": "/home/me/l", "type": "symlink" }, { "name": "f", "path": "/home/me/f", "type": "file" }]));
        c.listings.insert("/home/me".into(), Listing::Entries(e));
        assert_eq!(c.rows().len(), 3);
        c.expanded.insert("/home/me/d".into());
        c.listings.insert("/home/me/d".into(), Listing::Entries(vec![]));
        assert_eq!(c.rows()[1], Row::Note { text: "Empty".into(), depth: 1, error: false });
        assert_eq!(c.shown_dirs(), ["/home/me", "/home/me/d"]);
        c.listings.insert("/home/me/d".into(), Listing::Failed("denied".into()));
        assert_eq!(c.rows()[1], Row::Note { text: "denied".into(), depth: 1, error: true });
        // a folder that lists itself ends
        c.listings.insert("/home/me/d".into(), Listing::Entries(vec![Entry { name: "d".into(), path: "/home/me/d".into(), dir: true, symlink: false }]));
        assert!(c.rows().len() < 60);
        assert!(Conn::parse(&json!({}), &Site::default()).is_none());
    }

    #[test]
    fn tabs_survive_a_reconnect() {
        let mut m = RemoteModel::default();
        m.connected(conn(1));
        m.attach(10, 1, "/a.txt", false);
        m.attach(11, 1, "/b.bin", true);
        m.attach(12, 99, "/no", false);
        assert_eq!((m.docs.len(), m.save_problem(10), m.save_problem(5)), (2, None, None));
        assert!(m.save_problem(11).unwrap().contains("UTF-8"));
        m.selected = Some((1, "/a.txt".into()));
        m.disconnected(1);
        assert!(m.selected.is_none() && m.save_problem(10).unwrap().contains("Not connected to h"));
        m.connected(Conn { user: "other".into(), ..conn(2) });
        assert!(m.save_problem(10).is_some(), "another account does not take over");
        m.connected(conn(3));
        assert_eq!((m.save_problem(10), m.docs[&10].conn), (None, 3));
    }

    #[test]
    fn restored_tabs_are_recognised_by_their_address() {
        let c = conn(1);
        let d = parse_url(&c.url("/srv/a b.txt")).unwrap();
        assert_eq!((d.kind.as_str(), d.user.as_str(), d.host.as_str(), d.port, d.path.as_str(), d.closed), ("sftp", "me", "h", 2222, "/srv/a b.txt", true));
        assert_eq!(parse_url("ftp://x/y").map(|d| (d.user, d.port)), Some((String::new(), 21)));
        assert_eq!(parse_url("sftp://u@::1/y").map(|d| (d.host, d.port)), Some(("::1".into(), 22)));
        assert!(parse_url("/home/a").is_none() && parse_url("C:\\a").is_none() && parse_url("https://x/y").is_none());
        let mut m = RemoteModel::default();
        m.adopt(5, "sftp://me@h:2222/srv/a.txt", false);
        m.adopt(6, "/local.txt", false);
        assert_eq!((m.docs.len(), m.save_problem(5).is_some()), (1, true));
        m.connected(c);
        assert_eq!(m.save_problem(5), None);
    }

    #[test]
    fn bytes_round_trip() {
        let d = decode(b"\xEF\xBB\xBFh\xC3\xA9\r\n").unwrap();
        assert_eq!((d.text.as_str(), d.bom, d.lossless, eol_of(&d.text)), ("hé\r\n", true, true, "CRLF"));
        assert_eq!(encode("hé\n", true, "CRLF"), b"\xEF\xBB\xBFh\xC3\xA9\r\n");
        assert_eq!((encode("a\n", false, "LF"), encode("a\n", false, "CR")), (b"a\n".to_vec(), b"a\r".to_vec()));
        let l = decode(b"h\xE9").unwrap();
        assert_eq!((l.text.as_str(), l.lossless), ("hé", false));
        assert!(decode(b"a\0b").is_none() && decode(b"").is_some());
    }

    #[test]
    fn containers_or_a_reason() {
        let c = json!({ "containers": [{ "engine": "docker", "id": "abc", "name": "", "image": "nginx", "status": "Up" }] });
        assert_eq!(container_options(&c).unwrap(), [("0".to_string(), "abc · docker · nginx · Up".to_string())]);
        assert_eq!(container_options(&json!({ "containers": [], "errors": ["a", "b"] })).unwrap_err(), "a; b");
        assert!(container_options(&json!({ "engines": ["docker"] })).unwrap_err().contains("No containers"));
        assert!(container_options(&json!({ "engines": [] })).unwrap_err().contains("Neither"));
    }
}
