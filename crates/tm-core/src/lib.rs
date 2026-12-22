//! Shared contract between the TextMason service crates and the Tauri shell.
//!
//! Every service crate exposes `pub async fn handle<H: Host>(host: &H, channel: &str, args: &[Value]) -> Option<Res>`:
//! `None` means "not my channel", `Some(result)` is the answer sent back to the UI. The UI side (`window.textmason`)
//! has the same shape as the old Electron bridge: `invoke(channel, ...args)` and `on(event, callback)`.
use base64::Engine;
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::{json, Value};
use std::path::PathBuf;

pub use serde_json;

/// Result of a channel call; the error text is shown to the user, so keep it short and readable.
pub type Res = Result<Value, String>;

/// What a service needs from the application around it.
pub trait Host: Send + Sync + 'static {
    /// Send an event to the UI (`window.textmason.on(channel, ...)`).
    fn emit(&self, channel: &str, payload: Value);
    /// Folder for settings and state (Electron's `userData`).
    fn user_data(&self) -> PathBuf;
    /// Native message box; returns the index of the clicked button (the last button is also the "closed" answer).
    fn ask(&self, title: &str, detail: &str, buttons: &[&str]) -> usize;
    /// Node-style platform name the UI expects: "win32", "darwin" or "linux".
    fn platform(&self) -> &'static str {
        platform()
    }
}

pub fn platform() -> &'static str {
    match std::env::consts::OS {
        "windows" => "win32",
        "macos" => "darwin",
        _ => "linux",
    }
}

/// Positional arguments of a call, with typed accessors that produce readable errors.
#[derive(Clone, Copy)]
pub struct Args<'a>(pub &'a [Value]);

impl<'a> Args<'a> {
    pub fn val(&self, i: usize) -> &'a Value {
        self.0.get(i).unwrap_or(&Value::Null)
    }
    pub fn str(&self, i: usize) -> Result<&'a str, String> {
        self.val(i).as_str().ok_or_else(|| format!("Argument {} must be a string", i + 1))
    }
    pub fn opt_str(&self, i: usize) -> Option<&'a str> {
        self.val(i).as_str()
    }
    pub fn u64(&self, i: usize) -> Result<u64, String> {
        self.val(i).as_u64().ok_or_else(|| format!("Argument {} must be a non-negative number", i + 1))
    }
    pub fn f64(&self, i: usize) -> Result<f64, String> {
        self.val(i).as_f64().ok_or_else(|| format!("Argument {} must be a number", i + 1))
    }
    pub fn bool(&self, i: usize) -> bool {
        self.val(i).as_bool().unwrap_or(false)
    }
    /// Deserialize argument `i`; a missing argument deserializes from null (so `Option<T>` works).
    pub fn de<T: DeserializeOwned>(&self, i: usize) -> Result<T, String> {
        serde_json::from_value(self.val(i).clone()).map_err(|e| format!("Bad argument {}: {e}", i + 1))
    }
    /// Bytes sent by the UI as a Uint8Array (see [`bytes`]).
    pub fn bytes(&self, i: usize) -> Result<Vec<u8>, String> {
        bytes::decode(self.val(i)).ok_or_else(|| format!("Argument {} must be binary data", i + 1))
    }
}

/// Serialize a value as a successful answer.
pub fn ok<T: Serialize>(v: T) -> Res {
    serde_json::to_value(v).map_err(|e| e.to_string())
}

/// Binary data crosses the bridge as `{"__bytes": "<base64>"}`; the UI shim turns it into a Uint8Array and back.
pub mod bytes {
    use super::*;
    pub fn encode(data: &[u8]) -> Value {
        json!({ "__bytes": base64::engine::general_purpose::STANDARD.encode(data) })
    }
    pub fn decode(v: &Value) -> Option<Vec<u8>> {
        let s = v.get("__bytes")?.as_str()?;
        base64::engine::general_purpose::STANDARD.decode(s).ok()
    }
}

/// Test double: records events, answers `ask` from a script, uses a temp folder as user data.
pub mod testing {
    use super::*;
    use std::sync::Mutex;

