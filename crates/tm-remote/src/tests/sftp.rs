use super::servers::{start_ssh, SshOpts, PASSWORD};
use super::*;
use crate::secrets::SecretStore;
use russh::keys::ssh_key::LineEnding;

fn opts(port: u16, auth: Value) -> Value {
    json!({"kind": "sftp", "host": "127.0.0.1", "port": port, "user": "me", "auth": auth})
}

async fn connected(t: &T, port: u16) -> u64 {
    t.answer(&[0]);
    let c = t.call("remote:connect", vec![opts(port, json!({"password": PASSWORD}))]).await.unwrap();
    c["id"].as_u64().unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn host_key_is_confirmed_once_and_remembered() {
    let s = start_ssh(SshOpts::default()).await;
    let t = T::new("sftp-hk");
    t.answer(&[1]);
    let e = t.call("remote:connect", vec![opts(s.port, json!({"password": PASSWORD}))]).await.unwrap_err();
    assert!(e.starts_with("[hostkey-rejected]"), "{e}");
    let asked = t.events("test:ask");
    assert!(asked[0]["detail"].as_str().unwrap().contains(&crate::hostkeys::fingerprint(&s.host_key)));

    t.answer(&[0]);
    let c = t.call("remote:connect", vec![opts(s.port, json!({"password": PASSWORD}))]).await.unwrap();
    assert_eq!((c["kind"].as_str(), c["home"].as_str(), c["user"].as_str()), (Some("sftp"), Some("/"), Some("me")));
    assert_eq!(t.asked(), 2);
    let known = std::fs::read_to_string(crate::hostkeys::own_file(&t.host.user_data())).unwrap();
    assert!(known.contains(&format!("[127.0.0.1]:{}", s.port)));

    // Known now: connecting again does not ask (an unexpected question would be answered "Cancel").
    t.call("remote:connect", vec![opts(s.port, json!({"password": PASSWORD}))]).await.unwrap();
    assert_eq!(t.asked(), 2);
    let all = t.call("remote:connections", vec![]).await.unwrap();
    assert!(all.as_array().unwrap().iter().any(|x| x["id"] == c["id"]));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn changed_host_key_is_refused() {
    let s = start_ssh(SshOpts::default()).await;
    let t = T::new("sftp-changed");
    let other = russh::keys::PrivateKey::random(&mut rand::rng(), russh::keys::Algorithm::Ed25519).unwrap();
    crate::hostkeys::learn("127.0.0.1", s.port, other.public_key(), &t.host.user_data()).unwrap();
    let e = t.call("remote:connect", vec![opts(s.port, json!({"password": PASSWORD}))]).await.unwrap_err();
    assert!(e.starts_with("[hostkey-changed]") && e.contains("known_hosts"), "{e}");
    assert_eq!(t.asked(), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn file_operations_round_trip() {
    let s = start_ssh(SshOpts::default()).await;
    let t = T::new("sftp-ops");
    let id = connected(&t, s.port).await;
    std::fs::create_dir(s.root.join("Zdir")).unwrap();
    std::fs::write(s.root.join("a.txt"), "old").unwrap();

    let list = t.call("remote:list", vec![json!(id), json!("/")]).await.unwrap();
    let names: Vec<_> = list.as_array().unwrap().iter().map(|e| (e["name"].as_str().unwrap().to_string(), e["type"].as_str().unwrap().to_string())).collect();
    assert_eq!(names, vec![("Zdir".into(), "dir".into()), ("a.txt".into(), "file".into())]);
    assert_eq!(list[1]["path"], "/a.txt");
    assert_eq!(list[1]["size"], 3);

    assert_eq!(unbytes(&t.call("remote:read", vec![json!(id), json!("/a.txt")]).await.unwrap()), b"old");
    let data: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
    assert_eq!(t.call("remote:write", vec![json!(id), json!("/a.txt"), b(&data)]).await.unwrap(), json!(true));
    assert_eq!(std::fs::read(s.root.join("a.txt")).unwrap(), data);
    assert_eq!(unbytes(&t.call("remote:read", vec![json!(id), json!("/a.txt")]).await.unwrap()), data);
    let leftovers: Vec<_> = std::fs::read_dir(&s.root).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().contains(".tm-")).collect();
    assert!(leftovers.is_empty(), "temporary file left behind");

    t.call("remote:write", vec![json!(id), json!("/Zdir/new.txt"), b(b"n")]).await.unwrap();
    let st = t.call("remote:stat", vec![json!(id), json!("/Zdir/new.txt")]).await.unwrap();
    assert_eq!((st["type"].as_str(), st["size"].as_u64(), st["name"].as_str()), (Some("file"), Some(1), Some("new.txt")));
    assert!(st["mtime"].as_u64().unwrap() > 1_600_000_000_000);
    assert_eq!(t.call("remote:stat", vec![json!(id), json!("/nope")]).await.unwrap(), Value::Null);

    t.call("remote:mkdir", vec![json!(id), json!("/Zdir/sub")]).await.unwrap();
    assert!(s.root.join("Zdir/sub").is_dir());
    t.call("remote:rename", vec![json!(id), json!("/Zdir/new.txt"), json!("/Zdir/sub/moved.txt")]).await.unwrap();
    assert!(s.root.join("Zdir/sub/moved.txt").is_file());
    let e = t.call("remote:delete", vec![json!(id), json!("/Zdir/sub")]).await.unwrap_err();
    assert!(!e.is_empty());
    t.call("remote:delete", vec![json!(id), json!("/Zdir/sub/moved.txt")]).await.unwrap();
    t.call("remote:delete", vec![json!(id), json!("/Zdir/sub")]).await.unwrap();
    assert!(!s.root.join("Zdir/sub").exists());
    assert_eq!(t.call("remote:delete", vec![json!(id), json!("/gone")]).await.unwrap_err(), "No such file or folder");
    assert_eq!(t.call("remote:read", vec![json!(id), json!("/gone")]).await.unwrap_err(), "No such file or folder");
    assert!(t.call("remote:list", vec![json!(id), json!("/gone")]).await.is_err());
    assert!(t.call("remote:write", vec![json!(id), json!("/Zdir"), b(b"x")]).await.unwrap_err().contains("is a folder"));

    assert_eq!(t.call("remote:disconnect", vec![json!(id)]).await.unwrap(), json!(true));
    assert_eq!(t.call("remote:disconnect", vec![json!(id)]).await.unwrap(), json!(false));
    assert!(t.call("remote:list", vec![json!(id), json!("/")]).await.unwrap_err().contains("Not connected"));
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn save_keeps_permissions_and_symlinks() {
    use std::os::unix::fs::PermissionsExt;
    let s = start_ssh(SshOpts::default()).await;
    let t = T::new("sftp-perm");
    let id = connected(&t, s.port).await;
    std::fs::write(s.root.join("run.sh"), "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(s.root.join("run.sh"), std::fs::Permissions::from_mode(0o750)).unwrap();
    t.call("remote:write", vec![json!(id), json!("/run.sh"), b(b"#!/bin/sh\necho hi\n")]).await.unwrap();
    assert_eq!(std::fs::metadata(s.root.join("run.sh")).unwrap().permissions().mode() & 0o777, 0o750);

    std::fs::write(s.root.join("target.txt"), "t").unwrap();
    std::os::unix::fs::symlink(s.root.join("target.txt"), s.root.join("link.txt")).unwrap();
    std::os::unix::fs::symlink(s.root.join("Missing"), s.root.join("dangling")).unwrap();
    std::fs::create_dir(s.root.join("realdir")).unwrap();
    std::os::unix::fs::symlink(s.root.join("realdir"), s.root.join("dirlink")).unwrap();
    t.call("remote:write", vec![json!(id), json!("/link.txt"), b(b"through")]).await.unwrap();
    assert!(std::fs::symlink_metadata(s.root.join("link.txt")).unwrap().file_type().is_symlink());
    assert_eq!(std::fs::read_to_string(s.root.join("target.txt")).unwrap(), "through");

    let list = t.call("remote:list", vec![json!(id), json!("/")]).await.unwrap();
    let find = |n: &str| list.as_array().unwrap().iter().find(|e| e["name"] == n).cloned().unwrap();
    assert_eq!((find("dirlink")["type"].as_str(), find("dirlink")["link"].as_bool()), (Some("dir"), Some(true)));
    assert_eq!(find("link.txt")["type"], "file");
    assert_eq!(find("dangling")["type"], "symlink");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn save_without_posix_rename_replaces_the_file() {
    let s = start_ssh(SshOpts { no_posix_rename: true, ..Default::default() }).await;
    let t = T::new("sftp-noposix");
    let id = connected(&t, s.port).await;
    std::fs::write(s.root.join("f.txt"), "one").unwrap();
    t.call("remote:write", vec![json!(id), json!("/f.txt"), b(b"two")]).await.unwrap();
    assert_eq!(std::fs::read_to_string(s.root.join("f.txt")).unwrap(), "two");
    t.call("remote:write", vec![json!(id), json!("/fresh.txt"), b(b"new")]).await.unwrap();
    assert_eq!(std::fs::read_to_string(s.root.join("fresh.txt")).unwrap(), "new");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn passwords_are_asked_remembered_and_forgotten() {
    let s = start_ssh(SshOpts::default()).await;
    let t = T::new("sftp-pw");
    let key = crate::secrets::key("sftp", "me", "127.0.0.1", s.port, "password");
    t.answer(&[0]);
    let e = t.call("remote:connect", vec![opts(s.port, json!({}))]).await.unwrap_err();
    assert!(e.starts_with("[needs-password]"), "{e}");
    let e = t.call("remote:connect", vec![opts(s.port, json!({"password": "wrong"}))]).await.unwrap_err();
    assert!(e.starts_with("[auth-failed]"), "{e}");
    assert_eq!(t.ctx.persistent.get(&key), None);

    t.call("remote:connect", vec![opts(s.port, json!({"password": PASSWORD}))]).await.unwrap();
    assert_eq!((t.ctx.session.get(&key).as_deref(), t.ctx.persistent.get(&key)), (Some(PASSWORD), None), "not remembered unless asked");
    t.call("remote:connect", vec![opts(s.port, json!({}))]).await.unwrap();
    t.call("remote:connect", vec![opts(s.port, json!({"password": PASSWORD, "remember": true}))]).await.unwrap();
    assert_eq!(t.ctx.persistent.get(&key).as_deref(), Some(PASSWORD));

    // A remembered password that stopped working is dropped, so the next attempt asks again.
    t.ctx.session.set(&key, "stale").unwrap();
    t.ctx.persistent.set(&key, "stale").unwrap();
    assert!(t.call("remote:connect", vec![opts(s.port, json!({}))]).await.unwrap_err().starts_with("[auth-failed]"));
    assert_eq!((t.ctx.session.get(&key), t.ctx.persistent.get(&key)), (None, None));

    t.call("remote:connect", vec![opts(s.port, json!({"password": PASSWORD, "remember": false}))]).await.unwrap();
    assert_eq!(t.ctx.persistent.get(&key), None);
    let file = std::fs::read_to_string(crate::hostkeys::own_file(&t.host.user_data())).unwrap();
    assert!(!file.contains(PASSWORD));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn keyboard_interactive_password() {
    let s = start_ssh(SshOpts { kbd_only: true, ..Default::default() }).await;
    let t = T::new("sftp-kbd");
    t.answer(&[0]);
    t.call("remote:connect", vec![opts(s.port, json!({"password": PASSWORD}))]).await.unwrap();
    assert!(t.call("remote:connect", vec![opts(s.port, json!({"password": "nope"}))]).await.unwrap_err().starts_with("[auth-failed]"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn private_key_with_and_without_passphrase() {
    let s = start_ssh(SshOpts::default()).await;
    let t = T::new("sftp-key");
    let dir = temp_dir("keys");
    let (plain, locked) = (dir.join("id_plain"), dir.join("id_locked"));
    std::fs::write(&plain, s.user_key.to_openssh(LineEnding::LF).unwrap().as_bytes()).unwrap();
    std::fs::write(&locked, s.user_key.encrypt(&mut rand::rng(), "sesame").unwrap().to_openssh(LineEnding::LF).unwrap().as_bytes()).unwrap();
    let pp_key = crate::secrets::key("sftp", "me", "127.0.0.1", s.port, "passphrase");

    t.answer(&[0]);
    t.call("remote:connect", vec![opts(s.port, json!({"type": "key", "keyPath": plain}))]).await.unwrap();
    let e = t.call("remote:connect", vec![opts(s.port, json!({"keyPath": locked}))]).await.unwrap_err();
    assert!(e.starts_with("[needs-passphrase]"), "{e}");
    let e = t.call("remote:connect", vec![opts(s.port, json!({"keyPath": locked, "passphrase": "bad"}))]).await.unwrap_err();
    assert!(e.starts_with("[bad-passphrase]"), "{e}");
    t.call("remote:connect", vec![opts(s.port, json!({"keyPath": locked, "passphrase": "sesame", "remember": true}))]).await.unwrap();
    assert_eq!(t.ctx.persistent.get(&pp_key).as_deref(), Some("sesame"));
    t.call("remote:connect", vec![opts(s.port, json!({"keyPath": locked}))]).await.unwrap();

    let wrong = dir.join("id_other");
    let other = russh::keys::PrivateKey::random(&mut rand::rng(), russh::keys::Algorithm::Ed25519).unwrap();
    std::fs::write(&wrong, other.to_openssh(LineEnding::LF).unwrap().as_bytes()).unwrap();
    assert!(t.call("remote:connect", vec![opts(s.port, json!({"keyPath": wrong}))]).await.unwrap_err().starts_with("[auth-failed]"));
    assert!(t.call("remote:connect", vec![opts(s.port, json!({"keyPath": dir.join("missing")}))]).await.unwrap_err().contains("Cannot read the key file"));

    // No key path: the usual ~/.ssh names are tried.
    let e = t.call("remote:connect", vec![opts(s.port, json!({"type": "key"}))]).await.unwrap_err();
    assert!(e.contains("Choose a private key file"), "{e}");
    let ssh_dir = t.ctx.home.as_ref().unwrap().join(".ssh");
    std::fs::create_dir_all(&ssh_dir).unwrap();
    std::fs::copy(&plain, ssh_dir.join("id_ed25519")).unwrap();
    t.call("remote:connect", vec![opts(s.port, json!({"type": "key"}))]).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ssh_terminal_streams_resizes_and_exits() {
    let s = start_ssh(SshOpts::default()).await;
    let t = T::new("sftp-shell");
    let conn = connected(&t, s.port).await;
    let sh = t.call("remote:shell", vec![json!(conn), json!({"cols": 100, "rows": 30})]).await.unwrap();
    assert_eq!(sh["title"], "me@127.0.0.1");
    let id = sh["id"].as_u64().unwrap();
    until("prompt", || t.output(id).contains("$ ")).await;
    until("pty request", || s.log.lock().unwrap().contains(&"pty 100x30".to_string())).await;

    assert_eq!(t.call("remote:shellWrite", vec![json!(id), json!("héllo")]).await.unwrap(), json!(true));
    until("echo", || t.output(id).contains("echo:héllo")).await;
    assert_eq!(t.call("remote:shellResize", vec![json!(id), json!(120), json!(40)]).await.unwrap(), json!(true));
    until("resize", || s.log.lock().unwrap().contains(&"resize 120x40".to_string())).await;
    assert_eq!(t.call("remote:shellAck", vec![json!(id), json!(10)]).await.unwrap(), json!(true));

    t.call("remote:shellWrite", vec![json!(id), json!("exit\n")]).await.unwrap();
    until("exit event", || t.exit_of(id).is_some()).await;
    assert_eq!(t.exit_of(id).unwrap()["code"], 7);
    assert!(t.output(id).contains("bye"));
    assert_eq!(t.call("remote:shellWrite", vec![json!(id), json!("x")]).await.unwrap(), json!(false));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn killing_a_shell_and_disconnecting_end_shells() {
    let s = start_ssh(SshOpts::default()).await;
    let t = T::new("sftp-kill");
    let conn = connected(&t, s.port).await;
    let a = t.call("remote:shell", vec![json!(conn), json!({})]).await.unwrap()["id"].as_u64().unwrap();
    until("pty request", || s.log.lock().unwrap().contains(&"pty 80x24".to_string())).await;
    assert_eq!(t.call("remote:shellKill", vec![json!(a)]).await.unwrap(), json!(true));
    until("kill exit", || t.exit_of(a).is_some()).await;
    assert_eq!(t.exit_of(a).unwrap()["code"], Value::Null);

    let b2 = t.call("remote:shell", vec![json!(conn), json!({"cols": null})]).await.unwrap()["id"].as_u64().unwrap();
    until("prompt", || t.output(b2).contains("$ ")).await;
    t.call("remote:disconnect", vec![json!(conn)]).await.unwrap();
    until("disconnect exit", || t.exit_of(b2).is_some()).await;
    assert!(t.call("remote:shell", vec![json!(conn), json!({})]).await.unwrap_err().contains("Not connected"));
    assert!(t.call("remote:shell", vec![json!(conn), json!({"cols": 0})]).await.is_err());
}
