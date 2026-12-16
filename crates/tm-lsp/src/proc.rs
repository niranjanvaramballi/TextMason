//! Starting and stopping server processes.
use crate::exec::{Env, SpawnSpec};
use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};
use tokio::process::Command;

fn pids() -> &'static Mutex<HashSet<u32>> {
    static PIDS: OnceLock<Mutex<HashSet<u32>>> = OnceLock::new();
    PIDS.get_or_init(Default::default)
}

pub fn track(pid: u32) {
    pids().lock().unwrap_or_else(|e| e.into_inner()).insert(pid);
}

pub fn untrack(pid: u32) {
    pids().lock().unwrap_or_else(|e| e.into_inner()).remove(&pid);
}

/// Kill every server that is still running (the app is quitting).
pub fn kill_all() {
    let all: Vec<u32> = pids().lock().unwrap_or_else(|e| e.into_inner()).drain().collect();
    for pid in all {
        kill_tree(pid);
    }
}

/// The command line for a spec. A server runs in its own process group (POSIX) so its helpers can be stopped with it.
pub fn build_command(spec: &SpawnSpec, cwd: &str, env: &Env) -> Command {
    #[cfg(windows)]
    let mut cmd = if spec.shell {
        let mut c = Command::new("cmd.exe");
        let line = std::iter::once(spec.command.as_str()).chain(spec.args.iter().map(String::as_str)).collect::<Vec<_>>().join(" ");
        c.raw_arg(format!("/d /s /c \"{line}\""));
        c
    } else {
        let mut c = Command::new(&spec.command);
        c.args(&spec.args);
        c
    };
    #[cfg(not(windows))]
    let mut cmd = {
        let mut c = Command::new(&spec.command);
        c.args(&spec.args);
        c
    };
    cmd.current_dir(cwd).env_clear().envs(env);
    cmd.stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
    #[cfg(unix)]
    cmd.process_group(0);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    cmd
}

/// Stop a process and everything it started. POSIX: SIGTERM to the group, SIGKILL after a grace period if it is still
/// there. Windows: `taskkill /T /F`.
pub fn kill_tree(pid: u32) {
    #[cfg(unix)]
    {
        let group = -(pid as i32);
        // SAFETY: kill(2) with plain integers has no memory-safety preconditions.
        unsafe { libc::kill(group, libc::SIGTERM) };
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(1500));
            // SAFETY: as above; signal 0 only probes whether the group still exists.
            unsafe {
                if libc::kill(group, 0) == 0 {
                    libc::kill(group, libc::SIGKILL);
                }
            }
        });
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let _ = std::process::Command::new("taskkill")
            .args(["/pid", &pid.to_string(), "/T", "/F"])
            .creation_flags(0x0800_0000)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
    }
    #[cfg(not(any(unix, windows)))]
    let _ = pid;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[tokio::test]
    async fn kill_tree_stops_the_whole_group() {
        let spec = SpawnSpec { command: "/bin/sh".into(), args: vec!["-c".into(), "sleep 30 & echo $!; wait".into()], shell: false };
        let env: Env = [("PATH".to_string(), "/usr/bin:/bin".to_string())].into();
        let mut child = build_command(&spec, "/", &env).spawn().unwrap();
        let pid = child.id().unwrap();
        track(pid);
        let mut line = String::new();
        {
            use tokio::io::AsyncBufReadExt;
            let mut out = tokio::io::BufReader::new(child.stdout.take().unwrap());
            out.read_line(&mut line).await.unwrap();
        }
        let helper: i32 = line.trim().parse().unwrap();
        kill_all();
        child.wait().await.unwrap();
        // the helper was reparented and may be a zombie for a moment: poll until it is gone
        let mut gone = false;
        for _ in 0..50 {
            // SAFETY: probing a pid with signal 0.
            if unsafe { libc::kill(helper, 0) } != 0 {
                gone = true;
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        let state = std::fs::read_to_string(format!("/proc/{helper}/stat")).unwrap_or_default();
        assert!(gone || state.contains(") Z"), "helper still running: {state}");
        untrack(pid);
    }
}
