//! Marketplace through its channels against a local HTTP server (plain http is allowed only through the
//! test-only `Ctx::allow_plain_http`): fetch, cache, offline fallback, checksum and size checks, redirects,
//! update detection and the install that follows.
use super::*;
use crate::market::{sha256_hex, CACHE_FILE};
use crate::zip::MAX_EXTENSION_BYTES;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone)]
enum Route {
    Body { status: u16, body: Vec<u8>, length: bool },
    Redirect(String),
}

/// A tiny HTTP/1.1 server on 127.0.0.1: one request per connection, routes by path, counts hits.
#[derive(Clone)]
struct Server {
    base: String,
    routes: Arc<Mutex<HashMap<String, Route>>>,
    hits: Arc<Mutex<HashMap<String, usize>>>,
    down: Arc<AtomicBool>,
}

impl Server {
    fn start() -> Server {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let s = Server {
            base: format!("http://{}", l.local_addr().unwrap()),
            routes: Default::default(),
            hits: Default::default(),
            down: Default::default(),
        };
        let me = s.clone();
        std::thread::spawn(move || {
            for c in l.incoming().flatten() {
                let me = me.clone();
                std::thread::spawn(move || me.serve(c));
            }
        });
        s
    }
    fn serve(&self, mut c: TcpStream) {
        if self.down.load(Ordering::SeqCst) {
            return; // dropping the connection without an answer looks like a network failure
        }
        let mut req = vec![];
        let mut buf = [0u8; 1024];
        while !req.windows(4).any(|w| w == b"\r\n\r\n") {
            match c.read(&mut buf) {
                Ok(0) | Err(_) => return,
                Ok(n) => req.extend_from_slice(&buf[..n]),
            }
        }
        let line = String::from_utf8_lossy(&req).lines().next().unwrap_or("").to_string();
        let path = line.split(' ').nth(1).unwrap_or("/").to_string();
        *self.hits.lock().unwrap().entry(path.clone()).or_default() += 1;
        let route = self.routes.lock().unwrap().get(&path).cloned();
        let head = match &route {
            None => "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string(),
            Some(Route::Redirect(to)) => format!("HTTP/1.1 302 Found\r\nLocation: {to}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"),
            Some(Route::Body { status, body, length }) => {
                let len = if *length { format!("Content-Length: {}\r\n", body.len()) } else { String::new() };
                format!("HTTP/1.1 {status} X\r\n{len}Connection: close\r\n\r\n")
            }
        };
        let _ = c.write_all(head.as_bytes());
        if let Some(Route::Body { body, .. }) = route {
            let _ = c.write_all(&body);
        }
    }
    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base)
    }
    fn put(&self, path: &str, body: Vec<u8>) {
        self.routes.lock().unwrap().insert(path.into(), Route::Body { status: 200, body, length: true });
    }
    fn put_route(&self, path: &str, r: Route) {
        self.routes.lock().unwrap().insert(path.into(), r);
    }
    fn hits(&self, path: &str) -> usize {
        self.hits.lock().unwrap().get(path).copied().unwrap_or(0)
    }
}

async fn set_url(r: &Rig, url: &str) {
    tm_files::handle(&r.host, "store:set", &[json!("settings"), json!({ "extensions.marketplaceUrl": url })]).await.unwrap().unwrap();
}

fn rig(url: &str, allow_http: bool) -> Rig {
    let r = Rig::with(None, |c| c.allow_plain_http = allow_http);
    fs::write(r.host.user_data().join("User/settings.json"), json!({ "extensions.marketplaceUrl": url }).to_string()).unwrap();
    r
}

const TOML: &str = "textmason-samples.toml-language";

fn entry(s: &Server, id: &str, version: &str, zip: &[u8], path: &str) -> Value {
    let (publisher, name) = id.split_once('.').unwrap();
    json!({
        "id": id, "name": name, "publisher": publisher, "description": "d", "version": version,
        "engines": { "textmason": ">=0.1.0 <1" }, "permissions": [], "download": s.url(path),
        "sha256": sha256_hex(zip), "size": zip.len(), "homepage": "https://example.com/x",
    })
}

