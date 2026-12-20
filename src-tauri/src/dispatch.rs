//! Routes `invoke(channel, ...args)` from the UI to the service crates. Each service answers only its own
//! channels (`None` = not mine), so a new service is one line in `route`.
use serde_json::Value;
use tm_core::{Host, Res};

pub async fn call<H: Host + Clone>(host: &H, channel: &str, args: &[Value]) -> Res {
    if let Some(r) = route(host, channel, args).await {
        return r;
    }
    Err(format!("Channel not available: {channel}"))
}

async fn route<H: Host + Clone>(host: &H, channel: &str, args: &[Value]) -> Option<Res> {
    // ---- services (one block per crate, added as each is ported)
    // ---- tm-term, tm-spell
    if let Some(r) = tm_term::handle(host, channel, args).await { return Some(r); }
    if let Some(r) = tm_spell::handle(host, channel, args).await { return Some(r); }
    // ---- tm-files
    if let Some(r) = tm_files::handle(host, channel, args).await { return Some(r); }
    // ---- tm-trust, tm-git
    if let Some(r) = tm_trust::handle(host, channel, args).await { return Some(r); }
    if let Some(r) = tm_git::handle(host, channel, args).await { return Some(r); }
    // ---- tm-search
    if let Some(r) = tm_search::handle(host, channel, args).await { return Some(r); }
    // ---- tm-dap
    if let Some(r) = tm_dap::handle(host, channel, args).await { return Some(r); }
    // ---- tm-lsp
    if let Some(r) = tm_lsp::handle(host, channel, args).await { return Some(r); }
    // ---- tm-ext
    if let Some(r) = tm_ext::handle(host, channel, args).await { return Some(r); }
    // ---- tm-ai
    if let Some(r) = tm_ai::handle(host, channel, args).await { return Some(r); }
    // ---- tm-remote
    if let Some(r) = tm_remote::handle(host, channel, args).await { return Some(r); }
    None
}
