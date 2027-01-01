//! Credential prompts end to end: the helper program, the local socket, token checks, cancel and timeout.
mod common;
use common::*;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tm_git::{Askpass, AskpassEnv, EnvOptions, Endpoint, PromptReq, Transport};

type Answer = Arc<Mutex<Box<dyn Fn(&PromptReq) -> Option<Option<String>> + Send>>>;

fn answerer(f: impl Fn(&PromptReq) -> Option<Option<String>> + Send + 'static) -> Answer {
    Arc::new(Mutex::new(Box::new(f)))
}

/// Answers every prompt of this environment the way `answer` says (None = never answer).
fn drive(ask: &Arc<Askpass>, pass: &mut AskpassEnv, answer: &Answer, seen: &Arc<Mutex<Vec<PromptReq>>>) {
    let (ask, answer, seen) = (ask.clone(), answer.clone(), seen.clone());
    let (_tx, dummy) = tokio::sync::mpsc::unbounded_channel();
    let mut rx = std::mem::replace(&mut pass.prompts, dummy);
    tokio::spawn(async move {
        while let Some(p) = rx.recv().await {
            seen.lock().unwrap().push(p.clone());
            let a = (answer.lock().unwrap())(&p);
            if let Some(a) = a {
                let ask = ask.clone();
                tokio::spawn(async move {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                    ask.reply(p.id, a);
                });
            }
        }
    });
}

async fn helper(env: &HashMap<String, String>, prompt: &str) -> (i32, String) {
    let (env, prompt) = (env.clone(), prompt.to_string());
    tokio::task::spawn_blocking(move || {
        let o = Command::new(&env["GIT_ASKPASS"]).arg(&prompt).envs(&env).stdin(Stdio::null()).output().unwrap();
        (o.status.code().unwrap_or(-1), String::from_utf8_lossy(&o.stdout).into_owned())
    })
    .await
    .unwrap()
}

