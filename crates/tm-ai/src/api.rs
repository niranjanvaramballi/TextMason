//! Pure parts of the Claude Messages API client: settings, request body, editor context, error messages and the
//! meaning of each stream event. Kept free of I/O so every branch is unit-tested.
use serde::Deserialize;
use serde_json::{json, Value};

/// API version header value (platform.claude.com/docs/en/api/versioning, latest as of 2026-12).
pub const API_VERSION: &str = "2026-10-21";
/// Anthropic's recommended starting model (models overview, 2026-12); users change it with `ai.model`.
pub const DEFAULT_MODEL: &str = "claude-opus-5-5";
pub const DEFAULT_MAX_TOKENS: u64 = 8192;
/// Largest output the current models allow.
pub const MAX_TOKENS_LIMIT: u64 = 128_000;
/// Rough guard against pasting a whole repository: the largest context window is about 1M tokens (~4M characters).
pub const MAX_CONVERSATION_CHARS: usize = 4_000_000;
pub const MAX_SELECTION_CHARS: usize = 500_000;

/// Offered when the model list cannot be fetched (no key yet, offline).
pub const BUILTIN_MODELS: &[(&str, &str)] = &[
    ("claude-opus-5-5", "Claude Opus 5.5"),
    ("claude-sonnet-5-5", "Claude Sonnet 5.5"),
    ("claude-haiku-5-5", "Claude Haiku 5.5"),
    ("claude-fable-5-2", "Claude Fable 5.2"),
];

const BASE_SYSTEM: &str = "You are the AI assistant built into TextMason, a desktop code and text editor. \
Be concise and accurate. Put code in fenced Markdown code blocks with a language tag. \
When the user includes editor context, base your answer on it.";

#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    pub enabled: bool,
    pub model: String,
    pub max_tokens: u64,
}

/// `ai.*` settings with defaults. A model id is only checked for its shape; the API says whether it exists.
pub fn config(settings: &Value) -> Result<Config, String> {
    let enabled = settings.get("ai.enabled").and_then(Value::as_bool).unwrap_or(true);
    let model = match settings.get("ai.model") {
        None | Some(Value::Null) => DEFAULT_MODEL.to_string(),
        Some(Value::String(s)) if s.trim().is_empty() => DEFAULT_MODEL.to_string(),
        Some(Value::String(s)) if valid_model(s.trim()) => s.trim().to_string(),
        Some(_) => return Err("The ai.model setting is not a valid model id (for example \"claude-opus-5-5\")".into()),
    };
    let max_tokens = match settings.get("ai.maxTokens").and_then(Value::as_f64) {
        Some(n) if n.is_finite() && n >= 1.0 => (n as u64).min(MAX_TOKENS_LIMIT),
        _ => DEFAULT_MAX_TOKENS,
    };
    Ok(Config { enabled, model, max_tokens })
}

fn valid_model(s: &str) -> bool {
    s.len() <= 100 && s.chars().all(|c| c.is_ascii_alphanumeric() || "-._:@/".contains(c))
}

#[derive(Deserialize, Debug, Clone)]
pub struct Message {
    pub role: String,
    pub content: String,
}

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(rename_all = "camelCase")]
pub struct Context {
    pub file_name: Option<String>,
    pub language: Option<String>,
    pub selection: Option<String>,
}

#[derive(Deserialize, Debug, Clone)]
pub struct ChatRequest {
    pub messages: Vec<Message>,
    pub system: Option<String>,
    pub context: Option<Context>,
}

/// The JSON body for POST /v1/messages. Editor context (only present when the user chose to include it) is put in
/// front of the last user message, so earlier turns keep the context they were asked with.
pub fn body(cfg: &Config, req: &ChatRequest) -> Result<Value, String> {
    if req.messages.is_empty() {
        return Err("Type a message first".into());
    }
    let mut total = 0;
    let mut msgs = Vec::with_capacity(req.messages.len());
    for m in &req.messages {
        if m.role != "user" && m.role != "assistant" {
            return Err(format!("Unknown message role \"{}\"", m.role));
        }
        if m.content.trim().is_empty() {
            return Err("Messages cannot be empty".into());
        }
        total += m.content.chars().count();
        msgs.push(json!({ "role": m.role, "content": m.content }));
    }
    if req.messages.last().map(|m| m.role.as_str()) != Some("user") {
        return Err("The last message must be from you".into());
    }
    if let Some(ctx) = req.context.as_ref().and_then(context_block).transpose()? {
        total += ctx.chars().count();
        let last = msgs.len() - 1;
        let content = format!("{ctx}\n\n{}", req.messages[last].content);
        msgs[last]["content"] = Value::String(content);
    }
    if total > MAX_CONVERSATION_CHARS {
        return Err("This conversation is too long to send. Start a new chat or include less text.".into());
    }
    let system = match req.system.as_deref().map(str::trim) {
        Some(s) if !s.is_empty() => format!("{BASE_SYSTEM}\n\n{s}"),
        _ => BASE_SYSTEM.to_string(),
    };
    Ok(json!({ "model": cfg.model, "max_tokens": cfg.max_tokens, "stream": true, "system": system, "messages": msgs }))
}

