//! End-to-end tests with real shells (/bin/sh) over a real pseudo-terminal and real child processes. They run on Linux
//! (and macOS); the platform-specific pure logic is tested in `shells` and `sys` for every platform.
use super::*;
use crate::pty::{signal_number, Flow, Tuning};
use serde_json::json;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tm_core::testing::{temp_dir, MockHost};

#[derive(Clone)]
struct T(Arc<MockHost>);

impl Host for T {
    fn emit(&self, c: &str, p: Value) {
        self.0.emit(c, p)
    }
    fn user_data(&self) -> std::path::PathBuf {
        self.0.user_data()
    }
    fn ask(&self, t: &str, d: &str, b: &[&str]) -> usize {
        self.0.ask(t, d, b)
    }
}

/// Tests that call `kill_all` take this exclusively, so they cannot kill terminals other tests are using.
static GATE: std::sync::RwLock<()> = std::sync::RwLock::new(());

struct Rig {
    _gate: Box<dyn std::any::Any>,
    host: T,
    ctx: Ctx,
    cwd: std::path::PathBuf,
}

fn rig(settings: Value) -> Rig {
    build(settings, Box::new(GATE.read().unwrap_or_else(|e| e.into_inner())))
}

/// A second rig inside one test. Taking the gate again would deadlock as soon as an exclusive test is waiting for it.
fn rig_within(_outer: &Rig, settings: Value) -> Rig {
    build(settings, Box::new(()))
}

fn rig_exclusive(settings: Value) -> Rig {
    build(settings, Box::new(GATE.write().unwrap_or_else(|e| e.into_inner())))
}

fn build(settings: Value, gate: Box<dyn std::any::Any>) -> Rig {
    let host = T(Arc::new(MockHost::new(temp_dir("term-data"))));
    let mut s = json!({"terminal.shell": "/bin/sh"});
    s.as_object_mut().unwrap().extend(settings.as_object().unwrap().clone());
    std::fs::create_dir_all(host.user_data().join("User")).unwrap();
    std::fs::write(host.user_data().join("User").join("settings.json"), s.to_string()).unwrap();
    let mut ctx = Ctx::system();
    ctx.env.insert("PS1".into(), "$ ".into());
    Rig { _gate: gate, host, ctx, cwd: std::fs::canonicalize(temp_dir("term-cwd")).unwrap() }
}

impl Rig {
    async fn call(&self, ch: &str, args: Value) -> Res {
        handle_with(&self.host, &self.ctx, ch, args.as_array().unwrap()).await.unwrap()
    }
    async fn ok(&self, ch: &str, args: Value) -> Value {
        self.call(ch, args).await.unwrap()
    }
    fn events(&self, ch: &str, id: u64) -> Vec<Value> {
        self.host.0.events_named(ch).into_iter().filter(|p| p["id"] == id).collect()
    }
    fn text(&self, ch: &str, id: u64) -> String {
        self.events(ch, id).iter().filter_map(|p| p["data"].as_str()).collect()
    }
    async fn exited(&self, ch: &str, id: u64) -> Value {
        assert!(until(|| !self.events(ch, id).is_empty()).await, "no {ch} for {id}");
        self.events(ch, id)[0].clone()
    }
    async fn pty(&self, opts: Value) -> (u64, Value) {
        let t = self.ok("pty:create", json!([opts])).await;
        (t["id"].as_u64().unwrap(), t)
    }
}

async fn until(mut f: impl FnMut() -> bool) -> bool {
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_secs(10) {
        if f() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    false
}

fn alive(pid: u32) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/stat")).map(|s| !s.rsplit(')').next().unwrap_or("").trim_start().starts_with('Z')).unwrap_or(false)
}

#[tokio::test]
async fn pty_runs_a_real_shell_with_the_expected_environment() {
    let r = rig(json!({"terminal.env": {"TM_TEST": "yes"}}));
    let cwd = r.cwd.to_str().unwrap();
    let (id, t) = r.pty(json!({"cwd": cwd, "cols": 100, "rows": 30})).await;
    assert_eq!((t["cwd"].as_str(), t["shellId"].as_str(), t["shell"].as_str()), (Some(cwd), Some("custom"), Some("sh")));
    assert!(t["pid"].as_u64().unwrap() > 1);
    r.ok("pty:write", json!([id, "echo \"[$TERM $TM_TEST $(pwd) $LANG]\"; exit 7\r"])).await;
    let exit = r.exited("pty:exit", id).await;
    assert_eq!(exit, json!({"id": id, "code": 7, "signal": 0}));
    assert!(r.text("pty:data", id).contains(&format!("[xterm-256color yes {cwd} ")), "{}", r.text("pty:data", id));
    for (ch, args) in [("pty:write", json!([id, "x"])), ("pty:resize", json!([id, 10, 10])), ("pty:kill", json!([id])), ("pty:ack", json!([id, 1]))] {
        assert_eq!(r.ok(ch, args).await, json!(false), "{ch}");
    }
    assert_eq!(r.ok("pty:cwd", json!([id])).await, Value::Null);
}

