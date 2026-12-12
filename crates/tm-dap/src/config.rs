//! Debug configuration: `${variable}` substitution, `.textmason/launch.json`, the adapter presets (which program to
//! start for each debug type) and the arguments sent to the adapter.
use serde_json::{json, Map, Value};

pub const LAUNCH_FILE: &str = ".textmason/launch.json";

/// JavaScript-style truthiness of a JSON value: the settings and configurations are written by hand and `0`, `""` or
/// `false` mean "not set".
pub fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}

/// Text of a string, number or boolean (what JavaScript's `String(v)` gives for the values that occur in configurations).
pub fn as_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

// ---- jsonc

/// Copies `text` while calling `skip` at every position outside a string; `skip` returns how many chars to drop there.
fn outside_strings(text: &str, mut skip: impl FnMut(&[char], usize) -> usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let (mut i, mut in_str) = (0, false);
    while i < chars.len() {
        let c = chars[i];
        if in_str {
            out.push(c);
            if c == '\\' && i + 1 < chars.len() {
                out.push(chars[i + 1]);
                i += 1;
            } else if c == '"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        let n = skip(&chars, i);
        if n > 0 {
            i += n;
            continue;
        }
        in_str = c == '"';
        out.push(c);
        i += 1;
    }
    out
}

/// Removes `//` and `/* */` comments and trailing commas outside strings.
pub fn strip_json_comments(s: &str) -> String {
    let no_comments = outside_strings(s, |c, i| match (c[i], c.get(i + 1)) {
        ('/', Some('/')) => c[i..].iter().take_while(|&&x| x != '\n').count(),
        ('/', Some('*')) => c[i + 2..].windows(2).position(|w| w == ['*', '/']).map_or(c.len() - i, |p| p + 4),
        _ => 0,
    });
    outside_strings(&no_comments, |c, i| usize::from(c[i] == ',' && matches!(c[i + 1..].iter().find(|x| !x.is_whitespace()), Some('}' | ']'))))
}

// ---- ${variable} substitution

pub struct VarContext<'a> {
    pub file: &'a str,
    pub workspace_folder: &'a str,
    pub env: &'a [(String, String)],
}

fn split_path(p: &str) -> (&str, &str) {
    match p.rfind(['/', '\\']) {
        Some(i) => (&p[..i], &p[i + 1..]),
        None => ("", p),
    }
}

fn env_lookup(env: &[(String, String)], name: &str) -> String {
    // Windows environment names are case-insensitive
    env.iter().find(|(k, _)| k == name).or_else(|| env.iter().find(|(k, _)| k.eq_ignore_ascii_case(name))).map(|(_, v)| v.clone()).unwrap_or_default()
}

fn variable(name: &str, cx: &VarContext) -> Option<String> {
    let (dir, base) = split_path(cx.file);
    let dot = base.rfind('.').filter(|&d| d > 0);
    Some(match name {
        "file" => cx.file.to_string(),
        "fileDirname" => dir.to_string(),
        "fileBasename" => base.to_string(),
        "fileBasenameNoExtension" => dot.map_or(base, |d| &base[..d]).to_string(),
        "fileExtname" => dot.map_or("", |d| &base[d..]).to_string(),
        "workspaceFolder" => cx.workspace_folder.to_string(),
        "workspaceFolderBasename" => split_path(cx.workspace_folder).1.to_string(),
        "relativeFile" => match cx.file.strip_prefix(cx.workspace_folder) {
            Some(rest) if !cx.workspace_folder.is_empty() => rest.trim_start_matches(['/', '\\']).to_string(),
            _ => cx.file.to_string(),
        },
        "pathSeparator" => (if cx.file.contains('\\') || cx.workspace_folder.contains('\\') { "\\" } else { "/" }).to_string(),
        _ => return name.strip_prefix("env:").map(|n| env_lookup(cx.env, n)),
    })
}

