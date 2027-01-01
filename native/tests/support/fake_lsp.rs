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

fn has_null(v: &Value) -> bool {
    match v {
        Value::Null => true,
        Value::Array(l) => l.iter().any(has_null),
        Value::Object(o) => o.values().any(has_null),
        _ => false,
    }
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
            // the answer to a question of ours
            "" => writeln!(log, "answer {}", m["result"]),
            _ => writeln!(log, "{method}"),
        };
        // as strict as some real servers are: null is not the same as leaving a field out
        if method != "codeAction/resolve" && has_null(p) {
            let _ = writeln!(log, "null in {method}");
        }
        let asks = ["hover", "documentHighlight", "signatureHelp", "completion"].iter().any(|m| method == format!("textDocument/{m}"));
        if asks && text.contains("reject") {
            send(json!({ "id": m["id"], "error": { "code": -32602, "message": "InvalidParams: json: no" } }));
            continue;
        }
        match method.as_str() {
            "initialize" => reply(json!({ "capabilities": {
                "textDocumentSync": { "openClose": true, "change": 2, "save": true }, "hoverProvider": true, "definitionProvider": true,
                "completionProvider": { "triggerCharacters": ["."], "resolveProvider": true },
                "renameProvider": { "prepareProvider": true }, "referencesProvider": true, "documentHighlightProvider": true, "implementationProvider": true, "documentSymbolProvider": true, "workspaceSymbolProvider": true,
                "documentFormattingProvider": true, "documentRangeFormattingProvider": true, "codeActionProvider": { "resolveProvider": true },
                "signatureHelpProvider": { "triggerCharacters": ["(", ","] }, "executeCommandProvider": { "commands": ["fake.edit"] },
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
            // only where it is the name of a variable; nothing for other words
            "textDocument/documentHighlight" => {
                let w = word(&text, at);
                let list: Vec<Value> = text.match_indices(&format!("let {w}")).map(|(i, _)| json!({ "range": range(&text, i + 4, i + 4 + w.len()) })).collect();
                reply(if list.is_empty() { Value::Null } else { json!(list) })
            }
            "textDocument/definition" => {
                let w = word(&text, at);
                if w == "elsewhere" {
                    let other = uri.replace("main.fake", "other.fake");
                    reply(json!([{ "targetUri": other, "targetRange": range("", 0, 0), "targetSelectionRange": { "start": { "line": 1, "character": 4 }, "end": { "line": 1, "character": 13 } } }]))
                } else if w == "twice" {
                    // the same place a second time is one place
                    let here = json!({ "uri": uri, "range": range(&text, 4, 9) });
                    reply(json!([here, here, { "uri": uri.replace("main.fake", "other.fake"), "range": { "start": { "line": 1, "character": 4 }, "end": { "line": 1, "character": 13 } } }]))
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
            "textDocument/prepareRename" => {
                let w = word(&text, at);
                reply(if w == "let" { Value::Null } else { json!({ "range": range(&text, at, at), "placeholder": w }) })
            }
            // renames the word in both files of the test; `outside` also touches a file next to the workspace
            "textDocument/rename" => {
                let (w, new) = (word(&text, at), p["newName"].as_str().unwrap_or("").to_string());
                let mine: Vec<Value> = text.match_indices(&w).map(|(i, m)| json!({ "range": range(&text, i, i + m.len()), "newText": new })).collect();
                let first = json!([{ "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 5 } }, "newText": new }]);
                let mut changes = json!({ uri.clone(): mine, uri.replace("main.fake", "other.fake"): first });
                if w == "outside" {
                    changes[uri.replace("ws/main.fake", "beside.fake")] = first;
                }
                reply(json!({ "changes": changes }))
            }
            "textDocument/references" => {
                let w = word(&text, at);
                let mut l: Vec<Value> = text.match_indices(&w).map(|(i, m)| json!({ "uri": uri, "range": range(&text, i, i + m.len()) })).collect();
                l.push(json!({ "uri": uri.replace("main.fake", "other.fake"), "range": { "start": { "line": 1, "character": 4 }, "end": { "line": 1, "character": 13 } } }));
                reply(json!(l))
            }
            "textDocument/implementation" => reply(json!([{ "uri": uri, "range": range(&text, 0, 0) }, { "uri": uri.replace("main.fake", "other.fake"), "range": { "start": { "line": 1, "character": 0 }, "end": { "line": 1, "character": 0 } } }])),
            "textDocument/documentSymbol" => {
                reply(json!(text.match_indices("let ").map(|(i, _)| json!({ "name": word(&text, i + 4), "kind": 13, "range": range(&text, i, i + 4), "selectionRange": range(&text, i + 4, i + 5) })).collect::<Vec<_>>()))
            }
            "workspace/symbol" => {
                let main = docs.keys().next().cloned().unwrap_or_default();
                let all = [("alpha", main.clone(), 0), ("elsewhere", main.replace("main.fake", "other.fake"), 1)];
                let q = p["query"].as_str().unwrap_or("");
                reply(json!(all.iter().filter(|(n, ..)| n.contains(q)).map(|(n, u, l)| json!({ "name": n, "kind": 12, "location": { "uri": u, "range": { "start": { "line": l, "character": 4 }, "end": { "line": l, "character": 5 } } } })).collect::<Vec<_>>()))
            }
            // formatting: two spaces become one
            "textDocument/formatting" => reply(json!(text.match_indices("  ").map(|(i, _)| json!({ "range": range(&text, i, i + 2), "newText": " " })).collect::<Vec<_>>())),
            "textDocument/rangeFormatting" => {
                let (a, b) = (offset(&text, &p["range"]["start"]), offset(&text, &p["range"]["end"]));
                reply(json!(text[a..b].match_indices("  ").map(|(i, _)| json!({ "range": range(&text, a + i, a + i + 2), "newText": " " })).collect::<Vec<_>>()))
            }
            "textDocument/codeAction" => {
                let _ = writeln!(log, "diagnostics {}", p["context"]["diagnostics"].as_array().map_or(0, Vec::len));
                reply(json!([
                    { "title": "Run a command", "command": "fake.edit", "arguments": [uri] },
                    { "title": "Write outside", "command": "fake.edit", "arguments": [uri.replace("ws/main.fake", "beside.fake")] },
                    { "title": "Make it good", "kind": "quickfix", "isPreferred": true, "data": uri },
                    { "title": "Never", "disabled": { "reason": "no" } },
                ]))
            }
            "codeAction/resolve" => {
                let mut a = p.clone();
                let uri = a["data"].as_str().unwrap_or("").to_string();
                let t = docs.get(&uri).cloned().unwrap_or_default();
                let edits: Vec<Value> = t.match_indices("bad").map(|(i, _)| json!({ "range": range(&t, i, i + 3), "newText": "good" })).collect();
                a["edit"] = json!({ "documentChanges": [{ "textDocument": { "uri": uri, "version": null }, "edits": edits }] });
                reply(a)
            }
            "workspace/executeCommand" => {
                let top = json!({ "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 0 } });
                send(json!({ "id": 900, "method": "workspace/applyEdit", "params": { "edit": { "changes": { p["arguments"][0].as_str().unwrap_or(""): [{ "range": top, "newText": "from the server\n" }] } } } }));
                reply(Value::Null)
            }
            "textDocument/signatureHelp" => {
                let line = &text[text[..at].rfind('\n').map_or(0, |i| i + 1)..at];
                match line.rfind('(') {
                    Some(i) if !line[i..].contains(')') => reply(json!({ "activeSignature": 0, "activeParameter": line[i..].matches(',').count(), "signatures": [
                        { "label": "call(first, second)", "documentation": { "kind": "markdown", "value": "Calls **it**" }, "parameters": [{ "label": "first" }, { "label": "second" }] },
                        { "label": "call()" },
                    ] })),
                    _ => reply(Value::Null),
                }
            }
            "shutdown" => reply(Value::Null),
            "exit" => return,
            _ => {}
        }
    }
}
