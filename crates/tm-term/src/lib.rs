//! Terminals and user tools: the integrated pseudo-terminal (`pty:*`), the Basic terminal (`term:*`) and user-defined
//! tools / text filters (`tool:*`). Terminal link detection and OSC 7 parsing stay in the UI (`src/core/termlinks.mjs`),
//! which is where the terminal text is rendered.
mod procs;
mod pty;
mod shells;
mod sys;

use pty::Ctx;
use serde_json::Value;
use tm_core::{Args, Host, Res};

/// Kill every running terminal at once: pseudo-terminals (and their process trees) and Basic terminals.
/// Call when the window closes, the page reloads or the app quits.
pub fn kill_all() {
    pty::kill_all();
    procs::kill_all_terms(tm_core::platform());
}

/// `H: Clone` because output events are emitted from background tasks that outlive the call.
pub async fn handle<H: Host + Clone>(host: &H, channel: &str, args: &[Value]) -> Option<Res> {
    handle_with(host, &Ctx::system(), channel, args).await
}

async fn handle_with<H: Host + Clone>(host: &H, ctx: &Ctx, channel: &str, args: &[Value]) -> Option<Res> {
    let a = Args(args);
    Some(match channel {
        "pty:info" => Ok(pty::info(ctx, &pty::read_settings(&host.user_data()))),
        "pty:create" => pty::create(host, ctx, a.val(0)),
        "pty:write" => pty::write(a.val(0), a.val(1)).await,
        "pty:resize" => pty::resize(a.val(0), a.val(1), a.val(2)),
        "pty:ack" => pty::ack(a.val(0), a.val(1)),
        "pty:cwd" => pty::cwd(a.val(0)).await,
        "pty:kill" => pty::kill(a.val(0)),
        "term:create" => procs::term_create(host, ctx, a.val(0)),
        "term:write" => procs::term_write(a.val(0), a.val(1)).await,
        "term:kill" => procs::term_kill(ctx, a.val(0)),
        "term:external" => procs::term_external(ctx, a.val(0)),
        "tool:run" => procs::tool_run(host, ctx, a.val(0)),
        "tool:kill" => procs::tool_kill(ctx, a.val(0)),
        "tool:filter" => procs::tool_filter(ctx, a.val(0)).await,
        _ => return None,
    })
}

#[cfg(test)]
mod tests;