#[tokio::test]
async fn input_resize_and_utf8_reach_the_program_through_the_pty() {
    let r = rig(json!({}));
    let (id, _) = r.pty(json!({"folder": r.cwd})).await;
    r.ok("pty:write", json!([id, "read x; echo got:$x\r"])).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    r.ok("pty:write", json!([id, "héllo €\r"])).await;
    assert!(until(|| r.text("pty:data", id).contains("got:héllo €")).await, "{}", r.text("pty:data", id));
    assert_eq!(r.ok("pty:resize", json!([id, 120, 40])).await, json!(true));
    r.ok("pty:write", json!([id, "stty size\r"])).await;
    assert!(until(|| r.text("pty:data", id).contains("40 120")).await);
    r.ok("pty:write", json!([id, "exit\r"])).await;
    r.exited("pty:exit", id).await;
}

#[tokio::test]
async fn kill_takes_down_the_shell_and_everything_it_started() {
    let r = rig(json!({}));
    let (id, t) = r.pty(json!({})).await;
    let pid = t["pid"].as_u64().unwrap() as u32;
    r.ok("pty:write", json!([id, "sleep 1001 & echo bg:$!; sleep 1002\r"])).await;
    assert!(until(|| r.text("pty:data", id).contains("bg:") && r.text("pty:data", id).matches("bg:").count() >= 2).await);
    tokio::time::sleep(Duration::from_millis(200)).await;
    let text = r.text("pty:data", id);
    // The echo can share a line with the prompt or job-control output, so take the first `bg:` followed by digits.
    let bg: u32 = text.split("bg:").skip(1).find_map(|rest| {
        let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
        digits.parse().ok()
    }).unwrap_or_else(|| panic!("no background pid in {text:?}"));
    let ps = String::from_utf8(std::process::Command::new("ps").args(["-A", "-o", "pid=,ppid="]).output().unwrap().stdout).unwrap();
    let fg: Vec<u32> = sys::descendants(pid, &ps).into_iter().filter(|p| *p != bg).collect();
    assert!(!fg.is_empty() && alive(bg));
    assert_eq!(r.ok("pty:kill", json!([id])).await, json!(true));
    r.exited("pty:exit", id).await;
    assert!(until(|| !alive(bg) && fg.iter().all(|p| !alive(*p)) && !alive(pid)).await);
}

#[tokio::test]
async fn kill_all_force_kills_every_terminal_including_basic_ones() {
    let r = rig_exclusive(json!({}));
    let (a, _) = r.pty(json!({})).await;
    let (b, _) = r.pty(json!({})).await;
    let basic = r.ok("term:create", json!([{"cwd": r.cwd}])).await["id"].as_u64().unwrap();
    kill_all();
    assert_eq!(r.exited("pty:exit", a).await["signal"], 9);
    assert_eq!(r.exited("pty:exit", b).await["signal"], 9);
    r.exited("term:exit", basic).await;
}

