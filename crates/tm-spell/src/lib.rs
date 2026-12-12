//! Spell checking (`spell:check`, `spell:suggest`, `spell:add`): the stock en_US Hunspell dictionary compiled into the
//! binary, plus the user's personal words in the `spelling` store (`{ "words": [...] }` in the user-data folder).
use serde_json::{json, Value};
use spellbook::Dictionary;
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use tm_core::{ok, Args, Host, Res};

const AFF: &str = include_str!("../dict/en_US.aff");
const DIC: &str = include_str!("../dict/en_US.dic");
const MAX_WORDS: usize = 20_000;
const MAX_SUGGESTIONS: usize = 8;

type Shared = Arc<Mutex<Dictionary>>;

/// One dictionary per user-data folder; the async lock is held while loading so concurrent first calls load once.
static CACHE: OnceLock<tokio::sync::Mutex<HashMap<PathBuf, Shared>>> = OnceLock::new();

pub async fn handle<H: Host>(host: &H, channel: &str, args: &[Value]) -> Option<Res> {
    let a = Args(args);
    Some(match channel {
        "spell:check" => check(host, a.val(0)).await,
        "spell:suggest" => suggest(host, a.val(0)).await,
        "spell:add" => add(host, a.val(0)).await,
        _ => return None,
    })
}

/// Valid distinct words (non-empty, under 64 UTF-16 units like the JS length test), capped at `MAX_WORDS`.
fn words<'a>(list: impl Iterator<Item = &'a Value>) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for w in list.filter_map(Value::as_str) {
        let n = w.encode_utf16().count();
        if n > 0 && n < 64 && seen.insert(w) {
            out.push(w.to_string());
            if out.len() == MAX_WORDS {
                break;
            }
        }
    }
    out
}

fn store_file(dir: &Path) -> PathBuf {
    dir.join("spelling.json")
}

/// The store as saved; anything unreadable or not an object is an empty store (same as a missing file in the JS).
fn read_store(dir: &Path) -> serde_json::Map<String, Value> {
    std::fs::read_to_string(store_file(dir))
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| if let Value::Object(m) = v { Some(m) } else { None })
        .unwrap_or_default()
}

fn write_store(dir: &Path, store: &serde_json::Map<String, Value>) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("Cannot save the personal dictionary: {e}"))?;
    let file = store_file(dir);
    let tmp = file.with_extension("json.tmp");
    let text = serde_json::to_string_pretty(store).map_err(|e| e.to_string())?;
    std::fs::write(&tmp, text).and_then(|_| std::fs::rename(&tmp, &file)).map_err(|e| format!("Cannot save the personal dictionary: {e}"))
}

fn stored_words(store: &serde_json::Map<String, Value>) -> Vec<String> {
    store.get("words").and_then(Value::as_array).map(|l| l.iter().filter_map(|w| w.as_str().map(str::to_string)).collect()).unwrap_or_default()
}

fn build(dir: &Path) -> Result<Dictionary, String> {
    let mut dict = Dictionary::new(AFF, DIC).map_err(|e| format!("Cannot load the dictionary: {e}"))?;
    for w in stored_words(&read_store(dir)) {
        // A personal word that is not valid dictionary syntax (for example one with '/') is simply not learned.
        let _ = dict.add(&w);
    }
    Ok(dict)
}

async fn dictionary<H: Host>(host: &H) -> Result<Shared, String> {
    let dir = host.user_data();
    let mut cache = CACHE.get_or_init(Default::default).lock().await;
    if let Some(d) = cache.get(&dir) {
        return Ok(d.clone());
    }
    let d = dir.clone();
    let dict = tokio::task::spawn_blocking(move || build(&d)).await.map_err(|e| e.to_string())??;
    let shared = Arc::new(Mutex::new(dict));
    cache.insert(dir, shared.clone());
    Ok(shared)
}

fn lock(d: &Shared) -> Result<std::sync::MutexGuard<'_, Dictionary>, String> {
    d.lock().map_err(|_| "The dictionary is unavailable".to_string())
}

fn list_of(v: &Value) -> Result<&Vec<Value>, String> {
    v.as_array().ok_or_else(|| "Expected a list of words".to_string())
}

async fn check<H: Host>(host: &H, list: &Value) -> Res {
    let list = words(list_of(list)?.iter());
    let dict = dictionary(host).await?;
    let dict = lock(&dict)?;
    ok(list.into_iter().filter(|w| !dict.check(w)).collect::<Vec<_>>())
}

async fn suggest<H: Host>(host: &H, word: &Value) -> Res {
    let Some(w) = words(std::iter::once(word)).pop() else { return ok(Vec::<String>::new()) };
    let dict = dictionary(host).await?;
    let mut out = Vec::new();
    lock(&dict)?.suggest(&w, &mut out);
    out.truncate(MAX_SUGGESTIONS);
    ok(out)
}