fn publish(s: &Server, entries: Vec<Value>) {
    s.put("/index.json", json!({ "schema": 1, "extensions": entries }).to_string().into_bytes());
}

/// The TOML sample as a zip, with its version changed to `version`.
fn toml_zip(version: &str) -> Vec<u8> {
    let dir = temp_dir("mkt-src").join("toml-language");
    fsx::copy_extension(&samples().join("toml-language"), &dir).unwrap();
    let mut pkg: Value = serde_json::from_str(&fs::read_to_string(dir.join("package.json")).unwrap()).unwrap();
    pkg["version"] = json!(version);
    fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
    zip_folder(&dir, "toml-language/")
}

fn staging_count(r: &Rig) -> usize {
    let s = r.root().join(".staging");
    if s.exists() { fs::read_dir(&s).unwrap().count() } else { 0 }
}

fn by_id<'a>(v: &'a Value, id: &str) -> &'a Value {
    v["extensions"].as_array().unwrap().iter().find(|e| e["id"] == id).unwrap()
}

fn list_update(r: &Rig, id: &str) -> Value {
    r.svc().list().as_array().unwrap().iter().find(|x| x["id"] == id).unwrap()["update"].clone()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn fetches_caches_for_an_hour_and_refreshes_on_request() {
    let s = Server::start();
    let zip = toml_zip("1.0.0");
    publish(&s, vec![entry(&s, TOML, "1.0.0", &zip, "/toml.zip"), json!({ "id": "broken" })]);
    let r = rig(&s.url("/index.json"), true);

    let m = r.ok("ext:marketplace", json!([])).await;
    assert_eq!((m["source"].as_str(), m["offline"].as_bool()), (Some("network"), Some(false)));
    assert_eq!(m["url"], s.url("/index.json"));
    assert_eq!(m["extensions"].as_array().unwrap().len(), 1);
    assert!(m["warnings"][0].as_str().unwrap().starts_with("entry 2 (broken):"));
    let e = by_id(&m, TOML);
    assert_eq!((e["compatible"].as_bool(), e["installed"].is_null(), e["update"].as_bool()), (Some(true), true, Some(false)));
    assert_eq!(e["engine"], ">=0.1.0 <1");
    assert_eq!(e["permissions"], json!([]));
    let cache = r.host.user_data().join(CACHE_FILE);
    assert!(cache.is_file());

    assert_eq!(r.ok("ext:marketplace", json!([])).await["source"], "cache");
    assert_eq!(s.hits("/index.json"), 1, "a fresh cache is used without the network");
    assert_eq!(r.ok("ext:marketplace", json!([{ "refresh": true }])).await["source"], "network");
    assert_eq!(s.hits("/index.json"), 2);

    // older than an hour: fetched again
    let mut c: Value = serde_json::from_slice(&fs::read(&cache).unwrap()).unwrap();
    c["fetchedAt"] = json!(fsx::now_ms() - 2 * 3_600_000);
    fs::write(&cache, c.to_string()).unwrap();
    assert_eq!(r.ok("ext:marketplace", json!([])).await["source"], "network");
    assert_eq!(s.hits("/index.json"), 3);

    // a cache written for another index URL is not used
    set_url(&r, &s.url("/other.json")).await;
    assert!(r.err("ext:marketplace", json!([])).await.contains("HTTP 404"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn offline_falls_back_to_the_cache_of_any_age() {
    let s = Server::start();
    let zip = toml_zip("1.0.0");
    publish(&s, vec![entry(&s, TOML, "1.0.0", &zip, "/toml.zip")]);
    let r = rig(&s.url("/index.json"), true);

    s.down.store(true, Ordering::SeqCst);
    let e = r.err("ext:marketplace", json!([])).await;
    assert!(e.starts_with("cannot load the extension marketplace:"), "{e}");

    s.down.store(false, Ordering::SeqCst);
    r.ok("ext:marketplace", json!([])).await;
    s.down.store(true, Ordering::SeqCst);
    let m = r.ok("ext:marketplace", json!([{ "refresh": true }])).await;
    assert_eq!((m["source"].as_str(), m["offline"].as_bool()), (Some("cache"), Some(true)));
    assert!(!m["error"].as_str().unwrap().is_empty());
    assert_eq!(m["extensions"].as_array().unwrap().len(), 1);

    // a server error or a broken index also falls back
    s.down.store(false, Ordering::SeqCst);
    s.put_route("/index.json", Route::Body { status: 500, body: vec![], length: true });
    let m = r.ok("ext:marketplace", json!([{ "refresh": true }])).await;
    assert!(m["error"].as_str().unwrap().contains("HTTP 500"));
    s.put("/index.json", b"{ not json".to_vec());
    let m = r.ok("ext:marketplace", json!([{ "refresh": true }])).await;
    assert!(m["error"].as_str().unwrap().contains("not valid JSON"));
    s.put("/index.json", br#"{"schema": 2, "extensions": []}"#.to_vec());
    let m = r.ok("ext:marketplace", json!([{ "refresh": true }])).await;
    assert!(m["error"].as_str().unwrap().contains("schema"));
    assert_eq!(m["extensions"].as_array().unwrap().len(), 1, "the last good index is kept");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn installs_through_the_normal_flow_and_detects_updates() {
    let s = Server::start();
    let v1 = toml_zip("1.0.0");
    s.put("/toml-1.0.0.zip", v1.clone());
    publish(&s, vec![entry(&s, TOML, "1.0.0", &v1, "/toml-1.0.0.zip")]);
    let r = rig(&s.url("/index.json"), true);

    let info = r.ok("ext:marketplaceInstall", json!([TOML])).await;
    assert_eq!((info["id"].as_str(), info["version"].as_str(), info["marketplace"].as_bool()), (Some(TOML), Some("1.0.0"), Some(true)));
    assert!(info["replaces"].is_null());
    assert_eq!(staging_count(&r), 1, "only the staged folder, the downloaded zip is gone");
    r.ok("ext:install", json!([info["token"]])).await;
    assert!(r.root().join(format!("{TOML}-1.0.0/package.json")).is_file());
    assert!(list_update(&r, TOML).is_null());
    assert_eq!(by_id(&r.ok("ext:marketplace", json!([])).await, TOML)["installed"], "1.0.0");

    // the index moves on: ext:list reports the update from the cache, ext:marketplace marks it
    let v2 = toml_zip("1.1.0");
    s.put("/toml-1.1.0.zip", v2.clone());
    publish(&s, vec![entry(&s, TOML, "1.1.0", &v2, "/toml-1.1.0.zip")]);
    let m = r.ok("ext:marketplace", json!([{ "refresh": true }])).await;
    assert_eq!(by_id(&m, TOML)["update"], true);
    assert_eq!(list_update(&r, TOML), "1.1.0");
    assert_eq!(r.ok("ext:list", json!([])).await[0]["update"], "1.1.0");

    let info = r.ok("ext:marketplaceInstall", json!([TOML])).await;
    assert_eq!(info["replaces"], "1.0.0");
    r.ok("ext:install", json!([info["token"]])).await;
    assert!(r.root().join(format!("{TOML}-1.1.0")).is_dir());
    assert!(!r.root().join(format!("{TOML}-1.0.0")).exists());
    assert!(list_update(&r, TOML).is_null());

    // a newer version that needs another TextMason is not offered as an update and cannot be installed
    let mut e = entry(&s, TOML, "2.0.0", &v2, "/toml-1.1.0.zip");
    e["engines"]["textmason"] = json!("^9.0.0");
    publish(&s, vec![e]);
    let m = r.ok("ext:marketplace", json!([{ "refresh": true }])).await;
    assert_eq!((by_id(&m, TOML)["compatible"].as_bool(), by_id(&m, TOML)["update"].as_bool()), (Some(false), Some(false)));
    assert!(list_update(&r, TOML).is_null());
    assert!(r.err("ext:marketplaceInstall", json!([TOML])).await.contains("requires TextMason ^9.0.0"));
    assert!(r.err("ext:marketplaceInstall", json!(["nobody.nothing"])).await.contains("not in the marketplace"));
    assert!(r.err("ext:marketplaceInstall", json!([""])).await.contains("id must be"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn refuses_a_download_whose_checksum_or_size_does_not_match() {
    let s = Server::start();
    let zip = toml_zip("1.0.0");
    let r = rig(&s.url("/index.json"), true);

    // bad SHA-256: refused before unpacking, nothing staged or installed
    let mut tampered = zip.clone();
    let last = tampered.len() - 30;
    tampered[last] ^= 0xff;
    s.put("/toml.zip", tampered);
    publish(&s, vec![entry(&s, TOML, "1.0.0", &zip, "/toml.zip")]);
    let e = r.err("ext:marketplaceInstall", json!([TOML])).await;
    assert!(e.contains("SHA-256 does not match"), "{e}");
    assert_eq!(staging_count(&r), 0);

    // larger than the index says, announced by Content-Length and without it
    let mut big = zip.clone();
    big.extend_from_slice(&[0; 64]);
    s.put("/toml.zip", big.clone());
    let e = r.err("ext:marketplaceInstall", json!([TOML])).await;
    assert!(e.contains("larger than") && e.contains(&zip.len().to_string()), "{e}");
    s.put_route("/toml.zip", Route::Body { status: 200, body: big, length: false });
    assert!(r.err("ext:marketplaceInstall", json!([TOML])).await.contains("larger than"));
    // shorter than the index says
    s.put("/toml.zip", zip[..zip.len() - 10].to_vec());
    assert!(r.err("ext:marketplaceInstall", json!([TOML])).await.contains("the index lists"));
    // missing file
    s.routes.lock().unwrap().remove("/toml.zip");
    assert!(r.err("ext:marketplaceInstall", json!([TOML])).await.contains("HTTP 404"));

    // an entry over the size limit is left out of the catalog
    let mut huge = entry(&s, TOML, "1.0.0", &zip, "/toml.zip");
    huge["size"] = json!(MAX_EXTENSION_BYTES + 1);
    publish(&s, vec![huge]);
    let m = r.ok("ext:marketplace", json!([{ "refresh": true }])).await;
    assert!(m["extensions"].as_array().unwrap().is_empty());
    assert!(m["warnings"][0].as_str().unwrap().contains("larger than 100 MB"));
    assert!(r.err("ext:marketplaceInstall", json!([TOML])).await.contains("not in the marketplace"));
    assert!(r.svc().list().as_array().unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_package_that_is_not_what_the_index_lists_is_discarded() {
    let s = Server::start();
    let zip = toml_zip("1.0.0");
    s.put("/toml.zip", zip.clone());
    // the index claims a different version than the package holds
    publish(&s, vec![entry(&s, TOML, "1.2.0", &zip, "/toml.zip")]);
    let r = rig(&s.url("/index.json"), true);
    let e = r.err("ext:marketplaceInstall", json!([TOML])).await;
    assert!(e.contains("the package is textmason-samples.toml-language 1.0.0, but the marketplace lists"), "{e}");
    assert_eq!(staging_count(&r), 0);

    // a valid hash of an invalid package: the existing validation still runs
    let junk = make_zip(&[Z { name: "package.json".into(), data: b"{}".to_vec(), ..Default::default() }], false);
    s.put("/junk.zip", junk.clone());
    publish(&s, vec![entry(&s, TOML, "1.0.0", &junk, "/junk.zip")]);
    r.ok("ext:marketplace", json!([{ "refresh": true }])).await;
    assert!(r.err("ext:marketplaceInstall", json!([TOML])).await.contains("invalid extension"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn risky_permissions_still_need_the_native_confirmation() {
    let s = Server::start();
    let dir = write_ext(&temp_dir("mkt-risky").join("net"), json!({ "name": "net", "permissions": ["network"] }), &[]);
    let zip = zip_folder(&dir, "");
    s.put("/net.zip", zip.clone());
    let mut e = entry(&s, "test.net", "1.0.0", &zip, "/net.zip");
    e["permissions"] = json!(["network"]);
    publish(&s, vec![e]);
    let r = rig(&s.url("/index.json"), true);
    let m = r.ok("ext:marketplace", json!([])).await;
    assert_eq!(by_id(&m, "test.net")["permissions"][0]["id"], "network");
    assert!(by_id(&m, "test.net")["permissions"][0]["description"].is_string());

    let info = r.ok("ext:marketplaceInstall", json!(["test.net"])).await;
    // MockHost answers the last button (Cancel) unless told otherwise
    assert_eq!(r.err("ext:install", json!([info["token"]])).await, "installation cancelled");
    let info = r.ok("ext:marketplaceInstall", json!(["test.net"])).await;
    r.host.mock.answer(&[0]);
    r.ok("ext:install", json!([info["token"]])).await;
    assert_eq!(r.svc().list()[0]["id"], "test.net");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn redirects_are_followed_only_to_allowed_links() {
    let s = Server::start();
    let zip = toml_zip("1.0.0");
    s.put("/real.zip", zip.clone());
    s.put_route("/moved.zip", Route::Redirect(s.url("/real.zip")));
    publish(&s, vec![entry(&s, TOML, "1.0.0", &zip, "/moved.zip")]);
    let r = rig(&s.url("/index.json"), true);
    assert_eq!(r.ok("ext:marketplaceInstall", json!([TOML])).await["version"], "1.0.0");

    s.put_route("/moved.zip", Route::Redirect("file:///etc/passwd".into()));
    let e = r.err("ext:marketplaceInstall", json!([TOML])).await;
    assert!(e.contains("refused a redirect"), "{e}");
    s.put_route("/moved.zip", Route::Redirect(s.url("/moved.zip")));
    assert!(r.err("ext:marketplaceInstall", json!([TOML])).await.contains("too many redirects"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn without_the_test_flag_only_https_is_accepted() {
    let s = Server::start();
    let r = rig(&s.url("/index.json"), false);
    let e = r.err("ext:marketplace", json!([])).await;
    assert!(e.contains("extensions.marketplaceUrl") && e.contains("only https://"), "{e}");
    assert_eq!(s.hits("/index.json"), 0, "nothing was requested");

    // a cached index with http downloads (written by a test-mode run) is not trusted either
    let zip = toml_zip("1.0.0");
    let https = "https://127.0.0.1:9/index.json";
    let index = json!({ "schema": 1, "extensions": [entry(&s, TOML, "1.0.0", &zip, "/toml.zip")] });
    crate::market::write_cache(&r.host.user_data().join(CACHE_FILE), https, fsx::now_ms(), &index).unwrap();
    set_url(&r, https).await;
    let m = r.ok("ext:marketplace", json!([])).await;
    assert_eq!(m["source"], "cache");
    assert!(m["extensions"].as_array().unwrap().is_empty());
    assert!(m["warnings"][0].as_str().unwrap().contains("only https://"));

    // the default index is used when the setting is empty
    set_url(&r, " ").await;
    assert_eq!(r.svc().market_url(), crate::market::DEFAULT_INDEX_URL);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_ready_to_publish_samples_install_from_their_index() {
    let docs = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/marketplace");
    let mut index: Value = serde_json::from_str(&fs::read_to_string(docs.join("index.example.json")).unwrap()).unwrap();
    let parsed = crate::market::parse_index(&index, false).unwrap();
    assert_eq!((parsed.entries.len(), parsed.warnings.len()), (2, 0), "{:?}", parsed.warnings);
    // serve the packaged zips locally under the file names the index links to
    let s = Server::start();
    for e in index["extensions"].as_array_mut().unwrap() {
        let file = e["download"].as_str().unwrap().rsplit('/').next().unwrap().to_string();
        let zip = fs::read(docs.join("dist").join(&file)).unwrap();
        assert_eq!((sha256_hex(&zip), zip.len() as u64), (e["sha256"].as_str().unwrap().to_string(), e["size"].as_u64().unwrap()), "{file} matches its entry");
        s.put(&format!("/{file}"), zip);
        e["download"] = json!(s.url(&format!("/{file}")));
    }
    s.put("/index.json", index.to_string().into_bytes());
    let r = rig(&s.url("/index.json"), true);
    for id in [TOML, "textmason-samples.word-count-plus"] {
        let info = r.ok("ext:marketplaceInstall", json!([id])).await;
        r.ok("ext:install", json!([info["token"]])).await;
    }
    let m = r.ok("ext:marketplace", json!([])).await;
    assert!(m["extensions"].as_array().unwrap().iter().all(|e| e["installed"] == "1.0.0" && e["update"] == false));
}
