//! Scripted language server for the headless editor tests. Its language: `bad` is an error, `let NAME` defines NAME.
//! It writes what it was sent to the file named by its only argument, one line per message.
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, Write};

fn send(mut msg: Value) {
    msg["jsonrpc"] = json!("2.0");
    let body = msg.to_string();
    let mut out = std::io::stdout().lock();
    let _ = write!(out, "Content-Length: {}\r\n\r\n{body}", body.len());
    let _ = out.flush();
}

fn read(input: &mut impl BufRead) -> Option<Value> {
    let mut len = 0;
    loop {
        let mut line = String::new();
        if input.read_line(&mut line).ok()? == 0 {
            return None;
        }
        match line.trim_end() {
            "" => break,
            l => {
                if let Some(n) = l.strip_prefix("Content-Length: ") {
                    len = n.parse().ok()?;
                }
            }
        }
    }
    let mut body = vec![0; len];
    input.read_exact(&mut body).ok()?;
    serde_json::from_slice(&body).ok()
}

/// Byte offset of a position. The tests keep to one UTF-16 unit per character except for one emoji line.
fn offset(text: &str, pos: &Value) -> usize {
    let (line, ch) = (pos["line"].as_u64().unwrap_or(0) as usize, pos["character"].as_u64().unwrap_or(0) as usize);
    let start: usize = text.split_inclusive('\n').take(line).map(str::len).sum();
    let mut units = 0;
    for (i, c) in text[start..].char_indices() {
        if units >= ch {
            return start + i;
        }
        units += c.len_utf16();
    }
    text.len()
}

fn position(text: &str, at: usize) -> Value {
    let line = text[..at].matches('\n').count();
    let start = text[..at].rfind('\n').map_or(0, |i| i + 1);
    json!({ "line": line, "character": text[start..at].encode_utf16().count() })
}

fn range(text: &str, a: usize, b: usize) -> Value {
    json!({ "start": position(text, a), "end": position(text, b) })
}

fn word(text: &str, at: usize) -> String {
    let is = |c: char| c.is_alphanumeric() || c == '_';
    let a = text[..at].rfind(|c| !is(c)).map_or(0, |i| i + text[i..].chars().next().map_or(1, char::len_utf8));
    let b = text[at..].find(|c| !is(c)).map_or(text.len(), |i| at + i);
    text[a..b].to_string()
}

fn publish(uri: &str, version: &Value, text: &str) {
    let list: Vec<Value> = text.match_indices("bad").map(|(i, w)| json!({ "range": range(text, i, i + w.len()), "severity": 1, "source": "fake", "code": "E7", "message": "bad word" })).collect();
    send(json!({ "method": "textDocument/publishDiagnostics", "params": { "uri": uri, "version": version, "diagnostics": list } }));
}

fn main() {
    let log = std::env::args().nth(1).expect("log file");
    let mut log = std::fs::OpenOptions::new().create(true).append(true).open(log).expect("log file opens");
    let mut input = std::io::BufReader::new(std::io::stdin());
    let mut docs: HashMap<String, String> = HashMap::new();
    while let Some(m) = read(&mut input) {
        let (method, p) = (m["method"].as_str().unwrap_or("").to_string(), &m["params"]);
        let uri = p["textDocument"]["uri"].as_str().unwrap_or("").to_string();
        let text = docs.get(&uri).cloned().unwrap_or_default();
        let at = offset(&text, &p["position"]);
        let reply = |r: Value| send(json!({ "id": m["id"], "result": r }));
        let _ = match method.as_str() {
            "textDocument/didChange" => writeln!(log, "change {}", p["textDocument"]["version"]),
            _ => writeln!(log, "{method}"),
        };
        match method.as_str() {
            "initialize" => reply(json!({ "capabilities": {
                "textDocumentSync": { "openClose": true, "change": 2, "save": true }, "hoverProvider": true, "definitionProvider": true,
                "completionProvider": { "triggerCharacters": ["."], "resolveProvider": true },
            } })),
            "textDocument/didOpen" => {
                let t = p["textDocument"]["text"].as_str().unwrap_or("").to_string();
                publish(&uri, &p["textDocument"]["version"], &t);
                docs.insert(uri, t);
            }
            "textDocument/didChange" => {
                let mut t = text;
                for c in p["contentChanges"].as_array().into_iter().flatten() {
                    let (a, b) = (offset(&t, &c["range"]["start"]), offset(&t, &c["range"]["end"]));
                    t.replace_range(a..b, c["text"].as_str().unwrap_or(""));
                }
                publish(&uri, &p["textDocument"]["version"], &t);
                let _ = writeln!(log, "text {}", json!(t));
                docs.insert(uri, t);
            }
            "textDocument/hover" => {
                let w = word(&text, at);
                reply(if w.is_empty() { Value::Null } else { json!({ "contents": { "kind": "markdown", "value": format!("**{w}** is a word") } }) })
            }
            "textDocument/definition" => {
                let w = word(&text, at);
                if w == "elsewhere" {
                    let other = uri.replace("main.fake", "other.fake");
                    reply(json!([{ "targetUri": other, "targetRange": range("", 0, 0), "targetSelectionRange": { "start": { "line": 1, "character": 4 }, "end": { "line": 1, "character": 13 } } }]))
                } else {
                    reply(text.find(&format!("let {w}")).map_or(Value::Null, |i| json!({ "uri": uri, "range": range(&text, i + 4, i + 4 + w.len()) })))
                }
            }
            "textDocument/completion" => {
                if text[..at].ends_with('.') {
                    reply(json!([{ "label": "member", "kind": 5 }]))
                } else {
                    reply(json!({ "isIncomplete": false, "items": [
                        { "label": "print", "kind": 3, "insertText": "print(${1:value})", "insertTextFormat": 2 },
                        { "label": "private", "kind": 14 },
                        { "label": "prelude", "kind": 9, "data": 1 },
                    ] }))
                }
            }
            "completionItem/resolve" => {
                let mut it = p.clone();
                if it["data"] == 1 {
                    it["additionalTextEdits"] = json!([{ "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 0 } }, "newText": "use prelude\n" }]);
                }
                reply(it)
            }
            "shutdown" => reply(Value::Null),
            "exit" => return,
            _ => {}
        }
    }
}
