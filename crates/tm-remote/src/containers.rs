//! Running Docker / Podman containers, listed through the engine's own CLI, and a terminal inside one
//! (`<engine> exec -it <id> <shell>` on a local pseudo-terminal). Every command is an argv list: container ids and shell
//! paths are validated and never pass through a shell on this computer.
use crate::shells::{self, Io, Msg};
use portable_pty::{native_pty_system, CommandBuilder, PtySize};
use serde::Serialize;
use serde_json::{json, Value};
use std::io::Read;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tm_core::Host;

#[derive(Clone)]
pub struct Engine {
    pub name: String,
    pub program: String,
}

pub fn default_engines() -> Vec<Engine> {
    ["docker", "podman"].iter().map(|n| Engine { name: n.to_string(), program: n.to_string() }).collect()
}

#[derive(Serialize, Debug, PartialEq)]
pub struct Container {
    pub engine: String,
    pub id: String,
    pub name: String,
    pub image: String,
    pub status: String,
}

pub fn list_args(engine: &str) -> Vec<&'static str> {
    if engine == "podman" { vec!["ps", "--format", "json"] } else { vec!["ps", "--format", "{{json .}}"] }
}

fn text(v: &Value, keys: &[&str]) -> String {
    for k in keys {
        match v.get(*k) {
            Some(Value::String(s)) if !s.is_empty() => return s.clone(),
            Some(Value::Array(a)) if !a.is_empty() => return a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(","),
            _ => {}
        }
    }
    String::new()
}

/// Docker prints one JSON object per line; Podman prints one JSON array. Both shapes are accepted from either.
pub fn parse(engine: &str, out: &str) -> Vec<Container> {
    let items: Vec<Value> = match serde_json::from_str::<Value>(out.trim()) {
        Ok(Value::Array(a)) => a,
        _ => out.lines().filter_map(|l| serde_json::from_str::<Value>(l.trim()).ok()).filter(Value::is_object).collect(),
    };
    items
        .iter()
        .filter_map(|v| {
            let id = text(v, &["ID", "Id", "id"]);
            if id.is_empty() {
                return None;
            }
            Some(Container {
                engine: engine.to_string(),
                name: text(v, &["Names", "Name", "names"]).trim_start_matches('/').to_string(),
                image: text(v, &["Image", "image"]),
                status: text(v, &["Status", "State", "status"]),
                id: id.chars().take(12).collect(),
            })
        })
        .collect()
}

fn command(program: &str) -> tokio::process::Command {
    let mut c = tokio::process::Command::new(program);
    c.stdin(std::process::Stdio::null()).kill_on_drop(true);
    #[cfg(windows)]
    c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW: no console flashing up for each listing
    c
}

/// Engines that are not installed are left out silently; an installed engine that fails (daemon not running, no
/// permission) is reported, since the user can fix that.
pub async fn list(engines: &[Engine], timeout: Duration) -> Value {
    let (mut containers, mut errors, mut found) = (vec![], vec![], vec![]);
    for e in engines {
        let run = command(&e.program).args(list_args(&e.name)).output();
        let out = match tokio::time::timeout(timeout, run).await {
            Err(_) => {
                errors.push(format!("{}: timed out", e.name));
                found.push(e.name.clone());
                continue;
            }
            Ok(Err(err)) if err.kind() == std::io::ErrorKind::NotFound => continue,
            Ok(Err(err)) => {
                errors.push(format!("{}: {err}", e.name));
                continue;
            }
            Ok(Ok(o)) => o,
        };
        found.push(e.name.clone());
        if out.status.success() {
            containers.extend(parse(&e.name, &String::from_utf8_lossy(&out.stdout)));
        } else {
            let msg = String::from_utf8_lossy(&out.stderr);
            let first = msg.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("failed");
            errors.push(format!("{}: {first}", e.name));
        }
    }
    json!({"containers": containers, "errors": errors, "engines": found})
}

pub fn valid_id(id: &str) -> bool {
    let mut cs = id.chars();
    id.len() <= 128 && cs.next().is_some_and(|c| c.is_ascii_alphanumeric()) && cs.all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c))
}

/// Picks bash when the image has it, else sh. The script runs inside the container, never on this computer, and
/// contains nothing from the user.
const SHELL_PICK: &str = "if command -v bash >/dev/null 2>&1; then exec bash; else exec sh; fi";

