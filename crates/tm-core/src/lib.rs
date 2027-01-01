//! Shared contract between the TextMason service crates and the Tauri shell.
//!
//! Every service crate exposes `pub async fn handle<H: Host>(host: &H, channel: &str, args: &[Value]) -> Option<Res>`:
//! `None` means "not my channel", `Some(result)` is the answer sent back to the UI. The UI side (`window.textmason`)
//! has the same shape as the old Electron bridge: `invoke(channel, ...args)` and `on(event, callback)`.
use base64::Engine;
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::{json, Value};
use std::path::PathBuf;

pub use serde_json;

/// Result of a channel call; the error text is shown to the user, so keep it short and readable.
pub type Res = Result<Value, String>;

/// What a service needs from the application around it.
pub trait Host: Send + Sync + 'static {
    /// Send an event to the UI (`window.textmason.on(channel, ...)`).
    fn emit(&self, channel: &str, payload: Value);
    /// Folder for settings and state (Electron's `userData`).
    fn user_data(&self) -> PathBuf;
    /// Native message box; returns the index of the clicked button (the last button is also the "closed" answer).
    fn ask(&self, title: &str, detail: &str, buttons: &[&str]) -> usize;
    /// Node-style platform name the UI expects: "win32", "darwin" or "linux".
    fn platform(&self) -> &'static str {
        platform()
    }
}

pub fn platform() -> &'static str {
    match std::env::consts::OS {
        "windows" => "win32",
        "macos" => "darwin",
        _ => "linux",
    }
}

/// Positional arguments of a call, with typed accessors that produce readable errors.
#[derive(Clone, Copy)]
pub struct Args<'a>(pub &'a [Value]);

impl<'a> Args<'a> {
    pub fn val(&self, i: usize) -> &'a Value {
        self.0.get(i).unwrap_or(&Value::Null)
    }
    pub fn str(&self, i: usize) -> Result<&'a str, String> {
        self.val(i).as_str().ok_or_else(|| format!("Argument {} must be a string", i + 1))
    }
    pub fn opt_str(&self, i: usize) -> Option<&'a str> {
        self.val(i).as_str()
    }
    pub fn u64(&self, i: usize) -> Result<u64, String> {
        self.val(i).as_u64().ok_or_else(|| format!("Argument {} must be a non-negative number", i + 1))
    }
    pub fn f64(&self, i: usize) -> Result<f64, String> {
        self.val(i).as_f64().ok_or_else(|| format!("Argument {} must be a number", i + 1))
    }
    pub fn bool(&self, i: usize) -> bool {
        self.val(i).as_bool().unwrap_or(false)
    }
    /// Deserialize argument `i`; a missing argument deserializes from null (so `Option<T>` works).
    pub fn de<T: DeserializeOwned>(&self, i: usize) -> Result<T, String> {
        serde_json::from_value(self.val(i).clone()).map_err(|e| format!("Bad argument {}: {e}", i + 1))
    }
    /// Bytes sent by the UI as a Uint8Array (see [`bytes`]).
    pub fn bytes(&self, i: usize) -> Result<Vec<u8>, String> {
        bytes::decode(self.val(i)).ok_or_else(|| format!("Argument {} must be binary data", i + 1))
    }
}

/// Serialize a value as a successful answer.
pub fn ok<T: Serialize>(v: T) -> Res {
    serde_json::to_value(v).map_err(|e| e.to_string())
}

/// Binary data crosses the bridge as `{"__bytes": "<base64>"}`; the UI shim turns it into a Uint8Array and back.
pub mod bytes {
    use super::*;
    pub fn encode(data: &[u8]) -> Value {
        json!({ "__bytes": base64::engine::general_purpose::STANDARD.encode(data) })
    }
    pub fn decode(v: &Value) -> Option<Vec<u8>> {
        let s = v.get("__bytes")?.as_str()?;
        base64::engine::general_purpose::STANDARD.decode(s).ok()
    }
}

