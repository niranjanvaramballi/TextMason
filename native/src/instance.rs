//! One running TextMason per settings folder (a portable copy has its own). A later start hands the files, folders and
//! positions of its command line to the running one and ends.
//!
//! The first start holds a lock on `instance.lock` in the settings folder, which goes away with the process however it
//! ends, and says in `instance.json` where it listens. Only the same user gets through: that file and the socket's
//! folder are private, the socket checks the user on the other end (a Windows pipe can by default only be written to by
//! the user who made it), and every message carries the secret of the file. A message can only name paths to open.
use futures::channel::{mpsc, oneshot};
use serde_json::{json, Value};
use std::fs::{File, OpenOptions, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};

/// More than any command line of Windows or macOS; a longer one opens in a window of its own.
const MAX_MESSAGE: usize = 1 << 20;
const ANSWER: Duration = Duration::from_secs(5);
/// How long a start tries to reach the running one, which may itself be starting or closing.
const PATIENCE: Duration = Duration::from_secs(8);
const RETRY: Duration = Duration::from_millis(100);

/// Something to open, with a line and column (from 1).
#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub path: PathBuf,
    pub at: Option<(usize, usize)>,
}

/// What a command line asks to open. Switches are not files (macOS and launchers add some).
pub fn targets(args: &[String], cwd: &Path) -> Vec<Target> {
    let full = |p: &str| std::path::absolute(cwd.join(p)).unwrap_or_else(|_| cwd.join(p));
    let one = |a: &String| {
        let (path, at) = crate::ui::files::split_position(a, |p| cwd.join(p).exists());
        Target { path: full(&path), at }
    };
    args.iter().filter(|a| !a.is_empty() && !a.starts_with('-')).map(one).collect()
}

/// Files that macOS asks a running program to open.
pub fn from_urls(urls: &[String]) -> Vec<Target> {
    urls.iter().filter_map(|u| url::Url::parse(u).ok()?.to_file_path().ok()).map(|path| Target { path, at: None }).collect()
}

/// Another start's targets. The answer goes out once the window has taken them; dropping it says the window is gone.
pub struct Request {
    pub targets: Vec<Target>,
    pub taken: oneshot::Sender<()>,
}

pub enum Claim {
    /// This is the only one, or no other could be reached (then without a lock).
    Run(Option<Instance>),
    /// The running one has taken the targets.
    HandedOver,
}

/// Kept for as long as the program runs.
pub struct Instance {
    folder: PathBuf,
    /// Folder of the socket.
    private: Option<PathBuf>,
    _lock: File,
}

fn lock_file(folder: &Path) -> PathBuf {
    folder.join("instance.lock")
}

fn info_file(folder: &Path) -> PathBuf {
    folder.join("instance.json")
}

fn encode(token: &str, targets: &[Target]) -> String {
    let open: Vec<Value> = targets.iter().map(|t| json!({ "path": t.path.to_string_lossy(), "line": t.at.map(|a| a.0), "column": t.at.map(|a| a.1) })).collect();
    format!("{}\n", json!({ "token": token, "open": open }))
}

/// The targets of a message with the right secret; anything but absolute paths is left out.
fn decode(line: &[u8], token: &str) -> Option<Vec<Target>> {
    let v: Value = serde_json::from_slice(line).ok()?;
    if v["token"].as_str()? != token {
        return None;
    }
    let number = |v: &Value| v.as_u64().and_then(|n| usize::try_from(n).ok()).filter(|n| *n > 0);
    let one = |t: &Value| {
        let path = PathBuf::from(t["path"].as_str().filter(|p| !p.contains('\0'))?);
        path.is_absolute().then(|| Target { path, at: number(&t["line"]).map(|l| (l, number(&t["column"]).unwrap_or(1))) })
    };
    Some(v["open"].as_array()?.iter().filter_map(one).collect())
}

/// Take the settings folder for this process, or hand `targets` to the one that has it.
pub fn claim(folder: &Path, targets: &[Target]) -> Claim {
    claim_within(folder, targets, PATIENCE)
}

