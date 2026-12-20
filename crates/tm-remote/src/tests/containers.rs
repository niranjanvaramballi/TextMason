use super::*;
use crate::containers::Engine;

#[cfg(unix)]
fn fake_engine(dir: &std::path::Path, name: &str, script: &str) -> Engine {
    use std::os::unix::fs::PermissionsExt;
    let p = dir.join(name);
    std::fs::write(&p, format!("#!/bin/sh\n{script}\n")).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    Engine { name: name.into(), program: p.to_string_lossy().into_owned() }
}

/// A stand-in `docker`: `ps` prints two containers, `exec -it -e TERM=.. <id> <cmd...>` runs the command locally, so
/// the shell really runs on a pseudo-terminal.
#[cfg(unix)]
const FAKE_DOCKER: &str = r#"case "$1" in
  ps) echo '{"ID":"aaaaaaaaaaaa1111","Names":"web","Image":"nginx","Status":"Up 1 minute"}'
      echo '{"ID":"bbbbbbbbbbbb2222","Names":"db","Image":"postgres","Status":"Up 2 minutes"}' ;;
  exec) shift 5; exec "$@" ;;
esac"#;

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn lists_containers_and_reports_broken_engines() {
    let dir = temp_dir("engines");
    let mut t = T::new("containers");
    t.ctx.engines = vec![
        fake_engine(&dir, "docker", FAKE_DOCKER),
        fake_engine(&dir, "podman", "echo 'Cannot connect to Podman' >&2\nexit 125"),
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

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn container_shell_runs_on_a_pty() {
    let dir = temp_dir("engines-shell");
    let mut t = T::new("container-shell");
    t.ctx.engines = vec![fake_engine(&dir, "docker", FAKE_DOCKER)];
    let r = t.call("remote:containerShell", vec![json!({"engine": "docker", "id": "aaaaaaaaaaaa", "name": "web", "shell": "/bin/sh", "cols": 90, "rows": 20})]).await.unwrap();
    assert_eq!(r["title"], "docker: web");
    let id = r["id"].as_u64().unwrap();
    t.call("remote:shellWrite", vec![json!(id), json!("stty size; echo in-$((40+2))\n")]).await.unwrap();
    until("shell output", || t.output(id).contains("in-42")).await;
    assert!(t.output(id).contains("20 90"), "pty size: {}", t.output(id));
    assert_eq!(t.call("remote:shellResize", vec![json!(id), json!(100), json!(30)]).await.unwrap(), json!(true));
    t.call("remote:shellWrite", vec![json!(id), json!("stty size\n")]).await.unwrap();
    until("resized", || t.output(id).contains("30 100")).await;
    t.call("remote:shellWrite", vec![json!(id), json!("exit 3\n")]).await.unwrap();
    until("exit", || t.exit_of(id).is_some()).await;
    assert_eq!(t.exit_of(id).unwrap()["code"], 3);

    // The default command picks bash or sh inside the container; killing ends it.
    let id2 = t.call("remote:containerShell", vec![json!({"engine": "docker", "id": "bbbbbbbbbbbb"})]).await.unwrap()["id"].as_u64().unwrap();
    t.call("remote:shellWrite", vec![json!(id2), json!("echo ready-$((1+1))\n")]).await.unwrap();
    until("default shell", || t.output(id2).contains("ready-2")).await;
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
