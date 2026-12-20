//! SFTP and remote shells over SSH with russh (pure Rust: no OpenSSL, no libssh2). One SSH connection per site carries
//! the SFTP session and any number of shell channels.
use crate::shells::{self, Io, Msg};
use crate::{hostkeys, paths, Entry};
use russh::client::{self, Handle, KeyboardInteractiveAuthResponse};
use russh::keys::{decode_secret_key, HashAlg, PrivateKey, PrivateKeyWithHashAlg, PublicKeyOrCertificate};
use russh::{ChannelMsg, Disconnect};
use russh_sftp::client::SftpSession;
use russh_sftp::protocol::{FileAttributes, StatusCode};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tm_core::Host;
use tokio::io::AsyncWriteExt;

pub type Ask = Arc<dyn Fn(&str, &str, &[&str]) -> usize + Send + Sync>;

pub struct Client {
    ask: Ask,
    host: String,
    port: u16,
    user_data: PathBuf,
    known_files: Vec<PathBuf>,
    /// Why the host key was refused, for a readable error instead of russh's generic one.
    verdict: Arc<Mutex<Option<String>>>,
}

impl client::Handler for Client {
    type Error = russh::Error;

    async fn check_server_key(&mut self, k: &PublicKeyOrCertificate) -> Result<bool, Self::Error> {
        let key = match k {
            PublicKeyOrCertificate::PublicKey { key, .. } => key.clone(),
            PublicKeyOrCertificate::Certificate(_) => return Ok(self.refuse("SSH host certificates are not supported; the server must offer a plain host key".into())),
        };
        match hostkeys::check(&self.host, self.port, &key, &self.known_files) {
            hostkeys::Status::Known => Ok(true),
            hostkeys::Status::Changed(file, line) => Ok(self.refuse(hostkeys::changed_error(&self.host, &file, line, &key))),
            hostkeys::Status::Unknown => {
                let (title, detail) = hostkeys::unknown_prompt(&self.host, self.port, &key);
                let ask = self.ask.clone();
                // The dialog blocks until the user answers; keep it off the async worker threads.
                let yes = tokio::task::spawn_blocking(move || ask(&title, &detail, &["Connect", "Cancel"]) == 0).await.unwrap_or(false);
                if !yes {
                    return Ok(self.refuse("[hostkey-rejected] Not connected: the host key was not accepted".into()));
                }
                // Not being able to record the key only means the question comes again next time.
                let _ = hostkeys::learn(&self.host, self.port, &key, &self.user_data);
                Ok(true)
            }
        }
    }
}

impl Client {
    fn refuse(&self, why: String) -> bool {
        if let Ok(mut v) = self.verdict.lock() {
            *v = Some(why);
        }
        false
    }
}

pub enum Auth {
    Password(String),
    Key { path: PathBuf, passphrase: Option<String> },
}

pub struct Params {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub auth: Auth,
    pub user_data: PathBuf,
    pub home: Option<PathBuf>,
    pub timeout: Duration,
}

pub struct SshConn {
    handle: Handle<Client>,
    pub sftp: SftpSession,
    pub home: String,
}

/// Read a private key; the error codes in brackets tell the UI to ask for (another) passphrase.
pub fn load_key(text: &str, passphrase: Option<&str>) -> Result<PrivateKey, String> {
    match decode_secret_key(text, passphrase) {
        Ok(k) => Ok(k),
        Err(russh::keys::Error::KeyIsEncrypted) => Err("[needs-passphrase] The private key is protected by a passphrase".into()),
        Err(_) if passphrase.is_some() => Err("[bad-passphrase] Cannot unlock the private key: wrong passphrase?".into()),
        Err(e) => Err(format!("Cannot read the private key: {e}")),
    }
}