/// The processes a program has started, for ending a whole process tree.
pub mod processes {
    #[cfg(windows)]
    use windows_sys::Win32::{
        Foundation::{CloseHandle, HANDLE},
        System::JobObjects::{AssignProcessToJobObject, CreateJobObjectW, TerminateJobObject},
    };

    /// A Windows job: a program and everything it starts. `taskkill /T` goes by the parent of each process, so it misses
    /// what is left of a program that has ended itself, and what Git's `sh` starts.
    #[cfg(windows)]
    pub struct Job(HANDLE);

    // SAFETY: a job handle may be used from any thread.
    #[cfg(windows)]
    unsafe impl Send for Job {}
    // SAFETY: as above; the calls made through it are thread-safe.
    #[cfg(windows)]
    unsafe impl Sync for Job {}

    #[cfg(windows)]
    impl Job {
        /// Puts a program that was just started into a job of its own; None when Windows refuses.
        pub fn with(process: std::os::windows::io::RawHandle) -> Option<Self> {
            // SAFETY: null asks for a job without a name and with default security; both handles are valid here.
            unsafe {
                let handle = CreateJobObjectW(std::ptr::null(), std::ptr::null());
                if handle.is_null() {
                    return None;
                }
                let job = Self(handle);
                (AssignProcessToJobObject(handle, process as HANDLE) != 0).then_some(job)
            }
        }

        pub fn end(&self) -> bool {
            // SAFETY: the handle is valid until `drop`.
            unsafe { TerminateJobObject(self.0, 1) != 0 }
        }
    }

    #[cfg(windows)]
    impl Drop for Job {
        fn drop(&mut self) {
            // SAFETY: the handle is owned by this value and closed once. Closing it does not end the programs.
            unsafe { CloseHandle(self.0) };
        }
    }

    /// `pid ppid` of every process, one per line; None when `ps` cannot be run (and on Windows, where `taskkill` walks the tree).
    pub fn table() -> Option<String> {
        let out = std::process::Command::new("ps").args(["-A", "-o", "pid=,ppid="]).output().ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
    }

    /// Process ids of every descendant of `pid` in such a table, children before their own children.
    pub fn descendants(pid: u32, table: &str) -> Vec<u32> {
        let mut kids: std::collections::HashMap<u32, Vec<u32>> = Default::default();
        for line in table.lines() {
            let mut f = line.split_whitespace().map(|x| x.parse::<u32>().ok());
            if let (Some(Some(c)), Some(Some(p))) = (f.next(), f.next()) {
                if c != 0 && p != 0 {
                    kids.entry(p).or_default().push(c);
                }
            }
        }
        let (mut out, mut stack) = (vec![], vec![pid]);
        while let Some(p) = stack.pop() {
            for &c in kids.get(&p).into_iter().flatten() {
                out.push(c);
                stack.push(c);
            }
        }
        out
    }
}

/// Test double: records events, answers `ask` from a script, uses a temp folder as user data.
pub mod testing {
    use super::*;
    use std::path::Path;
    use std::sync::Mutex;

    pub struct MockHost {
        pub events: Mutex<Vec<(String, Value)>>,
        pub answers: Mutex<Vec<usize>>,
        pub dir: PathBuf,
    }

    impl MockHost {
        pub fn new(dir: PathBuf) -> Self {
            std::fs::create_dir_all(&dir).ok();
            Self { events: Mutex::new(vec![]), answers: Mutex::new(vec![]), dir }
        }
        pub fn events_named(&self, channel: &str) -> Vec<Value> {
            self.events.lock().unwrap().iter().filter(|(c, _)| c == channel).map(|(_, v)| v.clone()).collect()
        }
        /// Queue the answers `ask` will give, first call first.
        pub fn answer(&self, a: &[usize]) {
            let mut q = self.answers.lock().unwrap();
            q.clear();
            q.extend(a.iter().rev());
        }
    }

