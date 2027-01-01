//! The channels end to end through `handle`, with real files (the cases of test/integration/services.test.mjs).
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tm_core::testing::{temp_dir, MockHost};
use tm_core::{bytes, Res};

struct Env {
    host: MockHost,
    dir: PathBuf,
}

fn env(tag: &str) -> Env {
    let root = temp_dir(tag);
    let dir = root.join("work");
    std::fs::create_dir_all(&dir).unwrap();
    Env { host: MockHost::new(root.join("userdata")), dir }
}

impl Env {
    fn p(&self, name: &str) -> String {
        self.dir.join(name.replace('/', std::path::MAIN_SEPARATOR_STR)).to_string_lossy().into_owned()
    }
    async fn call(&self, ch: &str, args: &[Value]) -> Res {
        tm_files::handle(&self.host, ch, args).await.expect("channel is routed")
    }
    async fn ok(&self, ch: &str, args: &[Value]) -> Value {
        self.call(ch, args).await.unwrap_or_else(|e| panic!("{ch}: {e}"))
    }
}

#[tokio::test]
async fn foreign_channels_are_not_ours() {
    let e = env("route");
    assert!(tm_files::handle(&e.host, "git:status", &[]).await.is_none());
    assert!(tm_files::handle(&e.host, "fs:compareFolders", &[]).await.is_none());
}

#[tokio::test]
async fn read_detects_encoding_eol_mixed_eol_and_readonly() {
    let e = env("read");
    std::fs::write(e.p("a.txt"), "one\r\ntwo\r\n").unwrap();
    let r = e.ok("fs:read", &[json!(e.p("a.txt")), json!({})]).await;
    assert_eq!((r["encoding"].clone(), r["eol"].clone(), r["mixedEol"].clone(), r["text"].clone(), r["lossless"].clone(), r["bom"].clone()), (json!("utf8"), json!("CRLF"), json!(false), json!("one\r\ntwo\r\n"), json!(true), json!(false)));
    assert_eq!((r["path"].clone(), r["size"].clone(), r["readonly"].clone()), (json!(e.p("a.txt")), json!(10), json!(false)));
    assert!(r["mtime"].is_number());
    std::fs::write(e.p("mixed.txt"), "a\r\nb\nc").unwrap();
    assert_eq!(e.ok("fs:read", &[json!(e.p("mixed.txt"))]).await["mixedEol"], true);
    std::fs::write(e.p("empty.txt"), "").unwrap();
    let r = e.ok("fs:read", &[json!(e.p("empty.txt")), json!({})]).await;
    assert_eq!((r["text"].clone(), r["eol"].clone()), (json!(""), json!(if cfg!(windows) { "CRLF" } else { "LF" })), "a file without lines has the system's");
    assert!(e.call("fs:read", &[json!(e.dir.to_string_lossy())]).await.unwrap_err().contains("directory"));
    assert!(e.call("fs:read", &[json!("")]).await.unwrap_err().contains("path must be a non-empty string"));
    assert!(e.call("fs:read", &[json!(e.p("missing"))]).await.unwrap_err().starts_with("ENOENT"));
}

#[tokio::test]
async fn binary_and_large_descriptors_force_and_explicit_encoding() {
    let e = env("binary");
    std::fs::write(e.p("b.bin"), [1u8, 0, 2, 0, 0, 0, 3]).unwrap();
    let r = e.ok("fs:read", &[json!(e.p("b.bin")), json!({})]).await;
    assert_eq!(r["binary"], true);
    assert!(r.get("text").is_none());
    assert!(e.ok("fs:read", &[json!(e.p("b.bin")), json!({ "force": true })]).await["text"].is_string());
    std::fs::write(e.p("big.txt"), "x".repeat(1_500_000)).unwrap();
    e.ok("store:set", &[json!("settings"), json!({ "files.largeFileThresholdMB": 1 })]).await;
    let r = e.ok("fs:read", &[json!(e.p("big.txt"))]).await;
    assert_eq!(r["large"], true);
    assert!(r.get("text").is_none());
    assert_eq!(e.ok("fs:read", &[json!(e.p("big.txt")), json!({ "force": true })]).await["text"].as_str().unwrap().len(), 1_500_000);
    std::fs::write(e.p("l.txt"), [0x63u8, 0x61, 0x66, 0xe9]).unwrap();
    assert_eq!(e.ok("fs:read", &[json!(e.p("l.txt")), json!({ "encoding": "iso88591" })]).await["text"], "café");
    let auto = e.ok("fs:read", &[json!(e.p("l.txt"))]).await;
    assert_eq!((auto["encoding"].clone(), auto["text"].clone()), (json!("windows1252"), json!("café")));
    e.ok("store:set", &[json!("settings"), json!({ "files.fallbackEncoding": "iso88595" })]).await;
    assert_eq!(e.ok("fs:read", &[json!(e.p("l.txt"))]).await["encoding"], "iso88595");
}