#[tokio::test]
async fn argument_validation_matches_the_js_messages() {
    let r = rig(json!({}));
    let err = |ch: &'static str, args: Value| {
        let r = &r;
        async move { r.call(ch, args).await.unwrap_err() }
    };
    assert!(err("pty:create", json!([null])).await.contains("object"));
    assert!(err("pty:create", json!([[]])).await.contains("object"));
    assert!(err("pty:create", json!([{"shellId": "nope"}])).await.contains("unknown shell nope"));
    assert!(err("pty:create", json!([{"shellId": 5}])).await.contains("shellId must be a string"));
    assert!(err("pty:create", json!([{"cols": 0}])).await.contains("cols must be an integer in 1..1000"));
    assert!(err("pty:create", json!([{"rows": 1.5}])).await.contains("rows"));
    assert!(err("pty:create", json!([{"cwd": {}}])).await.contains("cwd"));
    assert!(err("pty:write", json!([1, 42])).await.contains("string"));
    assert!(err("pty:write", json!([1, "x".repeat((1 << 20) + 1)])).await.contains("1 MB"));
    assert!(err("pty:resize", json!([1, "a", 2])).await.contains("cols"));
    assert!(err("pty:resize", json!([1, 2, 5000])).await.contains("rows"));
    let (id, _) = r.pty(json!({"cols": null})).await;
    assert!(err("pty:ack", json!([id, -1])).await.contains("chars"));
    assert_eq!(r.ok("pty:write", json!(["x", "y"])).await, json!(false));
    r.ok("pty:write", json!([id, "exit\r"])).await;
    assert!(err("tool:run", json!([{}])).await.contains("command"));
    assert!(err("tool:filter", json!([{}])).await.contains("command"));
    assert!(handle(&r.host, "pty:nope", &[]).await.is_none());
    let bad = rig_within(&r, json!({"terminal.shell": "/definitely/not/here"}));
    assert!(bad.call("pty:create", json!([{}])).await.unwrap_err().contains("Cannot start /definitely/not/here"));
    let none = rig_within(&r, json!({"terminal.shell": ""}));
    let mut empty = none.ctx.clone();
    empty.platform = "win32";
    empty.env.clear();
    assert!(handle_with(&none.host, &empty, "pty:info", &[]).await.unwrap().is_ok());
}

#[tokio::test]
async fn info_lists_shells_with_the_custom_shell_first() {
    let r = rig(json!({"terminal.shellArgs": ["-x"]}));
    let info = r.ok("pty:info", json!([])).await;
    assert_eq!(info["available"], true);
    assert_eq!(info["error"], Value::Null);
    assert_eq!(info["shells"][0], json!({"id": "custom", "name": "sh", "path": "/bin/sh"}));
    assert!(info["shells"].as_array().unwrap().len() >= 1);
    let (id, _) = r.pty(json!({"shellId": "custom"})).await;
    r.ok("pty:write", json!([id, "echo $-; exit\r"])).await;
    r.exited("pty:exit", id).await;
    assert!(r.text("pty:data", id).contains('x'));
}

#[tokio::test]
async fn cwd_follows_the_shell_after_cd() {
    let r = rig(json!({}));
    let (id, _) = r.pty(json!({"cwd": r.cwd})).await;
    assert_eq!(r.ok("pty:cwd", json!([id])).await, json!(r.cwd.to_str().unwrap()));
    let tmp = std::fs::canonicalize(std::env::temp_dir()).unwrap();
    r.ok("pty:write", json!([id, format!("cd {}; echo moved\r", tmp.display())])).await;
    assert!(until(|| r.text("pty:data", id).contains("moved\r")).await);
    assert_eq!(r.ok("pty:cwd", json!([id])).await, json!(tmp.to_str().unwrap()));
    r.ok("pty:write", json!([id, "exit\r"])).await;
    r.exited("pty:exit", id).await;
}

#[tokio::test]
async fn terminal_cwd_setting_and_folder_pick_the_start_folder() {
    let r = rig(json!({"terminal.cwd": "sub"}));
    std::fs::create_dir_all(r.cwd.join("sub")).unwrap();
    let (id, t) = r.pty(json!({"folder": r.cwd})).await;
    assert_eq!(t["cwd"], json!(r.cwd.join("sub").to_str().unwrap()));
    r.ok("pty:kill", json!([id])).await;
}

#[tokio::test]
async fn a_background_program_holding_the_terminal_does_not_delay_the_exit_event() {
    let r = rig_exclusive(json!({}));
    let (id, _) = r.pty(json!({})).await;
    r.ok("pty:write", json!([id, "(sleep 20 &) ; exit 3\r"])).await;
    let t0 = Instant::now();
    assert_eq!(r.exited("pty:exit", id).await["code"], 3);
    assert!(t0.elapsed() < Duration::from_secs(3));
    kill_all();
}