fn claim_within(folder: &Path, targets: &[Target], patience: Duration) -> Claim {
    let Ok(lock) = OpenOptions::new().create(true).write(true).truncate(false).open(lock_file(folder)) else { return Claim::Run(None) };
    let end = Instant::now() + patience;
    loop {
        match lock.try_lock() {
            Ok(()) => {
                sweep(folder);
                return Claim::Run(Some(Instance { folder: folder.to_path_buf(), private: None, _lock: lock }));
            }
            // some network drives have no locks
            Err(TryLockError::Error(_)) => return Claim::Run(None),
            Err(TryLockError::WouldBlock) => {}
        }
        if hand_over(folder, targets).unwrap_or(false) {
            return Claim::HandedOver;
        }
        if Instant::now() >= end {
            return Claim::Run(None);
        }
        std::thread::sleep(RETRY);
    }
}

/// True when the running program has taken the targets.
fn hand_over(folder: &Path, targets: &[Target]) -> io::Result<bool> {
    let info: Value = serde_json::from_slice(&std::fs::read(info_file(folder))?)?;
    let (Some(address), Some(token)) = (info["address"].as_str(), info["token"].as_str()) else { return Ok(false) };
    let message = encode(token, targets);
    if message.len() > MAX_MESSAGE {
        return Ok(false);
    }
    #[cfg(windows)]
    allow_foreground(info["pid"].as_u64().unwrap_or(0) as u32);
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    rt.block_on(async {
        let talk = async {
            let mut s = connect(address).await?;
            s.write_all(message.as_bytes()).await?;
            s.flush().await?;
            let mut answer = [0u8; 2];
            s.read_exact(&mut answer).await?;
            Ok::<_, io::Error>(&answer == b"ok")
        };
        tokio::time::timeout(ANSWER, talk).await.unwrap_or(Ok(false))
    })
}

/// Only the program in front may put another there: pass that right on.
#[cfg(windows)]
fn allow_foreground(pid: u32) {
    #[link(name = "user32")]
    extern "system" {
        fn AllowSetForegroundWindow(process: u32) -> i32;
    }
    // SAFETY: a documented Win32 call without pointers; an unknown process id only makes it fail
    unsafe { AllowSetForegroundWindow(pid) };
}

#[cfg(unix)]
async fn connect(address: &str) -> io::Result<tokio::net::UnixStream> {
    let s = tokio::net::UnixStream::connect(address).await?;
    let mine = std::os::unix::fs::MetadataExt::uid(&std::fs::metadata(address)?);
    if s.peer_cred()?.uid() == mine { Ok(s) } else { Err(io::ErrorKind::PermissionDenied.into()) }
}

#[cfg(windows)]
async fn connect(address: &str) -> io::Result<tokio::net::windows::named_pipe::NamedPipeClient> {
    if !address.starts_with(PIPE) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    tokio::net::windows::named_pipe::ClientOptions::new().open(address)
}

#[cfg(windows)]
const PIPE: &str = r"\\.\pipe\textmason-app-";
#[cfg(unix)]
const PRIVATE: &str = "textmason-app-";

/// What a program that was killed left behind. The name is checked, because a settings folder can come from anywhere.
fn sweep(folder: &Path) {
    #[cfg(unix)]
    if let Some(socket) = std::fs::read(info_file(folder)).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()).and_then(|v| v["address"].as_str().map(PathBuf::from)) {
        if let Some(dir) = socket.parent().filter(|d| d.file_name().is_some_and(|n| n.to_string_lossy().starts_with(PRIVATE))) {
            let _ = std::fs::remove_file(dir.join("socket"));
            let _ = std::fs::remove_dir(dir);
        }
    }
    let _ = std::fs::remove_file(info_file(folder));
}

fn random() -> io::Result<String> {
    let mut b = [0u8; 24];
    getrandom::fill(&mut b).map_err(io::Error::other)?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}