#[tokio::test]
async fn readonly_on_undecodable_bytes_is_reported_through_lossless() {
    let e = env("lossy");
    std::fs::write(e.p("bad.txt"), [0x41u8, 0xff, 0x42]).unwrap();
    let r = e.ok("fs:read", &[json!(e.p("bad.txt")), json!({ "encoding": "utf8" })]).await;
    assert_eq!(r["lossless"], false);
}

#[tokio::test]
async fn long_text_is_chunked_and_chunks_expire_once_read() {
    let e = env("chunk");
    e.ok("store:set", &[json!("settings"), json!({ "files.largeFileThresholdMB": 64 })]).await;
    let text = "ab\n".repeat((4 * 1024 * 1024 + 1000) / 3 + 1);
    std::fs::write(e.p("chunk.txt"), &text).unwrap();
    let r = e.ok("fs:read", &[json!(e.p("chunk.txt"))]).await;
    assert!(r.get("text").is_none());
    let (id, count) = (r["chunked"]["id"].clone(), r["chunked"]["count"].as_u64().unwrap());
    assert_eq!(count, 2);
    let mut out = String::new();
    for i in 0..count {
        out += e.ok("fs:readChunk", &[id.clone(), json!(i)]).await.as_str().unwrap();
    }
    assert_eq!(out, text);
    assert_eq!(e.call("fs:readChunk", &[id, json!(0)]).await.unwrap_err(), "expired");
    assert!(e.ok("fs:readText", &[json!(e.p("chunk.txt"))]).await.as_str().unwrap().len() > 4_000_000);
}

#[tokio::test]
async fn safe_save_backs_up_converts_eol_and_truncates() {
    let e = env("save");
    std::fs::write(e.p("s.txt"), "old").unwrap();
    #[cfg(unix)] // std has no file number on Windows
    let ino = std::os::unix::fs::MetadataExt::ino(&std::fs::metadata(e.p("s.txt")).unwrap());
    for i in 0..5 {
        let r = e.ok("fs:write", &[json!(e.p("s.txt")), json!(format!("v{i}\nline")), json!({ "encoding": "utf8", "eol": "CRLF" })]).await;
        assert_eq!((r["ok"].clone(), r["encoding"].clone(), r["size"].clone()), (json!(true), json!("utf8"), json!(8)));
        std::thread::sleep(Duration::from_millis(3));
    }
    assert_eq!(std::fs::read_to_string(e.p("s.txt")).unwrap(), "v4\r\nline");
    #[cfg(unix)]
    assert_eq!(std::os::unix::fs::MetadataExt::ino(&std::fs::metadata(e.p("s.txt")).unwrap()), ino, "in-place write keeps the file");
    let backups = std::fs::read_dir(e.host.dir.join("Backups")).unwrap().flatten().filter(|f| f.file_name().to_string_lossy().starts_with("s.txt.")).count();
    assert_eq!(backups, 3);
    e.ok("fs:write", &[json!(e.p("s.txt")), json!("short"), json!({ "encoding": "utf8" })]).await;
    assert_eq!(std::fs::read_to_string(e.p("s.txt")).unwrap(), "short");
    assert_eq!(e.ok("fs:write", &[json!(e.p("n.txt")), json!(7)]).await["ok"], true);
    assert_eq!(std::fs::read_to_string(e.p("n.txt")).unwrap(), "7");
}