async fn authenticate(h: &mut Handle<Client>, p: &Params) -> Result<(), String> {
    let failed = || format!("[auth-failed] The server rejected the sign-in for {}@{}", p.user, p.host);
    let net = |e: russh::Error| format!("Sign-in failed: {e}");
    match &p.auth {
        Auth::Password(pw) => {
            if h.authenticate_password(&p.user, pw).await.map_err(net)?.success() {
                return Ok(());
            }
            // Servers with "PasswordAuthentication no" often still accept the password through keyboard-interactive.
            let mut r = h.authenticate_keyboard_interactive_start(&p.user, None).await.map_err(net)?;
            for _ in 0..4 {
                match r {
                    KeyboardInteractiveAuthResponse::Success => return Ok(()),
                    KeyboardInteractiveAuthResponse::Failure { .. } => break,
                    KeyboardInteractiveAuthResponse::InfoRequest { prompts, .. } => {
                        let answers = prompts.iter().map(|q| if q.echo { String::new() } else { pw.clone() }).collect();
                        r = h.authenticate_keyboard_interactive_respond(answers).await.map_err(net)?;
                    }
                }
            }
            Err(failed())
        }
        Auth::Key { path, passphrase } => {
            let text = tokio::fs::read_to_string(path).await.map_err(|e| format!("Cannot read the key file {}: {e}", path.display()))?;
            let key = load_key(&text, passphrase.as_deref())?;
            let hash = if key.algorithm().is_rsa() {
                // Servers announce rsa-sha2-* support in EXT_INFO; one that never does gets SHA-256, which every
                // maintained OpenSSH accepts.
                match tokio::time::timeout(Duration::from_secs(5), h.best_supported_rsa_hash()).await {
                    Ok(Ok(Some(alg))) => alg,
                    _ => Some(HashAlg::Sha256),
                }
            } else {
                None
            };
            let ok = h.authenticate_publickey(&p.user, PrivateKeyWithHashAlg::new(Arc::new(key), hash)).await.map_err(net)?.success();
            if ok { Ok(()) } else { Err(failed()) }
        }
    }
}

impl SshConn {
    pub async fn connect(p: &Params, ask: Ask) -> Result<SshConn, String> {
        let verdict = Arc::new(Mutex::new(None));
        let client = Client {
            ask,
            host: p.host.clone(),
            port: p.port,
            user_data: p.user_data.clone(),
            known_files: hostkeys::files(&p.user_data, p.home.clone()),
            verdict: verdict.clone(),
        };
        let config = Arc::new(client::Config {
            keepalive_interval: Some(Duration::from_secs(30)),
            keepalive_max: 4,
            inactivity_timeout: None,
            ..Default::default()
        });
        let connecting = client::connect(config, (p.host.as_str(), p.port), client);
        let mut h = match tokio::time::timeout(p.timeout, connecting).await {
            Err(_) => return Err(format!("Timed out connecting to {}:{}", p.host, p.port)),
            Ok(Err(e)) => {
                let why = verdict.lock().ok().and_then(|mut v| v.take());
                return Err(why.unwrap_or_else(|| format!("Cannot connect to {}:{}: {e}", p.host, p.port)));
            }
            Ok(Ok(h)) => h,
        };
        tokio::time::timeout(p.timeout, authenticate(&mut h, p)).await.map_err(|_| "Timed out signing in".to_string())??;
        let ch = h.channel_open_session().await.map_err(|e| format!("Cannot open an SSH channel: {e}"))?;
        ch.request_subsystem(true, "sftp").await.map_err(|e| format!("The server does not offer SFTP: {e}"))?;
        let sftp = SftpSession::new(ch.into_stream()).await.map_err(|e| format!("SFTP failed to start: {e}"))?;
        let home = sftp.canonicalize(".").await.unwrap_or_else(|_| "/".into());
        Ok(SshConn { handle: h, sftp, home })
    }

    pub async fn list(&self, dir: &str) -> Result<Vec<Entry>, String> {
        let rd = self.sftp.read_dir(dir).await.map_err(err)?;
        let mut out = Vec::new();
        for e in rd {
            let name = e.file_name();
            if name == "." || name == ".." {
                continue;
            }
            let path = paths::join(dir, &name);
            let meta = e.metadata();
            let mut entry = Entry::from_attrs(name, path.clone(), &meta);
            if entry.link {
                // Show a link to a folder as a folder; a dangling link stays a link.
                if let Ok(target) = self.sftp.metadata(&path).await {
                    entry.kind = kind_of(&target);
                    entry.size = target.size.unwrap_or(0);
                }
            }
            out.push(entry);
        }
        crate::sort_entries(&mut out);
        Ok(out)
    }