fn substitute_text(s: &str, cx: &VarContext) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(start) = rest.find("${") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        match after.find('}').filter(|&e| e > 0) {
            Some(end) => {
                match variable(&after[..end], cx) {
                    Some(v) => out.push_str(&v),
                    None => out.push_str(&rest[start..start + 2 + end + 1]),
                }
                rest = &after[end + 1..];
            }
            None => {
                out.push_str("${");
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// Replaces `${file}`, `${workspaceFolder}`, `${fileDirname}`, `${fileBasenameNoExtension}`, `${env:NAME}` and friends in
/// every string of a value. Unknown variables are left as written.
pub fn substitute_variables(value: &Value, cx: &VarContext) -> Value {
    match value {
        Value::String(s) => Value::String(substitute_text(s, cx)),
        Value::Array(a) => Value::Array(a.iter().map(|v| substitute_variables(v, cx)).collect()),
        Value::Object(o) => Value::Object(o.iter().map(|(k, v)| (k.clone(), substitute_variables(v, cx))).collect()),
        other => other.clone(),
    }
}

// ---- launch.json

/// Parses `.textmason/launch.json` (comments and trailing commas allowed) and returns its configurations.
pub fn parse_launch_json(text: &str) -> Result<Vec<Value>, String> {
    let data: Value = serde_json::from_str(&strip_json_comments(text)).map_err(|e| format!("{LAUNCH_FILE}: {e}"))?;
    let Some(list) = data.get("configurations").and_then(Value::as_array) else {
        return Err(format!("{LAUNCH_FILE}: expected an object with a \"configurations\" array"));
    };
    for (i, c) in list.iter().enumerate() {
        let valid = c.get("name").is_some_and(Value::is_string) && c.get("type").is_some_and(Value::is_string) && matches!(c.get("request").and_then(Value::as_str), Some("launch" | "attach"));
        if !valid {
            return Err(format!("{LAUNCH_FILE}: configuration {} needs \"name\", \"type\" and \"request\" (\"launch\" or \"attach\")", i + 1));
        }
    }
    Ok(list.clone())
}

/// Built-in presets: `(label, configuration)`. Presets with an `adapter` key name a program and are not started without launch.json.
pub fn launch_templates() -> Vec<(&'static str, Value)> {
    vec![
        ("Python (debugpy)", json!({"name": "Python: current file", "type": "python", "request": "launch", "program": "${file}", "cwd": "${fileDirname}", "console": "internalConsole", "justMyCode": true})),
        ("Python: attach (debugpy)", json!({"name": "Python: attach", "type": "python", "request": "attach", "connect": {"host": "127.0.0.1", "port": 5678}})),
        ("Node.js (js-debug)", json!({"name": "Node.js: current file", "type": "pwa-node", "request": "launch", "program": "${file}", "cwd": "${workspaceFolder}", "console": "internalConsole"})),
        ("Go (Delve)", json!({"name": "Go: package", "type": "go", "request": "launch", "mode": "debug", "program": "${fileDirname}"})),
        ("C/C++/Rust (lldb-dap)", json!({"name": "Native: lldb", "type": "lldb-dap", "request": "launch", "program": "${workspaceFolder}/a.out", "args": [], "cwd": "${workspaceFolder}", "stopOnEntry": false})),
        ("C/C++/Rust (gdb 14+)", json!({"name": "Native: gdb", "type": "gdb", "request": "launch", "program": "${workspaceFolder}/a.out", "args": [], "cwd": "${workspaceFolder}"})),
        (".NET (netcoredbg)", json!({"name": ".NET: launch", "type": "coreclr", "request": "launch", "program": "${workspaceFolder}/bin/Debug/net8.0/app.dll", "args": [], "cwd": "${workspaceFolder}", "stopAtEntry": false})),
        ("Java (jdtls + java-debug)", json!({"name": "Java: launch", "type": "java", "request": "launch", "mainClass": "${fileBasenameNoExtension}", "projectName": ""})),
        ("Custom adapter (command)", json!({"name": "Custom adapter", "type": "custom", "request": "launch", "adapter": {"command": "my-debug-adapter", "args": []}, "program": "${file}"})),
        ("Custom adapter (host/port)", json!({"name": "Custom adapter (TCP)", "type": "custom", "request": "attach", "adapter": {"host": "127.0.0.1", "port": 4711}})),
    ]
}

// ---- adapters

/// How to reach an adapter. `command` set: started by us, over stdio when `port` is None, otherwise as a TCP server on
/// `port` (0 = pick a free port, `${port}` in the arguments). No `command`: connect to `host:port` only.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Spec {
    pub command: Option<String>,
    pub args: Vec<String>,
    pub fallbacks: Vec<String>,
    pub cwd: Option<String>,
    /// Extra environment; a null value removes the variable.
    pub env: Vec<(String, Value)>,
    pub host: Option<String>,
    pub port: Option<u16>,
}

fn port_of(v: &Value) -> Result<u16, String> {
    let n = match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse::<f64>().ok(),
        _ => None,
    };
    n.filter(|f| f.fract() == 0.0 && (0.0..=65535.0).contains(f)).map(|f| f as u16).ok_or_else(|| format!("Invalid port {}", as_text(v)))
}