pub fn exec_args(id: &str, shell: Option<&str>) -> Result<Vec<String>, String> {
    if !valid_id(id) {
        return Err(format!("Invalid container id: {id}"));
    }
    let mut a: Vec<String> = ["exec", "-it", "-e", "TERM=xterm-256color", id].map(String::from).to_vec();
    match shell.filter(|s| !s.is_empty()) {
        Some(s) if s.chars().all(|c| c.is_ascii_alphanumeric() || "/_.-".contains(c)) && !s.starts_with('-') => a.push(s.into()),
        Some(s) => return Err(format!("Invalid shell: {s}")),
        None => a.extend(["sh", "-c", SHELL_PICK].map(String::from)),
    }
    Ok(a)
}

pub fn shell<H: Host + Clone>(host: &H, engine: &Engine, id: &str, shell: Option<&str>, cols: u16, rows: u16) -> Result<u64, String> {
    let args = exec_args(id, shell)?;
    let pair = native_pty_system().openpty(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 }).map_err(|e| format!("Cannot open a terminal: {e}"))?;
    let mut cmd = CommandBuilder::new(&engine.program);
    cmd.args(&args);
    if let Some(home) = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }) {
        cmd.cwd(home);
    }
    let mut child = pair.slave.spawn_command(cmd).map_err(|e| format!("Cannot start {}: {e}", engine.name))?;
    // Close our copy of the slave end, or the reader never sees the end of output.
    drop(pair.slave);
    let mut reader = pair.master.try_clone_reader().map_err(|e| format!("Cannot open a terminal: {e}"))?;
    let writer = pair.master.take_writer().map_err(|e| format!("Cannot open a terminal: {e}"))?;
    let killer = child.clone_killer();
    let (id, flow) = shells::register(Io::Pty { master: Mutex::new(pair.master), writer: Arc::new(Mutex::new(writer)), killer: Mutex::new(killer) }, None);
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let tx_exit = tx.clone();
    std::thread::spawn(move || {
        let (mut buf, mut carry) = (vec![0u8; 16 * 1024], vec![]);
        loop {
            flow.wait_blocking();
            match reader.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if !shells::send_text(&tx, &flow, shells::decode(&mut carry, &buf[..n])) {
                        return;
                    }
                }
            }
        }
        let _ = tx.send(Msg::Eof);
    });
    std::thread::spawn(move || {
        let code = child.wait().ok().map(|s| s.exit_code() as i64);
        let _ = tx_exit.send(Msg::Exit(code, None));
    });
    tokio::spawn(shells::pump(host.clone(), id, rx));
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_docker_lines_and_podman_arrays() {
        let docker = "{\"ID\":\"0123456789abcdef\",\"Names\":\"web\",\"Image\":\"nginx:1\",\"Status\":\"Up 2 hours\"}\nnot json\n{\"ID\":\"\"}\n";
        assert_eq!(parse("docker", docker), vec![Container { engine: "docker".into(), id: "0123456789ab".into(), name: "web".into(), image: "nginx:1".into(), status: "Up 2 hours".into() }]);
        let podman = r#"[{"Id":"fedcba9876543210","Names":["db","/alias"],"Image":"postgres","State":"running"}]"#;
        let p = parse("podman", podman);
        assert_eq!((p[0].id.as_str(), p[0].name.as_str(), p[0].status.as_str()), ("fedcba987654", "db,/alias", "running"));
        assert!(parse("docker", "").is_empty());
        assert_eq!(list_args("podman"), vec!["ps", "--format", "json"]);
        assert_eq!(list_args("docker")[2], "{{json .}}");
        assert_eq!(default_engines().len(), 2);
    }

    #[test]
    fn exec_arguments_are_validated() {
        let a = exec_args("web_1", None).unwrap();
        assert_eq!(&a[..5], &["exec", "-it", "-e", "TERM=xterm-256color", "web_1"]);
        assert_eq!(&a[5..7], &["sh", "-c"]);
        assert_eq!(exec_args("abc", Some("/bin/zsh")).unwrap().last().unwrap(), "/bin/zsh");
        assert_eq!(exec_args("abc", Some("")).unwrap().len(), 8);
        for bad in ["-it", "", "a b", "a;rm", "x$(y)"] {
            assert!(exec_args(bad, None).is_err(), "{bad:?}");
        }
        assert!(exec_args("abc", Some("bash -c x")).is_err());
        assert!(exec_args("abc", Some("--privileged")).is_err());
        assert!(!valid_id(&"a".repeat(129)));
    }
}