async fn add<H: Host>(host: &H, word: &Value) -> Res {
    let Some(w) = words(std::iter::once(word)).pop() else { return Ok(json!(false)) };
    let dict = dictionary(host).await?;
    let dir = host.user_data();
    let mut store = read_store(&dir);
    let mut list: BTreeSet<Vec<u16>> = stored_words(&store).iter().map(|s| s.encode_utf16().collect()).collect();
    list.insert(w.encode_utf16().collect());
    // Sorted by UTF-16 code units, which is what the JS default sort does, so the file layout is identical.
    let sorted: Vec<String> = list.into_iter().map(|u| String::from_utf16_lossy(&u)).collect();
    store.insert("words".into(), json!(sorted));
    write_store(&dir, &store)?;
    let _ = lock(&dict)?.add(&w);
    Ok(json!(true))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tm_core::testing::{temp_dir, MockHost};

    fn host() -> MockHost {
        MockHost::new(temp_dir("spell"))
    }
    async fn call(h: &MockHost, ch: &str, a: Value) -> Res {
        handle(h, ch, &[a]).await.unwrap()
    }

    #[tokio::test]
    async fn check_suggest_and_personal_dictionary() {
        let h = host();
        std::fs::write(h.user_data().join("spelling.json"), r#"{"words":["textmason"]}"#).unwrap();
        let r = call(&h, "spell:check", json!(["quick", "quikc", "textmason", "quikc", "", 5])).await.unwrap();
        assert_eq!(r, json!(["quikc"]));
        let s = call(&h, "spell:suggest", json!("quikc")).await.unwrap();
        assert!(s.as_array().unwrap().iter().any(|w| w == "quick"), "{s}");
        assert!(s.as_array().unwrap().len() <= 8);
        assert_eq!(call(&h, "spell:suggest", json!("")).await.unwrap(), json!([]));
        assert_eq!(call(&h, "spell:suggest", json!(7)).await.unwrap(), json!([]));
        assert_eq!(call(&h, "spell:add", json!("Zorblax")).await.unwrap(), json!(true));
        let saved: Value = serde_json::from_str(&std::fs::read_to_string(h.user_data().join("spelling.json")).unwrap()).unwrap();
        assert_eq!(saved, json!({"words": ["Zorblax", "textmason"]}));
        assert_eq!(call(&h, "spell:check", json!(["Zorblax"])).await.unwrap(), json!([]));
        assert_eq!(call(&h, "spell:add", json!("")).await.unwrap(), json!(false));
        assert_eq!(call(&h, "spell:add", json!(null)).await.unwrap(), json!(false));
        let e = call(&h, "spell:check", json!("word")).await.unwrap_err();
        assert!(e.contains("list of words"));
        assert!(handle(&h, "spell:other", &[]).await.is_none());
    }

    #[tokio::test]
    async fn add_keeps_other_fields_sorts_and_survives_a_restart() {
        let h = host();
        std::fs::write(h.user_data().join("spelling.json"), r#"{"words":["b"],"note":1}"#).unwrap();
        call(&h, "spell:add", json!("a")).await.unwrap();
        call(&h, "spell:add", json!("b")).await.unwrap();
        let saved: Value = serde_json::from_str(&std::fs::read_to_string(h.user_data().join("spelling.json")).unwrap()).unwrap();
        assert_eq!(saved, json!({"words": ["a", "b"], "note": 1}));
        // a fresh load (as after an app restart) reads the file again
        let d = build(&h.user_data()).unwrap();
        assert!(d.check("a") && d.check("b"));
        assert!(call(&h, "spell:add", json!("x/y")).await.is_ok());
    }

    #[tokio::test]
    async fn broken_store_is_an_empty_store_and_unwritable_folder_is_an_error() {
        let h = host();
        std::fs::write(h.user_data().join("spelling.json"), "not json").unwrap();
        assert_eq!(call(&h, "spell:check", json!(["hello"])).await.unwrap(), json!([]));
        std::fs::write(h.user_data().join("spelling.json"), "[1]").unwrap();
        assert!(stored_words(&read_store(&h.user_data())).is_empty());
        // the user-data path is a file, so nothing can be saved there
        let blocked = temp_dir("spell-blocked").join("file");
        std::fs::write(&blocked, "").unwrap();
        let h2 = MockHost { dir: blocked, ..MockHost::new(temp_dir("spell-x")) };
        assert!(call(&h2, "spell:add", json!("word")).await.unwrap_err().contains("Cannot save"));
    }

    #[tokio::test]
    async fn dictionary_loads_once_for_concurrent_calls() {
        let h = std::sync::Arc::new(host());
        let mut tasks = vec![];
        for i in 0..4 {
            let h = h.clone();
            tasks.push(tokio::spawn(async move { call(&h, if i % 2 == 0 { "spell:check" } else { "spell:suggest" }, if i % 2 == 0 { json!(["a"]) } else { json!("cta") }).await }));
        }
        for t in tasks {
            assert!(t.await.unwrap().is_ok());
        }
        assert_eq!(CACHE.get().unwrap().lock().await.keys().filter(|k| **k == h.user_data()).count(), 1);
    }

    #[test]
    fn word_filter_limits() {
        let long = "x".repeat(64);
        let ok_len = "y".repeat(63);
        let v = [json!("a"), json!("a"), json!(long), json!(ok_len.clone()), json!(null), json!("")];
        assert_eq!(words(v.iter()), vec!["a".to_string(), ok_len]);
        let many: Vec<Value> = (0..MAX_WORDS + 5).map(|i| json!(format!("w{i}"))).collect();
        assert_eq!(words(many.iter()).len(), MAX_WORDS);
    }
}