/// "File / Language / Selected text" block, or None when the context carries nothing. Only the file's name is sent,
/// never the folder path.
fn context_block(c: &Context) -> Option<Result<String, String>> {
    let name = c.file_name.as_deref().map(|p| p.rsplit(['/', '\\']).next().unwrap_or("").trim()).filter(|s| !s.is_empty());
    let lang: Option<String> = c
        .language
        .as_deref()
        .map(|l| l.chars().filter(|ch| ch.is_ascii_alphanumeric() || "+#._-".contains(*ch)).take(40).collect())
        .filter(|s: &String| !s.is_empty());
    let sel = c.selection.as_deref().filter(|s| !s.is_empty());
    if name.is_none() && lang.is_none() && sel.is_none() {
        return None;
    }
    let mut out = String::from("[Editor context]");
    if let Some(n) = name {
        out += &format!("\nFile: {n}");
    }
    if let Some(l) = &lang {
        out += &format!("\nLanguage: {l}");
    }
    if let Some(s) = sel {
        if s.chars().count() > MAX_SELECTION_CHARS {
            return Some(Err(format!("The selection is too large to send (more than {MAX_SELECTION_CHARS} characters)")));
        }
        let fence = "`".repeat(longest_backtick_run(s).max(2) + 1);
        out += &format!("\nSelected text:\n{fence}{}\n{s}\n{fence}", lang.as_deref().unwrap_or(""));
    }
    Some(Ok(out))
}

/// A fence longer than any backtick run inside the selection, so the selection cannot close it early.
fn longest_backtick_run(s: &str) -> usize {
    let (mut best, mut cur) = (0, 0);
    for ch in s.chars() {
        cur = if ch == '`' { cur + 1 } else { 0 };
        best = best.max(cur);
    }
    best
}

/// A failure shown to the user. `code` lets the UI offer the right next step (for example "Set API Key" on `auth`).
#[derive(Debug, Clone, PartialEq)]
pub struct AiError {
    pub code: &'static str,
    pub message: String,
    pub status: Option<u16>,
}

impl AiError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self { code, message: message.into(), status: None }
    }
}

pub fn no_key() -> AiError {
    AiError::new("no_key", "No Claude API key is set. Run \"AI: Set API Key\" (keys are created at console.anthropic.com).")
}

/// An HTTP error answer: `{"type":"error","error":{"type":..,"message":..}}` (platform.claude.com/docs/en/api/errors).
pub fn http_error(status: u16, body: &str, retry_after: Option<&str>) -> AiError {
    let v: Value = serde_json::from_str(body).unwrap_or(Value::Null);
    let kind = v.pointer("/error/type").and_then(Value::as_str).unwrap_or("");
    let msg = v.pointer("/error/message").and_then(Value::as_str).unwrap_or("");
    describe(status, kind, msg, retry_after)
}

/// An `error` event inside a stream that had already started; it carries a type but no HTTP status.
pub fn stream_error(data: &Value) -> AiError {
    let kind = data.pointer("/error/type").and_then(Value::as_str).unwrap_or("");
    let msg = data.pointer("/error/message").and_then(Value::as_str).unwrap_or("");
    let status = match kind {
        "invalid_request_error" => 400,
        "authentication_error" => 401,
        "billing_error" => 402,
        "permission_error" => 403,
        "not_found_error" => 404,
        "request_too_large" => 413,
        "rate_limit_error" => 429,
        "timeout_error" => 504,
        "overloaded_error" => 529,
        _ => 500,
    };
    let mut e = describe(status, kind, msg, None);
    e.status = None;
    e
}

