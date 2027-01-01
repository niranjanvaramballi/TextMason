//! Credential prompts for Git (GIT_ASKPASS / SSH_ASKPASS) and the helper environment for interactive rebase.
//! Git runs the TextMason executable as its askpass program (see `helper`), which connects to a private local
//! socket and sends the prompt with a token that is only valid while the Git operation that received it is
//! running. The UI shows an input box; answers are passed straight through and never stored.
//! Prompts of one operation are handed to that operation through a channel (`AskpassEnv::prompts`), so the
//! operation, which owns the `Host`, is the one that emits `git:askpass`.
use crate::endpoint::Endpoint;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::{mpsc, oneshot};

const MAX_LINE: usize = 65536;

#[derive(Debug, Clone, PartialEq)]
pub struct PromptReq {
    pub id: u64,
    pub prompt: String,
    pub secret: bool,
}

impl PromptReq {
    pub fn payload(&self) -> Value {
        json!({ "id": self.id, "prompt": self.prompt, "secret": self.secret })
    }
}

/// Every prompt is masked unless it clearly asks for a user name.
pub fn is_secret_prompt(text: &str) -> bool {
    let t = text.trim_start().to_lowercase();
    !["username", "user name", "login"].iter().any(|w| t.strip_prefix(w).is_some_and(|rest| !rest.starts_with(|c: char| c.is_alphanumeric() || c == '_')))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Transport {
    /// Unix socket on Unix (loopback TCP when its path would be too long), loopback TCP elsewhere.
    Auto,
    Tcp,
}

struct Pending {
    token: String,
    tx: oneshot::Sender<Option<String>>,
}

#[derive(Default)]
struct State {
    tokens: HashMap<String, mpsc::UnboundedSender<PromptReq>>,
    pending: HashMap<u64, Pending>,
    seq: u64,
}

struct Server {
    dir: PathBuf,
    endpoint: Endpoint,
    wrapper: PathBuf,
    task: tokio::task::JoinHandle<()>,
}

impl Server {
    fn teardown(self) {
        self.task.abort();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

pub struct Askpass {
    /// The command that starts the helper, before its switch. Installed builds pass `[TextMason executable]`.
    launch: Vec<String>,
    timeout: Duration,
    platform: &'static str,
    transport: Transport,
    tmp: PathBuf,
    state: Arc<Mutex<State>>,
    server: tokio::sync::Mutex<Option<Server>>,
}

#[derive(Default)]
pub struct EnvOptions<'a> {
    pub rebase_todo: Option<&'a str>,
    pub messages_file: Option<&'a Path>,
    pub git_dir: Option<&'a Path>,
}

/// Environment for one Git process. Dropping it revokes the token and closes the prompts still open.
pub struct AskpassEnv {
    pub env: HashMap<String, String>,
    pub prompts: mpsc::UnboundedReceiver<PromptReq>,
    _release: Release,
}

struct Release {
    state: Arc<Mutex<State>>,
    token: String,
    files: Vec<PathBuf>,
}

impl Drop for Release {
    fn drop(&mut self) {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.tokens.remove(&self.token);
        let ids: Vec<u64> = st.pending.iter().filter(|(_, p)| p.token == self.token).map(|(id, _)| *id).collect();
        for id in ids {
            if let Some(p) = st.pending.remove(&id) {
                let _ = p.tx.send(None); // the Git process is gone: close its prompts
            }
        }
        for f in &self.files {
            let _ = std::fs::remove_file(f);
        }
    }
}

pub fn random_hex(bytes: usize) -> Result<String, String> {
    let mut b = vec![0u8; bytes];
    getrandom::fill(&mut b).map_err(|e| format!("No secure random source: {e}"))?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}

fn shell_quote(a: &str) -> String {
    format!("'{}'", a.replace('\'', "'\\''"))
}

/// The command line Git runs through `sh` for GIT_EDITOR / GIT_SEQUENCE_EDITOR.
pub fn editor_command(launch: &[String], platform: &str, switch: &str) -> String {
    let quoted: Vec<String> = launch
        .iter()
        .map(|a| {
            let a = if platform == "win32" { a.replace('\\', "/") } else { a.clone() };
            let mut out = String::from("\"");
            for c in a.chars() {
                if matches!(c, '"' | '\\' | '$' | '`') {
                    out.push('\\');
                }
                out.push(c);
            }
            out.push('"');
            out
        })
        .collect();
    format!("{} {switch}", quoted.join(" "))
}

/// Contents of the GIT_ASKPASS wrapper script (not used when the executable is the askpass program itself).
pub fn wrapper_script(launch: &[String], platform: &str) -> String {
    if platform == "win32" {
        let cmd: Vec<String> = launch.iter().map(|a| format!("\"{a}\"")).collect();
        format!("@echo off\r\n{} --textmason-askpass %1\r\n", cmd.join(" "))
    } else {
        let cmd: Vec<String> = launch.iter().map(|a| shell_quote(a)).collect();
        format!("#!/bin/sh\nexec {} --textmason-askpass \"$@\"\n", cmd.join(" "))
    }
}

impl Askpass {
    pub fn new(launch: Vec<String>, timeout: Duration) -> Self {
        Self::with(launch, timeout, tm_core::platform(), Transport::Auto, std::env::temp_dir())
    }

    pub fn with(launch: Vec<String>, timeout: Duration, platform: &'static str, transport: Transport, tmp: PathBuf) -> Self {
        Self { launch, timeout, platform, transport, tmp, state: Arc::default(), server: tokio::sync::Mutex::new(None) }
    }

    /// An installed Windows build is its own askpass program: Git starts TextMason.exe with the prompt as the only
    /// argument and no cmd.exe wrapper re-parses it (the environment variable TEXTMASON_GIT_HELPER says so).
    fn direct(&self) -> bool {
        self.platform == "win32" && self.launch.len() == 1
    }

    async fn start(&self) -> Result<(Endpoint, PathBuf), String> {
        let mut guard = self.server.lock().await;
        if let Some(s) = guard.as_ref() {
            let socket_ok = match &s.endpoint {
                Endpoint::Unix(p) => Path::new(p).exists(),
                Endpoint::Tcp(_) => true,
            };
            if (self.direct() || s.wrapper.exists()) && socket_ok && !s.task.is_finished() {
                return Ok((s.endpoint.clone(), s.wrapper.clone()));
            }
            if let Some(old) = guard.take() {
                old.teardown(); // the temp folder was cleaned up underneath us
            }
        }
        let dir = self.tmp.join(format!("textmason-git-{}", random_hex(6)?));
        make_private_dir(&dir).map_err(|e| format!("Cannot prepare credential prompts: {e}"))?;
        let wrapper = if self.direct() { PathBuf::from(&self.launch[0]) } else { dir.join(if self.platform == "win32" { "askpass.cmd" } else { "askpass.sh" }) };
        if !self.direct() {
            write_private(&wrapper, wrapper_script(&self.launch, self.platform).as_bytes(), true).map_err(|e| format!("Cannot prepare credential prompts: {e}"))?;
        }
        let built = self.listen(&dir).await.map_err(|e| {
            let _ = std::fs::remove_dir_all(&dir);
            format!("Cannot listen for credential prompts: {e}")
        })?;
        let (endpoint, task) = built;
        *guard = Some(Server { dir, endpoint: endpoint.clone(), wrapper: wrapper.clone(), task });
        Ok((endpoint, wrapper))
    }

    async fn listen(&self, dir: &Path) -> std::io::Result<(Endpoint, tokio::task::JoinHandle<()>)> {
        let (state, timeout) = (self.state.clone(), self.timeout);
        #[cfg(unix)]
        if self.transport == Transport::Auto {
            let path = dir.join("askpass.sock");
            match tokio::net::UnixListener::bind(&path) {
                Ok(listener) => {
                    let task = tokio::spawn(async move {
                        while let Ok((sock, _)) = listener.accept().await {
                            tokio::spawn(serve(sock, state.clone(), timeout));
                        }
                    });
                    return Ok((Endpoint::Unix(path.to_string_lossy().into_owned()), task));
                }
                // the temp folder's path is too long for a socket (104 bytes on macOS, 108 on Linux): loopback TCP
                Err(e) if e.kind() == std::io::ErrorKind::InvalidInput => {}
                Err(e) => return Err(e),
            }
        }
        let _ = dir;
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
        let addr = listener.local_addr()?;
        let task = tokio::spawn(async move {
            while let Ok((sock, _)) = listener.accept().await {
                tokio::spawn(serve(sock, state.clone(), timeout));
            }
        });
        Ok((Endpoint::Tcp(addr.to_string()), task))
    }

    /// Environment for one Git process; drop the result when it exits.
    pub async fn env(&self, opts: EnvOptions<'_>) -> Result<AskpassEnv, String> {
        let (endpoint, wrapper) = self.start().await?;
        let token = random_hex(24)?;
        let (tx, rx) = mpsc::unbounded_channel();
        self.state.lock().unwrap_or_else(|e| e.into_inner()).tokens.insert(token.clone(), tx);
        let mut release = Release { state: self.state.clone(), token: token.clone(), files: vec![] };
        let w = wrapper.to_string_lossy().into_owned();
        let mut env: HashMap<String, String> = HashMap::new();
        for (k, v) in [
            ("GIT_ASKPASS", w.clone()),
            ("SSH_ASKPASS", w),
            ("SSH_ASKPASS_REQUIRE", "force".into()),
            ("TEXTMASON_ASKPASS_PIPE", endpoint.to_env()),
            ("TEXTMASON_ASKPASS_TOKEN", token.clone()),
            ("TEXTMASON_ASKPASS_TIMEOUT", (self.timeout.as_millis() + 5000).to_string()),
        ] {
            env.insert(k.into(), v);
        }
        if self.direct() {
            env.insert("TEXTMASON_GIT_HELPER".into(), "askpass".into());
        }
        if self.platform == "linux" && std::env::var_os("DISPLAY").is_none() {
            env.insert("DISPLAY".into(), ":0".into()); // older OpenSSH ignores SSH_ASKPASS without it
        }
        if opts.rebase_todo.is_some() || opts.messages_file.is_some() {
            if let Some(d) = opts.git_dir {
                env.insert("TEXTMASON_GIT_DIR".into(), d.to_string_lossy().into_owned());
            }
        }
        if let Some(todo) = opts.rebase_todo {
            let dir = self.server.lock().await.as_ref().map(|s| s.dir.clone()).ok_or("Credential prompts are not running")?;
            let file = dir.join(format!("todo-{}.txt", &token[..12]));
            write_private(&file, todo.as_bytes(), false).map_err(|e| format!("Cannot write the rebase plan: {e}"))?;
            release.files.push(file.clone());
            env.insert("GIT_SEQUENCE_EDITOR".into(), editor_command(&self.launch, self.platform, "--textmason-seq-editor"));
            env.insert("TEXTMASON_REBASE_TODO".into(), file.to_string_lossy().into_owned());
        }
        if let Some(m) = opts.messages_file {
            env.insert("GIT_EDITOR".into(), editor_command(&self.launch, self.platform, "--textmason-msg-editor"));
            env.insert("TEXTMASON_REBASE_MESSAGES".into(), m.to_string_lossy().into_owned());
        }
        Ok(AskpassEnv { env, prompts: rx, _release: release })
    }

    /// The UI's answer to a prompt (None = cancelled). False when the prompt is not open any more.
    pub fn reply(&self, id: u64, answer: Option<String>) -> bool {
        let p = self.state.lock().unwrap_or_else(|e| e.into_inner()).pending.remove(&id);
        p.is_some_and(|p| {
            let _ = p.tx.send(answer);
            true
        })
    }

    pub async fn dispose(&self) {
        {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            for (_, p) in st.pending.drain() {
                let _ = p.tx.send(None);
            }
            st.tokens.clear();
        }
        if let Some(s) = self.server.lock().await.take() {
            s.teardown();
        }
    }

    /// Where the helper connects, once started.
    pub async fn endpoint(&self) -> Option<Endpoint> {
        self.server.lock().await.as_ref().map(|s| s.endpoint.clone())
    }
}

fn make_private_dir(dir: &Path) -> std::io::Result<()> {
    let mut b = std::fs::DirBuilder::new();
    b.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
    b.create(dir)
}

fn write_private(path: &Path, data: &[u8], executable: bool) -> std::io::Result<()> {
    use std::io::Write;
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, if executable { 0o700 } else { 0o600 });
    #[cfg(not(unix))]
    let _ = executable;
    o.open(path)?.write_all(data)
}

async fn read_line<S: AsyncRead + Unpin>(sock: &mut S) -> Option<Vec<u8>> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        if let Some(nl) = buf.iter().position(|b| *b == b'\n') {
            buf.truncate(nl);
            return Some(buf);
        }
        if buf.len() > MAX_LINE {
            return None;
        }
        match sock.read(&mut chunk).await {
            Ok(0) | Err(_) => return None,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    }
}

