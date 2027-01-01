//! End-to-end tests with real shells (/bin/sh, cmd.exe on Windows) over a real pseudo-terminal and real child processes;
//! the platform-specific pure logic is tested in `shells` and `sys` for every platform.
use super::*;
use crate::pty::{signal_number, Flow, Tuning};
use serde_json::json;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tm_core::processes::descendants;
use tm_core::testing::{dense, process_alive, process_table, real_path, temp_dir, MockHost};

/// What to type or run: the line for /bin/sh, or the one for cmd.exe.
fn either<'a>(sh: &'a str, cmd: &'a str) -> &'a str {
    if cfg!(windows) { cmd } else { sh }
}

fn shell() -> String {
    if cfg!(windows) { std::env::var("ComSpec").unwrap() } else { "/bin/sh".into() }
}

/// Lines as a program on any system would have ended them.
fn lf(s: String) -> String {
    s.replace("\r\n", "\n")
}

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
    let mut s = json!({"terminal.shell": shell()});
    s.as_object_mut().unwrap().extend(settings.as_object().unwrap().clone());
    std::fs::create_dir_all(host.user_data().join("User")).unwrap();
    std::fs::write(host.user_data().join("User").join("settings.json"), s.to_string()).unwrap();
    let mut ctx = Ctx::system();
    ctx.env.insert("PS1".into(), "$ ".into());
    Rig { _gate: gate, host, ctx, cwd: real_path(&temp_dir("term-cwd")) }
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
        let id = t["id"].as_u64().unwrap();
        if cfg!(windows) {
            // its pseudo-terminal first asks where the cursor is and waits for the answer, which the UI's emulator gives
            self.ok("pty:write", json!([id, "\x1b[1;1R"])).await;
        }
        (id, t)
    }
}