    impl Host for MockHost {
        fn emit(&self, channel: &str, payload: Value) {
            self.events.lock().unwrap().push((channel.to_string(), payload));
        }
        fn user_data(&self) -> PathBuf {
            self.dir.clone()
        }
        fn ask(&self, _title: &str, _detail: &str, buttons: &[&str]) -> usize {
            self.answers.lock().unwrap().pop().unwrap_or(buttons.len().saturating_sub(1))
        }
    }

    /// A fresh folder under the system temp dir, removed by the OS eventually; unique per call.
    pub fn temp_dir(tag: &str) -> PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static N: AtomicU64 = AtomicU64::new(0);
        let d = std::env::temp_dir().join(format!("tm-{tag}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// The real path the way the app writes it: links resolved, without Windows' `\\?\` prefix (which cmd.exe and Git
    /// do not accept as a folder).
    pub fn real_path(p: &Path) -> PathBuf {
        let real = std::fs::canonicalize(p).unwrap();
        let plain = real.to_string_lossy().strip_prefix(r"\\?\").map(PathBuf::from);
        plain.unwrap_or(real)
    }

    /// Terminal output without escape sequences and white space: Windows' pseudo-terminal moves the cursor where a program
    /// printed spaces, and wraps long lines.
    pub fn dense(s: &str) -> String {
        let (mut out, mut it) = (String::new(), s.chars().peekable());
        while let Some(c) = it.next() {
            if c == '\u{1b}' {
                match it.next() {
                    Some('[') => while it.next().is_some_and(|c| !('@'..='~').contains(&c)) {},
                    Some(']') => while it.next().is_some_and(|c| c != '\u{7}') {},
                    _ => {}
                }
            } else if !c.is_whitespace() {
                out.push(c);
            }
        }
        out
    }

    /// `pid ppid` of every process on any system.
    pub fn process_table() -> String {
        if cfg!(windows) {
            let list = "Get-CimInstance Win32_Process | ForEach-Object { \"$($_.ProcessId) $($_.ParentProcessId)\" }";
            let out = std::process::Command::new("powershell").args(["-NoProfile", "-NonInteractive", "-Command", list]).output().unwrap();
            return String::from_utf8_lossy(&out.stdout).into_owned();
        }
        processes::table().unwrap()
    }

    /// Whether a process is running. One that has ended but was not reaped yet (a zombie) is not.
    pub fn process_alive(pid: u32) -> bool {
        let run = |program: &str, args: &[&str]| String::from_utf8_lossy(&std::process::Command::new(program).args(args).output().unwrap().stdout).into_owned();
        if cfg!(windows) {
            return run("tasklist", &["/FI", &format!("PID eq {pid}"), "/FO", "CSV", "/NH"]).contains(&format!("\"{pid}\""));
        }
        let state = run("ps", &["-o", "stat=", "-p", &pid.to_string()]);
        !state.trim().is_empty() && !state.trim().starts_with('Z')
    }

    /// Lets a script be started as a program. Windows goes by the name's extension instead.
    pub fn make_executable(p: &Path) {
        #[cfg(unix)]
        std::fs::set_permissions(p, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        #[cfg(not(unix))]
        let _ = p;
    }

    /// Makes `link` lead to the folder `target`. Windows: a junction, which needs no special right.
    pub fn link_dir(target: &Path, link: &Path) {
        #[cfg(unix)]
        std::os::unix::fs::symlink(target, link).unwrap();
        #[cfg(not(unix))]
        {
            let o = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(link).arg(target).output().unwrap();
            assert!(o.status.success(), "mklink: {}", String::from_utf8_lossy(&o.stderr));
        }
    }

    /// Makes `link` lead to the file `target`, which may be missing. False when Windows does not let this user make
    /// links (neither an administrator nor in developer mode); with TEXTMASON_REQUIRE_TOOLS=1 that is a failure.
    #[must_use]
    pub fn link_file(target: &Path, link: &Path) -> bool {
        #[cfg(unix)]
        std::os::unix::fs::symlink(target, link).unwrap();
        #[cfg(windows)]
        if let Err(e) = std::os::windows::fs::symlink_file(target, link) {
            const PRIVILEGE_NOT_HELD: i32 = 1314;
            assert!(e.raw_os_error() == Some(PRIVILEGE_NOT_HELD) && std::env::var("TEXTMASON_REQUIRE_TOOLS").as_deref() != Ok("1"), "{e}");
            return false;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_times_survive_json_exactly() {
        for i in 0..2000 {
            let t = 1_766_000_000_000.0_f64 + f64::from(i) * 0.123_456_7;
            let back: f64 = serde_json::from_str(&serde_json::to_string(&t).unwrap()).unwrap();
            assert_eq!(t.to_bits(), back.to_bits());
        }
    }

    #[test]
    fn args_accessors_report_readable_errors() {
        let v = [json!("a"), json!(7), json!(true), json!({"x": 1})];
        let a = Args(&v);
        assert_eq!(a.str(0).unwrap(), "a");
        assert!(a.str(1).unwrap_err().contains("Argument 2 must be a string"));
        assert_eq!(a.u64(1).unwrap(), 7);
        assert_eq!(a.f64(1).unwrap(), 7.0);
        assert!(a.u64(0).is_err() && a.f64(0).is_err());
        assert!(a.bool(2) && !a.bool(0) && !a.bool(9));
        assert_eq!(a.opt_str(9), None);
        assert_eq!(a.val(9), &Value::Null);
        #[derive(serde::Deserialize)]
        struct X { x: i32 }
        assert_eq!(a.de::<X>(3).unwrap().x, 1);
        assert!(a.de::<X>(0).is_err());
        assert_eq!(a.de::<Option<X>>(9).unwrap().is_none(), true);
    }

    #[test]
    fn bytes_round_trip_and_ok() {
        let v = bytes::encode(&[0, 1, 254, 255]);
        assert_eq!(bytes::decode(&v).unwrap(), vec![0, 1, 254, 255]);
        assert!(bytes::decode(&json!("no")).is_none());
        assert!(bytes::decode(&json!({"__bytes": "***"})).is_none());
        let a = [v];
        assert_eq!(Args(&a).bytes(0).unwrap().len(), 4);
        assert!(Args(&[]).bytes(0).is_err());
        assert_eq!(ok(5).unwrap(), json!(5));
    }

    #[test]
    fn the_process_tree_is_read_from_a_table() {
        assert_eq!(processes::descendants(1, "\n2 1\nbad\n3 2\n4 1\n"), vec![2, 4, 3]);
        let mut child = if cfg!(windows) { std::process::Command::new("ping").args(["-n", "60", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn() } else { std::process::Command::new("sleep").arg("60").spawn() }.unwrap();
        assert!(processes::descendants(std::process::id(), &testing::process_table()).contains(&child.id()));
        assert!(testing::process_alive(child.id()));
        child.kill().unwrap();
        #[cfg(unix)]
        {
            let t0 = std::time::Instant::now();
            while testing::process_alive(child.id()) {
                assert!(t0.elapsed().as_secs() < 5, "a zombie is not alive");
            }
        }
        child.wait().unwrap();
        assert!(!testing::process_alive(child.id()));
    }

    #[test]
    fn mock_host_scripts_answers_and_records_events() {
        let h = testing::MockHost::new(testing::temp_dir("core"));
        h.emit("a", json!(1)); h.emit("b", json!(2)); h.emit("a", json!(3));
        assert_eq!(h.events_named("a"), vec![json!(1), json!(3)]);
        h.answer(&[0, 1]);
        assert_eq!((h.ask("t", "d", &["x", "y"]), h.ask("t", "d", &["x", "y"]), h.ask("t", "d", &["x", "y"])), (0, 1, 1));
        assert!(["win32", "darwin", "linux"].contains(&h.platform()));
        assert!(h.user_data().is_dir());
    }
}