fn describe(status: u16, kind: &str, msg: &str, retry_after: Option<&str>) -> AiError {
    let detail = short(msg);
    let with = |s: &str| if detail.is_empty() { format!("{s}.") } else { format!("{s}: {detail}") };
    let (code, message) = match (status, kind) {
        (401, _) | (_, "authentication_error") => ("auth", "The API key was rejected (401). Set a valid key with \"AI: Set API Key\".".to_string()),
        (429, _) | (_, "rate_limit_error") => {
            let wait = retry_after.and_then(|s| s.trim().parse::<u64>().ok()).map(|s| format!(" Try again in {s} s.")).unwrap_or_else(|| " Wait a moment and try again.".into());
            ("rate_limit", format!("Rate limit reached (429).{wait}"))
        }
        (529, _) | (_, "overloaded_error") => ("overloaded", "Claude is overloaded right now (529). Try again in a little while.".to_string()),
        (402, _) | (_, "billing_error") => ("billing", with("There is a billing problem with the Anthropic account (402)")),
        (403, _) | (_, "permission_error") => ("permission", with("This API key is not allowed to do that (403)")),
        (404, _) | (_, "not_found_error") => ("not_found", with("Not found (404); check the ai.model setting")),
        (413, _) | (_, "request_too_large") => ("too_large", "The conversation is too large to send (413). Start a new chat or include less text.".to_string()),
        (400, _) | (_, "invalid_request_error") => ("bad_request", with("The request was rejected (400)")),
        (504, _) | (_, "timeout_error") => ("server", "The Claude API timed out (504). Try again.".to_string()),
        _ => ("server", with(&format!("The Claude API reported an error ({status})"))),
    };
    AiError { code, message, status: Some(status) }
}