#[tokio::test]
async fn cr_utf16_bom_and_new_folders() {
    let e = env("enc");
    e.ok("fs:write", &[json!(e.p("cr.txt")), json!("a\nb"), json!({ "encoding": "utf8", "eol": "CR" })]).await;
    assert_eq!(std::fs::read(e.p("cr.txt")).unwrap(), b"a\rb");
    e.ok("fs:write", &[json!(e.p("u16.txt")), json!("hé"), json!({ "encoding": "utf16le" })]).await;
    assert_eq!(std::fs::read(e.p("u16.txt")).unwrap(), [0xff, 0xfe, 0x68, 0, 0xe9, 0]);
    e.ok("fs:write", &[json!(e.p("u16n.txt")), json!("hé"), json!({ "encoding": "utf16le", "bom": false })]).await;
    assert_eq!(std::fs::read(e.p("u16n.txt")).unwrap(), [0x68, 0, 0xe9, 0]);
    e.ok("fs:write", &[json!(e.p("bom.txt")), json!("A"), json!({ "encoding": "utf8bom", "bom": false })]).await;
    assert_eq!(std::fs::read(e.p("bom.txt")).unwrap(), [0xef, 0xbb, 0xbf, 0x41]);
    assert_eq!(e.ok("fs:write", &[json!(e.p("deep/new/file.txt")), json!("x"), json!({})]).await["ok"], true);
    let left: Vec<_> = std::fs::read_dir(e.p("deep/new")).unwrap().flatten().map(|f| f.file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(left, ["file.txt"]);
    let r = e.ok("fs:read", &[json!(e.p("u16n.txt"))]).await;
    assert_eq!((r["encoding"].clone(), r["bom"].clone()), (json!("utf16le"), json!(false)), "BOM-less UTF-16 round-trips");
}

#[tokio::test]
async fn unrepresentable_characters_ask_utf8_or_replace() {
    let e = env("unrep");
    let w = |opts: Value| json!([e.p("w.txt"), "naïve ✓", opts]);
    let r = e.ok("fs:write", w(json!({ "encoding": "windows1252" })).as_array().unwrap()).await;
    assert_eq!((r["ok"].clone(), r["error"].clone(), r["chars"].clone()), (json!(false), json!("unrepresentable"), json!(["✓"])));
    assert!(!std::path::Path::new(&e.p("w.txt")).exists());
    let r = e.ok("fs:write", w(json!({ "encoding": "windows1252", "onUnrepresentable": "utf8" })).as_array().unwrap()).await;
    assert_eq!(r["encoding"], "utf8");
    assert_eq!(std::fs::read_to_string(e.p("w.txt")).unwrap(), "naïve ✓");
    let r = e.ok("fs:write", w(json!({ "encoding": "windows1252", "onUnrepresentable": "replace" })).as_array().unwrap()).await;
    assert_eq!(r["ok"], true);
    assert_eq!(std::fs::read(e.p("w.txt")).unwrap(), b"na\xefve ?");
    assert!(e.call("fs:write", &[json!(e.p("w.txt")), json!("x"), json!({ "encoding": "klingon" })]).await.is_err());
}

#[tokio::test]
async fn readonly_files_need_clear_readonly_option() {
    let e = env("ro");
    std::fs::write(e.p("ro2.txt"), "x").unwrap();
    let mut perms = std::fs::metadata(e.p("ro2.txt")).unwrap().permissions();
    perms.set_readonly(true);
    std::fs::set_permissions(e.p("ro2.txt"), perms).unwrap();
    assert_eq!(e.ok("fs:stat", &[json!(e.p("ro2.txt"))]).await["readonly"], true);
    assert_eq!(e.ok("fs:write", &[json!(e.p("ro2.txt")), json!("y"), json!({})]).await["error"], "readonly");
    assert_eq!(e.ok("fs:write", &[json!(e.p("ro2.txt")), json!("y"), json!({ "clearReadonly": true })]).await["ok"], true);
    assert_eq!(std::fs::read_to_string(e.p("ro2.txt")).unwrap(), "y");
}

#[tokio::test]
async fn chunked_write_bytes_list_mkdir_create_rename() {
    let e = env("ops");
    let id = e.ok("fs:writeBegin", &[]).await;
    e.ok("fs:writeChunk", &[id.clone(), json!("hello ")]).await;
    e.ok("fs:writeChunk", &[id.clone(), json!("world")]).await;
    assert_eq!(e.ok("fs:writeEnd", &[id.clone(), json!(e.p("cw.txt")), json!({ "encoding": "utf8" })]).await["ok"], true);
    assert_eq!(std::fs::read_to_string(e.p("cw.txt")).unwrap(), "hello world");
    assert!(e.call("fs:writeEnd", &[id.clone(), json!(e.p("cw.txt")), json!({})]).await.is_err());
    assert!(e.call("fs:writeChunk", &[id, json!("x")]).await.is_err());
    let b = e.ok("fs:readBytes", &[json!(e.p("cw.txt")), json!(6), json!(5)]).await;
    assert_eq!(bytes::decode(&b).unwrap(), b"world");
    let b = e.ok("fs:readBytes", &[json!(e.p("cw.txt")), json!(6), json!(500)]).await;
    assert_eq!(bytes::decode(&b).unwrap(), b"world", "short read at end of file");
    let b = e.ok("fs:readBytes", &[json!(e.p("cw.txt"))]).await;
    assert_eq!(bytes::decode(&b).unwrap().len(), 11, "defaults: offset 0, 64 KiB");
    assert_eq!(e.ok("fs:mkdir", &[json!(e.p("dir/sub"))]).await, true);
    assert_eq!(e.ok("fs:createFile", &[json!(e.p("dir/z.txt"))]).await, true);
    assert!(e.call("fs:createFile", &[json!(e.p("dir/z.txt"))]).await.unwrap_err().starts_with("EEXIST"));
    assert_eq!(e.ok("fs:rename", &[json!(e.p("dir/z.txt")), json!(e.p("dir/a.txt"))]).await, true);
    std::fs::write(e.p("dir/b.txt"), "").unwrap();
    assert_eq!(e.call("fs:rename", &[json!(e.p("dir/a.txt")), json!(e.p("dir/b.txt"))]).await.unwrap_err(), "\"b.txt\" already exists");
    let list = e.ok("fs:list", &[json!(e.p("dir"))]).await;
    let names: Vec<_> = list.as_array().unwrap().iter().map(|x| (x["name"].as_str().unwrap().to_string(), x["isDir"].as_bool().unwrap())).collect();
    assert_eq!(names, [("sub".to_string(), true), ("a.txt".to_string(), false), ("b.txt".to_string(), false)]);
    assert_eq!(list[0]["path"], e.p("dir/sub"));
    assert_eq!(e.ok("fs:stat", &[json!(e.p("nope"))]).await, json!({ "exists": false }));
    let st = e.ok("fs:stat", &[json!(e.p("dir"))]).await;
    assert_eq!(st["isDir"], true);
}

#[tokio::test]
async fn normalize_follows_the_host_platform() {
    let e = env("norm");
    let drive = std::env::current_dir().unwrap().to_string_lossy()[..2].to_lowercase();
    assert_eq!(e.ok("fs:normalize", &[json!("/a/B/../c")]).await, if cfg!(windows) { format!("{drive}\\a\\c") } else { "/a/c".into() });
    assert!(e.call("fs:normalize", &[json!(3)]).await.is_err());
}

#[tokio::test]
async fn templates_are_created_once_and_listed() {
    let e = env("tpl");
    let t = e.ok("fs:templates", &[]).await;
    let files: Vec<&str> = t["files"].as_array().unwrap().iter().map(|f| f.as_str().unwrap()).collect();
    assert_eq!(files.len(), 3);
    assert!(files[0].ends_with("HTML page.html") && files[2].ends_with("Python script.py"));
    assert!(t["dir"].as_str().unwrap().ends_with("templates"));
    std::fs::remove_file(files[0]).unwrap();
    assert_eq!(e.ok("fs:templates", &[]).await["files"].as_array().unwrap().len(), 2, "existing folders are not refilled");
}

#[tokio::test]
async fn trash_moves_the_file_away() {
    let e = env("trash");
    std::fs::write(e.p("gone.txt"), "x").unwrap();
    match e.call("fs:trash", &[json!(e.p("gone.txt"))]).await {
        Ok(v) => {
            assert_eq!(v, true);
            assert!(!std::path::Path::new(&e.p("gone.txt")).exists());
        }
        // A sandbox without a trash folder (CI containers) must give a readable error, not a panic.
        Err(msg) => assert!(!msg.is_empty()),
    }
    assert!(e.call("fs:trash", &[json!(e.p("never-existed.txt"))]).await.is_err());
}

#[tokio::test]
async fn stores_through_the_channels() {
    let e = env("stores");
    assert_eq!(e.ok("store:get", &[json!("settings")]).await["editor.tabSize"], 4);
    let saved = e.ok("store:set", &[json!("settings"), json!({ "editor.tabSize": 2 })]).await;
    assert_eq!((saved["editor.tabSize"].clone(), saved["editor.fontSize"].clone()), (json!(2), json!(14)));
    assert_eq!(e.ok("store:get", &[json!("settings")]).await["editor.tabSize"], 2);
    assert!(e.host.dir.join("User").join("settings.json").exists());
    assert_eq!(e.ok("store:defaults", &[json!("keybindings")]).await, json!([]));
    assert!(e.call("store:get", &[json!("nope")]).await.unwrap_err().contains("unknown store"));
    assert!(e.call("store:get", &[json!("")]).await.is_err());
    e.ok("store:set", &[json!("recent"), json!({ "files": ["x"], "folders": [] })]).await;
    let target = e.p("backup.json");
    assert_eq!(e.ok("store:export", &[json!(target)]).await, target.as_str());
    let exported: Value = serde_json::from_str(&std::fs::read_to_string(&target).unwrap()).unwrap();
    assert_eq!((exported["textmasonBackup"].clone(), exported["recent"]["files"].clone(), exported.get("session").is_none()), (json!(1), json!(["x"]), true));
    let other = env("stores2");
    assert_eq!(other.ok("store:import", &[json!(target)]).await, true);
    assert_eq!(other.ok("store:get", &[json!("settings")]).await["editor.tabSize"], 2);
    std::fs::write(other.p("junk.json"), "{}").unwrap();
    assert!(other.call("store:import", &[json!(other.p("junk.json"))]).await.unwrap_err().contains("backup"));
    std::fs::write(other.p("junk.json"), "{").unwrap();
    assert!(other.call("store:import", &[json!(other.p("junk.json"))]).await.is_err());
    assert!(other.call("store:import", &[json!(other.p("none.json"))]).await.is_err());
    assert!(other.call("store:import", &[]).await.is_err());
    assert!(other.call("store:export", &[]).await.is_err());
    assert!(other.call("store:export", &[json!(other.p("no/dir/x.json"))]).await.is_err());
    assert_eq!(tm_files::settings(&other.host)["editor.tabSize"], 2);
}

#[tokio::test]
async fn hot_exit_journal() {
    let e = env("hot");
    assert_eq!(e.ok("hotexit:write", &[json!("doc/1"), json!({ "id": "doc/1", "text": "a" })]).await, true);
    e.ok("hotexit:write", &[json!("doc2"), json!({ "id": "doc2", "text": "b" })]).await;
    std::fs::write(e.host.dir.join("HotExit").join("bad.json"), "{").unwrap();
    let ids = |v: Value| -> Vec<String> { let mut o: Vec<String> = v.as_array().unwrap().iter().map(|j| j["id"].as_str().unwrap().to_string()).collect(); o.sort(); o };
    assert_eq!(ids(e.ok("hotexit:list", &[]).await), ["doc/1", "doc2"]);
    assert_eq!(e.ok("hotexit:clearExcept", &[json!(["doc2"])]).await, Value::Null);
    assert_eq!(ids(e.ok("hotexit:list", &[]).await), ["doc2"]);
    assert_eq!(e.ok("hotexit:remove", &[json!("doc2")]).await, true);
    assert_eq!(e.ok("hotexit:remove", &[json!("missing")]).await, true);
    assert!(e.ok("hotexit:list", &[]).await.as_array().unwrap().is_empty());
    e.ok("hotexit:write", &[json!("a"), json!({ "id": "a" })]).await;
    e.ok("hotexit:clearExcept", &[Value::Null]).await;
    assert!(e.ok("hotexit:list", &[]).await.as_array().unwrap().is_empty());
    assert!(e.call("hotexit:write", &[json!(""), json!({})]).await.is_err());
}

#[tokio::test]
async fn watcher_reports_external_changes_to_watched_files_only_and_skips_own_saves() {
    let e = Arc::new(env("watch"));
    std::fs::write(e.p("watch.txt"), "1").unwrap();
    std::fs::write(e.p("other.txt"), "1").unwrap();
    std::fs::write(e.p("mine.txt"), "1").unwrap();
    let host = Arc::new(MockHost::new(e.host.dir.clone()));
    let task = tokio::spawn(tm_files::run_watcher(host.clone(), Duration::from_millis(30)));
    assert_eq!(e.ok("fs:watch", &[json!([e.p("watch.txt"), e.p("mine.txt"), e.p("no/such/dir/f.txt"), 5])]).await, true);
    tokio::time::sleep(Duration::from_millis(100)).await;
    std::fs::write(e.p("watch.txt"), "22").unwrap();
    std::fs::write(e.p("other.txt"), "2").unwrap();
    e.ok("fs:write", &[json!(e.p("mine.txt")), json!("own save"), json!({})]).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let ev = host.events_named("fs:changed");
    assert_eq!(ev.len(), 1, "{ev:?}");
    assert_eq!((ev[0]["path"].clone(), ev[0]["exists"].clone(), ev[0]["size"].clone()), (json!(e.p("watch.txt")), json!(true), json!(2)));
    std::fs::remove_file(e.p("watch.txt")).unwrap();
    tokio::time::sleep(Duration::from_millis(400)).await;
    let ev = host.events_named("fs:changed");
    assert_eq!((ev.len(), ev[1]["exists"].clone()), (2, json!(false)));
    assert_eq!(e.ok("fs:watch", &[json!([])]).await, true);
    task.abort();
}
