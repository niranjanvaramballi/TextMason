//! Test set-up for the Settings, AI, Remote and Extensions screens: a workbench whose AI and Remote services keep
//! secrets in memory and talk to servers on 127.0.0.1, so no test reaches the network, the OS credential store or a
//! native message box.
use super::actions;
use super::testkit::wait_for;
use super::workbench::Workbench;
use crate::host::NativeHost;
use crate::services::{Interceptor, Services};
use futures::FutureExt;
use gpui::{Entity, Focusable, Modifiers, TestAppContext, VisualTestContext};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tm_core::{Host, Res};

/// Answers every native question with its first button and remembers it.
#[derive(Clone)]
pub struct TestHost {
    inner: NativeHost,
    asked: Arc<Mutex<Vec<String>>>,
}

impl Host for TestHost {
    fn emit(&self, channel: &str, payload: Value) {
        self.inner.emit(channel, payload)
    }
    fn user_data(&self) -> PathBuf {
        self.inner.user_data()
    }
    fn ask(&self, title: &str, _: &str, _: &[&str]) -> usize {
        self.asked.lock().unwrap().push(title.into());
        0
    }
}

type Fake = Arc<dyn Fn(&[Value]) -> Option<Res> + Send + Sync>;

pub struct Mocks {
    pub ai: Arc<tm_ai::Service>,
    pub ai_keys: Arc<tm_ai::secrets::MemoryStore>,
    pub remote: tm_remote::Ctx,
    pub remote_keys: Arc<tm_remote::secrets::MemoryStore>,
    /// Channels answered by the test itself; `None` passes the call on.
    pub fakes: HashMap<&'static str, Fake>,
    /// The package a marketplace install "downloads" (tm-ext itself accepts only https).
    pub market_zip: Option<PathBuf>,
}

impl Mocks {
    pub fn new() -> Self {
        Self::with_ai("http://127.0.0.1:9")
    }

    pub fn with_ai(base: &str) -> Self {
        let ai_keys = Arc::new(tm_ai::secrets::MemoryStore::default());
        let remote_keys = Arc::new(tm_remote::secrets::MemoryStore::default());
        let mut remote = tm_remote::Ctx::system();
        remote.persistent = remote_keys.clone();
        remote.home = None;
        remote.engines.clear();
        Self { ai: tm_ai::Service::new(base, ai_keys.clone(), true), ai_keys, remote, remote_keys, fakes: HashMap::new(), market_zip: None }
    }

    pub fn fake(&mut self, channel: &'static str, f: impl Fn(&[Value]) -> Option<Res> + Send + Sync + 'static) {
        self.fakes.insert(channel, Arc::new(f));
    }
}

pub struct Rig {
    pub wb: Entity<Workbench>,
    pub dir: PathBuf,
    pub services: Services,
    pub asked: Arc<Mutex<Vec<String>>>,
}

pub fn rig<'a>(cx: &'a mut TestAppContext, name: &str, settings: Value, mocks: Mocks) -> (Rig, &'a mut VisualTestContext) {
    cx.executor().allow_parking();
    let dir = tm_core::testing::temp_dir(name);
    let user = dir.join("ud").join("User");
    std::fs::create_dir_all(&user).unwrap();
    std::fs::write(user.join("settings.json"), settings.to_string()).unwrap();
    let asked: Arc<Mutex<Vec<String>>> = Default::default();
    let (ai, remote, fakes, zip, questions) = (mocks.ai, Arc::new(mocks.remote), Arc::new(mocks.fakes), mocks.market_zip, asked.clone());
    let interceptor: Interceptor = Arc::new(move |inner, channel, args| {
        let (ai, remote, fakes, zip) = (ai.clone(), remote.clone(), fakes.clone(), zip.clone());
        let host = TestHost { inner, asked: questions.clone() };
        async move {
            if let Some(r) = fakes.get(channel.as_str()).and_then(|f| f(&args)) {
                return Some(r);
            }
            if let Some(z) = zip.filter(|_| channel == "ext:marketplaceInstall") {
                return tm_ext::handle(&host, "ext:inspect", &[json!(z.to_string_lossy())]).await;
            }
            match channel.split(':').next() {
                Some("ai") => ai.handle(&host, &channel, &args).await,
                Some("remote") => tm_remote::handle_with(&host, &remote, &channel, &args).await,
                Some("ext") => tm_ext::handle(&host, &channel, &args).await,
                _ => None,
            }
        }
        .boxed()
    });
    let (host, events) = NativeHost::with_user_data(dir.join("ud"));
    let services = Services::new(host).unwrap().with_interceptor(interceptor);
    cx.update(|cx| {
        let keys = actions::key_bindings(false, cx);
        cx.bind_keys(keys);
    });
    let svc = services.clone();
    let (wb, vcx) = cx.add_window_view(|_, cx| Workbench::new(svc, events, cx));
    vcx.update(|window, cx| window.focus(&wb.focus_handle(cx), cx));
    vcx.run_until_parked();
    (Rig { wb, dir, services, asked }, vcx)
}

