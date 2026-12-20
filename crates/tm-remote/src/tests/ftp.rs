use super::servers::{start_ftp, PASSWORD};
use super::*;
use crate::secrets::SecretStore;

fn opts(kind: &str, port: u16, user: &str, auth: Value) -> Value {
    json!({"kind": kind, "host": "127.0.0.1", "port": port, "user": user, "auth": auth})
}

async fn exercise(t: &T, id: u64, root: &std::path::Path) {
    std::fs::create_dir(root.join("docs")).unwrap();
    std::fs::write(root.join("readme.txt"), "hello").unwrap();
    let list = t.call("remote:list", vec![json!(id), json!("/")]).await.unwrap();
    let names: Vec<_> = list.as_array().unwrap().iter().map(|e| format!("{}:{}", e["name"].as_str().unwrap(), e["type"].as_str().unwrap())).collect();
    assert_eq!(names, vec!["docs:dir", "readme.txt:file"]);
    assert_eq!(list[1]["size"], 5);
    assert_eq!(unbytes(&t.call("remote:read", vec![json!(id), json!("/readme.txt")]).await.unwrap()), b"hello");

    // Binary transfer: line endings and high bytes come back unchanged.
    let data: Vec<u8> = b"line1\nline2\r\n\xff\x00end".iter().copied().cycle().take(100_000).collect();
    t.call("remote:write", vec![json!(id), json!("/readme.txt"), b(&data)]).await.unwrap();
    assert_eq!(std::fs::read(root.join("readme.txt")).unwrap(), data);
    assert_eq!(unbytes(&t.call("remote:read", vec![json!(id), json!("/readme.txt")]).await.unwrap()), data);
    assert!(!std::fs::read_dir(root).unwrap().flatten().any(|e| e.file_name().to_string_lossy().contains(".tm-")), "temporary file left behind");

    t.call("remote:write", vec![json!(id), json!("/docs/new file.txt"), b(b"n")]).await.unwrap();
    let st = t.call("remote:stat", vec![json!(id), json!("/docs/new file.txt")]).await.unwrap();
    assert_eq!((st["type"].as_str(), st["size"].as_u64(), st["path"].as_str()), (Some("file"), Some(1), Some("/docs/new file.txt")));
    assert_eq!(t.call("remote:stat", vec![json!(id), json!("/docs/missing")]).await.unwrap(), Value::Null);
    assert_eq!(t.call("remote:stat", vec![json!(id), json!("/")]).await.unwrap()["type"], "dir");
    assert_eq!(t.call("remote:stat", vec![json!(id), json!("/docs")]).await.unwrap()["type"], "dir");

    t.call("remote:mkdir", vec![json!(id), json!("/docs/sub")]).await.unwrap();
    assert!(root.join("docs/sub").is_dir());
    t.call("remote:rename", vec![json!(id), json!("/docs/new file.txt"), json!("/docs/sub/renamed.txt")]).await.unwrap();
    assert!(root.join("docs/sub/renamed.txt").is_file());
    let sub = t.call("remote:list", vec![json!(id), json!("/docs/sub")]).await.unwrap();
    assert_eq!(sub[0]["path"], "/docs/sub/renamed.txt");
    t.call("remote:delete", vec![json!(id), json!("/docs/sub/renamed.txt")]).await.unwrap();
    t.call("remote:delete", vec![json!(id), json!("/docs/sub")]).await.unwrap();
    assert!(!root.join("docs/sub").exists());
    assert!(t.call("remote:read", vec![json!(id), json!("/nope.txt")]).await.is_err());
    assert!(t.call("remote:rename", vec![json!(id), json!("/nope.txt"), json!("/x.txt")]).await.is_err());
    assert!(t.call("remote:mkdir", vec![json!(id), json!("/docs")]).await.is_err());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn plain_ftp_file_operations() {
    let s = start_ftp(false, None).await;
    let t = T::new("ftp-ops");
    let c = t.call("remote:connect", vec![opts("ftp", s.port, "me", json!({"password": PASSWORD}))]).await.unwrap();
    assert_eq!((c["kind"].as_str(), c["home"].as_str()), (Some("ftp"), Some("/")));
    let id = c["id"].as_u64().unwrap();
    exercise(&t, id, &s.root).await;
    let e = t.call("remote:shell", vec![json!(id), json!({})]).await.unwrap_err();
    assert!(e.contains("FTP has no shell"));
    assert_eq!(t.call("remote:disconnect", vec![json!(id)]).await.unwrap(), json!(true));
    assert_eq!(t.asked(), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ftp_passwords_and_anonymous_login() {
    let s = start_ftp(false, None).await;
    let t = T::new("ftp-pw");
    let key = crate::secrets::key("ftp", "me", "127.0.0.1", s.port, "password");
    assert!(t.call("remote:connect", vec![opts("ftp", s.port, "me", json!({}))]).await.unwrap_err().starts_with("[needs-password]"));
    let e = t.call("remote:connect", vec![opts("ftp", s.port, "me", json!({"password": "bad"}))]).await.unwrap_err();
    assert!(e.starts_with("[auth-failed]"), "{e}");
    t.call("remote:connect", vec![opts("ftp", s.port, "me", json!({"password": PASSWORD, "remember": true}))]).await.unwrap();
    assert_eq!(t.ctx.persistent.get(&key).as_deref(), Some(PASSWORD));
    t.call("remote:connect", vec![opts("ftp", s.port, "me", json!(null))]).await.unwrap();
    t.ctx.session.set(&key, "stale").unwrap();
    assert!(t.call("remote:connect", vec![opts("ftp", s.port, "me", json!({}))]).await.unwrap_err().starts_with("[auth-failed]"));
    assert_eq!((t.ctx.session.get(&key), t.ctx.persistent.get(&key)), (None, None));
    assert!(t.call("remote:connect", vec![opts("ftp", s.port, "me", json!({"password": "pw\r\nDELE x"}))]).await.unwrap_err().contains("line break"));
    // No user name: anonymous login.
    t.call("remote:connect", vec![opts("ftp", s.port, "", json!({}))]).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ftps_self_signed_certificate_is_confirmed_and_pinned() {
    let s = start_ftp(true, None).await;
    let t = T::new("ftps");
    t.answer(&[1]);
    let e = t.call("remote:connect", vec![opts("ftps", s.port, "me", json!({"password": PASSWORD}))]).await.unwrap_err();
    assert!(e.starts_with("[cert-rejected]"), "{e}");
    let detail = t.events("test:ask")[0]["detail"].as_str().unwrap().to_string();
    assert!(detail.contains("SHA-256 fingerprint"), "{detail}");

    t.answer(&[0]);
    let id = t.call("remote:connect", vec![opts("ftps", s.port, "me", json!({"password": PASSWORD}))]).await.unwrap()["id"].as_u64().unwrap();
    assert_eq!(t.asked(), 2);
    assert!(crate::tls::pinned(&t.host.user_data(), "127.0.0.1", s.port).is_some());
    exercise(&t, id, &s.root).await;
    t.call("remote:connect", vec![opts("ftps", s.port, "me", json!({"password": PASSWORD}))]).await.unwrap();
    assert_eq!(t.asked(), 2, "a pinned certificate is not asked about again");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ftps_against_a_plain_server_fails_clearly() {
    let s = start_ftp(false, None).await;
    let t = T::new("ftps-plain");
    let e = t.call("remote:connect", vec![opts("ftps", s.port, "me", json!({"password": PASSWORD}))]).await.unwrap_err();
    assert!(e.contains("did not accept a secure connection"), "{e}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ftp_reconnects_after_the_server_drops_an_idle_session() {
    let s = start_ftp(false, Some(1)).await;
    let t = T::new("ftp-idle");
    let id = t.call("remote:connect", vec![opts("ftp", s.port, "me", json!({"password": PASSWORD}))]).await.unwrap()["id"].as_u64().unwrap();
    std::fs::write(s.root.join("x.txt"), "x").unwrap();
    tokio::time::sleep(Duration::from_millis(2500)).await;
    let list = t.call("remote:list", vec![json!(id), json!("/")]).await.unwrap();
    assert_eq!(list[0]["name"], "x.txt");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn connection_failures_are_readable() {
    let t = T::new("ftp-refused");
    let port = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    let e = t.call("remote:connect", vec![opts("ftp", port, "", json!({}))]).await.unwrap_err();
    assert!(e.starts_with("Connection error"), "{e}");
    let e = t.call("remote:connect", vec![opts("sftp", port, "me", json!({"password": "x"}))]).await.unwrap_err();
    assert!(e.starts_with("Cannot connect to 127.0.0.1"), "{e}");
}
