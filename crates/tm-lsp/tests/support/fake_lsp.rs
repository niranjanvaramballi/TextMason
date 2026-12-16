//! Scripted language server for the tm-lsp integration tests. Language: words; `bad` is an error, `def NAME` declares
//! NAME. Environment: FAKE_LSP_INIT_FAIL=1 (initialize fails), FAKE_LSP_SYNC=1|2 (full/incremental sync),
//! FAKE_LSP_PULL=1 (pull diagnostics instead of publishing), FAKE_LSP_CRASH_FILE=<path> (exit(3) on didOpen while that
//! file exists), FAKE_LSP_HANG_SHUTDOWN=1 (never answers shutdown).
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::io::{BufRead, Read, Write};

struct Fake {
    input: std::io::BufReader<std::io::Stdin>,
    backlog: VecDeque<Value>,
    docs: HashMap<String, String>,
    seq: u64,
    sync: i64,
    pull: bool,
}

fn send(msg: Value) {
    let mut m = msg;
    m["jsonrpc"] = json!("2.0");
    let body = m.to_string();
    let mut out = std::io::stdout().lock();
    let _ = write!(out, "Content-Length: {}\r\n\r\n{body}", body.len());
    let _ = out.flush();
}

fn log(text: &str) {
    send(json!({ "method": "window/logMessage", "params": { "type": 3, "message": text } }));
}