fn setting(settings: &Value, key: &str) -> Option<String> {
    settings.get(key).filter(|v| truthy(v)).map(as_text)
}

fn stdio(command: String, args: &[&str]) -> Spec {
    Spec { command: Some(command), args: args.iter().map(|a| a.to_string()).collect(), ..Spec::default() }
}

fn connect_only(port: u16) -> Spec {
    Spec { host: Some("127.0.0.1".into()), port: Some(port), ..Spec::default() }
}

fn custom_adapter(cfg: &Value, a: &Map<String, Value>) -> Result<Spec, String> {
    let host = a.get("host").filter(|h| truthy(h)).map(as_text).unwrap_or_else(|| "127.0.0.1".into());
    if let Some(command) = a.get("command").filter(|c| truthy(c)) {
        let port = a.get("port").filter(|p| !p.is_null()).map(port_of).transpose()?;
        return Ok(Spec {
            command: Some(as_text(command)),
            args: a.get("args").and_then(Value::as_array).map(|l| l.iter().map(as_text).collect()).unwrap_or_default(),
            cwd: a.get("cwd").filter(|c| truthy(c)).map(as_text),
            env: a.get("env").and_then(Value::as_object).map(|o| o.iter().map(|(k, v)| (k.clone(), v.clone())).collect()).unwrap_or_default(),
            host: port.map(|_| host),
            port,
            ..Spec::default()
        });
    }
    match a.get("port").filter(|p| truthy(p)) {
        Some(p) => Ok(Spec { host: Some(host), port: Some(port_of(p)?), ..Spec::default() }),
        None => Err(format!("\"{}\": \"adapter\" needs \"command\" or \"port\"", cfg.get("name").map_or_else(|| "undefined".into(), as_text))),
    }
}

/// Which adapter to start for a configuration.
pub fn adapter_for(cfg: &Value, platform: &str, settings: &Value) -> Result<Spec, String> {
    let s = |key: &str, default: &str| setting(settings, key).unwrap_or_else(|| default.to_string());
    if let Some(p) = cfg.get("debugServer").filter(|p| truthy(p)) {
        return Ok(connect_only(port_of(p)?));
    }
    if let Some(a) = cfg.get("adapter").filter(|a| truthy(a)) {
        return custom_adapter(cfg, a.as_object().unwrap_or(&Map::new()));
    }
    let ty = cfg.get("type").and_then(Value::as_str).unwrap_or("");
    Ok(match ty {
        "python" | "debugpy" => stdio(s("debug.pythonPath", if platform == "win32" { "py" } else { "python3" }), &["-m", "debugpy.adapter"]),
        "node" | "pwa-node" => {
            let Some(dir) = setting(settings, "debug.jsDebugPath") else {
                return Err("Node.js debugging needs the \"debug.jsDebugPath\" setting: the folder of the vscode-js-debug standalone DAP server (js-debug-dap-<version>.tar.gz from its GitHub releases).".into());
            };
            let script = format!("{}/src/dapDebugServer.js", dir.trim_end_matches(['/', '\\']));
            Spec { port: Some(0), ..stdio(s("debug.nodePath", "node"), &[&script, "${port}", "127.0.0.1"]) }
        }
        "go" => Spec { port: Some(0), ..stdio(s("debug.dlvPath", "dlv"), &["dap", "--listen", "127.0.0.1:${port}"]) },
        "lldb" | "lldb-dap" => match setting(settings, "debug.lldbDapPath") {
            Some(path) => stdio(path, &[]),
            None => Spec { fallbacks: vec!["lldb-vscode".into()], ..stdio("lldb-dap".into(), &[]) },
        },
        "gdb" => stdio(s("debug.gdbPath", "gdb"), &["-i", "dap"]),
        "coreclr" | "netcoredbg" => stdio(s("debug.netcoredbgPath", "netcoredbg"), &["--interpreter=vscode"]),
        "java" => {
            let port = cfg.get("debugPort").filter(|p| truthy(p)).or_else(|| settings.get("debug.javaDebugPort").filter(|p| truthy(p)));
            match port {
                Some(p) => connect_only(port_of(p)?),
                None => return Err("Java debugging connects to the java-debug plugin inside jdtls. Run the jdtls command \"vscode.java.startDebugSession\" and put the port it returns in the \"debug.javaDebugPort\" setting (or \"debugPort\" in the configuration).".into()),
            }
        }
        _ => return Err(format!("Unknown debug type \"{ty}\". Use a preset type or add \"adapter\": {{\"command\", \"args\"}} or {{\"host\", \"port\"}}.")),
    })
}

