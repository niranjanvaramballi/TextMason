//! A scripted Debug Adapter Protocol adapter for tests. Speaks DAP on stdio, or on TCP with `--server <port>` (one
//! debug session per connection). The "program" is a list of lines; execution moves one line per step.
//!
//! Flags: `--restart` advertises the restart request; `--slow` writes every small message in pieces; `--pids=<folder>`
//! leaves a file named after the process id there (tests find their adapters by it); `--junk` sends malformed frames
//! before the initialize response; `--chatty` first writes 3000 lines of 51 bytes to stderr.
//! Other programs the tests need on every system: `--debuggee` prints a greeting, `--exit=<code>` ends at once,
//! `--sleep` does nothing for a minute, and `--tree=<file>` starts a `--sleep` of its own, writes its process id to the
//! file and waits for it, or with `--leave` ends right away. Launch arguments: lines, stopOnEntry, runInTerminal ("integrated" or
//! "external"), startChild, failLaunch, noInitialized, crashAtConfigurationDone, bigOutput.
use serde_json::{json, Value};
use std::collections::{BTreeSet, VecDeque};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;

struct Session<R: Read, W: Write> {
    input: BufReader<R>,
    output: W,
    queue: VecDeque<Value>,
    seq: u64,
    slow: bool,
    restart: bool,
    junk: bool,
    lines: i64,
    line: i64,
    x: i64,
    bps: BTreeSet<i64>,
    launch: Value,
    filters: Value,
    done: bool,
    ended: bool,
}

impl<R: Read, W: Write> Session<R, W> {
    fn new(input: R, output: W, flags: &[String]) -> Self {
        let has = |f: &str| flags.iter().any(|a| a == f);
        Session { input: BufReader::new(input), output, queue: VecDeque::new(), seq: 1, slow: has("--slow"), restart: has("--restart"), junk: has("--junk"), lines: 5, line: 0, x: 1, bps: BTreeSet::new(), launch: json!({}), filters: json!(null), done: false, ended: false }
    }

    fn read_raw(&mut self) -> Option<Value> {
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
        let mut body = vec![0u8; len?];
        self.input.read_exact(&mut body).ok()?;
        serde_json::from_slice(&body).ok()
    }

