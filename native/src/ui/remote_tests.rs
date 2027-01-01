//! The Remote view against tm-remote's test servers: SSH/SFTP and FTP on 127.0.0.1, with secrets kept in memory.
use super::super::feature_kit::{rig, Mocks, Rig};
use crate::remote::{Entry, Row};
use crate::state::SideView;
use gpui::{TestAppContext, VisualTestContext};
use serde_json::json;

#[path = "../../../crates/tm-remote/src/tests/servers.rs"]
#[allow(dead_code)]
mod servers;
use servers::{start_ftp, start_ssh, SshOpts, PASSWORD};

/// The names on screen below connection `i`.
fn names(r: &Rig, cx: &mut VisualTestContext, i: usize) -> Vec<String> {
    r.read(cx, |w, _| {
        w.features.remote.model.conns.get(i).map(|c| c.rows()).unwrap_or_default().into_iter().map(|row| match row {
            Row::Entry { entry, .. } => entry.name,
            Row::Note { text, .. } => format!("({text})"),
        })
        .collect()
    })
}

fn wait_names(r: &Rig, cx: &mut VisualTestContext, i: usize, want: &[&str]) {
    let want: Vec<String> = want.iter().map(|s| s.to_string()).collect();
    super::super::testkit::wait_for(cx, &format!("remote tree {want:?}"), |cx| names(r, cx, i) == want);
}

fn entry(r: &Rig, cx: &mut VisualTestContext, name: &str) -> Entry {
    r.read(cx, |w, _| {
        w.features.remote.model.conns[0].rows().into_iter().find_map(|row| match row {
            Row::Entry { entry, .. } if entry.name == name => Some(entry),
            _ => None,
        })
    })
    .unwrap_or_else(|| panic!("{name} is not in the tree"))
}

fn conn_id(r: &Rig, cx: &mut VisualTestContext) -> u64 {
    r.read(cx, |w, _| w.features.remote.model.conns[0].id)
}

