//! Helper programs Git starts while TextMason runs a Git operation. The TextMason executable is its own helper:
//! Git starts it with one of the switches below and `run_helper` (called first thing in `main`, before any window or
//! lock exists) answers the one request and returns the process exit code.
//!   --textmason-askpass <prompt>        GIT_ASKPASS / SSH_ASKPASS: ask TextMason, print the answer
//!   --textmason-seq-editor <file>       GIT_SEQUENCE_EDITOR: replace the rebase todo with TextMason's plan
//!   --textmason-msg-editor <file>       GIT_EDITOR during an interactive rebase: apply reworded messages
//! Arguments and environment are untrusted input: nothing is evaluated, the socket token is checked by the
//! server, and the editors only write files inside the repository's .git folder.
use crate::endpoint::Endpoint;
use serde_json::Value;
use std::collections::HashMap;
use std::io::{Read, Write};
use crate::paths::{relative_inside, resolve};
use std::path::Path;
use std::time::Duration;

pub const SWITCHES: [&str; 3] = ["--textmason-askpass", "--textmason-seq-editor", "--textmason-msg-editor"];
const MAX_LINE: usize = 65536;

#[derive(Debug, PartialEq, Eq)]
pub struct HelperRequest {
    pub mode: String,
    pub args: Vec<String>,
}

/// The helper switch and its arguments in argv (argv[0] is the executable), or None when TextMason starts normally.
/// On Windows an installed build can be GIT_ASKPASS itself (no cmd.exe wrapper): then the environment says so and
/// the prompt is the only argument.
pub fn helper_request(argv: &[String], env: &HashMap<String, String>) -> Option<HelperRequest> {
    if let Some(i) = argv.iter().position(|a| SWITCHES.contains(&a.as_str())) {
        return Some(HelperRequest { mode: argv[i].clone(), args: argv[i + 1..].to_vec() });
    }
    (env.get("TEXTMASON_GIT_HELPER").map(String::as_str) == Some("askpass") && argv.len() == 2).then(|| HelperRequest { mode: SWITCHES[0].into(), args: vec![argv[1].clone()] })
}

/// If this process was started as a Git helper, does the job and returns the exit code; None means "start normally".
/// Call it first thing in `main`: `if let Some(code) = tm_git::run_helper(&args, &env) { std::process::exit(code) }`.
pub fn run_helper(argv: &[String], env: &HashMap<String, String>) -> Option<i32> {
    let req = helper_request(argv, env)?;
    let stdout = std::io::stdout();
    Some(run_request(&req, env, &mut stdout.lock()))
}

/// Runs one helper request, writing the answer to `out`; returns the exit code.
pub fn run_request(req: &HelperRequest, env: &HashMap<String, String>, out: &mut dyn Write) -> i32 {
    let result = match req.mode.as_str() {
        "--textmason-askpass" => ask(&req.args.join(" "), env, out),
        "--textmason-seq-editor" => Ok(sequence_editor(req.args.first(), env)),
        "--textmason-msg-editor" => message_editor(req.args.first(), env),
        _ => Ok(1),
    };
    result.unwrap_or_else(|e| {
        eprintln!("TextMason Git helper: {e}");
        1
    })
}

fn valid_token(t: &str) -> bool {
    t.len() == 48 && t.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn ask(prompt: &str, env: &HashMap<String, String>, out: &mut dyn Write) -> Result<i32, String> {
    let (Some(pipe), Some(token)) = (env.get("TEXTMASON_ASKPASS_PIPE"), env.get("TEXTMASON_ASKPASS_TOKEN")) else { return Ok(1) };
    if pipe.is_empty() || !valid_token(token) {
        return Ok(1);
    }
    let timeout = env.get("TEXTMASON_ASKPASS_TIMEOUT").and_then(|t| t.parse::<u64>().ok()).filter(|t| *t > 0).unwrap_or(300_000);
    let Ok(mut conn) = Endpoint::parse(pipe).connect(Duration::from_millis(timeout)) else { return Ok(1) };
    let prompt: String = prompt.chars().take(4096).collect();
    let line = serde_json::json!({ "token": token, "prompt": prompt }).to_string() + "\n";
    if conn.write_all(line.as_bytes()).is_err() {
        return Ok(1);
    }
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    let reply = loop {
        if let Some(nl) = buf.iter().position(|b| *b == b'\n') {
            break serde_json::from_slice::<Value>(&buf[..nl]).ok();
        }
        if buf.len() > MAX_LINE {
            return Ok(1);
        }
        match conn.read(&mut chunk) {
            Ok(0) | Err(_) => return Ok(1),
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    };
    let Some(answer) = reply.as_ref().and_then(|r| r.get("answer")).and_then(Value::as_str) else { return Ok(1) };
    let clean: String = answer.chars().filter(|c| *c != '\r' && *c != '\n').collect();
    out.write_all(format!("{clean}\n").as_bytes()).and_then(|_| out.flush()).map_err(|e| e.to_string())?;
    Ok(0)
}

/// `file` must be inside the repository's git directory (Git passes .git/rebase-merge/git-rebase-todo, .git/COMMIT_EDITMSG).
pub fn inside_git_dir(file: &str, git_dir: &str, case_insensitive: bool) -> bool {
    !git_dir.is_empty() && !file.is_empty() && relative_inside(&resolve(Path::new(git_dir)), &resolve(Path::new(file)), case_insensitive).is_some()
}

fn inside(file: Option<&String>, env: &HashMap<String, String>) -> bool {
    matches!(file, Some(f) if inside_git_dir(f, env.get("TEXTMASON_GIT_DIR").map_or("", String::as_str), cfg!(windows)))
}

fn sequence_editor(file: Option<&String>, env: &HashMap<String, String>) -> i32 {
    let Some(file) = file.filter(|f| inside(Some(f), env) && Path::new(f.as_str()).file_name().is_some_and(|n| n == "git-rebase-todo")) else { return 1 };
    let Some(src) = env.get("TEXTMASON_REBASE_TODO") else { return 1 };
    match std::fs::read(src).and_then(|t| std::fs::write(file, t)) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("TextMason Git helper: {e}");
            1
        }
    }
}

/// The hash prefix of the last `reword` line in git's `done` list.
pub fn last_reword(done: &str) -> Option<&str> {
    let last = done.trim().lines().last()?;
    let rest = last.strip_prefix("reword ").or_else(|| last.strip_prefix("r "))?;
    let h: &str = rest.split(|c: char| !(c.is_ascii_digit() || ('a'..='f').contains(&c))).next().unwrap_or("");
    (h.len() >= 7).then(|| &h[..h.len().min(40)])
}

fn message_editor(file: Option<&String>, env: &HashMap<String, String>) -> Result<i32, String> {
    let Some(file) = file.filter(|f| inside(Some(f), env)) else { return Ok(1) };
    let messages_file = env.get("TEXTMASON_REBASE_MESSAGES").ok_or("no messages file")?;
    let messages: Value = serde_json::from_slice(&std::fs::read(messages_file).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    let git_dir = env.get("TEXTMASON_GIT_DIR").map_or("", String::as_str);
    let Ok(done) = std::fs::read_to_string(Path::new(git_dir).join("rebase-merge").join("done")) else { return Ok(0) };
    let Some(prefix) = last_reword(&done) else { return Ok(0) };
    let found = messages.as_object().and_then(|m| m.iter().find(|(h, v)| (h.starts_with(prefix) || prefix.starts_with(h.as_str())) && v.is_string()));
    if let Some((_, Value::String(text))) = found {
        std::fs::write(file, format!("{text}\n")).map_err(|e| e.to_string())?;
    }
    Ok(0)
}
