//! Process helpers shared by the pty and the process services: UTF-8 stream decoding, process-tree kill, a process's cwd.
use std::time::Duration;

/// Decode a chunk of a byte stream; an incomplete UTF-8 sequence at the end is kept in `carry` for the next chunk, and
/// invalid bytes become U+FFFD (like Node's `toString`).
pub fn decode_chunk(carry: &mut Vec<u8>, chunk: &[u8]) -> String {
    carry.extend_from_slice(chunk);
    let keep = incomplete_tail(carry);
    let split = carry.len() - keep;
    let out = String::from_utf8_lossy(&carry[..split]).into_owned();
    carry.drain(..split);
    out
}

/// Length of a trailing partial (but so far valid) UTF-8 sequence.
fn incomplete_tail(b: &[u8]) -> usize {
    for back in 1..=b.len().min(3) {
        let byte = b[b.len() - back];
        if byte & 0xC0 == 0x80 {
            continue;
        }
        let need = match byte {
            0xC2..=0xDF => 2,
            0xE0..=0xEF => 3,
            0xF0..=0xF4 => 4,
            _ => return 0,
        };
        return if back < need { back } else { 0 };
    }
    0
}

/// Process ids of every descendant of `pid`, from `ps -A -o pid=,ppid=` output, deepest last.
pub fn descendants(pid: u32, ps_output: &str) -> Vec<u32> {
    let mut kids: std::collections::HashMap<u32, Vec<u32>> = Default::default();
    for line in ps_output.lines() {
        let mut f = line.split_whitespace().map(|x| x.parse::<u32>().ok());
        if let (Some(Some(c)), Some(Some(p))) = (f.next(), f.next()) {
            if c != 0 && p != 0 {
                kids.entry(p).or_default().push(c);
            }
        }
    }
    let (mut out, mut stack) = (vec![], vec![pid]);
    while let Some(p) = stack.pop() {
        for &c in kids.get(&p).into_iter().flatten() {
            out.push(c);
            stack.push(c);
        }
    }
    out
}

#[derive(Debug, PartialEq)]
pub enum KillPlan {
    /// Windows: `taskkill` with these arguments.
    Taskkill(Vec<String>),
    /// POSIX: send `first` (a signal number) to every pid; when `escalate`, SIGKILL them again after a grace period.
    Signals { pids: Vec<u32>, first: i32, escalate: bool },
}

#[cfg(unix)]
pub const SIGHUP: i32 = libc::SIGHUP;
#[cfg(unix)]
pub const SIGKILL: i32 = libc::SIGKILL;
#[cfg(not(unix))]
pub const SIGHUP: i32 = 1;
#[cfg(not(unix))]
pub const SIGKILL: i32 = 9;

/// How to take down a shell and everything it started. POSIX: SIGHUP (what closing a terminal sends), SIGKILL after a
/// grace period or at once when `force`. `ps_output` is None when `ps` is unavailable (the shell alone is signalled).
pub fn kill_plan(platform: &str, pid: u32, force: bool, ps_output: Option<&str>) -> KillPlan {
    if platform == "win32" {
        return KillPlan::Taskkill(vec!["/pid".into(), pid.to_string(), "/T".into(), "/F".into()]);
    }
    let mut pids = vec![pid];
    if let Some(ps) = ps_output {
        pids.extend(descendants(pid, ps));
    }
    KillPlan::Signals { pids, first: if force { SIGKILL } else { SIGHUP }, escalate: !force }
}

pub const GRACE: Duration = Duration::from_millis(1500);

#[cfg(unix)]
pub fn send_signal(pid: i32, sig: i32) -> bool {
    // SAFETY: kill(2) with plain integers has no memory-safety preconditions.
    unsafe { libc::kill(pid, sig) == 0 }
}

#[cfg(windows)]
pub fn taskkill(args: &[String]) -> bool {
    use std::os::windows::process::CommandExt;
    std::process::Command::new("taskkill").args(args).creation_flags(0x0800_0000).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status().map(|s| s.success()).unwrap_or(false)
}