/// Launch/attach arguments sent to the adapter: the configuration minus TextMason-only keys.
pub fn launch_arguments(cfg: &Value) -> Value {
    let mut rest = cfg.as_object().cloned().unwrap_or_default();
    for key in ["adapter", "debugServer", "debugPort"] {
        rest.remove(key);
    }
    Value::Object(rest)
}

/// Formats a DAP error response: `body.error.format` with `{variables}` filled in, else the message.
pub fn format_error(res: &Value) -> String {
    let error = &res["body"]["error"];
    if let Some(format) = error["format"].as_str() {
        let mut out = String::new();
        let mut rest = format;
        while let Some(open) = rest.find('{') {
            out.push_str(&rest[..open]);
            let after = &rest[open + 1..];
            let name_len = after.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).unwrap_or(after.len());
            if name_len > 0 && after[name_len..].starts_with('}') {
                match error["variables"].get(&after[..name_len]) {
                    Some(v) => out.push_str(&as_text(v)),
                    None => out.push_str(&rest[open..open + name_len + 2]),
                }
                rest = &after[name_len + 1..];
            } else {
                out.push('{');
                rest = after;
            }
        }
        out.push_str(rest);
        return out;
    }
    match res["message"].as_str() {
        Some(m) if !m.is_empty() => m.to_string(),
        _ => format!("{} failed", res["command"].as_str().unwrap_or("request")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn comments_and_trailing_commas_are_stripped_outside_strings_only() {
        let text = "// head\n{ \"a\": \"x // y, ]\", /* c */ \"b\": [1, 2, // last\n ], \"c\": \"q\\\"//\", }";
        let v: Value = serde_json::from_str(&strip_json_comments(text)).unwrap();
        assert_eq!(v, json!({"a": "x // y, ]", "b": [1, 2], "c": "q\"//"}));
        assert_eq!(strip_json_comments("1 /* open"), "1 ");
    }

    #[test]
    fn variables_file_folder_env_nested_and_unknown() {
        let e = env(&[("HOME", "/home/u"), ("Path", "C:\\bin")]);
        let cx = VarContext { file: "/w/src/app.test.py", workspace_folder: "/w", env: &e };
        let r = substitute_variables(&json!({"program": "${file}", "cwd": "${fileDirname}", "args": ["${fileBasenameNoExtension}", "${fileBasename}", "${fileExtname}", "${relativeFile}"], "env": {"H": "${env:HOME}", "P": "${env:PATH}", "N": "${env:NOPE}"}, "keep": "${port}", "ws": "${workspaceFolderBasename}${pathSeparator}", "n": 3, "b": true, "z": null}), &cx);
        assert_eq!(r, json!({"program": "/w/src/app.test.py", "cwd": "/w/src", "args": ["app.test", "app.test.py", ".py", "src/app.test.py"], "env": {"H": "/home/u", "P": "C:\\bin", "N": ""}, "keep": "${port}", "ws": "w/", "n": 3, "b": true, "z": null}));
        let cx = VarContext { file: "C:\\p\\Makefile", workspace_folder: "D:\\other", env: &[] };
        let w = substitute_variables(&json!(["${fileDirname}", "${fileBasenameNoExtension}", "${relativeFile}", "${pathSeparator}", "${fileExtname}"]), &cx);
        assert_eq!(w, json!(["C:\\p", "Makefile", "C:\\p\\Makefile", "\\", ""]));
        let empty = VarContext { file: "", workspace_folder: "", env: &[] };
        assert_eq!(substitute_variables(&json!("${file}|${fileDirname}|${workspaceFolder}"), &empty), json!("||"));
        let plain = VarContext { file: "plain.py", workspace_folder: "", env: &[] };
        assert_eq!(substitute_variables(&json!("${fileDirname}"), &plain), json!(""));
        assert_eq!(substitute_variables(&json!("a${}b${unterminated ${file}"), &empty), json!("a${}b${unterminated ${file}"));
        assert_eq!(substitute_variables(&json!("${${file}}"), &empty), json!("${${file}}"));
        assert_eq!(substitute_variables(&json!("tail ${"), &empty), json!("tail ${"));
        assert_eq!(substitute_variables(&json!("${env:toString}|${constructor}"), &empty), json!("|${constructor}"));
    }

    #[test]
    fn launch_json_accepts_comments_and_rejects_bad_shapes() {
        let list = parse_launch_json("// hi\n{ \"configurations\": [ { \"name\": \"a\", \"type\": \"python\", \"request\": \"launch\", }, ], }").unwrap();
        assert_eq!(list[0]["name"], "a");
        assert!(parse_launch_json("{ nope").unwrap_err().contains("launch.json"));
        assert!(parse_launch_json("{\"configurations\": {}}").unwrap_err().contains("\"configurations\" array"));
        assert!(parse_launch_json("null").unwrap_err().contains("\"configurations\" array"));
        assert!(parse_launch_json("{\"configurations\": [{\"name\": \"a\", \"type\": \"x\", \"request\": \"run\"}]}").unwrap_err().contains("configuration 1"));
        assert!(parse_launch_json("{\"configurations\": [null]}").unwrap_err().contains("configuration 1"));
        let all: Vec<Value> = launch_templates().into_iter().map(|t| t.1).collect();
        assert_eq!(parse_launch_json(&json!({"configurations": all}).to_string()).unwrap().len(), 10);
    }

    #[test]
    fn every_preset_and_custom_adapter() {
        let none = json!({});
        let a = |cfg: Value, platform: &str, settings: Value| adapter_for(&cfg, platform, &settings);
        assert_eq!(a(json!({"type": "python"}), "win32", none.clone()).unwrap(), stdio("py".into(), &["-m", "debugpy.adapter"]));
        assert_eq!(a(json!({"type": "debugpy"}), "linux", none.clone()).unwrap().command.unwrap(), "python3");
        assert_eq!(a(json!({"type": "python"}), "linux", json!({"debug.pythonPath": "/venv/bin/python"})).unwrap().command.unwrap(), "/venv/bin/python");
        assert!(a(json!({"type": "pwa-node"}), "linux", none.clone()).unwrap_err().contains("debug.jsDebugPath"));
        let node = a(json!({"type": "node"}), "linux", json!({"debug.jsDebugPath": "C:\\js-debug\\"})).unwrap();
        assert_eq!((node.command.as_deref(), node.args, node.port), (Some("node"), vec!["C:\\js-debug/src/dapDebugServer.js".to_string(), "${port}".into(), "127.0.0.1".into()], Some(0)));
        let go = a(json!({"type": "go"}), "linux", none.clone()).unwrap();
        assert_eq!((go.command.as_deref(), go.args, go.port), (Some("dlv"), vec!["dap".to_string(), "--listen".into(), "127.0.0.1:${port}".into()], Some(0)));
        let lldb = a(json!({"type": "lldb-dap"}), "linux", none.clone()).unwrap();
        assert_eq!((lldb.command.as_deref(), lldb.fallbacks), (Some("lldb-dap"), vec!["lldb-vscode".to_string()]));
        let lldb = a(json!({"type": "lldb"}), "linux", json!({"debug.lldbDapPath": "/opt/lldb-dap"})).unwrap();
        assert_eq!((lldb.command.as_deref(), lldb.fallbacks.len()), (Some("/opt/lldb-dap"), 0));
        assert_eq!(a(json!({"type": "gdb"}), "linux", none.clone()).unwrap(), stdio("gdb".into(), &["-i", "dap"]));
        assert_eq!(a(json!({"type": "coreclr"}), "linux", none.clone()).unwrap(), stdio("netcoredbg".into(), &["--interpreter=vscode"]));
        assert_eq!(a(json!({"type": "netcoredbg"}), "linux", json!({"debug.netcoredbgPath": "n.exe"})).unwrap().command.unwrap(), "n.exe");
        assert!(a(json!({"type": "java"}), "linux", none.clone()).unwrap_err().contains("debug.javaDebugPort"));
        assert_eq!(a(json!({"type": "java"}), "linux", json!({"debug.javaDebugPort": 5005})).unwrap(), connect_only(5005));
        assert_eq!(a(json!({"type": "java", "debugPort": "6000"}), "linux", none.clone()).unwrap(), connect_only(6000));
        assert_eq!(a(json!({"type": "x", "debugServer": "4711"}), "linux", none.clone()).unwrap(), connect_only(4711));
        assert!(a(json!({"type": "x", "debugServer": "nope"}), "linux", none.clone()).unwrap_err().contains("Invalid port"));
        assert!(a(json!({"type": "x", "debugServer": 70000}), "linux", none.clone()).unwrap_err().contains("Invalid port"));
        let c = a(json!({"type": "x", "adapter": {"command": "a", "cwd": "/c", "env": {"A": "1", "B": null}}}), "linux", none.clone()).unwrap();
        assert_eq!((c.command.as_deref(), c.cwd.as_deref(), c.port, c.env), (Some("a"), Some("/c"), None, vec![("A".to_string(), json!("1")), ("B".to_string(), Value::Null)]));
        let c = a(json!({"type": "x", "adapter": {"command": "a", "args": ["--port", "${port}"], "port": 0}}), "linux", none.clone()).unwrap();
        assert_eq!((c.args, c.port, c.host.as_deref()), (vec!["--port".to_string(), "${port}".into()], Some(0), Some("127.0.0.1")));
        assert_eq!(a(json!({"type": "x", "adapter": {"host": "10.0.0.2", "port": 9}}), "linux", none.clone()).unwrap(), Spec { host: Some("10.0.0.2".into()), port: Some(9), ..Spec::default() });
        assert_eq!(a(json!({"type": "x", "adapter": {"port": 9}}), "linux", none.clone()).unwrap().host.as_deref(), Some("127.0.0.1"));
        assert_eq!(a(json!({"type": "x", "adapter": {"command": "a", "port": 9, "host": "h"}}), "linux", none.clone()).unwrap().host.as_deref(), Some("h"));
        assert!(a(json!({"name": "n", "type": "x", "adapter": {}}), "linux", none.clone()).unwrap_err().starts_with("\"n\": \"adapter\" needs"));
        assert!(a(json!({"type": "x", "adapter": true}), "linux", none.clone()).unwrap_err().contains("\"adapter\" needs"));
        assert!(a(json!({"type": "cobol"}), "linux", none).unwrap_err().contains("Unknown debug type \"cobol\""));
    }

    #[test]
    fn launch_arguments_and_error_formatting() {
        assert_eq!(launch_arguments(&json!({"name": "a", "type": "t", "request": "launch", "adapter": {}, "debugServer": 1, "debugPort": 2, "program": "p"})), json!({"name": "a", "type": "t", "request": "launch", "program": "p"}));
        assert_eq!(launch_arguments(&json!(5)), json!({}));
        let f = |v: Value| format_error(&v);
        assert_eq!(f(json!({"body": {"error": {"format": "Bad {path} {other}", "variables": {"path": "/x"}}}})), "Bad /x {other}");
        assert_eq!(f(json!({"body": {"error": {"format": "No vars {a}"}}})), "No vars {a}");
        assert_eq!(f(json!({"body": {"error": {"format": "{ {a} {} {b", "variables": {"a": 1}}}})), "{ 1 {} {b");
        assert_eq!(f(json!({"message": "cancelled"})), "cancelled");
        assert_eq!(f(json!({"command": "next"})), "next failed");
        assert_eq!(f(json!({"body": {"error": {"format": 42}}, "message": 7, "command": "x"})), "x failed");
        assert_eq!(f(json!({})), "request failed");
    }

    #[test]
    fn truthiness_follows_javascript() {
        assert!(!truthy(&json!(0)) && !truthy(&json!("")) && !truthy(&Value::Null) && !truthy(&json!(false)));
        assert!(truthy(&json!(1)) && truthy(&json!("a")) && truthy(&json!([])) && truthy(&json!({})) && truthy(&json!(true)));
    }
}
