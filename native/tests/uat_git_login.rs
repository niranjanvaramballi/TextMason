//! A Git remote that asks for a user name and a password: a small HTTP server of this test, on 127.0.0.1. The app asks,
//! Git gets the answer, and the password is in no file and in nothing the app shows.
#![cfg(feature = "test-support")]
#[path = "support/uat.rs"]
mod uat;
use gpui::TestAppContext;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use uat::*;

const USER: &str = "tess";
const PASSWORD: &str = "s3cret-Pa55-of-the-test";
/// base64 of "tess:s3cret-Pa55-of-the-test", as it is in the header
const BASIC: &str = "dGVzczpzM2NyZXQtUGE1NS1vZi10aGUtdGVzdA==";

/// Serves the files of a folder (Git's "dumb" HTTP protocol) to those who log in. Notes each request's login.
fn serve(root: PathBuf) -> (u16, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen: Arc<Mutex<Vec<String>>> = Default::default();
    let log = seen.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let (root, log) = (root.clone(), log.clone());
            std::thread::spawn(move || {
                // a connection that Git closes early is no failure of the test
                let _ = answer(stream, &root, &log);
            });
        }
    });
    (port, seen)
}

fn answer(stream: TcpStream, root: &Path, log: &Mutex<Vec<String>>) -> std::io::Result<()> {
    let mut lines = BufReader::new(stream.try_clone()?).lines();
    let request = lines.next().transpose()?.unwrap_or_default();
    let mut login = String::new();
    for line in lines {
        let line = line?;
        if line.is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(": ") {
            if name.eq_ignore_ascii_case("authorization") {
                login = value.to_string();
            }
        }
    }
    log.lock().unwrap().push(login.clone());
    let mut out = stream;
    let mut send = |head: &str, body: &[u8]| {
        write!(out, "HTTP/1.1 {head}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len())?;
        out.write_all(body)
    };
    if login != format!("Basic {BASIC}") {
        return send("401 Unauthorized\r\nWWW-Authenticate: Basic realm=\"test\"", b"");
    }
    let path = request.split(' ').nth(1).unwrap_or_default().split('?').next().unwrap_or_default().to_string();
    let file = path.split('/').filter(|p| !p.is_empty() && *p != "..").fold(root.to_path_buf(), |p, part| p.join(part));
    match std::fs::read(file) {
        Ok(bytes) => send("200 OK\r\nContent-Type: application/octet-stream", &bytes),
        Err(_) => send("404 Not Found", b""),
    }
}

/// Answer Git's two questions in the app's prompt.
fn log_in(a: &mut App, password: &str) {
    let prompt = |w: &textmason_native::ui::workbench::Workbench, cx: &gpui::App| w.scm.read(cx).model.prompt.as_ref().map(|p| (p.title.clone(), p.secret, p.display_text()));
    a.wait("user name asked for", |w, cx| prompt(w, cx).is_some_and(|p| p.0.contains("Username") && !p.1));
    a.cx.run_until_parked();
    a.cx.simulate_input(USER);
    a.keys("enter");
    a.wait("password asked for", |w, cx| prompt(w, cx).is_some_and(|p| p.0.contains("Password") && p.1));
    a.cx.run_until_parked();
    a.cx.simulate_input(password);
    let shown = a.read(|w, cx| prompt(w, cx)).unwrap().2;
    assert_eq!(shown, "•".repeat(password.chars().count()), "the password is hidden while it is typed");
    // and cannot be copied from there
    a.keys("shift-home ctrl-c");
    assert_ne!(a.cx.read_from_clipboard().and_then(|c| c.text()).as_deref(), Some(password));
    a.keys("end enter");
}

#[gpui::test]
fn git_asks_for_a_login_and_the_password_goes_nowhere_else(cx: &mut TestAppContext) {
    // Git must reach the server of this test directly
    for k in ["NO_PROXY", "no_proxy"] {
        std::env::set_var(k, "127.0.0.1");
    }
    let mut a = start(cx, "uat-git-login");
    if !git_installed() {
        return;
    }
    let source = a.dir.join("source");
    std::fs::create_dir_all(&source).unwrap();
    git(&source, &["init", "-q", "-b", "main"]);
    write(&source.join("a.txt"), "from the server\n");
    git(&source, &["add", "."]);
    git(&source, &["commit", "-qm", "first"]);
    let served = a.dir.join("served");
    git(&a.dir, &["clone", "-q", "--bare", "source", "served/project.git"]);
    let bare = served.join("project.git");
    git(&bare, &["update-server-info"]);
    let (port, seen) = serve(served);

    let into = a.dir.join("clones");
    std::fs::create_dir_all(&into).unwrap();
    let url = format!("http://127.0.0.1:{port}/project.git");
    let clone = |a: &mut App| {
        a.palette("Git: Clone…");
        a.dialog("Clone Repository", &[("url", &url), ("parent", &into.to_string_lossy())], true);
    };

    // a wrong password is refused by the server, and nothing is left behind
    clone(&mut a);
    log_in(&mut a, "wrong-word");
    a.until("refused", |a| a.read(|w, _| w.state.status.as_ref().is_some_and(|s| s.1 && s.0.contains("Authentication failed"))));
    assert!(!a.status().contains("wrong-word"), "{}", a.status());

    clone(&mut a);
    log_in(&mut a, PASSWORD);
    let project = into.join("project");
    a.wait("cloned and open", |w, _| w.state.explorer.root_name().as_deref() == Some("project"));
    assert_eq!(read(&project.join("a.txt")).trim_end(), "from the server");
    assert!(seen.lock().unwrap().iter().any(|l| l.contains(BASIC)), "the server got the login");

    // a fetch in the clone asks again: nothing remembered the password
    write(&source.join("b.txt"), "later\n");
    git(&source, &["add", "."]);
    git(&source, &["commit", "-qm", "second"]);
    git(&source, &["push", "-q", &bare.to_string_lossy(), "main"]);
    git(&bare, &["update-server-info"]);
    a.keys("ctrl-shift-g");
    a.wait("repository", |w, cx| w.scm.read(cx).model.status.upstream.as_deref() == Some("origin/main"));
    a.palette("Git: Fetch");
    log_in(&mut a, PASSWORD);
    a.wait("one behind", |w, cx| w.scm.read(cx).model.status.behind == 1);

    // neither the files of the test (settings, session, both repositories) nor what is on screen hold it
    let home = PathBuf::from(std::env::var_os("GIT_CONFIG_GLOBAL").unwrap()).parent().unwrap().to_path_buf();
    for secret in [PASSWORD, BASIC] {
        assert_eq!(a.files_with(secret), Vec::<PathBuf>::new());
        assert_eq!(files_with(&home, secret), Vec::<PathBuf>::new());
        let shown = a.situation() + &a.read(|w, cx| format!("{:?}{:?}{}{:?}", w.scm.read(cx).model.progress_label(), w.scm.read(cx).notice, w.tools.results.text(), w.features.ext.model.log));
        assert!(!shown.contains(secret));
    }
    assert!(a.read(|w, cx| w.scm.read(cx).model.prompt.is_none()));
}
