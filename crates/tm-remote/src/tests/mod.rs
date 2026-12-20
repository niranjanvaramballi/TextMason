//! Channel-level tests against real servers started in-process (see `servers`), plus container shells through a
//! stand-in `docker` script (Unix) and the real engine when one is running.
mod channels;
mod containers;
mod ftp;
mod servers;
mod sftp;

use crate::{handle_with, Ctx};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tm_core::testing::{temp_dir, MockHost};
use tm_core::{bytes, Host};

/// MockHost is not Clone; the service clones its host into background tasks.
#[derive(Clone)]
pub struct H(pub Arc<MockHost>);

impl Host for H {
    fn emit(&self, channel: &str, payload: Value) {
        self.0.emit(channel, payload)
    }
    fn user_data(&self) -> PathBuf {
        self.0.user_data()
    }
    fn ask(&self, title: &str, detail: &str, buttons: &[&str]) -> usize {
        self.0.emit("test:ask", json!({"title": title, "detail": detail}));
        self.0.ask(title, detail, buttons)
    }
}

pub struct T {
    pub host: H,
    pub ctx: Ctx,
}

impl T {
    pub fn new(tag: &str) -> T {
        let ctx = Ctx {
            persistent: Arc::new(crate::secrets::MemoryStore::default()),
            session: Default::default(),
            engines: vec![],
            home: Some(temp_dir(&format!("{tag}-home"))),
            timeout: Duration::from_secs(15),
        };
        T { host: H(Arc::new(MockHost::new(temp_dir(tag)))), ctx }
    }
    pub async fn call(&self, channel: &str, args: Vec<Value>) -> Result<Value, String> {
        handle_with(&self.host, &self.ctx, channel, &args).await.expect("channel is handled")
    }
    pub fn answer(&self, a: &[usize]) {
        self.host.0.answer(a);
    }
    pub fn events(&self, name: &str) -> Vec<Value> {
        self.host.0.events_named(name)
    }
    pub fn asked(&self) -> usize {
        self.events("test:ask").len()
    }
    /// All `remote:data` text of one shell so far.
    pub fn output(&self, id: u64) -> String {
        self.events("remote:data").iter().filter(|e| e["id"] == id).filter_map(|e| e["data"].as_str().map(String::from)).collect()
    }
    pub fn exit_of(&self, id: u64) -> Option<Value> {
        self.events("remote:exit").into_iter().find(|e| e["id"] == id)
    }
}

/// Wait for a condition instead of asserting an asynchronous event immediately.
pub async fn until(what: &str, mut f: impl FnMut() -> bool) {
    let end = tokio::time::Instant::now() + Duration::from_secs(20);
    while !f() {
        assert!(tokio::time::Instant::now() < end, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

pub fn b(data: &[u8]) -> Value {
    bytes::encode(data)
}

pub fn unbytes(v: &Value) -> Vec<u8> {
    bytes::decode(v).expect("binary answer")
}
