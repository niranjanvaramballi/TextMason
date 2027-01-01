//! Real servers for the integration tests, on 127.0.0.1 with random ports: an SSH server (russh) with an SFTP
//! subsystem over a temp folder and a toy shell, and an FTP / FTPS server (libunftp) over a temp folder.
use russh::keys::{Algorithm, PrivateKey, PublicKey};
use russh::server::{Auth, ChannelOpenHandle, Msg, Session, VerifiedPublicKey};
use russh::{Channel, ChannelId, MethodKind, MethodSet};
use russh_sftp::protocol::{Attrs, Data, File, FileAttributes, Handle, Name, OpenFlags, Packet, SftpHandle, Status, StatusCode, Version};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tm_core::testing::temp_dir;

/// With characters that Base64 does not have: a test looks for it in the file of host keys, where "pw" can turn up by chance.
pub const PASSWORD: &str = "pass-word!";

#[derive(Clone, Copy, Default)]
pub struct SshOpts {
    /// Refuse plain password auth and ask for the password through keyboard-interactive instead.
    pub kbd_only: bool,
    /// Offer posix-rename@openssh.com.
    pub no_posix_rename: bool,
}

pub struct SshServer {
    pub port: u16,
    pub root: PathBuf,
    pub host_key: PublicKey,
    pub user_key: PrivateKey,
    /// What the toy shell saw: "pty 80x24", "resize 100x30", ...
    pub log: Arc<Mutex<Vec<String>>>,
}