#[gpui::test]
fn sftp_browse_edit_save_and_terminal(cx: &mut TestAppContext) {
    let mocks = Mocks::new();
    let keys = mocks.remote_keys.clone();
    let (r, cx) = rig(cx, "native-sftp", json!({}), mocks);
    let server = r.services.runtime().block_on(start_ssh(SshOpts::default()));
    std::fs::create_dir(server.root.join("src")).unwrap();
    std::fs::write(server.root.join("src").join("main.rs"), "fn main() {}\r\n").unwrap();
    std::fs::write(server.root.join("latin.txt"), b"caf\xE9\n").unwrap();
    std::fs::write(server.root.join("logo.bin"), b"\x89PNG\0\0").unwrap();
    let port = server.port.to_string();

    // the first password is wrong; the dialog asks again
    r.wb.update(cx, |w, cx| w.show_remote(cx));
    r.click(cx, "remote-connect");
    r.dialog(cx, "Connect to Server", &[("name", "Box"), ("host", "127.0.0.1"), ("port", &port), ("user", "me"), ("secret", "wr0ng-pass"), ("path", "/")], true);
    r.dialog(cx, "Password for sftp://me@127.0.0.1", &[("secret", PASSWORD), ("remember", "true")], true);
    wait_names(&r, cx, 0, &["src", "latin.txt", "logo.bin"]);
    assert_eq!(r.asked.lock().unwrap().len(), 1, "the unknown host key was confirmed once");
    r.read(cx, |w, _| assert_eq!((w.state.side_view, w.features.remote.model.sites.len(), w.features.remote.model.connecting.clone()), (SideView::Remote, 1, None)));
    let key = tm_remote::secrets::key("sftp", "me", "127.0.0.1", server.port, "password");
    assert_eq!(tm_remote::secrets::SecretStore::get(&*keys, &key).as_deref(), Some(PASSWORD));
    assert!(r.files_with("wr0ng-pass").is_empty());

    // open, edit and save a file; its line ending is kept
    r.click(cx, "remote-/src");
    wait_names(&r, cx, 0, &["src", "main.rs", "latin.txt", "logo.bin"]);
    r.click(cx, "remote-/src/main.rs");
    r.wait(cx, "remote file open", |w, _| w.state.doc().is_some());
    r.read(cx, |w, _| {
        let d = &w.state.doc().unwrap().doc;
        assert_eq!((d.title().as_str(), d.language, d.eol), ("main.rs", crate::syntax::Language::Rust, "CRLF"));
    });
    cx.simulate_keystrokes("ctrl-end");
    cx.simulate_input("// é");
    cx.simulate_keystrokes("ctrl-s");
    r.wait(cx, "saved", |w, _| !w.state.doc().unwrap().doc.is_dirty());
    assert_eq!(std::fs::read(server.root.join("src").join("main.rs")).unwrap(), "fn main() {}\r\n// é".as_bytes());
    let conn = conn_id(&r, cx);
    r.wb.update(cx, |w, cx| w.open_remote(conn, "/src/main.rs".into(), cx));
    cx.run_until_parked();
    r.read(cx, |w, _| assert_eq!(w.state.docs.len(), 1, "an open remote file is focused, not opened twice"));

    // save as another remote path
    cx.simulate_keystrokes("ctrl-shift-s");
    r.dialog(cx, "Save on 127.0.0.1", &[("path", "/src/copy.py")], true);
    r.wait(cx, "renamed tab", |w, _| w.state.doc().unwrap().doc.title() == "copy.py");
    assert!(server.root.join("src").join("copy.py").is_file());
    // rows move when the new file appears; click only after that
    wait_names(&r, cx, 0, &["src", "copy.py", "main.rs", "latin.txt", "logo.bin"]);

    // binary files do not open; other encodings open but are never written back
    r.click(cx, "remote-/logo.bin");
    r.wait(cx, "binary refused", |w, _| w.state.status.as_ref().is_some_and(|s| s.0.contains("binary")));
    r.click(cx, "remote-/latin.txt");
    r.wait(cx, "latin file", |w, _| w.state.docs.len() == 2);
    cx.simulate_input("x");
    r.read(cx, |w, _| assert_eq!(w.state.doc().unwrap().doc.model.text(), "café\n", "locked"));
    cx.simulate_keystrokes("ctrl-s");
    assert!(r.status(cx).contains("read-only"));
    assert_eq!(std::fs::read(server.root.join("latin.txt")).unwrap(), b"caf\xE9\n");

    // create, rename and delete
    r.wb.update(cx, |w, cx| w.remote_new_entry(conn, "/".into(), true, cx));
    r.dialog(cx, "New Folder", &[("name", "docs")], true);
    r.wb.update(cx, |w, cx| w.remote_new_entry(conn, "/".into(), false, cx));
    r.dialog(cx, "New File", &[("name", "todo.md")], true);
    r.wait(cx, "new file open", |w, _| w.state.doc().unwrap().doc.title() == "todo.md");
    wait_names(&r, cx, 0, &["docs", "src", "copy.py", "main.rs", "latin.txt", "logo.bin", "todo.md"]);
    r.wb.update(cx, |w, cx| w.remote_new_entry(conn, "/".into(), false, cx));
    r.dialog(cx, "New File", &[("name", "latin.txt")], true);
    r.wait(cx, "existing file kept", |w, _| w.state.status.as_ref().is_some_and(|s| s.0.contains("already exists")));
    let e = entry(&r, cx, "todo.md");
    r.wb.update(cx, |w, cx| w.remote_rename(conn, e, cx));
    r.dialog(cx, "Rename todo.md", &[("name", "done.md")], true);
    r.wait(cx, "tab follows", |w, _| w.state.doc().unwrap().doc.title() == "done.md");
    super::super::testkit::wait_for(cx, "renamed in the tree", |cx| names(&r, cx, 0).contains(&"done.md".to_string()));
    let e = entry(&r, cx, "done.md");
    r.wb.update(cx, |w, cx| w.remote_delete(conn, e, cx));
    r.dialog(cx, "Delete /done.md", &[], true);
    super::super::testkit::wait_for(cx, "deleted", |_| !server.root.join("done.md").exists());

    // an SSH terminal in the terminal panel
    r.wb.update(cx, |w, cx| w.remote_shell(conn, cx));
    let screen = |w: &super::Workbench, app: &gpui::App| w.terminal.read(app).panel.active_tab().map(|t| t.term.all_text()).unwrap_or_default();
    r.wait(cx, "prompt", |w, app| screen(w, app).contains('$'));
    r.wb.update(cx, |w, cx| w.terminal.update(cx, |t, cx| t.input(b"hi".to_vec(), cx)));
    r.wait(cx, "echo", |w, app| screen(w, app).contains("echo:hi"));
    r.read(cx, |w, app| assert_eq!(w.terminal.read(app).panel.tabs[0].label(0), "1: me@127.0.0.1"));
    r.wb.update(cx, |w, cx| w.terminal.update(cx, |t, cx| t.input(b"exit".to_vec(), cx)));
    r.wait(cx, "shell ended", |w, app| w.terminal.read(app).panel.tabs[0].exited && screen(w, app).contains("code 7"));

    // disconnecting keeps the tabs; they save again after connecting to the same account
    r.wb.update(cx, |w, cx| {
        w.state.activate(0);
        cx.notify();
    });
    cx.simulate_input("#");
    r.click(cx, &format!("conn-close-{conn}"));
    r.dialog(cx, "Disconnect from me@127.0.0.1", &[], true);
    r.wait(cx, "disconnected", |w, _| w.features.remote.model.conns.is_empty());
    r.wb.update(cx, |w, cx| {
        w.state.activate(0);
        cx.notify();
    });
    cx.simulate_input("#");
    cx.simulate_keystrokes("ctrl-s");
    r.wait(cx, "save refused", |w, _| w.state.status.as_ref().is_some_and(|s| s.0.contains("Not connected")));
    r.read(cx, |w, _| assert!(w.state.doc().unwrap().doc.is_dirty(), "a refused save must not mark the text as saved"));
    r.click(cx, "site-connect-0");
    r.wait(cx, "connected with the remembered password", |w, _| w.features.remote.model.conns.len() == 1);
    cx.simulate_keystrokes("ctrl-s");
    r.wait(cx, "saved after reconnecting", |w, _| !w.state.doc().unwrap().doc.is_dirty());

    r.click(cx, "site-delete-0");
    r.dialog(cx, "Delete the saved site Box?", &[], true);
    r.wait(cx, "site gone", |w, _| w.features.remote.model.sites.is_empty());
    assert_eq!(tm_remote::secrets::SecretStore::get(&*keys, &key), None);
}

