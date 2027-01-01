//! The real program with a real window: it starts on a file, stays up, opens the file of a second start, and
//! ends cleanly when its window is closed. The other tests are headless, so this is the only one that needs a screen
//! (`xvfb-run` on a Linux machine without one).
//!
//! TEXTMASON_APP names the program to test, normally the release build. Without it the test is skipped with a message,
//! or fails when TEXTMASON_REQUIRE_TOOLS=1.
//! The program needs nothing built in for this: a `portable` file beside a copy of it keeps its data in the test's
//! folder, the session file there tells which files it has open, and the window is asked to close as the window
//! manager would.
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

struct Running {
    child: Child,
    errors: PathBuf,
}

impl Drop for Running {
    fn drop(&mut self) {
        // only when the test has failed: otherwise it has ended by itself
        if matches!(self.child.try_wait(), Ok(None)) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

fn start(exe: &Path, file: &Path, errors: PathBuf) -> Running {
    let log = File::create(&errors).unwrap();
    // under X11, where the test can see and close the window
    let child = Command::new(exe).arg(file).env_remove("WAYLAND_DISPLAY").stdin(Stdio::null()).stdout(Stdio::null()).stderr(log).spawn().unwrap();
    Running { child, errors }
}

impl Running {
    fn errors(&self) -> String {
        std::fs::read_to_string(&self.errors).unwrap_or_default()
    }

    #[track_caller]
    fn is_up(&mut self) {
        if let Some(status) = self.child.try_wait().unwrap() {
            panic!("the program has ended: {status}\n{}", self.errors());
        }
    }

    #[track_caller]
    fn until(&mut self, what: &str, mut ok: impl FnMut(u32) -> bool) {
        let end = Instant::now() + Duration::from_secs(90);
        while !ok(self.child.id()) {
            self.is_up();
            assert!(Instant::now() < end, "{what}: not reached\n{}", self.errors());
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    #[track_caller]
    fn ends_cleanly(mut self) {
        let end = Instant::now() + Duration::from_secs(60);
        let status = loop {
            if let Some(s) = self.child.try_wait().unwrap() {
                break s;
            }
            assert!(Instant::now() < end, "the program is still running a minute after it should have ended\n{}", self.errors());
            std::thread::sleep(Duration::from_millis(100));
        };
        assert!(status.success(), "{status}\n{}", self.errors());
        assert!(!self.errors().contains("panicked"), "{}", self.errors());
    }
}

/// Finding a window by its title and asking it to close, in the way of each system.
#[cfg(all(unix, not(target_os = "macos")))]
mod window {
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{AtomEnum, ClientMessageEvent, ConnectionExt, EventMask, Window};
    use x11rb::rust_connection::RustConnection;

    fn find(c: &RustConnection, root: Window, title: &str) -> Option<Window> {
        let name = c.intern_atom(false, b"_NET_WM_NAME").ok()?.reply().ok()?.atom;
        let mut list = vec![root];
        while let Some(w) = list.pop() {
            // a window can go away while its parent's list is read
            let shown = c.get_property(false, w, name, AtomEnum::ANY, 0, 1024).ok().and_then(|p| p.reply().ok()).map(|r| String::from_utf8_lossy(&r.value).into_owned()).unwrap_or_default();
            if shown.contains(title) {
                return Some(w);
            }
            list.extend(c.query_tree(w).ok().and_then(|t| t.reply().ok()).map(|t| t.children).unwrap_or_default());
        }
        None
    }

    pub fn is_open(_pid: u32, title: &str) -> bool {
        let (c, screen) = x11rb::connect(None).expect("an X display (run with xvfb-run)");
        let root = c.setup().roots[screen].root;
        find(&c, root, title).is_some_and(|w| c.get_window_attributes(w).ok().and_then(|a| a.reply().ok()).is_some_and(|a| u8::from(a.map_state) == 2))
    }

    pub fn close(_pid: u32, title: &str) {
        let (c, screen) = x11rb::connect(None).unwrap();
        let w = find(&c, c.setup().roots[screen].root, title).expect("the window is there");
        let atom = |n: &[u8]| c.intern_atom(false, n).unwrap().reply().unwrap().atom;
        let message = ClientMessageEvent::new(32, w, atom(b"WM_PROTOCOLS"), [atom(b"WM_DELETE_WINDOW"), 0, 0, 0, 0]);
        // check() waits for the server's answer: the connection closes right after this
        c.send_event(false, w, EventMask::NO_EVENT, message).unwrap().check().unwrap();
    }
}

#[cfg(windows)]
mod window {
    use std::process::Command;

    fn powershell(script: &str) -> String {
        let o = Command::new("powershell").args(["-NoProfile", "-NonInteractive", "-Command", script]).output().unwrap();
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    }

    pub fn is_open(pid: u32, title: &str) -> bool {
        powershell(&format!("(Get-Process -Id {pid}).MainWindowTitle")).contains(title)
    }

    pub fn close(pid: u32, _title: &str) {
        assert_eq!(powershell(&format!("(Get-Process -Id {pid}).CloseMainWindow()")), "True");
    }
}

/// Reading titles or pressing buttons of another program needs a permission on macOS; listing its windows and asking it
/// to quit do not.
#[cfg(target_os = "macos")]
mod window {
    use std::process::Command;

    fn script(text: &str) -> String {
        let o = Command::new("osascript").args(["-l", "JavaScript", "-e", text]).output().unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    }

    pub fn is_open(pid: u32, _title: &str) -> bool {
        // kCGWindowListOptionOnScreenOnly; layer 0 holds ordinary windows
        script(&format!("ObjC.import('CoreGraphics'); ObjC.deepUnwrap(ObjC.castRefToObject($.CGWindowListCopyWindowInfo(1, 0))).some((w) => w.kCGWindowOwnerPID === {pid} && w.kCGWindowLayer === 0)")) == "true"
    }

    pub fn close(pid: u32, _title: &str) {
        assert_eq!(script(&format!("ObjC.import('AppKit'); $.NSRunningApplication.runningApplicationWithProcessIdentifier({pid}).terminate")), "true");
    }
}

#[test]
fn the_program_starts_on_a_file_stays_up_and_ends_cleanly() {
    let Some(app) = std::env::var_os("TEXTMASON_APP") else {
        assert!(std::env::var("TEXTMASON_REQUIRE_TOOLS").as_deref() != Ok("1"), "TEXTMASON_REQUIRE_TOOLS=1 asks for this test, so TEXTMASON_APP must name the program");
        // not with eprintln!: the test runner hides that for tests that pass
        let _ = writeln!(std::io::stderr(), "SKIPPED: TEXTMASON_APP does not name a program to test");
        return;
    };
    let app = std::path::absolute(app).unwrap();
    assert!(app.is_file(), "{} does not exist", app.display());
    let dir = std::fs::canonicalize(tm_core::testing::temp_dir("app-window")).unwrap();
    let dir = PathBuf::from(tm_trust::strip_verbatim(&dir.to_string_lossy()));
    let exe = dir.join(app.file_name().unwrap());
    std::fs::copy(&app, &exe).unwrap();
    std::fs::write(dir.join("portable"), "").unwrap();
    let (one, two) = (dir.join("smoke-one.txt"), dir.join("smoke-two.txt"));
    std::fs::write(&one, "one\n").unwrap();
    std::fs::write(&two, "two\n").unwrap();
    // which files the session file names: it is written only once the window has been drawn with them
    let session = dir.join("data").join("User").join("session.json");
    let has = |name: &str| std::fs::read_to_string(&session).is_ok_and(|s| s.contains(name));

    let mut first = start(&exe, &one, dir.join("first.log"));
    first.until("the window", |pid| window::is_open(pid, "smoke-one.txt"));
    first.until("the file in the session", |_| has("smoke-one.txt"));
    std::thread::sleep(Duration::from_secs(3));
    first.is_up();

    // a second start hands its file to the first, which shows it, and ends without a window of its own
    let second = start(&exe, &two, dir.join("second.log"));
    second.ends_cleanly();
    first.until("the second file in the first window", |pid| window::is_open(pid, "smoke-two.txt"));
    first.until("both files in its session", |_| has("smoke-one.txt") && has("smoke-two.txt"));

    window::close(first.child.id(), "smoke-two.txt");
    first.ends_cleanly();
    assert_eq!(std::fs::read_to_string(&one).unwrap(), "one\n");
}