fn process_table() -> Option<String> {
    let out = std::process::Command::new("ps").args(["-A", "-o", "pid=,ppid="]).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Kill a process and its descendants. Returns immediately; the SIGKILL follow-up runs on a short-lived thread.
pub fn kill_process_tree(platform: &str, pid: u32, force: bool) {
    let ps = if platform == "win32" { None } else { process_table() };
    match kill_plan(platform, pid, force, ps.as_deref()) {
        KillPlan::Taskkill(args) => {
            #[cfg(windows)]
            std::thread::spawn(move || {
                taskkill(&args);
            });
            #[cfg(not(windows))]
            drop(args);
        }
        #[cfg(unix)]
        KillPlan::Signals { pids, first, escalate } => {
            for p in &pids {
                send_signal(*p as i32, first);
            }
            if escalate {
                std::thread::spawn(move || {
                    std::thread::sleep(GRACE);
                    for p in pids {
                        send_signal(p as i32, SIGKILL);
                    }
                });
            }
        }
        #[cfg(not(unix))]
        KillPlan::Signals { .. } => {}
    }
}

/// Current working folder of a process (a shell after `cd`), or None where the OS offers no cheap way to ask.
pub async fn process_cwd(platform: &str, pid: u32) -> Option<String> {
    match platform {
        "linux" => tokio::fs::read_link(format!("/proc/{pid}/cwd")).await.ok().map(|p| p.to_string_lossy().into_owned()),
        "darwin" => {
            let run = tokio::process::Command::new("lsof").args(["-a", "-p", &pid.to_string(), "-d", "cwd", "-Fn"]).stdin(std::process::Stdio::null()).kill_on_drop(true).output();
            let out = tokio::time::timeout(Duration::from_secs(2), run).await.ok()?.ok()?;
            out.status.success().then_some(())?;
            parse_lsof_cwd(&String::from_utf8_lossy(&out.stdout))
        }
        _ => None,
    }
}

pub fn parse_lsof_cwd(out: &str) -> Option<String> {
    out.lines().find(|l| l.starts_with('n')).map(|l| l[1..].to_string()).filter(|s| !s.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decoding_keeps_split_characters_together() {
        let mut c = vec![];
        let bytes = "aé€😀z".as_bytes();
        let mut out = String::new();
        for b in bytes.chunks(1) {
            out += &decode_chunk(&mut c, b);
        }
        assert_eq!(out, "aé€😀z");
        assert!(c.is_empty());
        assert_eq!(decode_chunk(&mut c, &[0x61, 0xFF, 0x62]), "a\u{FFFD}b");
        assert_eq!(decode_chunk(&mut c, &[0xE2, 0x82]), "");
        assert_eq!(c.len(), 2);
        assert_eq!(decode_chunk(&mut c, &[0x41]), "\u{FFFD}A");
    }

    #[test]
    fn process_tree_parsing_and_plans() {
        assert_eq!(descendants(1, "\n2 1\nbad\n3 2\n4 1\n"), vec![2, 4, 3]);
        assert_eq!(kill_plan("win32", 77, false, None), KillPlan::Taskkill(vec!["/pid".into(), "77".into(), "/T".into(), "/F".into()]));
        let ps = "10 1\n11 10\n12 11\n 13  99\n";
        assert_eq!(kill_plan("linux", 10, true, Some(ps)), KillPlan::Signals { pids: vec![10, 11, 12], first: SIGKILL, escalate: false });
        assert_eq!(kill_plan("darwin", 10, false, None), KillPlan::Signals { pids: vec![10], first: SIGHUP, escalate: true });
    }

    #[test]
    fn lsof_output() {
        assert_eq!(parse_lsof_cwd("p5\nfcwd\nn/Users/me/x\n").as_deref(), Some("/Users/me/x"));
        assert_eq!(parse_lsof_cwd("p5\n"), None);
    }

    #[tokio::test]
    async fn cwd_of_a_process() {
        let me = std::process::id();
        let here = std::env::current_dir().unwrap();
        if cfg!(target_os = "linux") {
            assert_eq!(process_cwd("linux", me).await.map(std::path::PathBuf::from), Some(here));
        }
        assert_eq!(process_cwd("win32", me).await, None);
        assert_eq!(process_cwd("linux", u32::MAX).await, None);
    }
}
