//! Extension marketplace without a server: the catalog is one JSON index file (usually in a GitHub repository,
//! served by raw.githubusercontent.com) that lists, for each extension, an HTTPS link to its .zip and the zip's
//! SHA-256. The index is cached for an hour and used offline; a download must match the listed size and hash
//! before it is unpacked, and then goes through the same inspect / install path as a local .zip.
use crate::fsx::{now_ms, random_hex};
use crate::manifest::{permission_description, permission_list, NAME};
use crate::semver::{compare_semver, parse_range, parse_semver, satisfies};
use crate::service::{blocking, Service};
use crate::zip::{mb, MAX_EXTENSION_BYTES};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::cmp::Ordering;
use std::fs;
use std::path::Path;
use std::sync::{Arc, Once};
use std::time::Duration;

pub const DEFAULT_INDEX_URL: &str = "https://raw.githubusercontent.com/niranjanvaramballi/textmason-extensions/main/index.json";
pub const SETTING: &str = "extensions.marketplaceUrl";
pub const CACHE_TTL_MS: u64 = 60 * 60 * 1000;
pub const CACHE_FILE: &str = "marketplace-cache.json";
const MAX_INDEX_BYTES: u64 = 5 * 1024 * 1024;
const MAX_REDIRECTS: usize = 5;
const INDEX_TIMEOUT: Duration = Duration::from_secs(30);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(300);

/// One extension as the index lists it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Entry {
    pub id: String,
    pub name: String,
    pub publisher: String,
    pub description: String,
    pub version: String,
    pub engines: Value,
    pub permissions: Vec<String>,
    pub download: String,
    pub sha256: String,
    pub size: u64,
    pub homepage: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
}

impl Entry {
    pub fn engine(&self) -> &str {
        self.engines.get("textmason").and_then(Value::as_str).unwrap_or("")
    }
}

/// Valid entries plus one warning per entry that was left out, so one bad entry does not hide the catalog.
#[derive(Debug, Default)]
pub struct Index {
    pub entries: Vec<Entry>,
    pub warnings: Vec<String>,
}

/// `http` is accepted only when `allow_http` is set, which only tests do (they serve the index from localhost).
pub fn check_url(url: &str, allow_http: bool) -> Result<reqwest::Url, String> {
    let u = reqwest::Url::parse(url).map_err(|_| format!("not a valid URL: {url}"))?;
    if !(u.scheme() == "https" || (allow_http && u.scheme() == "http")) {
        return Err(format!("only https:// links are allowed: {url}"));
    }
    if u.host_str().is_none_or(str::is_empty) {
        return Err(format!("not a valid URL: {url}"));
    }
    if !u.username().is_empty() || u.password().is_some() {
        return Err("links with a user name or password are not allowed".into());
    }
    Ok(u)
}

fn text(e: &Value, key: &str, required: bool) -> Result<String, String> {
    match e.get(key) {
        Some(Value::String(s)) if !s.trim().is_empty() => Ok(s.clone()),
        None | Some(Value::Null) if !required => Ok(String::new()),
        _ => Err(format!("{key} must be a non-empty string")),
    }
}