/// Server messages are shown as plain text; keep them to one readable line.
fn short(s: &str) -> String {
    let one: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.chars().count() > 300 {
        format!("{}…", one.chars().take(300).collect::<String>())
    } else {
        one
    }
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Usage {
    pub input: u64,
    pub output: u64,
}

impl Usage {
    pub fn json(&self) -> Value {
        json!({ "inputTokens": self.input, "outputTokens": self.output })
    }
}

/// What one stream event means for the reply being assembled.
#[derive(Debug, Default)]
pub struct Reply {
    pub pending: String,
    pub usage: Usage,
    pub stop_reason: Option<String>,
}

#[derive(Debug, PartialEq)]
pub enum Step {
    More,
    Done,
    Failed(AiError),
}

/// Apply one event (by its `type` field; unknown types, pings and non-text deltas are ignored as the streaming docs ask).
pub fn apply(reply: &mut Reply, data: &Value) -> Step {
    let num = |v: &Value, p: &str| v.pointer(p).and_then(Value::as_u64);
    match data.get("type").and_then(Value::as_str).unwrap_or("") {
        "message_start" => {
            let input = ["/message/usage/input_tokens", "/message/usage/cache_creation_input_tokens", "/message/usage/cache_read_input_tokens"]
                .iter()
                .filter_map(|p| num(data, p))
                .sum();
            reply.usage.input = input;
            reply.usage.output = num(data, "/message/usage/output_tokens").unwrap_or(0);
        }
        "content_block_delta" => {
            if data.pointer("/delta/type").and_then(Value::as_str) == Some("text_delta") {
                if let Some(t) = data.pointer("/delta/text").and_then(Value::as_str) {
                    reply.pending.push_str(t);
                }
            }
        }
        "message_delta" => {
            if let Some(n) = num(data, "/usage/output_tokens") {
                reply.usage.output = n;
            }
            if let Some(r) = data.pointer("/delta/stop_reason").and_then(Value::as_str) {
                reply.stop_reason = Some(r.to_string());
            }
        }
        "message_stop" => return Step::Done,
        "error" => return Step::Failed(stream_error(data)),
        _ => {}
    }
    Step::More
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> Config {
        config(&json!({})).unwrap()
    }
    fn req(v: Value) -> ChatRequest {
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn settings_have_defaults_and_limits() {
        assert_eq!(cfg(), Config { enabled: true, model: DEFAULT_MODEL.into(), max_tokens: DEFAULT_MAX_TOKENS });
        let c = config(&json!({"ai.enabled": false, "ai.model": " claude-haiku-5-5 ", "ai.maxTokens": 999999})).unwrap();
        assert_eq!(c, Config { enabled: false, model: "claude-haiku-5-5".into(), max_tokens: MAX_TOKENS_LIMIT });
        assert_eq!(config(&json!({"ai.maxTokens": 0})).unwrap().max_tokens, DEFAULT_MAX_TOKENS);
        assert_eq!(config(&json!({"ai.maxTokens": "x"})).unwrap().max_tokens, DEFAULT_MAX_TOKENS);
        assert_eq!(config(&json!({"ai.maxTokens": 1024.7})).unwrap().max_tokens, 1024);
        assert_eq!(config(&json!({"ai.model": ""})).unwrap().model, DEFAULT_MODEL);
        assert_eq!(config(&json!({"ai.model": null})).unwrap().model, DEFAULT_MODEL);
        assert!(config(&json!({"ai.model": "bad model"})).is_err());
        assert!(config(&json!({"ai.model": 5})).is_err());
        assert!(config(&json!({"ai.model": "a".repeat(101)})).is_err());
    }

    #[test]
    fn body_has_model_stream_system_and_messages() {
        let b = body(&cfg(), &req(json!({"messages": [{"role": "user", "content": "hi"}, {"role": "assistant", "content": "yo"}, {"role": "user", "content": "more"}]}))).unwrap();
        assert_eq!(b["model"], DEFAULT_MODEL);
        assert_eq!(b["max_tokens"], DEFAULT_MAX_TOKENS);
        assert_eq!(b["stream"], true);
        assert_eq!(b["system"], BASE_SYSTEM);
        assert_eq!(b["messages"].as_array().unwrap().len(), 3);
        assert_eq!(b["messages"][2], json!({"role": "user", "content": "more"}));
        assert!(b.get("temperature").is_none(), "removed in API version 2026-10-21");
        let b = body(&cfg(), &req(json!({"messages": [{"role": "user", "content": "hi"}], "system": "  Answer in French. "}))).unwrap();
        assert!(b["system"].as_str().unwrap().ends_with("\n\nAnswer in French."));
        let b = body(&cfg(), &req(json!({"messages": [{"role": "user", "content": "hi"}], "system": "  "}))).unwrap();
        assert_eq!(b["system"], BASE_SYSTEM);
    }

    #[test]
    fn body_rejects_bad_conversations() {
        let e = |v: Value| body(&cfg(), &req(v)).unwrap_err();
        assert!(e(json!({"messages": []})).contains("Type a message"));
        assert!(e(json!({"messages": [{"role": "system", "content": "x"}]})).contains("Unknown message role"));
        assert!(e(json!({"messages": [{"role": "user", "content": "  "}]})).contains("empty"));
        assert!(e(json!({"messages": [{"role": "user", "content": "a"}, {"role": "assistant", "content": "b"}]})).contains("last message"));
        let huge = "x".repeat(MAX_CONVERSATION_CHARS + 1);
        assert!(e(json!({"messages": [{"role": "user", "content": huge}]})).contains("too long"));
    }

    #[test]
    fn context_goes_before_the_last_user_message_with_a_safe_fence() {
        let r = req(json!({"messages": [{"role": "user", "content": "first"}, {"role": "assistant", "content": "ok"}, {"role": "user", "content": "Explain this"}],
            "context": {"fileName": "C:\\work\\secret\\main.rs", "language": "rust<script>", "selection": "let s = \"```\";"}}));
        let b = body(&cfg(), &r).unwrap();
        assert_eq!(b["messages"][0]["content"], "first");
        let last = b["messages"][2]["content"].as_str().unwrap();
        assert_eq!(last, "[Editor context]\nFile: main.rs\nLanguage: rustscript\nSelected text:\n````rustscript\nlet s = \"```\";\n````\n\nExplain this");
        assert!(!last.contains("secret"));
        let b = body(&cfg(), &req(json!({"messages": [{"role": "user", "content": "q"}], "context": {"fileName": "/home/u/a.py"}}))).unwrap();
        assert_eq!(b["messages"][0]["content"], "[Editor context]\nFile: a.py\n\nq");
        let b = body(&cfg(), &req(json!({"messages": [{"role": "user", "content": "q"}], "context": {"selection": "x"}}))).unwrap();
        assert_eq!(b["messages"][0]["content"], "[Editor context]\nSelected text:\n```\nx\n```\n\nq");
        for empty in [json!({}), json!({"fileName": "/dir/", "language": "!!", "selection": ""})] {
            let b = body(&cfg(), &req(json!({"messages": [{"role": "user", "content": "q"}], "context": empty}))).unwrap();
            assert_eq!(b["messages"][0]["content"], "q");
        }
        let big = "y".repeat(MAX_SELECTION_CHARS + 1);
        let e = body(&cfg(), &req(json!({"messages": [{"role": "user", "content": "q"}], "context": {"selection": big}}))).unwrap_err();
        assert!(e.contains("selection is too large"));
    }

    #[test]
    fn http_errors_are_readable() {
        let body = |t: &str, m: &str| json!({"type": "error", "error": {"type": t, "message": m}, "request_id": "req_1"}).to_string();
        let e = http_error(401, &body("authentication_error", "invalid x-api-key"), None);
        assert_eq!((e.code, e.status), ("auth", Some(401)));
        assert!(e.message.contains("Set API Key"));
        let e = http_error(429, &body("rate_limit_error", "slow down"), Some("17"));
        assert_eq!(e.code, "rate_limit");
        assert!(e.message.contains("17 s"));
        assert!(http_error(429, "", Some("soon")).message.contains("Wait a moment"));
        assert_eq!(http_error(529, &body("overloaded_error", "Overloaded"), None).code, "overloaded");
        assert_eq!(http_error(402, &body("billing_error", "no credit"), None).message, "There is a billing problem with the Anthropic account (402): no credit");
        assert_eq!(http_error(403, &body("permission_error", ""), None).message, "This API key is not allowed to do that (403).");
        assert!(http_error(404, &body("not_found_error", "model: nope"), None).message.contains("ai.model"));
        assert_eq!(http_error(413, "", None).code, "too_large");
        assert_eq!(http_error(400, &body("invalid_request_error", "bad\n  thing"), None).message, "The request was rejected (400): bad thing");
        assert_eq!(http_error(504, "", None).code, "server");
        let e = http_error(500, "<html>oops</html>", None);
        assert_eq!((e.code, e.message.as_str()), ("server", "The Claude API reported an error (500)."));
        let long = "z".repeat(400);
        assert!(http_error(500, &body("api_error", &long), None).message.ends_with("…"));
    }

    #[test]
    fn stream_errors_map_by_type() {
        let e = |t: &str| stream_error(&json!({"type": "error", "error": {"type": t, "message": "m"}}));
        assert_eq!(e("overloaded_error").code, "overloaded");
        assert_eq!(e("overloaded_error").status, None);
        for (t, code) in [("invalid_request_error", "bad_request"), ("authentication_error", "auth"), ("billing_error", "billing"), ("permission_error", "permission"),
            ("not_found_error", "not_found"), ("request_too_large", "too_large"), ("rate_limit_error", "rate_limit"), ("timeout_error", "server"), ("api_error", "server"), ("", "server")] {
            assert_eq!(e(t).code, code, "{t}");
        }
        assert_eq!(no_key().code, "no_key");
    }

    #[test]
    fn stream_events_build_the_reply() {
        let mut r = Reply::default();
        let s = |r: &mut Reply, v: Value| apply(r, &v);
        assert_eq!(s(&mut r, json!({"type": "message_start", "message": {"usage": {"input_tokens": 25, "cache_read_input_tokens": 5, "output_tokens": 1}}})), Step::More);
        assert_eq!(r.usage, Usage { input: 30, output: 1 });
        s(&mut r, json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}));
        s(&mut r, json!({"type": "ping"}));
        s(&mut r, json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": "Hel"}}));
        s(&mut r, json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": "lo"}}));
        s(&mut r, json!({"type": "content_block_delta", "index": 1, "delta": {"type": "thinking_delta", "thinking": "hmm"}}));
        s(&mut r, json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta"}}));
        s(&mut r, json!({"type": "something_new"}));
        assert_eq!(r.pending, "Hello");
        s(&mut r, json!({"type": "message_delta", "delta": {"stop_reason": "end_turn", "stop_sequence": null}, "usage": {"output_tokens": 15}}));
        s(&mut r, json!({"type": "message_delta", "delta": {}}));
        assert_eq!((r.usage.output, r.stop_reason.as_deref()), (15, Some("end_turn")));
        assert_eq!(r.usage.json(), json!({"inputTokens": 30, "outputTokens": 15}));
        assert_eq!(s(&mut r, json!({"type": "message_stop"})), Step::Done);
        match s(&mut r, json!({"type": "error", "error": {"type": "overloaded_error", "message": "Overloaded"}})) {
            Step::Failed(e) => assert_eq!(e.code, "overloaded"),
            other => panic!("{other:?}"),
        }
        let mut r = Reply::default();
        s(&mut r, json!({"type": "message_start", "message": {}}));
        assert_eq!(r.usage, Usage::default());
    }
}