#[tokio::test]
async fn output_pauses_until_the_ui_acknowledges_it() {
    let mut r = rig(json!({}));
    r.ctx.tuning = Tuning { batch: Duration::from_millis(5), max_batch: 4096, high_water: 2000, low_water: 200 };
    let (id, _) = r.pty(json!({})).await;
    r.ok("pty:write", json!([id, "seq 1 30000; echo DO''NE\r"])).await;
    let chars = |r: &Rig| r.text("pty:data", id).encode_utf16().count() as u64;
    // output stalls well short of the ~170 KB the command prints
    assert!(until(|| chars(&r) > 2000).await);
    let mut last = 0;
    tokio::time::sleep(Duration::from_millis(300)).await;
    for _ in 0..10 {
        let now = chars(&r);
        if now == last {
            break;
        }
        last = now;
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    assert!(last < 60_000 && !r.text("pty:data", id).contains("DONE\r"), "stalled at {last}");
    // acknowledging lets the rest through; batches never exceed max_batch by more than one read
    let mut acked = 0;
    let t0 = Instant::now();
    while !r.text("pty:data", id).contains("DONE\r") && t0.elapsed() < Duration::from_secs(20) {
        let now = chars(&r);
        if now > acked {
            r.ok("pty:ack", json!([id, now - acked])).await;
            acked = now;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(r.text("pty:data", id).contains("30000\r\nDONE\r"));
    assert!(r.events("pty:data", id).iter().all(|e| e["data"].as_str().unwrap().len() < 4096 + 16 * 1024));
    r.ok("pty:write", json!([id, "exit\r"])).await;
    r.exited("pty:exit", id).await;
}

#[test]
fn flow_counts_pauses_and_resumes() {
    let f = Flow::default();
    f.sent(10, 15);
    assert!(f.wait_resumed());
    f.sent(10, 15);
    let f = Arc::new(f);
    let g = f.clone();
    let waiter = std::thread::spawn(move || g.wait_resumed());
    std::thread::sleep(Duration::from_millis(50));
    assert!(!waiter.is_finished());
    f.ack(6, 5);
    std::thread::sleep(Duration::from_millis(50));
    assert!(!waiter.is_finished(), "still above the low-water mark");
    f.ack(100, 5);
    assert!(waiter.join().unwrap());
    f.sent(100, 15);
    let h = f.clone();
    let blocked = std::thread::spawn(move || h.wait_resumed());
    f.close();
    assert!(!blocked.join().unwrap());
}

#[test]
fn signal_names_map_to_numbers() {
    assert_eq!(signal_number("Killed"), 9);
    assert_eq!(signal_number("Hangup"), 1);
    assert_eq!(signal_number("Killed: 9"), 9);
    assert_eq!(signal_number("Signal 34"), 34);
    assert_eq!(signal_number("Mystery"), 1);
}

#[tokio::test]
async fn tool_run_streams_output_and_reports_the_exit_code() {
    let r = rig(json!({}));
    let id = r.ok("tool:run", json!([{"command": "echo out-$TM_X-$FORCE_COLOR; echo err >&2; pwd; exit 3", "cwd": r.cwd, "env": {"TM_X": "v", "N": 5}}])).await.as_u64().unwrap();
    assert_eq!(r.exited("tool:exit", id).await, json!({"id": id, "code": 3}));
    let by = |s: &str| r.events("tool:output", id).iter().filter(|e| e["stream"] == s).map(|e| e["data"].as_str().unwrap().to_string()).collect::<String>();
    assert_eq!(by("stdout"), format!("out-v-0\n{}\n", r.cwd.display()));
    assert_eq!(by("stderr"), "err\n");
    assert_eq!(r.ok("tool:kill", json!([id])).await, json!(false));
    assert_eq!(r.ok("tool:kill", json!(["x"])).await, json!(false));
}

#[tokio::test]
async fn tool_run_falls_back_to_home_when_the_folder_is_missing_and_prints_unicode() {
    let r = rig(json!({}));
    let id = r.ok("tool:run", json!([{"command": "pwd; printf '\\303\\251\\342\\202\\254'", "cwd": "/no/such/dir"}])).await.as_u64().unwrap();
    r.exited("tool:exit", id).await;
    let out = r.events("tool:output", id).iter().map(|e| e["data"].as_str().unwrap().to_string()).collect::<String>();
    assert!(out.starts_with(shells::home_dir().to_str().unwrap()) && out.ends_with("é€"), "{out}");
}

#[tokio::test]
async fn tool_kill_ends_the_whole_process_group() {
    let r = rig(json!({}));
    let id = r.ok("tool:run", json!([{"command": "sleep 1003 & echo bg:$!; wait"}])).await.as_u64().unwrap();
    assert!(until(|| r.text("tool:output", id).contains("bg:")).await);
    let bg: u32 = r.text("tool:output", id).trim().strip_prefix("bg:").unwrap().trim().parse().unwrap();
    assert!(alive(bg));
    assert_eq!(r.ok("tool:kill", json!([id])).await, json!(true));
    assert_eq!(r.exited("tool:exit", id).await["code"], Value::Null);
    assert!(until(|| !alive(bg)).await);
}

#[tokio::test]
async fn tool_filter_pipes_text_and_enforces_the_timeout() {
    let r = rig(json!({}));
    let out = r.ok("tool:filter", json!([{"command": "tr a-z A-Z; echo oops >&2", "input": "héllo\nworld\n", "cwd": r.cwd}])).await;
    assert_eq!(out, json!({"code": 0, "stdout": "HéLLO\nWORLD\n", "stderr": "oops\n"}));
    assert_eq!(r.ok("tool:filter", json!([{"command": "exit 5"}])).await["code"], 5);
    let slow = Instant::now();
    let out = r.ok("tool:filter", json!([{"command": "sleep 30", "timeoutMs": 200}])).await;
    assert_eq!(out["code"], Value::Null);
    assert!(slow.elapsed() < Duration::from_secs(5));
    // a program that never reads its input is not an error
    let big = "x".repeat(1 << 20);
    assert_eq!(r.ok("tool:filter", json!([{"command": "true", "input": big}])).await["code"], 0);
}

#[tokio::test]
async fn basic_terminal_runs_a_shell_with_piped_io() {
    let r = rig(json!({}));
    let t = r.ok("term:create", json!([{"cwd": r.cwd}])).await;
    let id = t["id"].as_u64().unwrap();
    assert_eq!(t["shell"], "/bin/sh");
    assert_eq!(r.ok("term:write", json!([id, "echo hi-$TERM; pwd\n"])).await, json!(true));
    assert!(until(|| r.text("term:data", id).contains(&format!("hi-dumb\n{}", r.cwd.display()))).await, "{}", r.text("term:data", id));
    r.ok("term:write", json!([id, "exit 4\n"])).await;
    assert_eq!(r.exited("term:exit", id).await, json!({"id": id, "code": 4}));
    assert_eq!(r.ok("term:write", json!([id, "x"])).await, json!(false));
    assert_eq!(r.ok("term:kill", json!([id])).await, json!(false));
}

#[tokio::test]
async fn basic_terminal_kill_and_non_string_writes() {
    let r = rig(json!({}));
    let id = r.ok("term:create", json!([{"shell": "/bin/sh"}])).await["id"].as_u64().unwrap();
    r.ok("term:write", json!([id, 42])).await;
    r.ok("term:write", json!([id, null])).await;
    r.ok("term:write", json!([id, "\n"])).await;
    assert_eq!(r.ok("term:kill", json!([id])).await, json!(true));
    r.exited("term:exit", id).await;
}

#[tokio::test]
async fn a_missing_shell_is_reported_in_the_terminal_not_as_an_error() {
    let r = rig(json!({}));
    let id = r.ok("term:create", json!([{"shell": "/no/such/shell"}])).await["id"].as_u64().unwrap();
    let exit = r.exited("term:exit", id).await;
    assert_eq!(exit["code"], -2);
    assert!(r.text("term:data", id).starts_with("\n[") && r.text("term:data", id).contains("os error 2"));
    // tools and shells go through /bin/sh, so spawn failure is exercised with a bad working folder type instead
    assert_eq!(r.ok("term:external", json!([null])).await, json!(true));
    assert_eq!(r.ok("term:external", json!(["/no/such/dir"])).await, json!(true));
}

#[test]
fn external_terminal_candidates_per_platform() {
    let win = procs::external_candidates("win32", "C:\\w x");
    assert_eq!(win[0], ("wt.exe".to_string(), vec!["-d".to_string(), "C:\\w x".to_string()]));
    assert_eq!(win[1].0, "cmd.exe");
    assert_eq!(win[1].1.last().unwrap(), "cd /d \"C:\\w x\"");
    assert_eq!(procs::external_candidates("darwin", "/w")[0].1, vec!["-a", "Terminal", "/w"]);
    let lin: Vec<_> = procs::external_candidates("linux", "/w").into_iter().map(|c| c.0).collect();
    assert_eq!(lin, vec!["x-terminal-emulator", "gnome-terminal", "konsole", "xterm"]);
}