impl Rig {
    #[track_caller]
    pub fn wait(&self, cx: &mut VisualTestContext, what: &str, f: impl Fn(&Workbench, &gpui::App) -> bool) {
        let mut last = String::new();
        let ok = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            wait_for(cx, what, |cx| {
                self.wb.read_with(cx, |w, app| {
                    last = format!("status {:?}, dialog {:?}", w.state.status, w.features.dialog.read(app).form().map(|f| f.title.clone()));
                    f(w, app)
                })
            })
        }));
        assert!(ok.is_ok(), "{what}: not reached ({last})");
    }

    pub fn read<R>(&self, cx: &mut VisualTestContext, f: impl FnOnce(&Workbench, &gpui::App) -> R) -> R {
        self.wb.read_with(cx, f)
    }

    /// Click the element with this debug selector, once it is there: a view that is filled from two answers of the
    /// services may not be complete when the first of them is in.
    #[track_caller]
    pub fn click(&self, cx: &mut VisualTestContext, selector: &str) {
        let selector: &'static str = Box::leak(selector.to_string().into_boxed_str());
        wait_for(cx, &format!("{selector} on screen"), |cx| cx.debug_bounds(selector).is_some());
        let bounds = cx.debug_bounds(selector).unwrap();
        cx.simulate_click(bounds.center(), Modifiers::default());
        cx.run_until_parked();
    }

    /// Wait for a dialog whose title contains `title`, fill in fields and accept (or cancel) it.
    #[track_caller]
    pub fn dialog(&self, cx: &mut VisualTestContext, title: &str, fields: &[(&str, &str)], accept: bool) {
        self.wait(cx, &format!("dialog {title}"), |w, app| w.features.dialog.read(app).form().is_some_and(|f| f.title.contains(title)));
        let dialog = self.read(cx, |w, _| w.features.dialog.clone());
        dialog.update(cx, |d, cx| {
            fields.iter().for_each(|(id, v)| d.set(id, v, cx));
            d.finish(accept, cx);
        });
        cx.run_until_parked();
    }

    pub fn status(&self, cx: &mut VisualTestContext) -> String {
        self.read(cx, |w, _| w.state.status.clone().map(|s| s.0).unwrap_or_default())
    }

    /// Every file below the user-data folder that contains `needle`.
    pub fn files_with(&self, needle: &str) -> Vec<PathBuf> {
        let mut found = vec![];
        let mut dirs = vec![self.dir.clone()];
        while let Some(d) = dirs.pop() {
            for e in std::fs::read_dir(d).unwrap().flatten() {
                if e.path().is_dir() {
                    dirs.push(e.path());
                } else if std::fs::read(e.path()).is_ok_and(|b| String::from_utf8_lossy(&b).contains(needle)) {
                    found.push(e.path());
                }
            }
        }
        found
    }
}

/// How the mock Messages API answers one POST.
pub enum Answer {
    /// These text pieces, then the end of the message.
    Text(Vec<&'static str>),
    /// These text pieces, then nothing until the client hangs up.
    Hang(Vec<&'static str>),
    Status(u16, Value),
}

pub struct AiServer {
    pub base: String,
    /// (request head, body) of every POST.
    pub seen: Arc<Mutex<Vec<(String, Value)>>>,
}

fn event(kind: &str, mut data: Value) -> String {
    data["type"] = json!(kind);
    format!("event: {kind}\ndata: {data}\n\n")
}

impl AiServer {
    pub fn start(answers: Vec<Answer>) -> Self {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        let seen: Arc<Mutex<Vec<(String, Value)>>> = Default::default();
        let log = seen.clone();
        std::thread::spawn(move || {
            let mut answers = answers.into_iter();
            for mut c in l.incoming().flatten() {
                let Some((head, body)) = read_request(&mut c) else { continue };
                if head.starts_with("GET ") {
                    let list = json!({ "data": [{ "id": "claude-test-1", "display_name": "Test One" }, { "id": "claude-test-2", "display_name": "Test Two" }] }).to_string();
                    let _ = c.write_all(format!("HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{list}", list.len()).as_bytes());
                    continue;
                }
                log.lock().unwrap().push((head, body));
                let Some(answer) = answers.next() else { return };
                std::thread::spawn(move || respond(c, answer));
            }
        });
        Self { base, seen }
    }
}

fn respond(mut c: TcpStream, answer: Answer) {
    let (parts, hang) = match answer {
        Answer::Status(code, body) => {
            let body = body.to_string();
            let _ = c.write_all(format!("HTTP/1.1 {code} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len()).as_bytes());
            return;
        }
        Answer::Text(p) => (p, false),
        Answer::Hang(p) => (p, true),
    };
    let mut out = String::from("HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n");
    out += &event("message_start", json!({ "message": { "usage": { "input_tokens": 11, "output_tokens": 1 } } }));
    out += &event("content_block_start", json!({ "index": 0, "content_block": { "type": "text", "text": "" } }));
    let _ = c.write_all(out.as_bytes());
    for p in parts {
        let _ = c.write_all(event("content_block_delta", json!({ "index": 0, "delta": { "type": "text_delta", "text": p } })).as_bytes());
        let _ = c.flush();
    }
    if hang {
        // returns when the client closes the connection
        let mut buf = [0u8; 64];
        while matches!(c.read(&mut buf), Ok(n) if n > 0) {}
        return;
    }
    let end = event("content_block_stop", json!({ "index": 0 })) + &event("message_delta", json!({ "delta": { "stop_reason": "end_turn" }, "usage": { "output_tokens": 7 } })) + &event("message_stop", json!({}));
    let _ = c.write_all(end.as_bytes());
}

fn read_request(c: &mut TcpStream) -> Option<(String, Value)> {
    let mut buf = vec![];
    let mut tmp = [0u8; 4096];
    let head_end = loop {
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
        match c.read(&mut tmp) {
            Ok(n) if n > 0 => buf.extend_from_slice(&tmp[..n]),
            _ => return None,
        }
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).to_ascii_lowercase().replacen("get ", "GET ", 1);
    let len = head.lines().find_map(|l| l.strip_prefix("content-length:")?.trim().parse::<usize>().ok()).unwrap_or(0);
    while buf.len() < head_end + len {
        match c.read(&mut tmp) {
            Ok(n) if n > 0 => buf.extend_from_slice(&tmp[..n]),
            _ => return None,
        }
    }
    Some((head, serde_json::from_slice(&buf[head_end..]).unwrap_or(Value::Null)))
}