    pub async fn stat(&self, path: &str) -> Result<Option<Entry>, String> {
        let name = paths::split(path).map_or_else(|| path.to_string(), |(_, n)| n.to_string());
        match self.sftp.metadata(path).await {
            Ok(m) => Ok(Some(Entry::from_attrs(name, path.to_string(), &m))),
            Err(russh_sftp::client::error::Error::Status(s)) if s.status_code == StatusCode::NoSuchFile => Ok(None),
            Err(e) => Err(err(e)),
        }
    }

    pub async fn read(&self, path: &str) -> Result<Vec<u8>, String> {
        if let Ok(m) = self.sftp.metadata(path).await {
            if m.size.unwrap_or(0) > crate::ftp::MAX_READ as u64 {
                return Err("File is too large to open (over 256 MB)".into());
            }
        }
        self.sftp.read(path).await.map_err(err)
    }

    async fn put(&self, path: &str, data: &[u8]) -> Result<(), String> {
        let mut f = self.sftp.create(path).await.map_err(err)?;
        f.write_all(data).await.map_err(|e| e.to_string())?;
        f.shutdown().await.map_err(|e| e.to_string())
    }

    /// Write a hidden sibling, give it the original's permissions, then rename it over the original (atomically with
    /// the OpenSSH posix-rename extension). Symbolic links are written in place so the link survives. A folder that
    /// does not allow new files gets a direct write.
    pub async fn write(&self, path: &str, data: &[u8]) -> Result<(), String> {
        let link = self.sftp.symlink_metadata(path).await.ok();
        if link.as_ref().is_some_and(|m| m.is_dir()) {
            return Err(format!("{path} is a folder"));
        }
        let tmp = paths::temp_sibling(path);
        let (Some(tmp), false) = (tmp, link.as_ref().is_some_and(|m| m.is_symlink())) else {
            return self.put(path, data).await;
        };
        if self.put(&tmp, data).await.is_err() {
            let _ = self.sftp.remove_file(&tmp).await;
            return self.put(path, data).await;
        }
        if let Some(perm) = link.as_ref().and_then(|m| m.permissions) {
            let attrs = FileAttributes { permissions: Some(perm & 0o7777), ..FileAttributes::empty() };
            let _ = self.sftp.set_metadata(&tmp, attrs).await;
        }
        if matches!(self.sftp.posix_rename(&tmp, path).await, Ok(true)) || self.sftp.rename(&tmp, path).await.is_ok() {
            return Ok(());
        }
        // Plain SFTP v3 rename refuses an existing target.
        if link.is_some() && self.sftp.remove_file(path).await.is_ok() && self.sftp.rename(&tmp, path).await.is_ok() {
            return Ok(());
        }
        let _ = self.sftp.remove_file(&tmp).await;
        self.put(path, data).await
    }

    pub async fn rename(&self, from: &str, to: &str) -> Result<(), String> {
        self.sftp.rename(from, to).await.map_err(err)
    }

    pub async fn mkdir(&self, path: &str) -> Result<(), String> {
        self.sftp.create_dir(path).await.map_err(err)
    }

    pub async fn delete(&self, path: &str, is_dir: bool) -> Result<(), String> {
        if is_dir { self.sftp.remove_dir(path).await.map_err(err) } else { self.sftp.remove_file(path).await.map_err(err) }
    }

