use super::*;
use crate::containers::Engine;
use tm_core::testing::dense;

/// An engine that is a script: for sh, or for cmd.exe on Windows.
fn fake_engine(dir: &std::path::Path, name: &str, sh: &str, cmd: &str) -> Engine {
    let p = dir.join(if cfg!(windows) { format!("{name}.cmd") } else { name.into() });
    std::fs::write(&p, if cfg!(windows) { format!("@echo off\r\n{}\r\n", cmd.replace('\n', "\r\n")) } else { format!("#!/bin/sh\n{sh}\n") }).unwrap();
    tm_core::testing::make_executable(&p);
    Engine { name: name.into(), program: p.to_string_lossy().into_owned() }
}

/// A stand-in `docker`: `ps` prints two containers, `exec -it -e TERM=.. <id> <cmd...>` runs the command locally (on
/// Windows, which has no sh, always cmd.exe), so the shell really runs on a pseudo-terminal.
fn fake_docker(dir: &std::path::Path) -> Engine {
    let list = dir.join("ps.txt");
    std::fs::write(&list, r#"{"ID":"aaaaaaaaaaaa1111","Names":"web","Image":"nginx","Status":"Up 1 minute"}
{"ID":"bbbbbbbbbbbb2222","Names":"db","Image":"postgres","Status":"Up 2 minutes"}
"#).unwrap();
    let list = list.display();
    fake_engine(
        dir,
        "docker",
        &format!("case \"$1\" in\n  ps) cat '{list}' ;;\n  exec) shift 5; exec \"$@\" ;;\nesac"),
        &format!("if \"%~1\"==\"ps\" type \"{list}\"\nif \"%~1\"==\"exec\" cmd.exe"),
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn lists_containers_and_reports_broken_engines() {
    let dir = temp_dir("engines");
    let mut t = T::new("containers");
    t.ctx.engines = vec![
        fake_docker(&dir),
        fake_engine(&dir, "podman", "echo 'Cannot connect to Podman' >&2\nexit 125", "echo Cannot connect to Podman>&2\nexit 125"),
        Engine { name: "nerdctl".into(), program: dir.join("not-installed").to_string_lossy().into_owned() },
    ];
    let r = t.call("remote:containers", vec![]).await.unwrap();
    let names: Vec<_> = r["containers"].as_array().unwrap().iter().map(|c| c["name"].as_str().unwrap()).collect();
    assert_eq!(names, vec!["web", "db"]);
    assert_eq!(r["containers"][0]["id"], "aaaaaaaaaaaa");
    assert_eq!(r["containers"][0]["engine"], "docker");
    assert_eq!(r["errors"], json!(["podman: Cannot connect to Podman"]));
    assert_eq!(r["engines"], json!(["docker", "podman"]));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn container_shell_runs_on_a_pty() {
    let dir = temp_dir("engines-shell");
    let mut t = T::new("container-shell");
    t.ctx.engines = vec![fake_docker(&dir)];
    let r = t.call("remote:containerShell", vec![json!({"engine": "docker", "id": "aaaaaaaaaaaa", "name": "web", "shell": "/bin/sh", "cols": 90, "rows": 20})]).await.unwrap();
    assert_eq!(r["title"], "docker: web");
    let id = r["id"].as_u64().unwrap();
    // Windows' pseudo-terminal first asks where the cursor is and waits for the answer, which the UI's emulator gives
    let cursor = |id: u64| vec![json!(id), json!(if cfg!(windows) { "\x1b[1;1R" } else { "" })];
    t.call("remote:shellWrite", cursor(id)).await.unwrap();
    // `mode con` is what `stty size` is elsewhere; Enter is a carriage return there
    let type_ = |id: u64, sh: &str, cmd: &str| vec![json!(id), json!(if cfg!(windows) { format!("{cmd}\r") } else { format!("{sh}\n") })];
    let sized = |id: u64, rows: u32, cols: u32| {
        let out = dense(&t.output(id));
        if cfg!(windows) { out.contains(&format!("Lines:{rows}")) && out.contains(&format!("Columns:{cols}")) } else { out.contains(&format!("{rows}{cols}")) }
    };
    t.call("remote:shellWrite", type_(id, "stty size; echo in-$((40+2))", "mode con& set /a 40+2& echo -in")).await.unwrap();
    until("shell output", || dense(&t.output(id)).contains(if cfg!(windows) { "42-in" } else { "in-42" })).await;
    assert!(sized(id, 20, 90), "pty size: {}", t.output(id));
    assert_eq!(t.call("remote:shellResize", vec![json!(id), json!(100), json!(30)]).await.unwrap(), json!(true));
    t.call("remote:shellWrite", type_(id, "stty size", "mode con")).await.unwrap();
    until("resized", || sized(id, 30, 100)).await;
    t.call("remote:shellWrite", type_(id, "exit 3", "exit 3")).await.unwrap();
    until("exit", || t.exit_of(id).is_some()).await;
    assert_eq!(t.exit_of(id).unwrap()["code"], 3);

    // The default command picks bash or sh inside the container; killing ends it.
    let id2 = t.call("remote:containerShell", vec![json!({"engine": "docker", "id": "bbbbbbbbbbbb"})]).await.unwrap()["id"].as_u64().unwrap();
    t.call("remote:shellWrite", cursor(id2)).await.unwrap();
    t.call("remote:shellWrite", type_(id2, "echo ready-$((1+1))", "set /a 1+1& echo -ready")).await.unwrap();
    until("default shell", || dense(&t.output(id2)).contains(if cfg!(windows) { "2-ready" } else { "ready-2" })).await;
    assert_eq!(t.call("remote:shellAck", vec![json!(id2), json!(5)]).await.unwrap(), json!(true));
    assert_eq!(t.call("remote:shellKill", vec![json!(id2)]).await.unwrap(), json!(true));
    until("killed", || t.exit_of(id2).is_some()).await;

    let id3 = t.call("remote:containerShell", vec![json!({"engine": "docker", "id": "bbbbbbbbbbbb", "shell": "/bin/sh"})]).await.unwrap()["id"].as_u64().unwrap();
    crate::kill_all();
    until("kill_all", || t.exit_of(id3).is_some()).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn container_shell_arguments_are_checked() {
    let mut t = T::new("container-args");
    t.ctx.engines = crate::containers::default_engines();
    assert!(t.call("remote:containerShell", vec![json!({"id": "x"})]).await.unwrap_err().contains("engine is required"));
    assert!(t.call("remote:containerShell", vec![json!({"engine": "rkt", "id": "x"})]).await.unwrap_err().contains("Unknown container engine"));
    assert!(t.call("remote:containerShell", vec![json!({"engine": "docker"})]).await.unwrap_err().contains("container id is required"));
    assert!(t.call("remote:containerShell", vec![json!({"engine": "docker", "id": "--privileged"})]).await.unwrap_err().contains("Invalid container id"));
    assert!(t.call("remote:containerShell", vec![json!({"engine": "docker", "id": "x", "shell": "sh; rm -rf /"})]).await.unwrap_err().contains("Invalid shell"));
    assert!(t.call("remote:containerShell", vec![json!({"engine": "docker", "id": "x", "rows": 5000})]).await.is_err());
}

/// The real engine, only where one is installed and running (CI machines and this sandbox usually have none).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn real_engine_when_available() {
    let running = std::process::Command::new("docker").arg("info").stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status().is_ok_and(|s| s.success());
    let mut t = T::new("container-real");
    t.ctx.engines = crate::containers::default_engines();
    let r = t.call("remote:containers", vec![]).await.unwrap();
    assert!(r["containers"].is_array() && r["errors"].is_array());
    if !running {
        eprintln!("docker is not running: skipping the live container test");
        return;
    }
    assert!(r["engines"].as_array().unwrap().iter().any(|e| e == "docker"));
}
