//! Routes `invoke(channel, ...args)` from the UI to the service crates. Each service answers only its own
//! channels (`None` = not mine), so a new service is one line in `route`.
use serde_json::Value;
use tm_core::{Host, Res};

pub async fn call<H: Host>(host: &H, channel: &str, args: &[Value]) -> Res {
    if let Some(r) = route(host, channel, args).await {
        return r;
    }
    Err(format!("Channel not available: {channel}"))
}

async fn route<H: Host>(_host: &H, _channel: &str, _args: &[Value]) -> Option<Res> {
    // ---- services (one block per crate, added as each is ported)
    None
}