#[gpui::test]
fn ftp_connects_and_failures_are_reported(cx: &mut TestAppContext) {
    let (r, cx) = rig(cx, "native-ftp", json!({}), Mocks::new());
    let server = r.services.runtime().block_on(start_ftp(false, None));
    std::fs::write(server.root.join("notes.txt"), "hello\n").unwrap();
    let port = server.port.to_string();
    r.wb.update(cx, |w, cx| {
        w.show_remote(cx);
        w.remote_new_connection(false, cx);
    });
    r.dialog(cx, "Connect to Server", &[("kind", "ftp"), ("host", "127.0.0.1"), ("port", &port), ("user", "me"), ("secret", PASSWORD), ("save", "false")], true);
    wait_names(&r, cx, 0, &["notes.txt"]);
    r.click(cx, "remote-/notes.txt");
    r.wait(cx, "open", |w, _| w.state.doc().is_some_and(|d| d.doc.model.text() == "hello\n"));
    cx.simulate_input("oh ");
    cx.simulate_keystrokes("ctrl-s");
    r.wait(cx, "saved", |w, _| !w.state.doc().unwrap().doc.is_dirty());
    assert_eq!(std::fs::read_to_string(server.root.join("notes.txt")).unwrap(), "oh hello\n");
    r.read(cx, |w, _| assert!(w.features.remote.model.sites.is_empty()));

    // closing a changed remote tab with "Save" must not lose the change: it reaches the server or the tab stays
    cx.simulate_input("more ");
    cx.simulate_keystrokes("ctrl-w");
    super::super::testkit::answer(cx, "Save");
    r.wait(cx, "save on close settled", |w, _| w.state.docs.is_empty() || w.state.status.as_ref().is_some_and(|s| s.1));
    let kept = r.read(cx, |w, _| w.state.doc().is_some_and(|d| d.doc.is_dirty() && d.doc.model.text() == "oh more hello\n"));
    assert!(kept || std::fs::read_to_string(server.root.join("notes.txt")).unwrap() == "oh more hello\n");
    assert!(!std::path::Path::new("ftp:").exists());

    // FTP has no shell: the error is shown in the terminal panel
    let conn = conn_id(&r, cx);
    r.wb.update(cx, |w, cx| w.remote_shell(conn, cx));
    r.wait(cx, "no shell over FTP", |w, app| w.terminal.read(app).error.as_ref().is_some_and(|e| e.contains("FTP has no shell")));

    // a server that is not there
    let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port().to_string();
    r.wb.update(cx, |w, cx| w.remote_new_connection(false, cx));
    r.dialog(cx, "Connect to Server", &[("host", "127.0.0.1"), ("port", &closed), ("user", "me"), ("secret", "pw"), ("save", "false")], true);
    r.wait(cx, "refused", |w, _| w.state.status.as_ref().is_some_and(|s| s.1 && s.0.contains("Cannot connect to 127.0.0.1")));
    r.read(cx, |w, _| assert!(w.features.remote.model.connecting.is_none()));

    // cancelling the password question gives up quietly
    r.wb.update(cx, |w, cx| w.remote_new_connection(false, cx));
    r.dialog(cx, "Connect to Server", &[("kind", "ftp"), ("host", "127.0.0.1"), ("port", &port), ("user", "someone"), ("save", "false")], true);
    r.dialog(cx, "Password for", &[], false);
    r.wait(cx, "gave up", |w, _| w.features.remote.model.connecting.is_none());
    r.read(cx, |w, _| assert_eq!(w.features.remote.model.conns.len(), 1));
}

