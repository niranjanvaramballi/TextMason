use super::*;
use crate::secrets::SecretStore;

#[tokio::test]
async fn foreign_channels_are_not_handled() {
    let t = T::new("chan-foreign");
    assert!(crate::handle(&t.host, "fs:read", &[]).await.is_none());
    assert!(handle_with(&t.host, &t.ctx, "remote:nope", &[]).await.is_none());
    let sites = crate::handle(&t.host, "remote:sites", &[]).await.unwrap().unwrap();
    assert_eq!(sites, json!([]));
}

#[tokio::test]
async fn bad_arguments_get_readable_errors() {
    let t = T::new("chan-bad");
    let e = t.call("remote:connect", vec![json!({"kind": "http", "host": "h"})]).await.unwrap_err();
    assert!(e.contains("Unknown connection type"));
    assert!(t.call("remote:connect", vec![json!("x")]).await.unwrap_err().starts_with("Bad connection options"));
    assert!(t.call("remote:connect", vec![json!({"kind": "sftp", "host": "a b"})]).await.unwrap_err().contains("valid host"));
    assert!(t.call("remote:connect", vec![json!({"kind": "sftp", "host": "h", "auth": {"password": "x"}})]).await.unwrap_err().contains("user name"));
    for ch in ["remote:list", "remote:stat", "remote:read", "remote:mkdir", "remote:delete"] {
        assert!(t.call(ch, vec![json!(999_999), json!("/x")]).await.unwrap_err().contains("Not connected"), "{ch}");
    }
    assert!(t.call("remote:list", vec![json!(999_999), json!(5)]).await.is_err());
    assert!(t.call("remote:write", vec![json!(999_999), json!("/x"), json!("text")]).await.is_err());
    assert!(t.call("remote:rename", vec![json!(999_999), json!("/a"), json!("/b")]).await.is_err());
    assert_eq!(t.call("remote:disconnect", vec![json!("x")]).await.unwrap(), json!(false));
    assert_eq!(t.call("remote:shellKill", vec![json!(999_999)]).await.unwrap(), json!(false));
    assert_eq!(t.call("remote:shellResize", vec![json!(999_999), json!(80), json!(24)]).await.unwrap(), json!(false));
    assert_eq!(t.call("remote:shellAck", vec![json!(999_999), json!(1)]).await.unwrap(), json!(false));
    assert!(t.call("remote:deleteSite", vec![json!(5)]).await.is_err());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn paths_are_validated_before_reaching_a_server() {
    let s = super::servers::start_ftp(false, None).await;
    let t = T::new("chan-paths");
    let id = t.call("remote:connect", vec![json!({"kind": "ftp", "host": "127.0.0.1", "port": s.port, "user": "me", "auth": {"password": super::servers::PASSWORD}})]).await.unwrap()["id"].clone();
    assert!(t.call("remote:read", vec![id.clone(), json!("/a\r\nDELE b")]).await.unwrap_err().contains("control characters"));
    assert!(t.call("remote:list", vec![id.clone(), json!("")]).await.unwrap_err().contains("empty"));
    assert!(t.call("remote:delete", vec![id.clone(), json!("/")]).await.unwrap_err().contains("root folder"));
    assert!(t.call("remote:mkdir", vec![id.clone(), json!("/")]).await.unwrap_err().contains("Invalid folder path"));
    assert!(t.call("remote:mkdir", vec![id.clone(), json!("/a/..")]).await.unwrap_err().contains("Invalid name"));
    assert!(t.call("remote:rename", vec![id.clone(), json!("/a"), json!("/")]).await.unwrap_err().contains("Invalid new path"));
    assert!(t.call("remote:write", vec![id.clone(), json!("/"), b(b"x")]).await.is_err());
}

#[tokio::test]
async fn saved_sites_never_store_secrets_and_deleting_forgets_them() {
    let t = T::new("chan-sites");
    let saved = t.call("remote:saveSite", vec![json!({"name": "Prod", "kind": "sftp", "host": "example.com", "port": 2222, "user": "deploy", "auth": "key", "keyPath": "/k/id", "password": "hunter2"})]).await.unwrap();
    let id = saved["id"].as_str().unwrap().to_string();
    assert_eq!((saved["name"].as_str(), saved["port"].as_u64(), saved["keyPath"].as_str()), (Some("Prod"), Some(2222), Some("/k/id")));
    let text = std::fs::read_to_string(t.host.user_data().join("User").join("remote-sites.json")).unwrap();
    assert!(!text.contains("hunter2"));
    assert_eq!(t.call("remote:sites", vec![]).await.unwrap()[0]["host"], "example.com");
    assert!(t.call("remote:saveSite", vec![json!({"kind": "gopher", "host": "h"})]).await.unwrap_err().contains("Unknown connection type"));

    let k = crate::secrets::key("sftp", "deploy", "example.com", 2222, "passphrase");
    t.ctx.persistent.set(&k, "pp").unwrap();
    t.ctx.session.set(&k, "pp").unwrap();
    assert_eq!(t.call("remote:deleteSite", vec![json!(id)]).await.unwrap(), json!(true));
    assert_eq!((t.ctx.persistent.get(&k), t.ctx.session.get(&k)), (None, None));
    assert_eq!(t.call("remote:deleteSite", vec![json!(id)]).await.unwrap(), json!(false));
    assert_eq!(t.call("remote:sites", vec![]).await.unwrap(), json!([]));
}

#[test]
fn entries_sort_folders_first_then_by_name() {
    let e = |n: &str, k: &'static str| crate::Entry { name: n.into(), path: format!("/{n}"), kind: k, size: 0, mtime: None, link: false };
    let mut v = vec![e("b", "file"), e("A", "file"), e("z", "dir"), e("C", "dir"), e("l", "symlink")];
    crate::sort_entries(&mut v);
    let names: Vec<_> = v.iter().map(|x| x.name.as_str()).collect();
    assert_eq!(names, vec!["C", "z", "A", "b", "l"]);
    assert_eq!(serde_json::to_value(&v[0]).unwrap()["type"], "dir");
}

#[test]
fn system_context_and_default_key_lookup() {
    let c = Ctx::system();
    assert_eq!(c.engines.len(), 2);
    assert!(c.timeout >= Duration::from_secs(5));
    assert_eq!(crate::default_key(None), None);
    let home = temp_dir("dk");
    assert_eq!(crate::default_key(Some(&home)), None);
    std::fs::create_dir_all(home.join(".ssh")).unwrap();
    std::fs::write(home.join(".ssh/id_rsa"), "k").unwrap();
    assert_eq!(crate::default_key(Some(&home)).unwrap(), home.join(".ssh/id_rsa"));
    std::fs::write(home.join(".ssh/id_ed25519"), "k").unwrap();
    assert_eq!(crate::default_key(Some(&home)).unwrap(), home.join(".ssh/id_ed25519"));
}