pub async fn start_ssh(opts: SshOpts) -> SshServer {
    let mut rng = rand::rng();
    let host = PrivateKey::random(&mut rng, Algorithm::Ed25519).unwrap();
    let user_key = PrivateKey::random(&mut rng, Algorithm::Ed25519).unwrap();
    let root = temp_dir("sftp-root");
    let log = Arc::new(Mutex::new(Vec::new()));
    let config = Arc::new(russh::server::Config {
        keys: vec![host.clone()],
        auth_rejection_time: std::time::Duration::from_millis(10),
        auth_rejection_time_initial: Some(std::time::Duration::ZERO),
        inactivity_timeout: None,
        ..Default::default()
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (r, l, pk) = (root.clone(), log.clone(), user_key.public_key().clone());
    tokio::spawn(async move {
        while let Ok((sock, _)) = listener.accept().await {
            let s = Sess { opts, root: r.clone(), log: l.clone(), user_pub: pk.clone(), channels: HashMap::new(), shells: HashSet::new() };
            let _ = russh::server::run_stream(config.clone(), sock, s).await;
        }
    });
    SshServer { port, root, host_key: host.public_key().clone(), user_key, log }
}

struct Sess {
    opts: SshOpts,
    root: PathBuf,
    log: Arc<Mutex<Vec<String>>>,
    user_pub: PublicKey,
    channels: HashMap<ChannelId, Channel<Msg>>,
    shells: HashSet<ChannelId>,
}

impl russh::server::Handler for Sess {
    type Error = russh::Error;

    async fn auth_password(&mut self, _user: &str, password: &str) -> Result<Auth, Self::Error> {
        if self.opts.kbd_only {
            return Ok(Auth::Reject { proceed_with_methods: Some(MethodSet::from(&[MethodKind::KeyboardInteractive][..])), partial_success: false });
        }
        Ok(if password == PASSWORD { Auth::Accept } else { Auth::reject() })
    }

    async fn auth_keyboard_interactive<'a>(&'a mut self, _user: &str, _sub: &str, response: Option<russh::server::Response<'a>>) -> Result<Auth, Self::Error> {
        Ok(match response {
            None => Auth::Partial { name: Cow::Borrowed(""), instructions: Cow::Borrowed(""), prompts: Cow::Owned(vec![(Cow::Borrowed("Password: "), false)]) },
            Some(mut r) => {
                if r.next().is_some_and(|b| &b[..] == PASSWORD.as_bytes()) { Auth::Accept } else { Auth::reject() }
            }
        })
    }

    async fn auth_publickey(&mut self, _user: &str, key: VerifiedPublicKey<'_>) -> Result<Auth, Self::Error> {
        Ok(if *key.public_key == self.user_pub { Auth::Accept } else { Auth::reject() })
    }

    async fn channel_open_session(&mut self, channel: Channel<Msg>, reply: ChannelOpenHandle, _s: &mut Session) -> Result<(), Self::Error> {
        self.channels.insert(channel.id(), channel);
        reply.accept().await;
        Ok(())
    }

    async fn subsystem_request(&mut self, id: ChannelId, name: &str, session: &mut Session) -> Result<(), Self::Error> {
        match (name, self.channels.remove(&id)) {
            ("sftp", Some(ch)) => {
                session.channel_success(id)?;
                let fs = Fs { root: self.root.clone(), posix: !self.opts.no_posix_rename, handles: HashMap::new(), next: 0 };
                russh_sftp::server::run(ch.into_stream(), fs).await;
            }
            _ => session.channel_failure(id)?,
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    async fn pty_request(&mut self, id: ChannelId, _term: &str, cols: u32, rows: u32, _pw: u32, _ph: u32, _m: &[(russh::Pty, u32)], session: &mut Session) -> Result<(), Self::Error> {
        self.log.lock().unwrap().push(format!("pty {cols}x{rows}"));
        session.channel_success(id)?;
        Ok(())
    }

    async fn shell_request(&mut self, id: ChannelId, session: &mut Session) -> Result<(), Self::Error> {
        self.shells.insert(id);
        session.channel_success(id)?;
        session.data(id, "$ ")?;
        Ok(())
    }

    async fn window_change_request(&mut self, id: ChannelId, cols: u32, rows: u32, _pw: u32, _ph: u32, session: &mut Session) -> Result<(), Self::Error> {
        self.log.lock().unwrap().push(format!("resize {cols}x{rows}"));
        session.channel_success(id)?;
        Ok(())
    }

    async fn data(&mut self, id: ChannelId, data: &[u8], session: &mut Session) -> Result<(), Self::Error> {
        if !self.shells.contains(&id) {
            return Ok(());
        }
        let text = String::from_utf8_lossy(data).into_owned();
        if text.contains("exit") {
            session.data(id, "bye\r\n")?;
            session.exit_status_request(id, 7)?;
            session.eof(id)?;
            session.close(id)?;
        } else {
            session.data(id, format!("echo:{text}"))?;
        }
        Ok(())
    }

    async fn channel_eof(&mut self, id: ChannelId, session: &mut Session) -> Result<(), Self::Error> {
        session.close(id)?;
        Ok(())
    }
}

enum H {
    File(std::fs::File),
    Dir(Option<Vec<File>>),
}

struct Fs {
    root: PathBuf,
    posix: bool,
    handles: HashMap<Vec<u8>, H>,
    next: u64,
}

/// Windows files have no POSIX mode, so there the server remembers the modes itself; a real SSH server is a Unix machine whatever TextMason runs on.
#[cfg(not(unix))]
static MODES: Mutex<std::collections::BTreeMap<PathBuf, u32>> = Mutex::new(std::collections::BTreeMap::new());

pub fn set_mode(path: &std::path::Path, mode: u32) -> std::io::Result<()> {
    #[cfg(unix)]
    std::fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(mode))?;
    #[cfg(not(unix))]
    MODES.lock().unwrap().insert(path.into(), mode);
    Ok(())
}

/// The permission bits; files nobody gave a mode have the one most servers start with.
pub fn mode(path: &std::path::Path) -> u32 {
    #[cfg(unix)]
    return std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(path).unwrap().permissions()) & 0o7777;
    #[cfg(not(unix))]
    MODES.lock().unwrap().get(path).copied().unwrap_or(0o644)
}

fn move_file(from: PathBuf, to: PathBuf) -> std::io::Result<()> {
    std::fs::rename(&from, &to)?;
    #[cfg(not(unix))]
    {
        let mut modes = MODES.lock().unwrap();
        modes.remove(&to);
        if let Some(m) = modes.remove(&from) {
            modes.insert(to, m);
        }
    }
    Ok(())
}

fn attributes(path: &std::path::Path, m: &std::fs::Metadata) -> FileAttributes {
    #[allow(unused_mut)]
    let mut a = FileAttributes::from(m);
    #[cfg(not(unix))]
    if m.is_file() {
        a.permissions = a.permissions.map(|p| p & !0o7777 | mode(path));
    }
    let _ = path;
    a
}

fn code(e: std::io::Error) -> StatusCode {
    match e.kind() {
        std::io::ErrorKind::NotFound => StatusCode::NoSuchFile,
        std::io::ErrorKind::PermissionDenied => StatusCode::PermissionDenied,
        _ => StatusCode::Failure,
    }
}

fn ok_status(id: u32) -> Status {
    Status { id, status_code: StatusCode::Ok, error_message: "Ok".into(), language_tag: "en-US".into() }
}

fn ssh_string(b: &[u8], at: &mut usize) -> Option<String> {
    let len = u32::from_be_bytes(b.get(*at..*at + 4)?.try_into().ok()?) as usize;
    let s = String::from_utf8(b.get(*at + 4..*at + 4 + len)?.to_vec()).ok()?;
    *at += 4 + len;
    Some(s)
}

impl Fs {
    fn real(&self, p: &str) -> PathBuf {
        self.root.join(p.trim_start_matches('/'))
    }
    fn add(&mut self, h: H) -> SftpHandle {
        self.next += 1;
        let k = self.next.to_string().into_bytes();
        self.handles.insert(k.clone(), h);
        SftpHandle::from(k)
    }
}

impl russh_sftp::server::Handler for Fs {
    type Error = StatusCode;

    fn unimplemented(&self) -> Self::Error {
        StatusCode::OpUnsupported
    }

    async fn init(&mut self, _v: u32, _e: HashMap<String, String>) -> Result<Version, Self::Error> {
        let mut v = Version::new();
        if self.posix {
            v.extensions.insert("posix-rename@openssh.com".into(), "1".into());
        }
        Ok(v)
    }

    async fn realpath(&mut self, id: u32, path: String) -> Result<Name, Self::Error> {
        let p = if path == "." || path.is_empty() { "/".to_string() } else { path };
        Ok(Name { id, files: vec![File::dummy(p)] })
    }

    async fn open(&mut self, id: u32, filename: String, flags: OpenFlags, _a: FileAttributes) -> Result<Handle, Self::Error> {
        let f = std::fs::OpenOptions::new()
            .read(flags.contains(OpenFlags::READ))
            .write(flags.contains(OpenFlags::WRITE) || flags.contains(OpenFlags::APPEND))
            .append(flags.contains(OpenFlags::APPEND))
            .create(flags.contains(OpenFlags::CREATE))
            .truncate(flags.contains(OpenFlags::TRUNCATE))
            .open(self.real(&filename))
            .map_err(code)?;
        Ok(Handle { id, handle: self.add(H::File(f)) })
    }

    async fn read(&mut self, id: u32, handle: SftpHandle, offset: u64, len: u32) -> Result<Data, Self::Error> {
        let Some(H::File(f)) = self.handles.get_mut(handle.as_bytes()) else { return Err(StatusCode::Failure) };
        f.seek(SeekFrom::Start(offset)).map_err(code)?;
        let mut buf = vec![0; len as usize];
        let n = f.read(&mut buf).map_err(code)?;
        if n == 0 {
            return Err(StatusCode::Eof);
        }
        buf.truncate(n);
        Ok(Data { id, data: buf })
    }

    async fn write(&mut self, id: u32, handle: SftpHandle, offset: u64, data: Vec<u8>) -> Result<Status, Self::Error> {
        let Some(H::File(f)) = self.handles.get_mut(handle.as_bytes()) else { return Err(StatusCode::Failure) };
        f.seek(SeekFrom::Start(offset)).and_then(|_| f.write_all(&data)).map_err(code)?;
        Ok(ok_status(id))
    }

    async fn close(&mut self, id: u32, handle: SftpHandle) -> Result<Status, Self::Error> {
        self.handles.remove(handle.as_bytes());
        Ok(ok_status(id))
    }

    async fn opendir(&mut self, id: u32, path: String) -> Result<Handle, Self::Error> {
        let mut files = vec![];
        for e in std::fs::read_dir(self.real(&path)).map_err(code)?.flatten() {
            if let Ok(m) = e.path().symlink_metadata() {
                files.push(File::new(e.file_name().to_string_lossy().into_owned(), attributes(&e.path(), &m)));
            }
        }
        files.push(File::new(".", FileAttributes::dummy()));
        Ok(Handle { id, handle: self.add(H::Dir(Some(files))) })
    }

    async fn readdir(&mut self, id: u32, handle: SftpHandle) -> Result<Name, Self::Error> {
        match self.handles.get_mut(handle.as_bytes()) {
            Some(H::Dir(files)) => files.take().map(|files| Name { id, files }).ok_or(StatusCode::Eof),
            _ => Err(StatusCode::Failure),
        }
    }

    async fn stat(&mut self, id: u32, path: String) -> Result<Attrs, Self::Error> {
        let m = std::fs::metadata(self.real(&path)).map_err(code)?;
        Ok(Attrs { id, attrs: attributes(&self.real(&path), &m) })
    }

    async fn lstat(&mut self, id: u32, path: String) -> Result<Attrs, Self::Error> {
        let m = std::fs::symlink_metadata(self.real(&path)).map_err(code)?;
        Ok(Attrs { id, attrs: attributes(&self.real(&path), &m) })
    }

    async fn setstat(&mut self, id: u32, path: String, attrs: FileAttributes) -> Result<Status, Self::Error> {
        if let Some(p) = attrs.permissions {
            set_mode(&self.real(&path), p).map_err(code)?;
        }
        Ok(ok_status(id))
    }

    async fn remove(&mut self, id: u32, path: String) -> Result<Status, Self::Error> {
        std::fs::remove_file(self.real(&path)).map_err(code)?;
        Ok(ok_status(id))
    }

    async fn mkdir(&mut self, id: u32, path: String, _a: FileAttributes) -> Result<Status, Self::Error> {
        std::fs::create_dir(self.real(&path)).map_err(code)?;
        Ok(ok_status(id))
    }

    async fn rmdir(&mut self, id: u32, path: String) -> Result<Status, Self::Error> {
        std::fs::remove_dir(self.real(&path)).map_err(code)?;
        Ok(ok_status(id))
    }

    /// SFTP v3 semantics: an existing target is an error.
    async fn rename(&mut self, id: u32, from: String, to: String) -> Result<Status, Self::Error> {
        if self.real(&to).symlink_metadata().is_ok() {
            return Err(StatusCode::Failure);
        }
        move_file(self.real(&from), self.real(&to)).map_err(code)?;
        Ok(ok_status(id))
    }

    async fn extended(&mut self, id: u32, request: String, data: Vec<u8>) -> Result<Packet, Self::Error> {
        if request != "posix-rename@openssh.com" || !self.posix {
            return Err(StatusCode::OpUnsupported);
        }
        let mut at = 0;
        let (from, to) = (ssh_string(&data, &mut at).ok_or(StatusCode::BadMessage)?, ssh_string(&data, &mut at).ok_or(StatusCode::BadMessage)?);
        move_file(self.real(&from), self.real(&to)).map_err(code)?;
        Ok(Packet::Status(ok_status(id)))
    }
}

// ---- FTP

#[derive(Debug)]
struct PwAuth;

#[async_trait::async_trait]
impl unftp_core::auth::Authenticator for PwAuth {
    async fn authenticate(&self, username: &str, creds: &unftp_core::auth::Credentials) -> Result<unftp_core::auth::Principal, unftp_core::auth::AuthenticationError> {
        if username == "anonymous" || creds.password.as_deref() == Some(PASSWORD) {
            Ok(unftp_core::auth::Principal { username: username.to_string() })
        } else {
            Err(unftp_core::auth::AuthenticationError::BadPassword)
        }
    }
}

pub struct FtpServer {
    pub port: u16,
    pub root: PathBuf,
}

pub async fn start_ftp(secure: bool, idle_secs: Option<u64>) -> FtpServer {
    let root = temp_dir("ftp-root");
    let r = root.clone();
    let mut b = libunftp::ServerBuilder::with_authenticator(Box::new(move || unftp_sbe_fs::Filesystem::new(r.clone()).unwrap()), Arc::new(PwAuth)).greeting("test server");
    if secure {
        let ck = rcgen::generate_simple_self_signed(vec!["localhost".to_string()]).unwrap();
        let dir = temp_dir("ftp-cert");
        let (cert, key) = (dir.join("cert.pem"), dir.join("key.pem"));
        std::fs::write(&cert, ck.cert.pem()).unwrap();
        std::fs::write(&key, ck.signing_key.serialize_pem()).unwrap();
        b = b.ftps(cert, key);
    }
    if let Some(s) = idle_secs {
        b = b.idle_session_timeout(s);
    }
    let server = b.build().unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(server.listen_with_listener(listener));
    FtpServer { port, root }
}