fn u16s(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

fn lines(text: &str) -> Vec<Vec<u16>> {
    text.split('\n').map(|l| u16s(l.strip_suffix('\r').unwrap_or(l))).collect()
}

/// Ranges of whole-word occurrences, in UTF-16 units.
fn occurrences(text: &str, word: &str) -> Vec<Value> {
    let w = u16s(word);
    let is_word = |c: u16| char::from_u32(c as u32).is_some_and(|c| c.is_alphanumeric() || c == '_');
    let mut out = vec![];
    for (line, l) in lines(text).iter().enumerate() {
        let mut i = 0;
        while i + w.len() <= l.len() {
            let before = i == 0 || !is_word(l[i - 1]);
            let after = i + w.len() == l.len() || !is_word(l[i + w.len()]);
            if l[i..i + w.len()] == w[..] && before && after {
                out.push(json!({ "start": { "line": line, "character": i }, "end": { "line": line, "character": i + w.len() } }));
                i += w.len();
            } else {
                i += 1;
            }
        }
    }
    out
}

fn offset(text: &[u16], pos: &Value) -> usize {
    let (line, ch) = (pos["line"].as_u64().unwrap_or(0) as usize, pos["character"].as_u64().unwrap_or(0) as usize);
    let mut at = 0;
    for _ in 0..line {
        match text[at..].iter().position(|&c| c == 10) {
            Some(i) => at += i + 1,
            None => return text.len(),
        }
    }
    (at + ch).min(text.len())
}

fn apply(text: &str, change: &Value) -> String {
    let Some(r) = change.get("range") else { return change["text"].as_str().unwrap_or("").to_string() };
    let t = u16s(text);
    let (s, e) = (offset(&t, &r["start"]), offset(&t, &r["end"]));
    let mut out = t[..s].to_vec();
    out.extend(u16s(change["text"].as_str().unwrap_or("")));
    out.extend_from_slice(&t[e..]);
    String::from_utf16_lossy(&out)
}

fn word_at(text: &str, pos: &Value) -> String {
    let ls = lines(text);
    let Some(l) = ls.get(pos["line"].as_u64().unwrap_or(0) as usize) else { return String::new() };
    let is_word = |c: u16| char::from_u32(c as u32).is_some_and(|c| c.is_alphanumeric() || c == '_');
    let (mut s, mut e) = ((pos["character"].as_u64().unwrap_or(0) as usize).min(l.len()), 0);
    e += s;
    while s > 0 && is_word(l[s - 1]) {
        s -= 1;
    }
    while e < l.len() && is_word(l[e]) {
        e += 1;
    }
    String::from_utf16_lossy(&l[s..e])
}

fn defs(text: &str) -> Vec<String> {
    text.split_whitespace().collect::<Vec<_>>().windows(2).filter(|w| w[0] == "def").map(|w| w[1].to_string()).collect()
}

impl Fake {
    fn read(&mut self) -> Option<Value> {
        if let Some(m) = self.backlog.pop_front() {
            return Some(m);
        }
        let mut len = None;
        loop {
            let mut line = String::new();
            if self.input.read_line(&mut line).ok()? == 0 {
                return None;
            }
            let line = line.trim_end();
            if line.is_empty() {
                break;
            }
            if let Some(v) = line.strip_prefix("Content-Length: ") {
                len = v.parse::<usize>().ok();
            }
        }
        let mut body = vec![0; len?];
        self.input.read_exact(&mut body).ok()?;
        serde_json::from_slice(&body).ok()
    }

    /// A request to the client; other messages that arrive meanwhile are handled afterwards.
    fn ask(&mut self, method: &str, params: Value) -> Value {
        self.seq += 1;
        let id = format!("s{}", self.seq);
        send(json!({ "id": id, "method": method, "params": params }));
        let mut held = VecDeque::new();
        let answer = loop {
            let Some(m) = self.read_raw() else { std::process::exit(0) };
            if m.get("method").is_none() && m["id"] == json!(id) {
                break m.get("result").cloned().unwrap_or_else(|| m.get("error").cloned().unwrap_or(Value::Null));
            }
            held.push_back(m);
        };
        self.backlog.extend(held);
        answer
    }

    fn read_raw(&mut self) -> Option<Value> {
        let saved = std::mem::take(&mut self.backlog);
        let m = self.read();
        self.backlog = saved;
        m
    }

    fn diagnostics(&self, uri: &str) -> Value {
        let text = self.docs.get(uri).map(String::as_str).unwrap_or("");
        Value::Array(occurrences(text, "bad").into_iter().map(|r| json!({ "range": r, "severity": 1, "source": "fake", "message": "bad word" })).collect())
    }

    fn publish(&self, uri: &str) {
        if !self.pull {
            send(json!({ "method": "textDocument/publishDiagnostics", "params": { "uri": uri, "diagnostics": self.diagnostics(uri) } }));
        }
    }

    fn handle(&mut self, msg: Value) {
        let Some(method) = msg.get("method").and_then(Value::as_str).map(str::to_string) else { return };
        let id = msg.get("id").cloned();
        let p = msg.get("params").cloned().unwrap_or(Value::Null);
        let uri = p["textDocument"]["uri"].as_str().unwrap_or("").to_string();
        let doc = self.docs.get(&uri).cloned().unwrap_or_default();
        let reply = |result: Value| send(json!({ "id": id, "result": result }));
        let fail = |code: i64, message: &str| send(json!({ "id": id, "error": { "code": code, "message": message } }));
        match method.as_str() {
            "initialize" => {
                if std::env::var_os("FAKE_LSP_INIT_FAIL").is_some() {
                    return fail(-32603, "no toolchain");
                }
                let mut caps = json!({
                    "textDocumentSync": { "openClose": true, "change": self.sync, "save": { "includeText": true } },
                    "hoverProvider": true, "documentSymbolProvider": true, "workspaceSymbolProvider": true,
                });
                if self.pull {
                    caps["diagnosticProvider"] = json!({ "interFileDependencies": false, "workspaceDiagnostics": false });
                }
                let opts = p.get("initializationOptions").cloned().unwrap_or(Value::Null);
                reply(json!({ "capabilities": caps, "serverInfo": { "name": "fake", "initializationOptions": opts, "processId": p["processId"] } }));
            }
            "initialized" => log(&format!("fake server ready, root {}", std::env::current_dir().map(|d| d.display().to_string()).unwrap_or_default())),
            "workspace/didChangeConfiguration" => log(&format!("settings {}", p["settings"])),
            "$/cancelRequest" => log(&format!("cancel {}", p["id"])),
            "textDocument/didOpen" => {
                if std::env::var_os("FAKE_LSP_CRASH_FILE").is_some_and(|f| std::path::Path::new(&f).exists()) {
                    std::process::exit(3);
                }
                self.docs.insert(uri.clone(), p["textDocument"]["text"].as_str().unwrap_or("").to_string());
                log(&format!("open {} {}", p["textDocument"]["languageId"], p["textDocument"]["version"]));
                self.publish(&uri);
            }
            "textDocument/didChange" => {
                let changes = p["contentChanges"].as_array().cloned().unwrap_or_default();
                log(&format!("change v{} with {} change(s){}", p["textDocument"]["version"], changes.len(), if changes.iter().any(|c| c.get("range").is_some()) { " incremental" } else { " full" }));
                let text = changes.iter().fold(doc, |t, c| apply(&t, c));
                self.docs.insert(uri.clone(), text);
                self.publish(&uri);
            }
            "textDocument/didSave" => log(&format!("saved {}", p["text"].as_str().map_or(-1, |t| t.encode_utf16().count() as i64))),
            "textDocument/didClose" => {
                self.docs.remove(&uri);
                log(&format!("closed {uri}"));
            }
            "textDocument/hover" => {
                let w = word_at(&doc, &p["position"]);
                reply(if w.is_empty() { Value::Null } else { json!({ "contents": { "kind": "markdown", "value": format!("**{w}** (fake)") } }) })
            }
            "textDocument/documentSymbol" => reply(Value::Array(defs(&doc).into_iter().map(|n| json!({ "name": n, "kind": 12 })).collect())),
            "workspace/symbol" => {
                let q = p["query"].as_str().unwrap_or("");
                let mut out = vec![];
                for (u, t) in &self.docs {
                    for n in defs(t).into_iter().filter(|n| n.contains(q)) {
                        out.push(json!({ "name": n, "kind": 12, "location": { "uri": u, "range": occurrences(t, &n)[0] } }));
                    }
                }
                out.push(json!("not a symbol"));
                reply(Value::Array(out))
            }
            "textDocument/diagnostic" => {
                if doc.contains("PULLFAIL") {
                    return fail(-32802, "server cancelled");
                }
                if p["previousResultId"] == json!(doc) {
                    reply(json!({ "kind": "unchanged", "resultId": doc }))
                } else {
                    reply(json!({ "kind": "full", "resultId": doc, "items": self.diagnostics(&uri) }))
                }
            }
            "workspace/executeCommand" => {
                let a = p["arguments"].as_array().cloned().unwrap_or_default();
                let arg = |i: usize| a.get(i).cloned().unwrap_or(Value::Null);
                match p["command"].as_str().unwrap_or("") {
                    "configuration" => {
                        let r = self.ask("workspace/configuration", json!({ "items": [{ "section": arg(0) }, {}] }));
                        reply(r)
                    }
                    "badConfiguration" => {
                        let r = self.ask("workspace/configuration", json!({}));
                        reply(r)
                    }
                    "applyEdit" => {
                        let r = self.ask("workspace/applyEdit", json!({ "edit": arg(0) }));
                        reply(r)
                    }
                    "showMessageRequest" => {
                        let r = self.ask("window/showMessageRequest", json!({ "type": 3, "message": "Pick", "actions": [{ "title": "A" }] }));
                        reply(r)
                    }
                    "folders" => {
                        let r = self.ask("workspace/workspaceFolders", Value::Null);
                        reply(r)
                    }
                    "register" => {
                        self.ask("client/registerCapability", json!({ "registrations": [{ "id": "r1", "method": "workspace/didChangeWatchedFiles" }, { "id": "r2", "method": "workspace/didChangeWatchedFiles" }] }));
                        self.ask("window/workDoneProgress/create", json!({ "token": "p1" }));
                        send(json!({ "method": "$/progress", "params": { "token": "p1", "value": { "kind": "begin", "title": "Indexing" } } }));
                        reply(json!(true))
                    }
                    "unregister" => {
                        self.ask("client/unregisterCapability", json!({ "unregisterations": [{ "id": "r1" }, { "id": "r2" }] }));
                        reply(json!(true))
                    }
                    "refresh" => {
                        let r = self.ask("workspace/diagnostic/refresh", Value::Null);
                        reply(r)
                    }
                    "unknown" => {
                        let r = self.ask("custom/thing", json!({}));
                        reply(r)
                    }
                    "showMessage" => {
                        send(json!({ "method": "window/showMessage", "params": { "type": 2, "message": "hello" } }));
                        send(json!({ "method": "window/logMessage", "params": { "type": 1, "message": "an error line" } }));
                        send(json!({ "method": "telemetry/event", "params": {} }));
                        reply(json!(true))
                    }
                    "garbage" => {
                        let mut out = std::io::stdout().lock();
                        let _ = out.write_all(b"Content-Type: x\r\n\r\nContent-Length: 3\r\n\r\n{{{Content-Length: 4\r\n\r\nnull");
                        let _ = out.flush();
                        drop(out);
                        send(json!({ "id": 999_999, "result": "orphan" }));
                        send(json!({ "id": "not-ours", "result": "orphan" }));
                        reply(json!(true))
                    }
                    "split" => {
                        // a response and a notification written byte by byte, splitting headers, bodies and code points
                        let mut bytes = Vec::new();
                        for m in [json!({ "jsonrpc": "2.0", "method": "window/logMessage", "params": { "type": 3, "message": "split ✓ 日本 😀" } }), json!({ "jsonrpc": "2.0", "id": id, "result": "héllo 😀 日本語" })] {
                            let body = m.to_string();
                            bytes.extend(format!("Content-Length: {}\r\n\r\n{body}", body.len()).into_bytes());
                        }
                        let mut out = std::io::stdout().lock();
                        for b in bytes {
                            let _ = out.write_all(&[b]);
                            let _ = out.flush();
                            std::thread::sleep(std::time::Duration::from_micros(300));
                        }
                    }
                    "text" => reply(json!(self.docs.get(arg(0).as_str().unwrap_or("")))),
                    "stderr" => {
                        eprintln!("something on stderr");
                        reply(json!(true))
                    }
                    "fail" => fail(-32001, "command failed"),
                    "hang" => {}
                    "huge" => {
                        let mut out = std::io::stdout().lock();
                        let _ = out.write_all(b"Content-Length: 999999999999\r\n\r\n{");
                        let _ = out.flush();
                    }
                    "crash" => std::process::exit(5),
                    _ => reply(Value::Null),
                }
            }
            "shutdown" => {
                if std::env::var_os("FAKE_LSP_HANG_SHUTDOWN").is_none() {
                    reply(Value::Null)
                }
            }
            "exit" => std::process::exit(0),
            _ => {
                if id.is_some() {
                    fail(-32601, &format!("unknown {method}"))
                }
            }
        }
    }
}

fn main() {
    let mut fake = Fake {
        input: std::io::BufReader::new(std::io::stdin()),
        backlog: VecDeque::new(),
        docs: HashMap::new(),
        seq: 0,
        sync: std::env::var("FAKE_LSP_SYNC").ok().and_then(|s| s.parse().ok()).unwrap_or(2),
        pull: std::env::var_os("FAKE_LSP_PULL").is_some(),
    };
    while let Some(msg) = fake.read() {
        fake.handle(msg);
    }
}
