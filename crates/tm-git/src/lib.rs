//! Git integration: channels `git:*`, credential prompts, the helper programs Git starts (askpass, rebase editors)
//! and the search for the Git executable. See `service` for the security rules.
mod askpass;
mod endpoint;
mod graph;
mod helper;
mod locate;
mod parse;
mod paths;
mod service;
mod text;

pub use askpass::{is_secret_prompt, Askpass, AskpassEnv, EnvOptions, PromptReq, Transport};
pub use endpoint::Endpoint;
pub use graph::{layout_graph, Row, Segment};
pub use helper::{helper_request, inside_git_dir, last_reword, run_helper, run_request, HelperRequest, SWITCHES};
pub use locate::{git_candidates, git_install_hint, git_version, locate_git, path_key, path_with_dir, read_git_path_setting, strip_json_comments, version_failure, GitHit, Locator};
pub use parse::*;
pub use service::{git_message, rel, Git, GitError};
pub use text::decode;

use serde_json::Value;
use std::sync::OnceLock;
use tm_core::{ok, Args, Host, Res};

/// The service of this process; Git starts the running executable as its credential helper.
pub fn service() -> &'static Git {
    static GIT: OnceLock<Git> = OnceLock::new();
    GIT.get_or_init(|| {
        let exe = std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        Git::new(vec![exe])
    })
}

/// Closes open credential prompts and removes the helper files; call when the app quits.
pub async fn dispose() {
    service().askpass.dispose().await;
}

pub async fn handle<H: Host>(host: &H, channel: &str, args: &[Value]) -> Option<Res> {
    handle_with(service(), host, channel, args).await
}

pub async fn handle_with<H: Host>(git: &Git, host: &H, channel: &str, args: &[Value]) -> Option<Res> {
    // boxed: the futures of all channels together are large, and handlers run on small worker stacks
    Box::pin(dispatch(git, host, channel, args)).await
}

async fn dispatch<H: Host>(git: &Git, host: &H, channel: &str, args: &[Value]) -> Option<Res> {
    let a = Args(args);
    let done = |r: service::R| r.map_err(|e| e.message);
    Some(match channel {
        "git:root" => match a.str(0) {
            Ok(dir) => done(git.root(host, dir).await),
            Err(e) => Err(e),
        },
        "git:status" => match a.str(0) {
            Ok(root) => done(git.status(host, root).await),
            Err(e) => Err(e),
        },
        "git:show" => match (a.str(0), a.str(2)) {
            (Ok(root), Ok(file)) => done(git.show(host, root, a.val(1), file, a.val(3)).await),
            (Err(e), _) | (_, Err(e)) => Err(e),
        },
        "git:log" => match a.str(0) {
            Ok(root) => done(git.log(host, root, a.opt_str(1).filter(|f| !f.is_empty()), a.val(2)).await),
            Err(e) => Err(e),
        },
        "git:branches" => match a.str(0) {
            Ok(root) => done(git.branches(host, root).await),
            Err(e) => Err(e),
        },
        "git:diffNames" => match a.str(0) {
            Ok(root) => done(git.diff_names(host, root, &Value::String(js_string(a.val(1))), &Value::String(js_string(a.val(2)))).await),
            Err(e) => Err(e),
        },
        "git:stage" | "git:unstage" => match a.str(0) {
            Ok(root) => {
                let list: Vec<String> = a.val(1).as_array().map(|l| l.iter().map(js_string).collect()).unwrap_or_default();
                done(if channel == "git:stage" { git.stage(host, root, &list).await } else { git.unstage(host, root, &list).await })
            }
            Err(e) => Err(e),
        },
        "git:op" => match a.str(0) {
            Ok(name) => done(git.op(host, name, &args[1..]).await),
            Err(_) => Err("Argument operation must be a string".into()),
        },
        "git:cancel" => ok(git.cancel(a.val(0).as_u64().unwrap_or(0))),
        "git:askpassReply" => ok(a.val(0).as_u64().is_some_and(|id| git.askpass.reply(id, a.opt_str(1).map(String::from)))),
        "git:info" => ok(git.info_value(host).await),
        // The Host has no file picker: the shell shows the dialog and passes the chosen file here to be verified.
        "git:locate" => match a.opt_str(0) {
            None => Err("Choose the Git executable with a file dialog; the shell must pass the chosen path to git:locate.".into()),
            Some(file) => match git_version(file).await {
                Ok(version) => ok(serde_json::json!({ "path": file, "source": "setting", "version": version })),
                Err(e) => Err(e),
            },
        },
        _ => return None,
    })
}

fn js_string(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "null".into(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod unit_tests;