    pub struct MockHost {
        pub events: Mutex<Vec<(String, Value)>>,
        pub answers: Mutex<Vec<usize>>,
        pub dir: PathBuf,
    }

    impl MockHost {
        pub fn new(dir: PathBuf) -> Self {
            std::fs::create_dir_all(&dir).ok();
            Self { events: Mutex::new(vec![]), answers: Mutex::new(vec![]), dir }
        }
        pub fn events_named(&self, channel: &str) -> Vec<Value> {
            self.events.lock().unwrap().iter().filter(|(c, _)| c == channel).map(|(_, v)| v.clone()).collect()
        }
        /// Queue the answers `ask` will give, first call first.
        pub fn answer(&self, a: &[usize]) {
            let mut q = self.answers.lock().unwrap();
            q.clear();
            q.extend(a.iter().rev());
        }
    }

    impl Host for MockHost {
        fn emit(&self, channel: &str, payload: Value) {
            self.events.lock().unwrap().push((channel.to_string(), payload));
        }
        fn user_data(&self) -> PathBuf {
            self.dir.clone()
        }
        fn ask(&self, _title: &str, _detail: &str, buttons: &[&str]) -> usize {
            self.answers.lock().unwrap().pop().unwrap_or(buttons.len().saturating_sub(1))
        }
    }

    /// A fresh folder under the system temp dir, removed by the OS eventually; unique per call.
    pub fn temp_dir(tag: &str) -> PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static N: AtomicU64 = AtomicU64::new(0);
        let d = std::env::temp_dir().join(format!("tm-{tag}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(&d).unwrap();
        d
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_times_survive_json_exactly() {
        for i in 0..2000 {
            let t = 1_766_000_000_000.0_f64 + f64::from(i) * 0.123_456_7;
            let back: f64 = serde_json::from_str(&serde_json::to_string(&t).unwrap()).unwrap();
            assert_eq!(t.to_bits(), back.to_bits());
        }
    }

    #[test]
    fn args_accessors_report_readable_errors() {
        let v = [json!("a"), json!(7), json!(true), json!({"x": 1})];
        let a = Args(&v);
        assert_eq!(a.str(0).unwrap(), "a");
        assert!(a.str(1).unwrap_err().contains("Argument 2 must be a string"));
        assert_eq!(a.u64(1).unwrap(), 7);
        assert_eq!(a.f64(1).unwrap(), 7.0);
        assert!(a.u64(0).is_err() && a.f64(0).is_err());
        assert!(a.bool(2) && !a.bool(0) && !a.bool(9));
        assert_eq!(a.opt_str(9), None);
        assert_eq!(a.val(9), &Value::Null);
        #[derive(serde::Deserialize)]
        struct X { x: i32 }
        assert_eq!(a.de::<X>(3).unwrap().x, 1);
        assert!(a.de::<X>(0).is_err());
        assert_eq!(a.de::<Option<X>>(9).unwrap().is_none(), true);
    }

    #[test]
    fn bytes_round_trip_and_ok() {
        let v = bytes::encode(&[0, 1, 254, 255]);
        assert_eq!(bytes::decode(&v).unwrap(), vec![0, 1, 254, 255]);
        assert!(bytes::decode(&json!("no")).is_none());
        assert!(bytes::decode(&json!({"__bytes": "***"})).is_none());
        let a = [v];
        assert_eq!(Args(&a).bytes(0).unwrap().len(), 4);
        assert!(Args(&[]).bytes(0).is_err());
        assert_eq!(ok(5).unwrap(), json!(5));
    }

    #[test]
    fn mock_host_scripts_answers_and_records_events() {
        let h = testing::MockHost::new(testing::temp_dir("core"));
        h.emit("a", json!(1)); h.emit("b", json!(2)); h.emit("a", json!(3));
        assert_eq!(h.events_named("a"), vec![json!(1), json!(3)]);
        h.answer(&[0, 1]);
        assert_eq!((h.ask("t", "d", &["x", "y"]), h.ask("t", "d", &["x", "y"]), h.ask("t", "d", &["x", "y"])), (0, 1, 1));
        assert!(["win32", "darwin", "linux"].contains(&h.platform()));
        assert!(h.user_data().is_dir());
    }
}
