use super::*;
use std::cell::Cell;
use tm_core::testing::{temp_dir, MockHost};

fn mk(p: &Path) -> PathBuf {
    fs::create_dir_all(p).unwrap();
    p.to_path_buf()
}

#[test]
fn request_asks_once_persists_covers_subfolders_and_revoke_removes() {
    let tmp = temp_dir("trust-a");
    let repo = mk(&tmp.join("Repo/sub")).parent().unwrap().to_path_buf();
    let file = tmp.join("trust.json");
    let t = Trust::new(file.clone());
    let asked = Cell::new(0);
    let answer = Cell::new(false);
    let dialog = |folder: &str, reason: &str| {
        asked.set(asked.get() + 1);
        assert_eq!(Path::new(folder), tm_core::testing::real_path(&repo), "the name as it is on disk");
        assert_eq!(reason, "run x");
        answer.get()
    };
    assert!(!t.request(&repo, "run x", dialog));
    assert!(!t.is_trusted(&repo));
    answer.set(true);
    assert!(t.request(&repo, "run x", dialog));
    assert!(t.request(&repo, "run x", dialog));
    assert_eq!(asked.get(), 2);
    assert!(t.is_trusted(&repo.join("sub")));
    let again = Trust::new(file);
    assert!(again.is_trusted(&repo));
    assert_eq!(again.list().len(), 1);
    assert!(again.revoke(&repo).unwrap());
    assert!(!again.is_trusted(&repo));
    assert!(!again.revoke(&tmp.join("nope")).unwrap());
}

#[test]
fn files_symlinks_missing_and_empty_paths_are_refused_or_resolved() {
    let tmp = temp_dir("trust-b");
    let repo = mk(&tmp.join("gone"));
    let t = Trust::new(tmp.join("t2.json"));
    assert!(t.request(&repo, "", |_, _| true));
    // trust reaches a folder through a link, and a folder trusted through a link is the folder itself
    tm_core::testing::link_dir(&repo, &tmp.join("alias"));
    assert!(t.is_trusted(&tmp.join("alias")));
    let other = mk(&tmp.join("other/sub")).parent().unwrap().to_path_buf();
    tm_core::testing::link_dir(&other, &tmp.join("way"));
    assert!(t.request(&tmp.join("way"), "", |name, _| Path::new(name) == tm_core::testing::real_path(&other)));
    assert!(t.is_trusted(&other) && t.is_trusted(&tmp.join("way/sub")));
    fs::write(tmp.join("f"), "x").unwrap();
    assert!(!t.request(&tmp.join("f"), "", |_, _| panic!("must not ask for a file")));
    assert!(!t.request(&tmp.join("missing"), "", |_, _| panic!("must not ask for a missing folder")));
    assert!(!t.is_trusted(Path::new("")));
}

#[test]
fn a_deleted_and_recreated_folder_is_not_trusted_unless_the_os_reuses_its_identity() {
    let tmp = temp_dir("trust-c");
    let repo = mk(&tmp.join("gone"));
    let t = Trust::new(tmp.join("t.json"));
    assert!(t.request(&repo, "", |_, _| true));
    let old = identify(&repo).unwrap();
    fs::remove_dir_all(&repo).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(20));
    fs::create_dir(&repo).unwrap();
    let now = identify(&repo).unwrap();
    assert_eq!(t.is_trusted(&repo), old == now);
}

#[test]
fn a_replaced_parent_no_longer_covers_its_subfolders() {
    let tmp = temp_dir("trust-d");
    let parent = mk(&tmp.join("p"));
    let t = Trust::new(tmp.join("t.json"));
    assert!(t.request(&parent, "", |_, _| true));
    let child = mk(&parent.join("c"));
    assert!(t.is_trusted(&child));
    // forge a list whose parent identity no longer matches (as if the folder had been swapped)
    let id = identify(&parent).unwrap();
    let forged = Entry { id: Identity { ino: "1".into(), ..id.clone() }, has_born: true, at: 0 };
    *t.cache.lock().unwrap() = Some(vec![forged]);
    assert!(!t.is_trusted(&child));
    // an entry without creation time matches any
    let loose = Entry { id, has_born: false, at: 0 };
    *t.cache.lock().unwrap() = Some(vec![loose]);
    assert!(t.is_trusted(&child));
}