#[gpui::test]
fn container_terminals_and_the_reason_when_there_are_none(cx: &mut TestAppContext) {
    let mut mocks = Mocks::new();
    let engines = std::sync::Mutex::new(vec![json!({ "containers": [{ "engine": "docker", "id": "abc", "name": "web", "image": "nginx", "status": "Up" }], "errors": [], "engines": ["docker"] }), json!({ "containers": [], "errors": [], "engines": [] })]);
    mocks.fake("remote:containers", move |_| Some(Ok(engines.lock().unwrap().pop().unwrap())));
    mocks.fake("remote:containerShell", |a| Some(if a[0]["id"] == "abc" && a[0]["engine"] == "docker" { Ok(json!({ "id": 77, "title": "docker: web" })) } else { Err("wrong container".into()) }));
    let (r, cx) = rig(cx, "native-containers", json!({}), mocks);
    r.wb.update(cx, |w, cx| w.remote_attach_container(cx));
    r.wait(cx, "reason", |w, _| w.state.status.as_ref().is_some_and(|s| s.0.contains("Neither Docker nor Podman")));
    r.wb.update(cx, |w, cx| w.remote_attach_container(cx));
    r.dialog(cx, "Container", &[("container", "0")], true);
    r.wait(cx, "terminal tab", |w, app| w.terminal.read(app).panel.active_tab().is_some_and(|t| t.shell == "docker: web"));
    tm_core::Host::emit(r.services.host(), "remote:data", json!({ "id": 77, "data": "root@web:/# " }));
    r.wait(cx, "container output", |w, app| w.terminal.read(app).panel.active_tab().unwrap().term.all_text().contains("root@web"));
}
