//! End-to-end tests through `handle`, on real files, with events collected by a mock host.
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tm_core::testing::{link_dir, link_file, temp_dir, MockHost};
use tm_core::{Host, Res};

#[derive(Clone)]
struct H(Arc<MockHost>);

impl Host for H {
    fn emit(&self, c: &str, p: Value) {
        self.0.emit(c, p)
    }
    fn user_data(&self) -> PathBuf {
        self.0.user_data()
    }
    fn ask(&self, t: &str, d: &str, b: &[&str]) -> usize {
        self.0.ask(t, d, b)
    }
}

fn host() -> H {
    H(Arc::new(MockHost::new(temp_dir("search-ud"))))
}

async fn call(h: &H, channel: &str, args: Value) -> Res {
    tm_search::handle(h, channel, args.as_array().unwrap()).await.expect("channel is handled")
}

fn w(root: &Path, rel: &str, data: impl AsRef<[u8]>) -> PathBuf {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(&p, data).unwrap();
    p
}

/// Wait until an event of `channel` for `id` with the given type arrives, then return all events of that id.
async fn events_until(h: &H, channel: &str, id: u64, last: &str) -> Vec<Value> {
    let t0 = Instant::now();
    loop {
        let all: Vec<Value> = h.0.events_named(channel).into_iter().filter(|e| e["id"] == id).collect();
        if all.iter().any(|e| e["type"] == last || e["type"] == "error") {
            return all;
        }
        assert!(t0.elapsed() < Duration::from_secs(20), "timed out waiting for {last} on {channel}: {all:?}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

async fn search(h: &H, q: Value) -> Vec<Value> {
    let id = call(h, "search:start", json!([q])).await.unwrap().as_u64().unwrap();
    events_until(h, "search:event", id, "done").await
}

fn done(ev: &[Value]) -> &Value {
    ev.iter().find(|e| e["type"] == "done").expect("done event")
}

fn files_of(ev: &[Value]) -> Vec<(String, Vec<Value>)> {
    ev.iter()
        .filter(|e| e["type"] == "batch")
        .flat_map(|e| e["results"].as_array().unwrap().clone())
        .map(|r| (Path::new(r["file"].as_str().unwrap()).file_name().unwrap().to_string_lossy().into_owned(), r["matches"].as_array().unwrap().clone()))
        .collect()
}

fn fixture() -> PathBuf {
    let root = temp_dir("search-fx");
    w(&root, ".gitignore", "ignored/\n*.tmp\n");
    w(&root, "src/A.java", "package p;\nimport q.B;\npublic class A {\n  B b;\n  void run() { b.go(); }\n}\n");
    w(&root, "src/q/B.java", "package q;\npublic class B {\n  public void go() {}\n}\n");
    w(&root, "ignored/C.java", "package z;\nclass C { }\n");
    w(&root, "notes.tmp", "TODO hidden");
    w(&root, "docs/readme.md", "TODO one\nnothing\nTODO two TODO three\n");
    let mut u16 = vec![0xff, 0xfe];
    u16.extend("TODO in utf16\n".encode_utf16().flat_map(|c| c.to_le_bytes()));
    w(&root, "docs/utf16.txt", u16);
    w(&root, "bin/data.bin", [0x54, 0x4f, 0x44, 0x4f, 0, 0, 1]);
    w(&root, "node_modules/x/TODO.js", "TODO");
    root
}

#[tokio::test]
async fn find_in_files_counts_decodes_and_filters() {
    let root = fixture();
    let h = host();
    let base = json!({ "query": "TODO", "folders": [root], "matchCase": true });
    let ev = search(&h, base.clone()).await;
    let by: std::collections::HashMap<_, _> = files_of(&ev).into_iter().collect();
    assert_eq!(by["readme.md"].len(), 3);
    assert_eq!(by["utf16.txt"].len(), 1);
    assert!(!by.contains_key("data.bin") && !by.contains_key("notes.tmp") && !by.contains_key("TODO.js"), "{:?}", by.keys());
    assert_eq!(done(&ev)["count"], 4);
    assert_eq!(done(&ev)["truncated"], false);
    assert_eq!(done(&ev)["cancelled"], false);
    let pos: Vec<(u64, u64)> = by["readme.md"].iter().map(|m| (m["line"].as_u64().unwrap(), m["column"].as_u64().unwrap())).collect();
    assert_eq!(pos, [(1, 1), (3, 1), (3, 10)]);
    assert_eq!(by["readme.md"][0]["length"], 4);
    assert_eq!(by["readme.md"][0]["text"], "TODO one");
    assert_eq!(by["readme.md"][0]["offsetInText"], 0);

    let ci = search(&h, json!({ "query": "todo", "folders": [root], "matchCase": false })).await;
    assert_eq!(done(&ci)["count"], 4);
    let ww = search(&h, json!({ "query": "TOD", "folders": [root], "wholeWord": true, "matchCase": true })).await;
    assert_eq!(done(&ww)["count"], 0);
    let ww = search(&h, json!({ "query": "TODO", "folders": [root], "wholeWord": true, "matchCase": true })).await;
    assert_eq!(done(&ww)["count"], 4);
}

#[tokio::test]
async fn include_exclude_globs_names_gitignore_and_hidden() {
    let root = fixture();
    w(&root, ".hidden/h.txt", "TODO hidden dir");
    let h = host();
    let names = |ev: &[Value]| {
        let mut v: Vec<String> = files_of(ev).into_iter().map(|f| f.0).collect();
        v.sort();
        v
    };
    let inc = search(&h, json!({ "query": "class", "folders": [root], "include": ["*.java"], "useGitignore": false, "exclude": [] })).await;
    assert_eq!(names(&inc), ["A.java", "B.java", "C.java"]);
    let gi = search(&h, json!({ "query": "class", "folders": [root], "include": ["*.java"] })).await;
    assert_eq!(names(&gi), ["A.java", "B.java"], "gitignore applies by default");
    let exg = search(&h, json!({ "query": "TODO", "folders": [root], "excludeGlobs": ["docs/**"] })).await;
    assert!(!names(&exg).contains(&"readme.md".to_string()));
    let hid = search(&h, json!({ "query": "TODO", "folders": [root] })).await;
    assert!(names(&hid).contains(&"h.txt".to_string()), "hidden folders are searched by default");
    std::fs::create_dir_all(h.user_data().join("User")).unwrap();
    std::fs::write(h.user_data().join("User").join("settings.json"), r#"{"search.includeHidden": false, "search.maxResults": 2, "files.exclude": ["docs"], "search.useGitignore": false}"#).unwrap();
    let st = search(&h, json!({ "query": "TODO", "folders": [root] })).await;
    assert!(!names(&st).contains(&"h.txt".to_string()), "settings: includeHidden false");
    assert!(!names(&st).contains(&"readme.md".to_string()), "settings: files.exclude");
    assert_eq!(done(&st)["count"], 2, "settings: maxResults");
    assert!(names(&st).contains(&"notes.tmp".to_string()), "settings: useGitignore false");
    let q = search(&h, json!({ "query": "TODO", "folders": [root], "maxResults": 3, "exclude": [] })).await;
    assert_eq!(done(&q)["count"], 3, "the query overrides settings");
    let bad = search(&h, json!({ "query": "x", "folders": [root], "include": ["{a"] })).await;
    assert_eq!(bad.last().unwrap()["type"], "error");
}

#[tokio::test]
async fn regex_limits_env_cancel_and_errors() {
    let root = fixture();
    let h = host();
    let re = search(&h, json!({ "query": "TODO (one|two)", "isRegex": true, "folders": [root] })).await;
    assert_eq!(done(&re)["count"], 2);
    let lim = search(&h, json!({ "query": "TODO", "folders": [root], "maxResults": 2 })).await;
    assert_eq!((done(&lim)["count"].as_u64(), done(&lim)["truncated"].as_bool()), (Some(2), Some(true)));
    std::env::set_var("TM_SEARCH_TEST_ROOT", &root);
    let env = search(&h, json!({ "query": "TODO", "folders": ["$TM_SEARCH_TEST_ROOT"] })).await;
    assert_eq!(done(&env)["count"], 4);
    let look = search(&h, json!({ "query": "(?<=TODO )t(wo|hree)", "isRegex": true, "folders": [root] })).await;
    assert_eq!(done(&look)["count"], 2, "lookbehind works through the fallback engine");
    let id = call(&h, "search:start", json!([{ "query": "TODO", "folders": [root] }])).await.unwrap().as_u64().unwrap();
    assert_eq!(call(&h, "search:cancel", json!([id])).await.unwrap(), json!(true));
    let c = events_until(&h, "search:event", id, "done").await;
    assert_eq!(done(&c)["cancelled"], true);
    let bad = search(&h, json!({ "query": "(", "isRegex": true, "folders": [root] })).await;
    let last = bad.last().unwrap();
    assert_eq!(last["type"], "error");
    assert!(last["message"].as_str().unwrap().starts_with("Invalid regular expression: "), "{last}");
    let none = search(&h, json!({ "query": "x", "folders": [root.join("missing")] })).await;
    assert_eq!(done(&none)["count"], 0);
    assert!(tm_search::handle(&h, "search:start", &[json!({ "query": 5 })]).await.unwrap().is_err());
    assert!(tm_search::handle(&h, "nope", &[]).await.is_none());
}

#[tokio::test]
async fn file_size_limit_encodings_and_long_lines() {
    let root = temp_dir("search-enc");
    w(&root, "big.txt", "TODO ".repeat(100));
    w(&root, "latin.txt", b"caf\xe9 TODO\n");
    w(&root, "sjis.txt", b"\x82\xa0 TODO\n");
    w(&root, "long.txt", format!("{}needle{}\n", "x".repeat(450), "y".repeat(450)));
    let h = host();
    let small = search(&h, json!({ "query": "TODO", "folders": [root], "maxFileSize": 100 })).await;
    assert_eq!(files_of(&small).len(), 2);
    let sj = search(&h, json!({ "query": "あ", "folders": [root], "fallbackEncoding": "shiftjis" })).await;
    assert!(files_of(&sj).into_iter().any(|f| f.0 == "sjis.txt"));
    let long = search(&h, json!({ "query": "needle", "folders": [root] })).await;
    let m = &files_of(&long)[0].1[0];
    assert_eq!(m["column"], 451);
    assert_eq!(m["offsetInText"], 100);
    assert_eq!(m["text"].as_str().unwrap().len(), 400);
}

#[tokio::test]
async fn batches_are_flushed_in_groups() {
    let root = temp_dir("search-batch");
    for i in 0..130 {
        w(&root, &format!("f{i}.txt"), "hit\n");
    }
    let h = host();
    let ev = search(&h, json!({ "query": "hit", "folders": [root] })).await;
    let batches: Vec<usize> = ev.iter().filter(|e| e["type"] == "batch").map(|e| e["results"].as_array().unwrap().len()).collect();
    assert_eq!(batches.iter().sum::<usize>(), 130);
    assert!(batches.iter().all(|&n| n <= 50), "{batches:?}");
    assert_eq!(done(&ev)["files"], 130);
}

#[tokio::test(flavor = "multi_thread")]
async fn java_index_cache_resolve_update_and_remove() {
    let root = fixture();
    let h = host();
    let started = call(&h, "java.index", json!([root])).await.unwrap().as_u64().unwrap();
    let ev = events_until(&h, "java:event", started, "done").await;
    let last = ev.last().unwrap();
    assert_eq!((last["type"].as_str(), last["files"].as_u64()), (Some("done"), Some(3)));
    assert!(last["ms"].is_number());
    let cache = h.user_data().join("java-index-cache.json");
    let t0 = Instant::now();
    while !cache.exists() {
        assert!(t0.elapsed() < Duration::from_secs(8), "cache written after the debounce");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let again = call(&h, "java.index", json!([root])).await.unwrap().as_u64().unwrap();
    assert_eq!(events_until(&h, "java:event", again, "done").await.last().unwrap()["files"], 3, "second build reuses the cache");

    // as the UI writes them, with the separators of the system
    let a = root.join("src").join("A.java");
    let src = std::fs::read_to_string(&a).unwrap();
    let q = |word: &str, qualifier: Value, offset: usize| json!([{ "file": a, "src": src, "word": word, "qualifier": qualifier, "offset": offset }]);
    let r = call(&h, "java.resolve", q("go", json!("b"), src.find("go()").unwrap())).await.unwrap();
    assert_eq!(r["type"], "done");
    assert_eq!(r["indexed"], 3);
    assert!(Path::new(r["results"][0]["file"].as_str().unwrap()).ends_with("B.java"));
    assert_eq!(r["results"][0]["line"], 3);
    assert_eq!(r["results"][0]["name"], "go");
    assert_eq!(r["results"][0]["owner"], "B");

    let b = root.join("src").join("q").join("B.java");
    let u = call(&h, "java.update", json!([b, "package q;\npublic class B {\n\n  public void go() {}\n}\n"])).await.unwrap();
    assert_eq!(u["type"], "done");
    assert_eq!(call(&h, "java.resolve", q("go", json!("b"), 0)).await.unwrap()["results"][0]["line"], 4, "unsaved buffer is reflected");
    call(&h, "java.update", json!([b, null])).await.unwrap();
    let gone = call(&h, "java.resolve", q("B", Value::Null, 0)).await.unwrap();
    assert_eq!(gone["results"].as_array().unwrap().len(), 0);
    let class = call(&h, "java.resolve", json!([{ "file": "/__none__.java", "src": "", "word": "A", "qualifier": null, "offset": 0 }])).await.unwrap();
    assert_eq!(class["results"][0]["kind"], "class");
    assert_eq!(class["results"][0]["qualified"], "A");
    assert_eq!(class["results"][0]["package"], "p");
    assert!(call(&h, "java.index", json!([""])).await.is_err());
    assert!(call(&h, "java.update", json!([a, 5])).await.is_err());
    assert!(call(&h, "java.resolve", json!([5])).await.is_err());
}

#[tokio::test]
async fn large_file_open_index_lines_search_close() {
    let root = temp_dir("search-large");
    let lines: Vec<String> = (1..=30000).map(|i| format!("line {i}{}", if i == 25000 { " NEEDLE" } else { "" })).collect();
    let f = w(&root, "big.log", lines.join("\r\n") + "\r\n");
    let h = host();
    let opened = call(&h, "large:open", json!([f])).await.unwrap();
    assert_eq!(opened["type"], "opened");
    assert_eq!(opened["encoding"], "utf8");
    assert!(opened["estimatedLines"].as_u64().unwrap() > 20000);
    let doc = opened["doc"].as_u64().unwrap();
    assert_eq!(opened["id"], doc);
    let ev = events_until(&h, "large:event", doc, "indexed").await;
    assert_eq!(ev.last().unwrap()["lines"], 30001);
    let got = call(&h, "large:lines", json!([doc, 24999, 3])).await.unwrap();
    assert_eq!(got["type"], "lines");
    assert_eq!(got["lines"], json!(["line 24999", "line 25000 NEEDLE", "line 25001"]));
    assert_eq!(got["estimated"], false);
    assert_eq!(got["start"], 24999);
    assert_eq!(call(&h, "large:lines", json!([doc, 1, 2])).await.unwrap()["lines"], json!(["line 1", "line 2"]));
    assert_eq!(call(&h, "large:lines", json!([doc, 1, 99999])).await.unwrap()["lines"].as_array().unwrap().len(), 2000, "windows are capped");
    let sid = call(&h, "large:search", json!([doc, { "query": "needle", "isRegex": false, "matchCase": false }])).await.unwrap().as_u64().unwrap();
    let s = events_until(&h, "large:event", sid, "done").await;
    let d = s.last().unwrap();
    assert_eq!(d["hits"], json!([{ "line": 25000, "text": "line 25000 NEEDLE" }]));
    assert_eq!(d["truncated"], false);
    let sid = call(&h, "large:search", json!([doc, { "query": "line 1", "max": 5 }])).await.unwrap().as_u64().unwrap();
    let d = events_until(&h, "large:event", sid, "done").await.pop().unwrap();
    assert_eq!((d["hits"].as_array().unwrap().len(), d["truncated"].as_bool()), (5, Some(true)));
    let sid = call(&h, "large:search", json!([doc, { "query": "(", "isRegex": true }])).await.unwrap().as_u64().unwrap();
    assert_eq!(events_until(&h, "large:event", sid, "done").await.last().unwrap()["type"], "error");
    let closed = call(&h, "large:close", json!([doc])).await.unwrap();
    assert_eq!(closed["type"], "done");
    call(&h, "large:close", json!([doc])).await.unwrap();
    let after = call(&h, "large:lines", json!([doc, 1, 1])).await.unwrap();
    assert_eq!((after["type"].as_str(), after["message"].as_str()), (Some("error"), Some("closed")));
    let sid = call(&h, "large:search", json!([doc, { "query": "x" }])).await.unwrap().as_u64().unwrap();
    assert_eq!(events_until(&h, "large:event", sid, "done").await.last().unwrap()["message"], "closed");
    let missing = call(&h, "large:open", json!([root.join("nope")])).await.unwrap();
    assert_eq!(missing["type"], "error");
    assert!(call(&h, "large:open", json!([""])).await.is_err());
    assert!(call(&h, "large:search", json!([doc, {}])).await.is_err());
}

#[tokio::test]
async fn folder_and_binary_comparison() {
    let tmp = temp_dir("search-cmp");
    let (l, r) = (tmp.join("L"), tmp.join("R"));
    w(&l, "same.txt", "same");
    w(&r, "same.txt", "same");
    w(&l, "mod.txt", "aaaa");
    w(&r, "mod.txt", "aaab");
    w(&l, "size.txt", "short");
    w(&r, "size.txt", "longer text");
    w(&l, "sub/onlyL.txt", "l");
    w(&r, "sub/onlyR.txt", "r");
    w(&l, "node_modules/skipped.txt", "x");
    w(&l, ".git/config", "x");
    let _ = link_file(&l.join("same.txt"), &l.join("link.txt"));
    link_dir(&l.join("sub"), &l.join("linked"));
    let h = host();
    let res = call(&h, "fs:compareFolders", json!([l, r])).await.unwrap();
    let entries: Vec<String> = res["entries"].as_array().unwrap().iter().map(|e| format!("{}:{}", e["rel"].as_str().unwrap(), e["status"].as_str().unwrap())).collect();
    assert_eq!(entries, ["mod.txt:modified", "same.txt:same", "size.txt:modified", "sub/onlyL.txt:leftOnly", "sub/onlyR.txt:rightOnly"]);
    assert_eq!(res["counts"], json!({ "same": 1, "modified": 2, "leftOnly": 1, "rightOnly": 1 }));
    assert_eq!(res["skipped"], json!([".git", ".svn", ".hg", "node_modules"]));
    assert_eq!(res["left"], json!(l));
    let same = &res["entries"][1];
    assert_eq!(same["left"]["hash"], same["right"]["hash"]);
    assert_eq!(same["left"]["hash"], "ff3390557335ba88d37755e41514beb03bc499ec");
    assert_eq!(res["entries"][3]["left"]["size"], 1);
    assert!(res["entries"][3].get("right").is_none());
    assert!(res["entries"][0]["left"]["mtime"].as_f64().unwrap() > 1.0e12);
    assert!(call(&h, "fs:compareFolders", json!([tmp.join("nope"), r])).await.unwrap_err().starts_with("Not a folder"));
    assert!(call(&h, "fs:compareFolders", json!([l, ""])).await.is_err());

    let (a, b) = (w(&tmp, "a.bin", [0u8, 1, 2, 3, 4, 5, 6, 7]), w(&tmp, "b.bin", [0u8, 9, 2, 9, 4, 5, 6, 7, 8, 9]));
    let d = call(&h, "fs:compareBinary", json!([a, b])).await.unwrap();
    assert_eq!((d["equal"].as_bool(), d["diffCount"].as_u64(), d["sizeDifference"].as_i64(), d["sizeA"].as_u64(), d["sizeB"].as_u64()), (Some(false), Some(2), Some(2), Some(8), Some(10)));
    assert_eq!(d["diffs"], json!([{ "offset": 1, "a": 1, "b": 9 }, { "offset": 3, "a": 3, "b": 9 }]));
    assert_eq!(d["truncated"], false);
    let same = call(&h, "fs:compareBinary", json!([a, a])).await.unwrap();
    assert_eq!((same["equal"].as_bool(), same["diffs"].as_array().unwrap().len()), (Some(true), 0));
    assert!(call(&h, "fs:compareBinary", json!([a, tmp.join("missing.bin")])).await.is_err());
}

#[tokio::test]
async fn files_listing_for_go_to_file_respects_excludes_gitignore_and_the_limit() {
    let h = host();
    let root = temp_dir("search-files");
    w(&root, "src/main.rs", "");
    w(&root, "src/gen/out.rs", "");
    w(&root, ".gitignore", "gen/\n*.log\n");
    w(&root, "a.log", "");
    w(&root, "node_modules/x/index.js", "");
    w(&root, ".hidden/h.txt", "");
    let r = root.to_string_lossy().to_string();
    let listed = |v: &Value| {
        let mut names: Vec<String> = v["files"].as_array().unwrap().iter().map(|p| Path::new(p.as_str().unwrap()).strip_prefix(&root).unwrap().to_string_lossy().replace('\\', "/")).collect();
        names.sort();
        names
    };
    let all = call(&h, "search:files", json!([r])).await.unwrap();
    assert_eq!(listed(&all), [".gitignore", ".hidden/h.txt", "src/main.rs"]);
    assert_eq!(all["truncated"], false);
    let one = call(&h, "search:files", json!([r, 1])).await.unwrap();
    assert_eq!((one["files"].as_array().unwrap().len(), one["truncated"].as_bool()), (1, Some(true)));
    std::fs::create_dir_all(h.user_data().join("User")).unwrap();
    std::fs::write(h.user_data().join("User").join("settings.json"), r#"{"search.includeHidden": false, "files.exclude": ["src"], "search.useGitignore": false}"#).unwrap();
    assert_eq!(listed(&call(&h, "search:files", json!([r])).await.unwrap()), ["a.log", "node_modules/x/index.js"]);
    assert_eq!(call(&h, "search:files", json!([""])).await.unwrap_err(), "argument must be a non-empty string");
    assert_eq!(call(&h, "search:files", json!([root.join("missing").to_string_lossy()])).await.unwrap()["files"], json!([]));
}