async fn until(mut f: impl FnMut() -> bool) -> bool {
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_secs(20) {
        if f() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    false
}

#[tokio::test]
async fn pty_runs_a_real_shell_with_the_expected_environment() {
    let r = rig(json!({"terminal.env": {"TM_TEST": "yes"}}));
    let cwd = r.cwd.to_str().unwrap();
    let (id, t) = r.pty(json!({"cwd": cwd, "cols": 250, "rows": 30})).await;
    assert_eq!((t["cwd"].as_str(), t["shellId"].as_str(), t["shell"].as_str()), (Some(cwd), Some("custom"), Some(either("sh", "cmd"))));
    assert!(t["pid"].as_u64().unwrap() > 1);
    r.ok("pty:write", json!([id, either("echo \"[$TERM $TM_TEST $(pwd) $LANG]\"; exit 7\r", "echo [%COLORTERM% %TM_TEST% %CD% ]& exit 7\r")])).await;
    let exit = r.exited("pty:exit", id).await;
    assert_eq!(exit, json!({"id": id, "code": 7, "signal": 0}));
    let seen = dense(&r.text("pty:data", id));
    assert!(seen.contains(&dense(&format!("[{} yes {cwd} ", either("xterm-256color", "truecolor")))), "{seen}");
    for (ch, args) in [("pty:write", json!([id, "x"])), ("pty:resize", json!([id, 10, 10])), ("pty:kill", json!([id])), ("pty:ack", json!([id, 1]))] {
        assert_eq!(r.ok(ch, args).await, json!(false), "{ch}");
    }
    assert_eq!(r.ok("pty:cwd", json!([id])).await, Value::Null);
}

#[tokio::test]
async fn input_resize_and_utf8_reach_the_program_through_the_pty() {
    let r = rig(json!({}));
    let (id, _) = r.pty(json!({"folder": r.cwd})).await;
    r.ok("pty:write", json!([id, either("read x; echo got:$x\r", "set /p x=name:\r")])).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    r.ok("pty:write", json!([id, "héllo €\r"])).await;
    if cfg!(windows) {
        r.ok("pty:write", json!([id, "echo got:%x%\r"])).await;
    }
    assert!(until(|| dense(&r.text("pty:data", id)).contains("got:héllo€")).await, "{}", r.text("pty:data", id));
    assert_eq!(r.ok("pty:resize", json!([id, 120, 40])).await, json!(true));
    r.ok("pty:write", json!([id, either("stty size\r", "mode con\r")])).await;
    let size = |out: String| if cfg!(windows) { out.contains("Lines:40") && out.contains("Columns:120") } else { out.contains("40120") };
    assert!(until(|| size(dense(&r.text("pty:data", id)))).await, "{}", r.text("pty:data", id));
    r.ok("pty:write", json!([id, "exit\r"])).await;
    r.exited("pty:exit", id).await;
}

#[tokio::test]
async fn kill_takes_down_the_shell_and_everything_it_started() {
    let r = rig(json!({}));
    let (id, t) = r.pty(json!({})).await;
    let pid = t["pid"].as_u64().unwrap() as u32;
    // one program in the background and one in front; on Windows the first has a console of its own, so closing the
    // pseudo-terminal does not reach it
    r.ok("pty:write", json!([id, either("sleep 1001 & sleep 1002\r", "start /min ping -n 1001 127.0.0.1 & ping -n 1002 127.0.0.1 >nul\r")])).await;
    let mut started = vec![];
    assert!(until(|| {
        started = descendants(pid, &process_table());
        started.len() >= 2
    }).await, "{}", r.text("pty:data", id));
    assert!(process_alive(pid));
    assert_eq!(r.ok("pty:kill", json!([id])).await, json!(true));
    r.exited("pty:exit", id).await;
    assert!(until(|| started.iter().chain([&pid]).all(|p| !process_alive(*p))).await, "{started:?} of {pid}");
}

/// Git Bash, which many use as their terminal: what it starts has no parent that taskkill could follow.
#[cfg(windows)]
#[tokio::test]
async fn kill_ends_what_git_bash_started() {
    let bash = std::path::Path::new(&std::env::var("ProgramFiles").unwrap()).join("Git").join("bin").join("bash.exe");
    if !bash.exists() {
        assert!(std::env::var("TEXTMASON_REQUIRE_TOOLS").as_deref() != Ok("1"), "Git for Windows is not installed");
        return;
    }
    let sleeping = || {
        let o = std::process::Command::new("tasklist").args(["/FI", "IMAGENAME eq sleep.exe", "/FO", "CSV", "/NH"]).output().unwrap();
        String::from_utf8_lossy(&o.stdout).lines().filter_map(|l| l.split('"').nth(3)?.parse::<u32>().ok()).collect::<Vec<_>>()
    };
    let before = sleeping();
    let r = rig(json!({"terminal.shell": bash}));
    let (id, _) = r.pty(json!({})).await;
    r.ok("pty:write", json!([id, "sleep 1005 & sleep 1006\r"])).await;
    let mut started = vec![];
    assert!(until(|| {
        started = sleeping().into_iter().filter(|p| !before.contains(p)).collect();
        started.len() == 2
    }).await, "{}", r.text("pty:data", id));
    r.ok("pty:kill", json!([id])).await;
    r.exited("pty:exit", id).await;
    assert!(until(|| started.iter().all(|p| !process_alive(*p))).await, "{started:?}");
}

#[tokio::test]
async fn kill_all_force_kills_every_terminal_including_basic_ones() {
    let r = rig_exclusive(json!({}));
    let (a, _) = r.pty(json!({})).await;
    let (b, _) = r.pty(json!({})).await;
    let basic = r.ok("term:create", json!([{"cwd": r.cwd}])).await["id"].as_u64().unwrap();
    kill_all();
    for id in [a, b] {
        // Windows has no signals: taskkill ends a program with exit code 1
        let exit = r.exited("pty:exit", id).await;
        assert_eq!(if cfg!(windows) { &exit["code"] } else { &exit["signal"] }, if cfg!(windows) { 1 } else { 9 }, "{exit}");
    }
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
    let r = rig(json!({"terminal.shellArgs": [either("-x", "/V:ON")]}));
    let info = r.ok("pty:info", json!([])).await;
    assert_eq!(info["available"], true);
    assert_eq!(info["error"], Value::Null);
    assert_eq!(info["shells"][0], json!({"id": "custom", "name": either("sh", "cmd"), "path": shell()}));
    assert!(info["shells"].as_array().unwrap().len() >= 1);
    let (id, _) = r.pty(json!({"shellId": "custom"})).await;
    // both print "<x>" only when the shell was started with the argument
    r.ok("pty:write", json!([id, either("case $- in *x*) echo \"<\"x\">\";; esac; exit\r", "set V=x& echo ^<!V!^>& exit\r")])).await;
    r.exited("pty:exit", id).await;
    assert!(dense(&r.text("pty:data", id)).contains("<x>"), "{}", r.text("pty:data", id));
}

#[tokio::test]
async fn cwd_follows_the_shell_after_cd() {
    let r = rig(json!({}));
    let (id, _) = r.pty(json!({"cwd": r.cwd})).await;
    assert_eq!(r.ok("pty:cwd", json!([id])).await, json!(r.cwd.to_str().unwrap()));
    let tmp = real_path(&std::env::temp_dir());
    r.ok("pty:write", json!([id, format!("{} {}{} echo mov^ed\r", either("cd", "cd /d"), tmp.display(), either(";", "&")).replace('^', either("''", "^"))])).await;
    assert!(until(|| r.text("pty:data", id).contains("moved")).await);
    // Windows does not tell another program's folder: the one the terminal started in is reported
    let now = if cfg!(windows) { &r.cwd } else { &tmp };
    assert_eq!(r.ok("pty:cwd", json!([id])).await, json!(now.to_str().unwrap()));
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
    r.ok("pty:write", json!([id, either("(sleep 20 &) ; exit 3\r", "start \"\" /b ping -n 20 127.0.0.1 >nul & exit 3\r")])).await;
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
    r.ok("pty:write", json!([id, either("seq 1 30000; echo DO''NE\r", "for /L %i in (1,1,30000) do @echo %i\recho DO^NE\r")])).await;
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
    assert!(last < 60_000 && !r.text("pty:data", id).contains("DONE"), "stalled at {last}");
    // acknowledging lets the rest through; batches never exceed max_batch by more than one read
    let mut acked = 0;
    let t0 = Instant::now();
    while !r.text("pty:data", id).contains("DONE") && t0.elapsed() < Duration::from_secs(60) {
        let now = chars(&r);
        if now > acked {
            r.ok("pty:ack", json!([id, now - acked])).await;
            acked = now;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let out = dense(&r.text("pty:data", id));
    let tail = &out[out.len().saturating_sub(300)..];
    assert!(if cfg!(windows) { out.contains("2999930000") && tail.contains("DONE") } else { out.contains("30000DONE") }, "{tail}");
    assert!(r.events("pty:data", id).iter().all(|e| e["data"].as_str().unwrap().len() < 4096 + 16 * 1024));
    r.ok("pty:ack", json!([id, chars(&r) - acked])).await;
    r.ok("pty:write", json!([id, "exit\r"])).await;
    r.exited("pty:exit", id).await;
}

/// macOS keeps a program that ends until somebody has read what it wrote to the terminal.
#[tokio::test]
async fn kill_ends_a_shell_whose_output_nobody_reads_any_more() {
    let mut r = rig(json!({}));
    r.ctx.tuning = Tuning { high_water: 2000, low_water: 200, ..Tuning::default() };
    let (id, t) = r.pty(json!({})).await;
    let pid = t["pid"].as_u64().unwrap() as u32;
    r.ok("pty:write", json!([id, either("yes\r", "for /L %i in (1,0,2) do @echo y\r")])).await;
    assert!(until(|| r.text("pty:data", id).len() > 2000).await);
    // time for the system's own buffer to fill up
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(r.ok("pty:kill", json!([id])).await, json!(true));
    r.exited("pty:exit", id).await;
    assert!(until(|| !process_alive(pid)).await);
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
    let id = r.ok("tool:run", json!([{"command": either("echo out-$TM_X-$FORCE_COLOR; echo err >&2; pwd; exit 3", "echo out-%TM_X%-%FORCE_COLOR%& echo err>&2& cd& exit 3"), "cwd": r.cwd, "env": {"TM_X": "v", "N": 5}}])).await.as_u64().unwrap();
    assert_eq!(r.exited("tool:exit", id).await, json!({"id": id, "code": 3}));
    let by = |s: &str| lf(r.events("tool:output", id).iter().filter(|e| e["stream"] == s).map(|e| e["data"].as_str().unwrap().to_string()).collect::<String>());
    assert_eq!(by("stdout"), format!("out-v-0\n{}\n", r.cwd.display()));
    assert_eq!(by("stderr"), "err\n");
    assert_eq!(r.ok("tool:kill", json!([id])).await, json!(false));
    assert_eq!(r.ok("tool:kill", json!(["x"])).await, json!(false));
}

#[tokio::test]
async fn tool_run_falls_back_to_home_when_the_folder_is_missing_and_prints_unicode() {
    let r = rig(json!({}));
    let utf8 = r.cwd.join("utf8.txt");
    std::fs::write(&utf8, "é€").unwrap();
    let command = if cfg!(windows) { format!("cd& type \"{}\"", utf8.display()) } else { format!("pwd; cat '{}'", utf8.display()) };
    let id = r.ok("tool:run", json!([{"command": command, "cwd": "/no/such/dir"}])).await.as_u64().unwrap();
    r.exited("tool:exit", id).await;
    let out = r.events("tool:output", id).iter().map(|e| e["data"].as_str().unwrap().to_string()).collect::<String>();
    assert!(out.to_lowercase().starts_with(&shells::home_dir().to_str().unwrap().to_lowercase()) && out.ends_with("é€"), "{out}");
}

#[tokio::test]
async fn tool_kill_ends_the_whole_process_group() {
    let r = rig(json!({}));
    let command = either("sleep 1003 & echo bg:$! ; wait", "powershell -NoProfile -Command \"$p = Start-Process ping -ArgumentList '-n 1003 127.0.0.1' -WindowStyle Hidden -PassThru; 'bg:' + $p.Id; Start-Sleep 1004\"");
    let id = r.ok("tool:run", json!([{"command": command}])).await.as_u64().unwrap();
    assert!(until(|| r.text("tool:output", id).ends_with('\n')).await, "{}", r.text("tool:output", id));
    let bg: u32 = r.text("tool:output", id).trim().strip_prefix("bg:").unwrap().trim().parse().unwrap();
    assert!(process_alive(bg));
    assert_eq!(r.ok("tool:kill", json!([id])).await, json!(true));
    // ended by a signal, or by taskkill with code 1
    assert_eq!(r.exited("tool:exit", id).await["code"], if cfg!(windows) { json!(1) } else { Value::Null });
    assert!(until(|| !process_alive(bg)).await);
}

#[tokio::test]
async fn tool_filter_pipes_text_and_enforces_the_timeout() {
    let r = rig(json!({}));
    let out = r.ok("tool:filter", json!([{"command": either("grep o; echo oops >&2", "findstr o& echo oops>&2"), "input": "héllo\nx\nworld\n", "cwd": r.cwd}])).await;
    assert_eq!((&out["code"], lf(out["stdout"].as_str().unwrap().into()), lf(out["stderr"].as_str().unwrap().into())), (&json!(0), "héllo\nworld\n".into(), "oops\n".into()));
    assert_eq!(r.ok("tool:filter", json!([{"command": "exit 5"}])).await["code"], 5);
    let slow = Instant::now();
    let out = r.ok("tool:filter", json!([{"command": either("sleep 30", "ping -n 30 127.0.0.1 >nul"), "timeoutMs": 200}])).await;
    assert_eq!(out["code"], if cfg!(windows) { json!(1) } else { Value::Null });
    assert!(slow.elapsed() < Duration::from_secs(15));
    // a program that never reads its input is not an error
    let big = "x".repeat(1 << 20);
    assert_eq!(r.ok("tool:filter", json!([{"command": "exit 0", "input": big}])).await["code"], 0);
}

#[tokio::test]
async fn basic_terminal_runs_a_shell_with_piped_io() {
    let r = rig(json!({}));
    let t = r.ok("term:create", json!([{"cwd": r.cwd}])).await;
    let id = t["id"].as_u64().unwrap();
    assert_eq!(t["shell"], json!(shell()));
    assert_eq!(r.ok("term:write", json!([id, either("echo hi-$TERM; pwd\n", "echo hi-%TERM%& cd\n")])).await, json!(true));
    assert!(until(|| lf(r.text("term:data", id)).contains(&format!("hi-dumb\n{}", r.cwd.display()))).await, "{}", r.text("term:data", id));
    r.ok("term:write", json!([id, "exit 4\n"])).await;
    assert_eq!(r.exited("term:exit", id).await, json!({"id": id, "code": 4}));
    assert_eq!(r.ok("term:write", json!([id, "x"])).await, json!(false));
    assert_eq!(r.ok("term:kill", json!([id])).await, json!(false));
}

#[tokio::test]
async fn basic_terminal_kill_and_non_string_writes() {
    let r = rig(json!({}));
    let id = r.ok("term:create", json!([{"shell": shell()}])).await["id"].as_u64().unwrap();
    r.ok("term:write", json!([id, 42])).await;
    r.ok("term:write", json!([id, null])).await;
    r.ok("term:write", json!([id, "\n"])).await;
    assert_eq!(r.ok("term:kill", json!([id])).await, json!(true));
    r.exited("term:exit", id).await;
}

#[tokio::test]
async fn a_missing_shell_is_reported_in_the_terminal_not_as_an_error() {
    let r = rig(json!({}));
    let missing = r.cwd.join(either("no-such-shell", "no-such-shell.exe"));
    let id = r.ok("term:create", json!([{"shell": missing}])).await["id"].as_u64().unwrap();
    let exit = r.exited("term:exit", id).await;
    assert_eq!(exit["code"], -2);
    assert!(r.text("term:data", id).starts_with("\n[") && r.text("term:data", id).contains("os error 2"));
    // not on Windows, where this opens a console window that stays; what is started there is in the next test
    if !cfg!(windows) {
        assert_eq!(r.ok("term:external", json!([null])).await, json!(true));
        assert_eq!(r.ok("term:external", json!(["/no/such/dir"])).await, json!(true));
    }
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