    /// A login shell on a new channel of this connection, streamed as `remote:data` / `remote:exit`.
    pub async fn shell<H: Host + Clone>(&self, host: &H, conn: u64, cols: u16, rows: u16) -> Result<u64, String> {
        let ch = self.handle.channel_open_session().await.map_err(|e| format!("Cannot open an SSH channel: {e}"))?;
        ch.request_pty(true, "xterm-256color", cols as u32, rows as u32, 0, 0, &[]).await.map_err(|e| format!("The server refused a terminal: {e}"))?;
        ch.request_shell(true).await.map_err(|e| format!("The server refused a shell: {e}"))?;
        let (mut read, write) = ch.split();
        let stop = Arc::new(tokio::sync::Notify::new());
        let (id, flow) = shells::register(Io::Ssh { writer: tokio::sync::Mutex::new(write), stop: stop.clone() }, Some(conn));
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        tokio::spawn(async move {
            let (mut carry, mut code, mut signal) = (Vec::new(), None, None);
            loop {
                let next = async {
                    flow.wait().await;
                    read.wait().await
                };
                let msg = tokio::select! {
                    _ = stop.notified() => break,
                    m = next => m,
                };
                match msg {
                    Some(ChannelMsg::Data { data }) | Some(ChannelMsg::ExtendedData { data, .. }) => {
                        if !shells::send_text(&tx, &flow, shells::decode(&mut carry, &data)) {
                            return;
                        }
                    }
                    Some(ChannelMsg::ExitStatus { exit_status }) => code = Some(exit_status as i64),
                    Some(ChannelMsg::ExitSignal { signal_name, .. }) => signal = Some(format!("{signal_name:?}")),
                    Some(ChannelMsg::Close) | None => break,
                    Some(_) => {}
                }
            }
            let _ = tx.send(Msg::Eof);
            let _ = tx.send(Msg::Exit(code, signal));
        });
        tokio::spawn(shells::pump(host.clone(), id, rx));
        Ok(id)
    }

    pub async fn close(&self) {
        let _ = self.sftp.close().await;
        let _ = self.handle.disconnect(Disconnect::ByApplication, "", "en").await;
    }
}

fn err(e: russh_sftp::client::error::Error) -> String {
    match e {
        russh_sftp::client::error::Error::Status(s) => match s.status_code {
            StatusCode::NoSuchFile => "No such file or folder".into(),
            StatusCode::PermissionDenied => "Permission denied".into(),
            _ if !s.error_message.is_empty() => s.error_message,
            c => format!("{c:?}"),
        },
        other => other.to_string(),
    }
}

fn kind_of(m: &FileAttributes) -> &'static str {
    if m.is_dir() { "dir" } else if m.is_symlink() { "symlink" } else { "file" }
}

impl Entry {
    fn from_attrs(name: String, path: String, m: &FileAttributes) -> Entry {
        Entry { name, path, kind: kind_of(m), size: m.size.unwrap_or(0), mtime: m.mtime.map(|t| t as u64 * 1000), link: m.is_symlink() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_loading_reports_passphrase_needs() {
        use russh::keys::ssh_key::LineEnding;
        use russh::keys::Algorithm;
        let mut rng = rand::rng();
        let k = PrivateKey::random(&mut rng, Algorithm::Ed25519).unwrap();
        let plain = k.to_openssh(LineEnding::LF).unwrap();
        assert!(load_key(&plain, None).is_ok());
        let locked = k.encrypt(&mut rng, "sesame").unwrap().to_openssh(LineEnding::LF).unwrap();
        assert!(load_key(&locked, None).unwrap_err().starts_with("[needs-passphrase]"));
        assert!(load_key(&locked, Some("wrong")).unwrap_err().starts_with("[bad-passphrase]"));
        assert_eq!(load_key(&locked, Some("sesame")).unwrap().public_key(), k.public_key());
        assert!(load_key("not a key", None).unwrap_err().starts_with("Cannot read the private key"));
    }

    #[test]
    fn sftp_errors_read_well() {
        use russh_sftp::protocol::Status;
        let st = |c: StatusCode, m: &str| russh_sftp::client::error::Error::Status(Status { id: 1, status_code: c, error_message: m.into(), language_tag: String::new() });
        assert_eq!(err(st(StatusCode::NoSuchFile, "x")), "No such file or folder");
        assert_eq!(err(st(StatusCode::PermissionDenied, "x")), "Permission denied");
        assert_eq!(err(st(StatusCode::Failure, "disk full")), "disk full");
        assert_eq!(err(st(StatusCode::Failure, "")), "Failure");
    }
}