async fn serve<S: AsyncRead + AsyncWrite + Unpin>(mut sock: S, state: Arc<Mutex<State>>, timeout: Duration) {
    let Some(line) = read_line(&mut sock).await else { return };
    let msg: Option<Value> = serde_json::from_slice(&line).ok();
    let token = msg.as_ref().and_then(|m| m.get("token")).and_then(Value::as_str).unwrap_or("").to_string();
    let prompt = msg.as_ref().and_then(|m| m.get("prompt")).and_then(Value::as_str).unwrap_or("").to_string();
    let lookup = {
        let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
        match st.tokens.get(&token).cloned() {
            None => None,
            Some(tx) => {
                st.seq += 1;
                let id = st.seq;
                let (otx, orx) = oneshot::channel();
                st.pending.insert(id, Pending { token: token.clone(), tx: otx });
                if tx.send(PromptReq { id, secret: is_secret_prompt(&prompt), prompt }).is_err() {
                    st.pending.remove(&id);
                    Some((None, id))
                } else {
                    Some((Some(orx), id))
                }
            }
        }
    };
    let Some((rx, id)) = lookup else {
        let _ = sock.write_all(b"{\"refused\":true}\n").await;
        return;
    };
    let answer = match rx {
        Some(rx) => match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(a)) => a,
            _ => {
                state.lock().unwrap_or_else(|e| e.into_inner()).pending.remove(&id);
                None
            }
        },
        None => None,
    };
    let _ = sock.write_all((json!({ "answer": answer }).to_string() + "\n").as_bytes()).await;
    let _ = sock.shutdown().await;
}