impl Instance {
    /// Start taking requests; needs a tokio runtime. Without a listener the program still runs, only for itself.
    pub fn listen(&mut self, to: mpsc::UnboundedSender<Request>) -> io::Result<()> {
        let token = random()?;
        let address = self.open(token.clone(), to)?;
        let info = json!({ "address": address, "token": token, "pid": std::process::id() }).to_string();
        // complete or not there: another start may be waiting for it
        let part = self.folder.join("instance.json.tmp");
        let mut o = OpenOptions::new();
        o.write(true).create(true).truncate(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
        let _ = std::fs::remove_file(&part);
        io::Write::write_all(&mut o.open(&part)?, info.as_bytes())?;
        std::fs::rename(&part, info_file(&self.folder))
    }

    #[cfg(unix)]
    fn open(&mut self, token: String, to: mpsc::UnboundedSender<Request>) -> io::Result<String> {
        use std::os::unix::fs::{DirBuilderExt, MetadataExt};
        // not in the settings folder: a socket's path must be shorter than about 100 characters
        let base = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).filter(|d| d.is_dir()).unwrap_or_else(std::env::temp_dir);
        let dir = base.join(format!("{PRIVATE}{}", &random()?[..12]));
        std::fs::DirBuilder::new().mode(0o700).create(&dir)?;
        self.private = Some(dir.clone());
        let user = std::fs::metadata(&dir)?.uid();
        let path = dir.join("socket");
        let listener = tokio::net::UnixListener::bind(&path)?;
        tokio::spawn(async move {
            while let Ok((s, _)) = listener.accept().await {
                if s.peer_cred().is_ok_and(|c| c.uid() == user) {
                    tokio::spawn(serve(s, token.clone(), to.clone()));
                }
            }
        });
        Ok(path.to_string_lossy().into_owned())
    }

    #[cfg(windows)]
    fn open(&mut self, token: String, to: mpsc::UnboundedSender<Request>) -> io::Result<String> {
        use tokio::net::windows::named_pipe::ServerOptions;
        let name = format!("{PIPE}{}", random()?);
        // other computers are refused by default
        let mut waiting = ServerOptions::new().first_pipe_instance(true).create(&name)?;
        let address = name.clone();
        tokio::spawn(async move {
            while waiting.connect().await.is_ok() {
                let Ok(next) = ServerOptions::new().create(&name) else { return };
                tokio::spawn(serve(std::mem::replace(&mut waiting, next), token.clone(), to.clone()));
            }
        });
        Ok(address)
    }
}