async fn round_trip(transport: Transport, folder: &Path) -> Endpoint {
    let launch = vec![env!("CARGO_BIN_EXE_tm-git-helper").to_string()];
    let ask = Arc::new(Askpass::with(launch, Duration::from_millis(400), tm_core::platform(), transport, folder.to_path_buf()));
    let seen = Arc::new(Mutex::new(Vec::new()));
    let answer = answerer(|p| Some(Some(if p.prompt.starts_with("Username") { "alice" } else { "s3cret" }.to_string())));
    let mut pass = ask.env(EnvOptions::default()).await.unwrap();
    drive(&ask, &mut pass, &answer, &seen);
    let env = pass.env.clone();
    assert!(Path::new(&env["GIT_ASKPASS"]).exists());
    assert_eq!(env["SSH_ASKPASS"], env["GIT_ASKPASS"]);
    assert_eq!(env["SSH_ASKPASS_REQUIRE"], "force");
    assert_eq!(env["TEXTMASON_ASKPASS_TOKEN"].len(), 48);
    assert_eq!(helper(&env, "Password for 'https://x': ").await, (0, "s3cret\n".to_string()));
    assert!(seen.lock().unwrap()[0].secret);

    // real git: credential fill asks through GIT_ASKPASS
    let e2 = env.clone();
    let cred = tokio::task::spawn_blocking(move || {
        let mut c = Command::new("git").args(["-c", "credential.helper=", "credential", "fill"]).envs(&e2).env("GIT_TERMINAL_PROMPT", "0").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
        c.stdin.take().unwrap().write_all(b"protocol=https\nhost=example.invalid\n\n").unwrap();
        let mut out = String::new();
        c.stdout.take().unwrap().read_to_string(&mut out).unwrap();
        c.wait().unwrap();
        out
    })
    .await
    .unwrap();
    assert!(cred.contains("username=alice") && cred.contains("password=s3cret"), "{cred}");
    assert!(!seen.lock().unwrap().iter().rev().nth(1).unwrap().secret);

    *answer.lock().unwrap() = Box::new(|_| Some(None)); // user cancelled
    assert_eq!(helper(&env, "Password: ").await.0, 1);
    *answer.lock().unwrap() = Box::new(|_| None); // never answered: times out
    assert_eq!(helper(&env, "Password: ").await.0, 1);
    assert!(!ask.reply(999, Some("x".into())));
    // a line break in an answer cannot smuggle a second value to Git
    *answer.lock().unwrap() = Box::new(|_| Some(Some("a\r\nb".to_string())));
    assert_eq!(helper(&env, "Password: ").await, (0, "ab\n".to_string()));
    let ep = ask.endpoint().await.unwrap();
    drop(pass); // token revoked after the operation
    *answer.lock().unwrap() = Box::new(|_| Some(Some("late".into())));
    assert_eq!(helper(&env, "Password: ").await.0, 1);
    let mut empty = env.clone();
    empty.insert("TEXTMASON_ASKPASS_TOKEN".into(), String::new());
    assert_eq!(helper(&empty, "x").await.0, 1);

    // garbage on the socket is refused, oversized garbage is dropped
    let ep2 = ep.clone();
    let reply = tokio::task::spawn_blocking(move || {
        let mut s = ep2.connect(Duration::from_secs(5)).unwrap();
        s.write_all(b"not json\n").unwrap();
        let mut b = String::new();
        s.read_to_string(&mut b).unwrap();
        b
    })
    .await
    .unwrap();
    assert!(reply.contains("refused"), "{reply}");
    let ep3 = ep.clone();
    tokio::task::spawn_blocking(move || {
        let mut s = ep3.connect(Duration::from_secs(5)).unwrap();
        let _ = s.write_all(&vec![b'x'; 70000]);
        let mut b = Vec::new();
        let _ = s.read_to_end(&mut b);
        assert!(b.is_empty());
    })
    .await
    .unwrap();

    // a second env reuses the server; rebase helpers point at the helper program
    let msgs = tmp().join("m.json");
    let p2 = ask.env(EnvOptions { rebase_todo: Some("pick abc\n"), messages_file: Some(&msgs), git_dir: Some(tmp()) }).await.unwrap();
    assert_eq!(ask.endpoint().await.unwrap(), ep);
    assert!(p2.env["GIT_SEQUENCE_EDITOR"].ends_with(&format!("tm-git-helper{}\" --textmason-seq-editor", std::env::consts::EXE_SUFFIX)));
    assert!(p2.env["GIT_EDITOR"].ends_with("--textmason-msg-editor"));
    assert_eq!(p2.env["TEXTMASON_GIT_DIR"], s(tmp()));
    let todo = p2.env["TEXTMASON_REBASE_TODO"].clone();
    assert_eq!(std::fs::read_to_string(&todo).unwrap(), "pick abc\n");
    drop(p2);
    assert!(!Path::new(&todo).exists());

    // a prompt left open is cancelled by dispose
    let mut p3 = ask.env(EnvOptions::default()).await.unwrap();
    drive(&ask, &mut p3, &answerer(|_| None), &seen);
    let e3 = p3.env.clone();
    let pending = tokio::spawn(async move { helper(&e3, "").await });
    tokio::time::sleep(Duration::from_millis(100)).await;
    ask.dispose().await;
    assert_eq!(pending.await.unwrap().0, 1);
    assert_eq!(seen.lock().unwrap().last().unwrap().prompt, "");
    assert!(ask.endpoint().await.is_none());
    ask.dispose().await;
    // the server starts again when needed
    let again = ask.env(EnvOptions::default()).await.unwrap();
    assert!(Path::new(&again.env["GIT_ASKPASS"]).exists());
    ask.dispose().await;
    ep
}

#[tokio::test(flavor = "multi_thread")]
async fn helper_round_trip_over_the_default_socket() {
    // in the folder the app uses
    let used = round_trip(Transport::Auto, &std::env::temp_dir()).await;
    assert_eq!(matches!(used, Endpoint::Unix(_)), cfg!(unix), "{used:?}");
}