    fn write_bytes(&mut self, bytes: &[u8]) {
        if self.slow && bytes.len() < 4096 {
            for piece in bytes.chunks(11) {
                let _ = self.output.write_all(piece);
                let _ = self.output.flush();
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        } else {
            let _ = self.output.write_all(bytes);
        }
        let _ = self.output.flush();
    }

    fn send(&mut self, mut m: Value) {
        m["seq"] = json!(self.seq);
        self.seq += 1;
        let body = m.to_string();
        let framed = format!("Content-Length: {}\r\n\r\n{body}", body.len());
        self.write_bytes(framed.as_bytes());
    }

    fn event(&mut self, name: &str, body: Value) {
        self.send(json!({"type": "event", "event": name, "body": body}));
    }

    fn reply(&mut self, req: &Value, body: Value, error: Option<&str>) {
        match error {
            Some(e) => self.send(json!({"type": "response", "request_seq": req["seq"], "command": req["command"], "success": false, "message": e, "body": {"error": {"id": 1, "format": format!("{e} ({{cmd}})"), "variables": {"cmd": req["command"]}}}})),
            None => self.send(json!({"type": "response", "request_seq": req["seq"], "command": req["command"], "success": true, "body": body})),
        }
    }

    /// Sends a request to the client and waits for its answer; other messages that arrive meanwhile are handled afterwards.
    fn reverse(&mut self, command: &str, args: Value) -> Value {
        let seq = self.seq;
        self.send(json!({"type": "request", "command": command, "arguments": args}));
        while let Some(m) = self.read_raw() {
            if m["type"] == "response" && m["request_seq"] == seq {
                return if m["success"] == true { m["body"].clone() } else { json!({"error": m["message"]}) };
            }
            self.queue.push_back(m);
        }
        Value::Null
    }

    fn stop_at(&mut self, line: i64, reason: &str) {
        self.line = line;
        self.event("stopped", json!({"reason": reason, "threadId": 1, "allThreadsStopped": true}));
    }

    fn finish(&mut self) {
        if self.done {
            return;
        }
        self.done = true;
        self.event("output", json!({"category": "stdout", "output": "program finished\n"}));
        self.event("exited", json!({"exitCode": 0}));
        self.event("terminated", json!({}));
    }

    fn run_from(&mut self, line: i64) {
        match self.bps.iter().find(|l| **l > line && **l <= self.lines).copied() {
            Some(next) => self.stop_at(next, "breakpoint"),
            None => self.finish(),
        }
    }

    fn step(&mut self, reason: &str) {
        self.x += 1;
        if self.line + 1 > self.lines {
            self.finish();
        } else {
            self.stop_at(self.line + 1, reason);
        }
    }

    fn handle(&mut self, r: Value) {
        let args = r["arguments"].clone();
        match r["command"].as_str().unwrap_or("") {
            "initialize" => {
                if self.junk {
                    self.write_bytes(b"X-Junk: 1\r\n\r\n");
                    self.write_bytes(b"Content-Length: 3\r\n\r\n{x}");
                    self.write_bytes(b"Content-Length: 2\r\n\r\n[]");
                }
                let restart = self.restart;
                self.reply(&r, json!({"supportsConfigurationDoneRequest": true, "supportsFunctionBreakpoints": true, "supportsSetVariable": true, "supportsConditionalBreakpoints": true, "supportsRestartRequest": restart, "exceptionBreakpointFilters": [{"filter": "raised", "label": "Raised Exceptions"}, {"filter": "uncaught", "label": "Uncaught Exceptions", "default": true}]}), None);
            }
            "launch" => {
                self.launch = args.clone();
                self.lines = args["lines"].as_i64().unwrap_or(5);
                if args["failLaunch"] == true {
                    return self.reply(&r, json!({}), Some("Launch failed"));
                }
                if let Some(kind) = args["runInTerminal"].as_str() {
                    let res = self.reverse("runInTerminal", json!({"kind": kind, "title": "fake", "cwd": std::env::current_dir().map(|d| d.display().to_string()).unwrap_or_default(), "args": [std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default(), "--debuggee"], "env": {"FAKE_DAP": "1", "HOME": null}}));
                    self.event("output", json!({"category": "console", "output": format!("runInTerminal: {res}\n")}));
                }
                if args["startChild"] == true {
                    let res = self.reverse("startDebugging", json!({"request": "launch", "configuration": {"name": "child", "type": "fake", "lines": 2, "stopOnEntry": true}}));
                    self.event("output", json!({"category": "console", "output": format!("startDebugging: {res}\n")}));
                }
                if args["noInitialized"] != true {
                    self.event("initialized", json!({}));
                }
                self.reply(&r, json!({}), None);
            }
            "attach" => {
                self.launch = args;
                self.event("initialized", json!({}));
                self.reply(&r, json!({}), None);
            }
            "setBreakpoints" => {
                let list = args["breakpoints"].as_array().cloned().unwrap_or_default();
                self.bps = list.iter().filter_map(|b| b["line"].as_i64()).collect();
                let verified: Vec<Value> = list.iter().enumerate().map(|(i, b)| json!({"id": i + 1, "verified": b["line"].as_i64().unwrap_or(0) <= self.lines, "line": b["line"], "source": {"path": args["source"]["path"]}, "condition": b["condition"]})).collect();
                self.reply(&r, json!({"breakpoints": verified}), None);
                self.event("progressStart", json!({"progressId": "x", "title": "ignored"}));
            }
            "setFunctionBreakpoints" => {
                let n = args["breakpoints"].as_array().map_or(0, Vec::len);
                self.reply(&r, json!({"breakpoints": vec![json!({"verified": true}); n]}), None);
            }
            "setExceptionBreakpoints" => {
                self.filters = args["filters"].clone();
                self.reply(&r, json!({}), None);
            }
            "configurationDone" => {
                if self.launch["crashAtConfigurationDone"] == true {
                    std::process::exit(7);
                }
                self.reply(&r, json!({}), None);
                if self.launch["bigOutput"] == true {
                    self.event("output", json!({"category": "stdout", "output": "y".repeat(300_000)}));
                }
                if self.launch["stopOnEntry"] == true {
                    self.stop_at(1, "entry");
                } else {
                    self.run_from(0);
                }
            }
            "threads" => self.reply(&r, json!({"threads": [{"id": 1, "name": "MainThread"}]}), None),
            "stackTrace" => {
                let frame = json!({"id": 7, "name": "main", "line": self.line, "column": 1, "source": {"path": self.launch["program"], "name": "prog"}});
                self.reply(&r, json!({"stackFrames": [frame], "totalFrames": 1}), None);
            }
            "scopes" => self.reply(&r, json!({"scopes": [{"name": "Locals", "variablesReference": 100, "expensive": false}]}), None),
            "variables" => {
                let vars = if args["variablesReference"] == 100 { json!([{"name": "x", "value": self.x.to_string(), "type": "int", "variablesReference": 0}, {"name": "obj", "value": "{a}", "variablesReference": 101}]) } else { json!([{"name": "a", "value": "1", "variablesReference": 0}]) };
                self.reply(&r, json!({"variables": vars}), None);
            }
            "evaluate" => match args["expression"].as_str().unwrap_or("") {
                "boom" => self.reply(&r, json!({}), Some("NameError")),
                "crash" => std::process::exit(9),
                e => {
                    let result = match e {
                        "x" => self.x.to_string(),
                        "filters" => self.filters.to_string(),
                        other => format!("<{other}@{}>", args["context"].as_str().unwrap_or("")),
                    };
                    self.reply(&r, json!({"result": result, "variablesReference": 0}), None);
                }
            },
            "setVariable" => {
                self.x = args["value"].as_str().and_then(|v| v.parse().ok()).unwrap_or(0);
                self.reply(&r, json!({"value": self.x.to_string()}), None);
            }
            "next" | "stepIn" | "stepOut" => {
                self.reply(&r, json!({}), None);
                self.step("step");
            }
            "continue" => {
                self.reply(&r, json!({"allThreadsContinued": true}), None);
                self.event("continued", json!({"threadId": 1}));
                self.run_from(self.line);
            }
            "restart" => {
                self.x = 1;
                self.done = false;
                self.reply(&r, json!({}), None);
                self.run_from(0);
            }
            "pause" => {
                self.reply(&r, json!({}), None);
                self.stop_at(self.line.max(1), "pause");
            }
            // never answered: lets tests exercise request timeouts
            "source" => {}
            "disconnect" => {
                self.reply(&r, json!({}), None);
                std::thread::sleep(std::time::Duration::from_millis(20));
                self.ended = true;
            }
            _ => self.reply(&r, json!({}), Some("Unknown request")),
        }
    }

    fn run(&mut self) {
        while !self.ended {
            let Some(m) = self.queue.pop_front().or_else(|| self.read_raw()) else { return };
            if m["type"] == "request" {
                self.handle(m);
            }
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let value = |flag: &str| args.iter().find_map(|a| a.strip_prefix(flag));
    let has = |flag: &str| args.iter().any(|a| a == flag);
    if let Some(dir) = value("--pids=") {
        std::fs::write(std::path::Path::new(dir).join(std::process::id().to_string()), "").unwrap();
    }
    if has("--chatty") {
        for i in 1..=3000 {
            eprint!("{i:050}\n");
        }
    }
    if has("--debuggee") {
        let var = |k: &str, missing: &str| std::env::var(k).unwrap_or_else(|_| missing.into());
        println!("hello from debuggee {} {}", var("FAKE_DAP", ""), var("HOME", "home-unset"));
        return;
    }
    if let Some(code) = value("--exit=") {
        std::process::exit(code.parse().unwrap());
    }
    if has("--sleep") {
        std::thread::sleep(std::time::Duration::from_secs(60));
        return;
    }
    if let Some(file) = value("--tree=") {
        let mut cmd = std::process::Command::new(std::env::current_exe().unwrap());
        cmd.arg("--sleep");
        #[cfg(unix)]
        if has("--own-group") {
            std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
        }
        let mut child = cmd.spawn().unwrap();
        // complete once it is there
        let part = format!("{file}.part");
        std::fs::write(&part, child.id().to_string()).unwrap();
        std::fs::rename(part, file).unwrap();
        if !has("--leave") {
            let _ = child.wait();
        }
        return;
    }
    if let Some(i) = args.iter().position(|a| a == "--server") {
        let port: u16 = args.get(i + 1).and_then(|p| p.parse().ok()).unwrap_or(0);
        let Ok(listener) = TcpListener::bind(("127.0.0.1", port)) else { std::process::exit(2) };
        println!("listening");
        let _ = std::io::stdout().flush();
        for sock in listener.incoming().flatten() {
            let flags = args.clone();
            std::thread::spawn(move || {
                if let Ok(out) = sock.try_clone() {
                    Session::new(sock, out, &flags).run();
                }
            });
        }
    } else {
        Session::new(std::io::stdin(), std::io::stdout(), &args).run();
    }
}