#[test]
fn a_corrupt_trust_file_is_set_aside_not_silently_trusted_or_overwritten() {
    let tmp = temp_dir("trust-e");
    let file = tmp.join("bad.json");
    fs::write(&file, "{not json").unwrap();
    let t = Trust::with_clock(file.clone(), || 7);
    assert!(t.list().is_empty());
    assert!(tmp.join("bad.json.corrupt-7").exists());
    assert!(!file.exists());
    fs::write(tmp.join("arr.json"), r#"{"folders":5}"#).unwrap();
    assert!(Trust::new(tmp.join("arr.json")).list().is_empty());
    assert!(tmp.join("arr.json").exists());
    // entries that are not objects with the needed fields are dropped, numbers are accepted for the identity
    fs::write(tmp.join("mix.json"), r#"{"folders":[1,{"path":"/a","dev":1,"ino":2},{"path":"/b"}]}"#).unwrap();
    assert_eq!(Trust::new(tmp.join("mix.json")).list(), vec!["/a".to_string()]);
}

#[test]
fn saving_is_atomic_creates_the_folder_and_reports_failure() {
    let tmp = temp_dir("trust-f");
    let repo = mk(&tmp.join("r"));
    let file = tmp.join("deep/er/trust.json");
    let t = Trust::new(file.clone());
    assert!(t.request(&repo, "", |_, _| true));
    let text = fs::read_to_string(&file).unwrap();
    let v: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(v["folders"][0]["path"], identify(&repo).unwrap().path);
    assert!(v["folders"][0]["at"].as_u64().unwrap() > 0);
    assert!(!tmp.join("deep/er/trust.json.tmp").exists());
    // a path that cannot be written: the grant is not reported as given
    let blocked = tmp.join("blocked");
    fs::write(&blocked, "x").unwrap();
    let t2 = Trust::new(blocked.join("trust.json"));
    assert!(!t2.request(&repo, "", |_, _| true));
    assert!(t2.revoke(&repo).is_err());
}

#[test]
fn identity_is_a_pure_function_of_what_the_os_reports() {
    let a = make_identity(r"C:\Users\Me\Repo", true, 7, 9, 1_700_000_000_123);
    assert_eq!(a, Identity { path: r"c:\users\me\repo".into(), dev: "7".into(), ino: "9".into(), born: "1700000000123".into() });
    assert_eq!(make_identity("/Home/Me", false, 1, 2, 0).path, "/Home/Me");
    // Windows: FILETIME of 2023-11-14T22:13:20Z is 133_443_...; 1970 and earlier map to 0
    assert_eq!(filetime_to_unix_ms(116_444_736_000_000_000), 0);
    assert_eq!(filetime_to_unix_ms(116_444_736_000_000_000 + 10_000 * 1_700_000_000_123), 1_700_000_000_123);
    assert_eq!(filetime_to_unix_ms(116_444_736_000_000_000 + 4_999), 0);
    assert_eq!(filetime_to_unix_ms(116_444_736_000_000_000 + 5_000), 1);
    assert_eq!(filetime_to_unix_ms(5), 0);
    assert_eq!(file_index(1, 2), (1u64 << 32) | 2);
    assert_eq!(file_index(u32::MAX, u32::MAX), u64::MAX);
    assert_eq!(strip_verbatim(r"\\?\C:\x\y"), r"C:\x\y");
    assert_eq!(strip_verbatim(r"\\?\UNC\srv\share\x"), r"\\srv\share\x");
    assert_eq!(strip_verbatim("/usr/x"), "/usr/x");
    assert!(is_below("/a/b", "/a/b/c", '/'));
    assert!(!is_below("/a/b", "/a/bc", '/'));
    assert!(!is_below("/a/b", "/a/b", '/'));
    assert!(is_below(r"c:\a", r"c:\a\b", '\\'));
}

#[test]
fn dialog_wording() {
    let (title, detail) = dialog_text("/x/proj", "Run adapter ./a.sh");
    assert_eq!(title, "Do you trust the authors of \"proj\"?");
    assert!(detail.starts_with("Run adapter ./a.sh\n\nA trusted folder"));
    assert!(detail.ends_with("Folder: /x/proj"));
    let (title, detail) = dialog_text("/", "");
    assert!(title.contains("\"/\""));
    assert!(detail.starts_with("A trusted folder"));
}

#[tokio::test]
async fn channels_use_the_host_dialog_and_the_shared_list() {
    let tmp = temp_dir("trust-g");
    let repo = mk(&tmp.join("proj"));
    let host = MockHost::new(tmp.join("data"));
    let d = repo.to_string_lossy().to_string();
    let call = |ch: &'static str, args: Vec<Value>| {
        let host = &host;
        async move { handle(host, ch, &args).await.unwrap() }
    };
    assert_eq!(call("trust:status", vec![json!(d)]).await.unwrap(), json!(false));
    // the default answer of the mock is the last button: Cancel
    assert_eq!(call("trust:request", vec![json!(d), json!("why")]).await.unwrap(), json!(false));
    host.answer(&[0]);
    assert_eq!(call("trust:request", vec![json!(d)]).await.unwrap(), json!(true));
    assert_eq!(call("trust:status", vec![json!(d)]).await.unwrap(), json!(true));
    assert!(is_trusted(&host, &repo.join("nothing")) == false);
    assert!(request(&host, &repo, "again"));
    assert_eq!(call("trust:revoke", vec![json!(d)]).await.unwrap(), json!(true));
    assert_eq!(call("trust:status", vec![json!(d)]).await.unwrap(), json!(false));
    assert!(call("trust:status", vec![json!(5)]).await.is_err());
    assert!(handle(&host, "other:channel", &[]).await.is_none());
    assert!(host.user_data().join(FILE_NAME).exists());
}