/// A socket's path may have 104 bytes on macOS and 108 on Linux.
#[tokio::test(flavor = "multi_thread")]
async fn helper_round_trip_from_a_temp_folder_with_a_long_path() {
    let folder = tmp().join("a-long-name".repeat(9));
    std::fs::create_dir(&folder).unwrap();
    let used = round_trip(Transport::Auto, &folder).await;
    assert!(matches!(used, Endpoint::Tcp(_)), "{used:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn helper_round_trip_over_loopback_tcp_as_used_on_windows() {
    round_trip(Transport::Tcp, tmp()).await;
    assert!(matches!(Endpoint::parse("tcp:127.0.0.1:9"), Endpoint::Tcp(_)));
    assert_eq!(Endpoint::parse("/tmp/x.sock").to_env(), "/tmp/x.sock");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_server_is_rebuilt_when_its_temp_folder_is_cleaned_up() {
    // started as in development, with an argument: then every system has its own askpass script in that folder
    let launch = vec![env!("CARGO_BIN_EXE_tm-git-helper").to_string(), "--flag".to_string()];
    let ask = Askpass::with(launch, Duration::from_millis(400), tm_core::platform(), Transport::Auto, std::env::temp_dir());
    let first = ask.env(EnvOptions::default()).await.unwrap().env["GIT_ASKPASS"].clone();
    std::fs::remove_dir_all(Path::new(&first).parent().unwrap()).unwrap();
    let second = ask.env(EnvOptions::default()).await.unwrap().env["GIT_ASKPASS"].clone();
    assert_ne!(first, second);
    assert!(Path::new(&second).exists());
    ask.dispose().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn channels_for_info_locate_cancel_and_reply() {
    let t = T::new();
    let info = tm_git::handle_with(&t.git, &t.host, "git:info", &[]).await.unwrap().unwrap();
    assert!(info["version"].as_str().unwrap().starts_with("git version"), "{info}");
    assert!(["path", "install", "setting"].contains(&info["source"].as_str().unwrap()));
    let none = T::with(git_with(Transport::Auto, Duration::from_secs(1), Some(None)));
    let info = tm_git::handle_with(&none.git, &none.host, "git:info", &[]).await.unwrap().unwrap();
    assert_eq!(info["error"], "Git was not found.");
    assert!(info["hint"].as_str().unwrap().contains("Locate Git Executable"));
    let located = tm_git::handle_with(&t.git, &t.host, "git:locate", &[json!(info_path())]).await.unwrap().unwrap();
    assert_eq!(located["source"], "setting");
    assert!(located["version"].as_str().unwrap().starts_with("git version"));
    assert!(tm_git::handle_with(&t.git, &t.host, "git:locate", &[json!("/definitely/not/git")]).await.unwrap().is_err());
    assert!(tm_git::handle_with(&t.git, &t.host, "git:locate", &[]).await.unwrap().is_err());
    assert_eq!(tm_git::handle_with(&t.git, &t.host, "git:cancel", &[json!(77)]).await.unwrap().unwrap(), json!(false));
    assert_eq!(tm_git::handle_with(&t.git, &t.host, "git:askpassReply", &[json!(77), Value::Null]).await.unwrap().unwrap(), json!(false));
    assert!(tm_git::handle_with(&t.git, &t.host, "git:root", &[json!(5)]).await.unwrap().is_err());
    assert!(tm_git::handle_with(&t.git, &t.host, "git:op", &[json!(5)]).await.unwrap().is_err());
    assert!(tm_git::handle_with(&t.git, &t.host, "fs:read", &[]).await.is_none());
}

fn info_path() -> String {
    let mut find = if cfg!(windows) { Command::new("where") } else { Command::new("which") };
    let out = find.arg("git").output().unwrap();
    String::from_utf8_lossy(&out.stdout).lines().next().unwrap().to_string()
}