impl Drop for Instance {
    fn drop(&mut self) {
        // before the lock goes: the next start writes its own
        sweep(&self.folder);
        if let Some(dir) = self.private.take() {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

async fn serve<S: AsyncRead + AsyncWrite + Unpin>(mut s: S, token: String, to: mpsc::UnboundedSender<Request>) {
    let mut line = vec![];
    let mut limited = BufReader::new((&mut s).take(MAX_MESSAGE as u64));
    let read = tokio::time::timeout(ANSWER, limited.read_until(b'\n', &mut line)).await;
    if !read.is_ok_and(|r| r.is_ok()) || line.pop() != Some(b'\n') {
        return;
    }
    let Some(targets) = decode(&line, &token) else { return };
    let (taken, answer) = oneshot::channel();
    let sent = to.unbounded_send(Request { targets, taken }).is_ok();
    let ok = sent && tokio::time::timeout(ANSWER, answer).await.is_ok_and(|a| a.is_ok());
    let _ = s.write_all(if ok { b"ok" } else { b"no" }).await;
    let _ = s.shutdown().await;
    // a Windows pipe that closes before the answer was read takes the answer with it
    let _ = tokio::time::timeout(ANSWER, s.read(&mut [0u8; 1])).await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::StreamExt;
    use tm_core::testing::temp_dir;

    fn strings(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn command_lines_become_absolute_paths_with_positions() {
        let dir = temp_dir("instance-args");
        std::fs::write(dir.join("a.txt"), "").unwrap();
        let t = targets(&strings(&["a.txt:12:5", "-psn_0_1", "--flag", "", "new.txt", "."]), &dir);
        assert_eq!(t, [Target { path: dir.join("a.txt"), at: Some((12, 5)) }, Target { path: dir.join("new.txt"), at: None }, Target { path: std::path::absolute(dir.join(".")).unwrap(), at: None }]);
    }

    #[test]
    fn urls_of_files_only() {
        let u = if cfg!(windows) { ("file:///C:/a%20b.txt", "C:\\a b.txt") } else { ("file:///w/a%20b.txt", "/w/a b.txt") };
        assert_eq!(from_urls(&strings(&[u.0, "https://example.com/x", "nonsense"])), [Target { path: u.1.into(), at: None }]);
    }

    #[test]
    fn a_message_holds_paths_and_nothing_else() {
        let abs = std::path::absolute("x.txt").unwrap();
        let sent = [Target { path: abs.clone(), at: Some((3, 4)) }];
        let m = encode("secret", &sent);
        let line = m.trim_end().as_bytes();
        assert_eq!(decode(line, "secret").unwrap(), sent);
        assert!(decode(line, "other").is_none());
        assert!(decode(b"{", "secret").is_none() && decode(b"{\"open\":[]}", "secret").is_none());
        let odd = json!({ "token": "secret", "run": "rm", "open": ["x", { "path": "relative" }, { "path": 5 }, { "path": format!("{}\0", abs.display()) }, { "path": abs.to_string_lossy(), "line": 0, "column": -1 }] }).to_string();
        assert_eq!(decode(odd.as_bytes(), "secret").unwrap(), [Target { path: abs, at: None }]);
    }

    fn first(dir: &Path) -> Instance {
        match claim_within(dir, &[], Duration::ZERO) {
            Claim::Run(Some(i)) => i,
            _ => panic!("the folder is taken"),
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_second_start_hands_over_and_a_closing_window_does_not_swallow_files() {
        let dir = temp_dir("instance-two");
        let mut one = first(&dir);
        let (tx, mut rx) = mpsc::unbounded();
        one.listen(tx).unwrap();
        let sent = vec![Target { path: dir.join("a.txt"), at: Some((7, 1)) }];
        let start = |patience| {
            let (d, t) = (dir.clone(), sent.clone());
            tokio::task::spawn_blocking(move || claim_within(&d, &t, patience))
        };
        let second = start(PATIENCE);
        let r = rx.next().await.unwrap();
        assert_eq!(r.targets, sent);
        r.taken.send(()).unwrap();
        assert!(matches!(second.await.unwrap(), Claim::HandedOver));

        // the window has closed: nobody takes the files, so the next start waits for the end of the first and runs itself
        let third = start(PATIENCE);
        drop(rx.next().await.unwrap());
        drop(rx);
        drop(one);
        assert!(matches!(third.await.unwrap(), Claim::Run(Some(_))));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn settings_folders_are_apart_and_nothing_is_left() {
        let (a, b) = (temp_dir("instance-a"), temp_dir("instance-b"));
        let (mut x, _y) = (first(&a), first(&b));
        let (tx, _rx) = mpsc::unbounded();
        x.listen(tx).unwrap();
        let private = x.private.clone();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
            assert_eq!((mode(&info_file(&a)), mode(private.as_deref().unwrap())), (0o600, 0o700));
        }
        // someone holds the lock and does not answer: run for oneself after a while
        std::fs::remove_file(info_file(&a)).unwrap();
        let folder = a.clone();
        assert!(matches!(tokio::task::spawn_blocking(move || claim_within(&folder, &[], RETRY)).await.unwrap(), Claim::Run(None)));
        drop(x);
        assert!(!info_file(&a).exists() && !private.is_some_and(|p| p.exists()));
        first(&a);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn oversized_and_foreign_messages_are_ignored() {
        let dir = temp_dir("instance-bad");
        let mut one = first(&dir);
        let (tx, mut rx) = mpsc::unbounded();
        one.listen(tx).unwrap();
        let info: Value = serde_json::from_slice(&std::fs::read(info_file(&dir)).unwrap()).unwrap();
        for bad in [vec![b'x'; MAX_MESSAGE + 10], encode("wrong", &[]).into_bytes()] {
            let mut s = connect(info["address"].as_str().unwrap()).await.unwrap();
            let _ = s.write_all(&bad).await;
            let mut answer = vec![];
            let _ = tokio::time::timeout(ANSWER, s.read_to_end(&mut answer)).await.expect("the connection is closed");
            assert!(answer.is_empty());
        }
        assert!(rx.try_recv().is_err());
    }

    // only a socket leaves a file to delete; on Windows the pipe goes away with its program
    #[cfg(unix)]
    #[test]
    fn a_settings_folder_cannot_name_other_files_for_deletion() {
        let dir = temp_dir("instance-evil");
        let other = dir.join("work");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join("socket"), "mine").unwrap();
        std::fs::write(info_file(&dir), json!({ "address": other.join("socket") }).to_string()).unwrap();
        first(&dir);
        assert!(other.join("socket").exists());
    }
}