fn is_sha256(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn entry(e: &Value, allow_http: bool) -> Result<Entry, String> {
    if !e.is_object() {
        return Err("must be an object".into());
    }
    let id = text(e, "id", true)?;
    let publisher = text(e, "publisher", true)?;
    let ext_name = id.strip_prefix(&format!("{publisher}.")).unwrap_or("");
    if !NAME.is_match(&publisher) || !NAME.is_match(ext_name) {
        return Err("id must be <publisher>.<name> in lower-case letters, digits and dashes".into());
    }
    let version = text(e, "version", true)?;
    if parse_semver(&version).is_none() {
        return Err(format!("version is not a semantic version: {version}"));
    }
    let engines = e.get("engines").cloned().unwrap_or(Value::Null);
    if engines.get("textmason").and_then(Value::as_str).and_then(parse_range).is_none() {
        return Err("engines.textmason must be a version range such as ^0.2.0".into());
    }
    let permissions: Vec<String> = match e.get("permissions") {
        None => vec![],
        Some(Value::Array(a)) => a.iter().map(|p| p.as_str().map(String::from).ok_or("permissions must be strings")).collect::<Result<_, _>>()?,
        Some(_) => return Err("permissions must be an array".into()),
    };
    if let Some(p) = permissions.iter().find(|p| permission_description(p).is_none()) {
        return Err(format!("unknown permission: {p}"));
    }
    let download = text(e, "download", true)?;
    check_url(&download, allow_http).map_err(|err| format!("download: {err}"))?;
    let sha256 = text(e, "sha256", true)?.to_ascii_lowercase();
    if !is_sha256(&sha256) {
        return Err("sha256 must be 64 hexadecimal digits".into());
    }
    let size = e.get("size").and_then(Value::as_u64).filter(|s| *s > 0).ok_or("size must be a positive whole number of bytes")?;
    if size > MAX_EXTENSION_BYTES {
        return Err(format!("package is larger than {} MB", mb(MAX_EXTENSION_BYTES)));
    }
    let homepage = text(e, "homepage", true)?;
    check_url(&homepage, false).map_err(|err| format!("homepage: {err}"))?;
    let icon = Some(text(e, "icon", false)?).filter(|s| !s.is_empty());
    if let Some(i) = &icon {
        check_url(i, allow_http).map_err(|err| format!("icon: {err}"))?;
    }
    Ok(Entry { id: id.clone(), name: text(e, "name", true)?, publisher, description: text(e, "description", false)?, version, engines, permissions, download, sha256, size, homepage, icon })
}

pub fn parse_index(v: &Value, allow_http: bool) -> Result<Index, String> {
    if v.get("schema").and_then(Value::as_u64) != Some(1) {
        return Err("unsupported marketplace index (expected \"schema\": 1)".into());
    }
    let list = v.get("extensions").and_then(Value::as_array).ok_or("the marketplace index has no \"extensions\" list")?;
    let mut out = Index::default();
    for (i, e) in list.iter().enumerate() {
        let label = e.get("id").and_then(Value::as_str).map_or(format!("entry {}", i + 1), |id| format!("entry {} ({id})", i + 1));
        match entry(e, allow_http) {
            Ok(x) if out.entries.iter().any(|y| y.id == x.id) => out.warnings.push(format!("{label}: listed twice, the first one is used")),
            Ok(x) => out.entries.push(x),
            Err(err) => out.warnings.push(format!("{label}: {err}")),
        }
    }
    Ok(out)
}

/// True when `available` is a later version than `installed`; unreadable versions never count as updates.
pub fn is_newer(installed: &str, available: &str) -> bool {
    match (parse_semver(installed), parse_semver(available)) {
        (Some(a), Some(b)) => compare_semver(&b, &a) == Ordering::Greater,
        _ => false,
    }
}

/// A cache younger than an hour is used without asking the network; a clock that went backwards makes it stale.
pub fn is_fresh(fetched_at: u64, now: u64) -> bool {
    now >= fetched_at && now - fetched_at < CACHE_TTL_MS
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Cache {
    url: String,
    fetched_at: u64,
    index: Value,
}

/// The cached index for `url`; a cache written for another URL does not count.
pub fn read_cache(file: &Path, url: &str) -> Option<(u64, Value)> {
    let c: Cache = serde_json::from_slice(&fs::read(file).ok()?).ok()?;
    (c.url == url).then_some((c.fetched_at, c.index))
}

pub fn write_cache(file: &Path, url: &str, fetched_at: u64, index: &Value) -> Result<(), String> {
    let text = serde_json::to_vec(&Cache { url: url.into(), fetched_at, index: index.clone() }).map_err(|e| e.to_string())?;
    let tmp = file.with_extension("json.tmp");
    fs::write(&tmp, text).and_then(|_| fs::rename(&tmp, file)).map_err(|e| format!("cannot save the marketplace cache: {e}"))
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

fn client(allow_http: bool, timeout: Duration, app_version: &str) -> Result<reqwest::Client, String> {
    static PROVIDER: Once = Once::new();
    // reqwest is built without a bundled provider; another crate may already have installed one, which is fine.
    // ring is deprecated only for lacking post-quantum key exchange; it avoids aws-lc's C/CMake build on every platform.
    #[allow(deprecated)]
    PROVIDER.call_once(|| {
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
    let policy = reqwest::redirect::Policy::custom(move |a| {
        if a.previous().len() >= MAX_REDIRECTS {
            a.error("too many redirects")
        } else if check_url(a.url().as_str(), allow_http).is_err() {
            let to = a.url().to_string();
            a.error(format!("refused a redirect to a non-https link: {to}"))
        } else {
            a.follow()
        }
    });
    let mut b = reqwest::Client::builder()
        .redirect(policy)
        .https_only(!allow_http)
        .connect_timeout(Duration::from_secs(15))
        .timeout(timeout)
        .user_agent(format!("TextMason/{app_version}"));
    if allow_http {
        // tests talk to 127.0.0.1; a proxy from the environment would not reach it
        b = b.no_proxy();
    }
    b.build().map_err(|e| format!("cannot start a network client: {e}"))
}

/// The innermost cause, which says what went wrong ("connection refused") rather than only "error sending request".
fn net_error(e: &reqwest::Error) -> String {
    let mut msg = e.to_string();
    let mut src = std::error::Error::source(e);
    while let Some(s) = src {
        msg = format!("{msg}: {s}");
        src = s.source();
    }
    msg
}

/// GET `url` and read at most `cap` bytes; larger answers are refused before and while reading.
async fn get_capped(c: &reqwest::Client, url: &str, cap: u64, what: &str) -> Result<Vec<u8>, String> {
    let mut res = c.get(url).send().await.map_err(|e| net_error(&e))?;
    if res.status().is_redirection() {
        // a Location that is not an http(s) URL at all never reaches the redirect policy
        let to = res.headers().get(reqwest::header::LOCATION).and_then(|l| l.to_str().ok()).unwrap_or("").to_string();
        return Err(format!("refused a redirect to a non-https link: {to}"));
    }
    if !res.status().is_success() {
        return Err(format!("{url}: HTTP {}", res.status().as_u16()));
    }
    let too_big = || format!("{what} is larger than {cap} bytes");
    if res.content_length().is_some_and(|n| n > cap) {
        return Err(too_big());
    }
    let mut out = Vec::new();
    while let Some(chunk) = res.chunk().await.map_err(|e| net_error(&e))? {
        if out.len() as u64 + chunk.len() as u64 > cap {
            return Err(too_big());
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

/// The index for the current URL and where it came from.
pub(crate) struct Fetched {
    url: String,
    index: Index,
    fetched_at: u64,
    source: &'static str,
    error: Option<String>,
}

impl Service {
    pub(crate) fn market_url(&self) -> String {
        let s = (self.hooks.settings)();
        s.get(SETTING).and_then(Value::as_str).map(str::trim).filter(|u| !u.is_empty()).unwrap_or(DEFAULT_INDEX_URL).to_string()
    }

    /// The cached index (any age), for update detection in `ext:list` without touching the network.
    pub(crate) fn cached_entries(&self) -> Option<Vec<Entry>> {
        let (_, v) = read_cache(&self.market_cache, &self.market_url())?;
        parse_index(&v, self.ctx.allow_plain_http).ok().map(|i| i.entries)
    }

    async fn fetch_index(self: &Arc<Self>, refresh: bool) -> Result<Fetched, String> {
        let url = self.market_url();
        check_url(&url, self.ctx.allow_plain_http).map_err(|e| format!("{SETTING}: {e}"))?;
        let (file, u) = (self.market_cache.clone(), url.clone());
        let cached = blocking(move || read_cache(&file, &u)).await?;
        let allow_http = self.ctx.allow_plain_http;
        let parse_cached = |c: &Option<(u64, Value)>| c.as_ref().and_then(|(at, v)| parse_index(v, allow_http).ok().map(|i| (*at, i)));
        let now = now_ms();
        if !refresh {
            if let Some((at, index)) = parse_cached(&cached).filter(|(at, _)| is_fresh(*at, now)) {
                return Ok(Fetched { url, index, fetched_at: at, source: "cache", error: None });
            }
        }
        let fetched = async {
            let c = client(allow_http, INDEX_TIMEOUT, &self.ctx.app_version)?;
            let bytes = get_capped(&c, &url, MAX_INDEX_BYTES, "the marketplace index").await?;
            let v: Value = serde_json::from_slice(&bytes).map_err(|e| format!("the marketplace index is not valid JSON: {e}"))?;
            parse_index(&v, allow_http).map(|i| (v, i))
        }
        .await;
        match fetched {
            Ok((v, index)) => {
                let (file, u) = (self.market_cache.clone(), url.clone());
                if let Err(e) = blocking(move || write_cache(&file, &u, now, &v)).await? {
                    self.log(&e, "error", None);
                }
                Ok(Fetched { url, index, fetched_at: now, source: "network", error: None })
            }
            Err(e) => match parse_cached(&cached) {
                Some((at, index)) => Ok(Fetched { url, index, fetched_at: at, source: "cache", error: Some(e) }),
                None => Err(format!("cannot load the extension marketplace: {e}")),
            },
        }
    }

    fn compatible(&self, e: &Entry) -> bool {
        satisfies(&self.ctx.app_version, e.engine())
    }

    /// `update` of an `ext:list` entry: the marketplace version when it is newer and runs on this TextMason, else null.
    pub(crate) fn update_for(&self, market: &[Entry], id: &str, installed: Option<&str>) -> Value {
        match (market.iter().find(|e| e.id == id), installed) {
            (Some(e), Some(i)) if self.compatible(e) && is_newer(i, &e.version) => json!(e.version),
            _ => Value::Null,
        }
    }

    /// `ext:marketplace`: the catalog with each entry's installed version and whether an update is available.
    pub async fn marketplace(self: &Arc<Self>, refresh: bool) -> Result<Value, String> {
        let f = self.fetch_index(refresh).await?;
        self.loaded().await?;
        let st = self.st();
        let cards: Vec<Value> = f
            .index
            .entries
            .iter()
            .map(|e| {
                let installed = st.installed.get(&e.id).and_then(|r| r.pkg.get("version")).and_then(Value::as_str);
                let compatible = self.compatible(e);
                let mut v = serde_json::to_value(e).unwrap_or(Value::Null);
                v["permissions"] = permission_list(&e.permissions);
                v["engine"] = json!(e.engine());
                v["compatible"] = json!(compatible);
                v["installed"] = json!(installed);
                v["update"] = json!(compatible && installed.is_some_and(|i| is_newer(i, &e.version)));
                v
            })
            .collect();
        Ok(json!({
            "url": f.url, "fetchedAt": f.fetched_at, "source": f.source, "offline": f.error.is_some(), "error": f.error,
            "warnings": f.index.warnings, "extensions": cards,
        }))
    }

    /// `ext:marketplaceInstall`: download, check size and SHA-256, then stage the archive exactly like `ext:inspect`.
    /// The answer is the same confirmation info (with a token for `ext:install`, which asks about risky permissions).
    pub async fn marketplace_install(self: &Arc<Self>, id: &str) -> Result<Value, String> {
        let f = self.fetch_index(false).await?;
        let e = f.index.entries.into_iter().find(|e| e.id == id).ok_or_else(|| format!("not in the marketplace: {id}"))?;
        if !self.compatible(&e) {
            return Err(format!("{} {} requires TextMason {} (this is {})", e.id, e.version, e.engine(), self.ctx.app_version));
        }
        check_url(&e.download, self.ctx.allow_plain_http)?;
        let c = client(self.ctx.allow_plain_http, DOWNLOAD_TIMEOUT, &self.ctx.app_version)?;
        let bytes = get_capped(&c, &e.download, e.size, &format!("the download of {}", e.id)).await.map_err(|err| format!("download failed: {err}"))?;
        if bytes.len() as u64 != e.size {
            return Err(format!("download failed: {} bytes received, the index lists {}", bytes.len(), e.size));
        }
        if sha256_hex(&bytes) != e.sha256 {
            return Err(format!("download of {} refused: its SHA-256 does not match the marketplace index", e.id));
        }
        let staging = self.staging.clone();
        let zip = blocking(move || -> Result<std::path::PathBuf, String> {
            fs::create_dir_all(&staging).map_err(|err| err.to_string())?;
            let p = staging.join(format!("{}.zip", random_hex(8)?));
            fs::write(&p, &bytes).map_err(|err| err.to_string())?;
            Ok(p)
        })
        .await??;
        let info = self.inspect(&zip.to_string_lossy()).await;
        let _ = blocking(move || {
            let _ = fs::remove_file(&zip);
        })
        .await;
        let mut info = info?;
        if info["id"] != json!(e.id) || info["version"] != json!(e.version) {
            if let Some(t) = info["token"].as_str() {
                self.discard(t).await;
            }
            return Err(format!("the package is {} {}, but the marketplace lists {} {}", info["id"].as_str().unwrap_or("?"), info["version"].as_str().unwrap_or("?"), e.id, e.version));
        }
        info["marketplace"] = json!(true);
        Ok(info)
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use tm_core::testing::temp_dir;

    fn good() -> Value {
        json!({
            "id": "acme.demo", "name": "Demo", "publisher": "acme", "description": "d", "version": "1.2.3",
            "engines": { "textmason": "^0.2.0" }, "permissions": ["clipboard"], "download": "https://example.com/demo-1.2.3.zip",
            "sha256": "AB".repeat(32), "size": 1234, "homepage": "https://example.com", "icon": "https://example.com/i.png",
        })
    }

    fn with(k: &str, v: Value) -> Value {
        let mut e = good();
        if v.is_null() {
            e.as_object_mut().unwrap().remove(k);
        } else {
            e[k] = v;
        }
        e
    }

    #[test]
    fn urls_must_be_https_without_credentials() {
        assert!(check_url("https://raw.githubusercontent.com/a/b/main/index.json", false).is_ok());
        assert!(check_url("http://example.com/x", false).unwrap_err().contains("only https://"));
        assert!(check_url("http://127.0.0.1:1/x", true).is_ok());
        assert!(check_url("ftp://example.com/x", true).unwrap_err().contains("only https://"));
        assert!(check_url("file:///etc/passwd", true).is_err());
        assert!(check_url("not a url", false).unwrap_err().contains("not a valid URL"));
        assert!(check_url("https://user:pw@example.com/x", false).unwrap_err().contains("password"));
        assert!(check_url("https://user@example.com/x", false).is_err());
    }

    #[test]
    fn index_entries_are_validated_one_by_one() {
        let i = parse_index(&json!({ "schema": 1, "extensions": [good()] }), false).unwrap();
        assert!(i.warnings.is_empty(), "{:?}", i.warnings);
        let e = &i.entries[0];
        assert_eq!((e.id.as_str(), e.engine(), e.sha256.as_str(), e.size), ("acme.demo", "^0.2.0", "ab".repeat(32).as_str(), 1234));
        assert_eq!(e.icon.as_deref(), Some("https://example.com/i.png"));
        let v = serde_json::to_value(with("icon", Value::Null)).unwrap();
        assert!(parse_index(&json!({ "schema": 1, "extensions": [v] }), false).unwrap().entries[0].icon.is_none());

        let bad = [
            (with("id", json!("other.demo")), "id must be"),
            (with("id", json!("acme.Demo")), "id must be"),
            (with("id", json!(5)), "id must be a non-empty string"),
            (with("name", json!("")), "name must be"),
            (with("version", json!("1.2")), "semantic version"),
            (with("engines", json!({})), "engines.textmason"),
            (with("engines", json!({ "textmason": "!!" })), "engines.textmason"),
            (with("permissions", json!(["root"])), "unknown permission: root"),
            (with("permissions", json!("network")), "must be an array"),
            (with("permissions", json!([1])), "must be strings"),
            (with("download", json!("http://example.com/x.zip")), "download: only https://"),
            (with("download", Value::Null), "download must be"),
            (with("sha256", json!("abc")), "64 hexadecimal"),
            (with("sha256", json!("zz".repeat(32))), "64 hexadecimal"),
            (with("size", json!(0)), "size must be"),
            (with("size", json!(-4)), "size must be"),
            (with("size", json!(MAX_EXTENSION_BYTES + 1)), "larger than 100 MB"),
            (with("homepage", json!("javascript:alert(1)")), "homepage: only https://"),
            (with("icon", json!("http://example.com/i.png")), "icon: only https://"),
            (json!("text"), "must be an object"),
        ];
        for (e, want) in bad {
            let i = parse_index(&json!({ "schema": 1, "extensions": [e, good()] }), false).unwrap();
            assert_eq!(i.entries.len(), 1);
            assert!(i.warnings[0].contains(want), "{want}: {:?}", i.warnings);
        }
        let dup = parse_index(&json!({ "schema": 1, "extensions": [good(), with("version", json!("9.0.0"))] }), false).unwrap();
        assert_eq!((dup.entries.len(), dup.entries[0].version.as_str()), (1, "1.2.3"));
        assert!(dup.warnings[0].starts_with("entry 2 (acme.demo): listed twice"));
        // plain http downloads only in test mode
        assert_eq!(parse_index(&json!({ "schema": 1, "extensions": [with("download", json!("http://127.0.0.1/x.zip"))] }), true).unwrap().entries.len(), 1);
    }

    #[test]
    fn the_index_needs_schema_1_and_a_list() {
        assert!(parse_index(&json!({ "extensions": [] }), false).unwrap_err().contains("schema"));
        assert!(parse_index(&json!({ "schema": 2, "extensions": [] }), false).unwrap_err().contains("schema"));
        assert!(parse_index(&json!({ "schema": 1 }), false).unwrap_err().contains("\"extensions\""));
        assert!(parse_index(&json!([]), false).is_err());
    }

    #[test]
    fn versions_and_cache_age() {
        assert!(is_newer("1.0.0", "1.0.1"));
        assert!(is_newer("1.0.0-beta.1", "1.0.0"));
        assert!(!is_newer("1.0.0", "1.0.0"));
        assert!(!is_newer("2.0.0", "1.9.9"));
        assert!(!is_newer("garbage", "1.0.0"));
        assert!(!is_newer("1.0.0", "garbage"));
        assert!(is_fresh(1000, 1000 + CACHE_TTL_MS - 1));
        assert!(!is_fresh(1000, 1000 + CACHE_TTL_MS));
        assert!(!is_fresh(5000, 1000), "a clock that went backwards");
    }

    #[test]
    fn cache_round_trip_is_tied_to_the_url() {
        let f = temp_dir("mkt-cache").join(CACHE_FILE);
        assert!(read_cache(&f, "https://a/x").is_none());
        write_cache(&f, "https://a/x", 42, &json!({ "schema": 1 })).unwrap();
        assert_eq!(read_cache(&f, "https://a/x"), Some((42, json!({ "schema": 1 }))));
        assert!(read_cache(&f, "https://b/x").is_none());
        fs::write(&f, "{ broken").unwrap();
        assert!(read_cache(&f, "https://a/x").is_none());
        assert!(write_cache(&f.join("no-dir/x.json"), "u", 1, &json!({})).unwrap_err().contains("cannot save"));
    }

    #[test]
    fn sha256_known_answer() {
        assert_eq!(sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }
}
