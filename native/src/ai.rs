//! The AI chat's view-model: the transcript, the stream of `ai:event`s, the messages sent to `ai:chat`, and replies
//! parsed from a small Markdown subset into plain data. The API key is never part of this state.
use regex::Regex;
use serde_json::{json, Value};
use std::ops::Range;
use std::sync::LazyLock;

/// What "Include selection" sends along: the file's name (no folders), its language and the selected text.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChatContext {
    pub file_name: String,
    pub language: String,
    pub selection: String,
}

impl ChatContext {
    pub fn to_json(&self) -> Value {
        json!({ "fileName": self.file_name, "language": self.language, "selection": self.selection })
    }

    /// "main.rs · Rust · 12 lines selected"
    pub fn label(&self) -> String {
        let mut parts = vec![];
        parts.extend([&self.file_name, &self.language].into_iter().filter(|s| !s.is_empty()).cloned());
        if !self.selection.is_empty() {
            let lines = self.selection.split('\n').count();
            parts.push(if lines == 1 { format!("{} characters selected", self.selection.chars().count()) } else { format!("{lines} lines selected") });
        }
        parts.join(" · ")
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Turn {
    pub user: bool,
    pub text: String,
    pub context: Option<ChatContext>,
    /// The request this reply belongs to, once `ai:chat` answered.
    pub id: Option<String>,
    pub pending: bool,
    pub cancelled: bool,
    pub error: Option<String>,
    /// The failure is about the API key, so the view offers to set one.
    pub needs_key: bool,
    /// Tokens in, tokens out.
    pub usage: Option<(u64, u64)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Model {
    pub id: String,
    pub name: String,
}

#[derive(Default)]
pub struct AiModel {
    pub turns: Vec<Turn>,
    pub include_selection: bool,
    /// `None` until the credential store was asked.
    pub has_key: Option<bool>,
    pub models: Vec<Model>,
    /// Events that arrived before `ai:chat` returned the id they belong to.
    early: Vec<Value>,
    stop_wanted: bool,
    /// Counts chats, so an answer that arrives after "New Chat" is not mixed into the next one.
    chat: u64,
}

impl AiModel {
    pub fn running(&self) -> bool {
        self.turns.last().is_some_and(|t| t.pending)
    }

    /// Add the question and an empty reply; returns the `ai:chat` argument and the chat it belongs to.
    pub fn begin(&mut self, text: &str, context: Option<ChatContext>) -> Option<(Value, u64)> {
        let text = text.trim();
        if text.is_empty() || self.running() {
            return None;
        }
        self.turns.push(Turn { user: true, text: text.into(), context: context.clone(), ..Turn::default() });
        let mut args = json!({ "messages": api_messages(&self.turns) });
        if let Some(c) = context {
            args["context"] = c.to_json();
        }
        self.turns.push(Turn { pending: true, ..Turn::default() });
        self.early.clear();
        self.stop_wanted = false;
        Some((args, self.chat))
    }

    /// `ai:chat` answered. Returns an id to cancel when Stop (or New Chat) came first.
    pub fn started(&mut self, chat: u64, answer: Result<String, String>) -> Option<String> {
        if chat != self.chat {
            return answer.ok();
        }
        let t = self.turns.last_mut().filter(|t| t.pending)?;
        match answer {
            Err(e) => {
                t.pending = false;
                t.needs_key = e.contains("API key");
                t.error = Some(e);
                None
            }
            Ok(id) => {
                t.id = Some(id.clone());
                for e in std::mem::take(&mut self.early) {
                    self.on_event(&e);
                }
                (self.stop_wanted && self.running()).then_some(id)
            }
        }
    }

    /// An `ai:event`; returns whether anything on screen changed.
    pub fn on_event(&mut self, ev: &Value) -> bool {
        let Some(t) = self.turns.last_mut().filter(|t| t.pending) else { return false };
        if t.id.is_none() {
            self.early.push(ev.clone());
            return false;
        }
        if t.id.as_deref() != ev["id"].as_str() {
            return false;
        }
        match ev["type"].as_str() {
            Some("delta") => t.text.push_str(ev["text"].as_str().unwrap_or("")),
            Some("done") => {
                t.pending = false;
                t.cancelled = ev["cancelled"] == true;
                t.usage = ev["usage"]["inputTokens"].as_u64().zip(ev["usage"]["outputTokens"].as_u64());
            }
            _ => {
                t.pending = false;
                t.error = Some(ev["text"].as_str().unwrap_or("The request failed.").to_string());
                t.needs_key = matches!(ev["code"].as_str(), Some("auth" | "no_key"));
                if t.needs_key {
                    self.has_key = None;
                }
            }
        }
        true
    }

    /// Stop: the id to cancel now, or none when the id is not known yet (then [`Self::started`] returns it).
    pub fn stop(&mut self) -> Option<String> {
        self.stop_wanted = self.running();
        self.turns.last().filter(|t| t.pending).and_then(|t| t.id.clone())
    }

    /// Forget the conversation; returns the id of a request to cancel.
    pub fn new_chat(&mut self) -> Option<String> {
        let id = self.stop();
        self.turns.clear();
        self.early.clear();
        self.chat += 1;
        id
    }

    /// The `ai:models` answer, with the configured model added when the list does not have it.
    pub fn set_models(&mut self, v: &Value, current: &str) {
        self.models = v["models"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|m| {
                let id = m["id"].as_str()?;
                Some(Model { id: id.into(), name: m["name"].as_str().unwrap_or(id).into() })
            })
            .collect();
        if !current.is_empty() && !self.models.iter().any(|m| m.id == current) {
            self.models.insert(0, Model { id: current.into(), name: current.into() });
        }
    }
}

/// The transcript as the API wants it: failed and empty turns left out, neighbours of the same role joined, and the
/// first message from the user.
pub fn api_messages(turns: &[Turn]) -> Vec<Value> {
    let mut out: Vec<(bool, String)> = vec![];
    for t in turns {
        if t.error.is_some() || t.pending || t.text.trim().is_empty() {
            continue;
        }
        match out.last_mut() {
            Some((user, text)) if *user == t.user => {
                text.push_str("\n\n");
                text.push_str(&t.text);
            }
            None if !t.user => {}
            _ => out.push((t.user, t.text.clone())),
        }
    }
    out.into_iter().map(|(user, text)| json!({ "role": if user { "user" } else { "assistant" }, "content": text })).collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    Code,
    Bold,
    Italic,
}

/// Text without its Markdown marks, and which byte ranges are styled.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Rich {
    pub text: String,
    pub styles: Vec<(Range<usize>, Style)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Block {
    Code { lang: String, code: String },
    Heading(Rich),
    /// A list item with its marker ("•" or "3.").
    Item(String, Rich),
    Para(Rich),
}

/// Inline `code`, **bold** and *italic*. Everything else, links included, stays literal text.
pub fn inline(s: &str) -> Rich {
    static RE: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"`([^`\n]+)`|\*\*([^*\n]+)\*\*|\*([^*\s][^*\n]*)\*").ok());
    let mut out = Rich::default();
    let mut at = 0;
    for c in RE.iter().flat_map(|re| re.captures_iter(s)) {
        let Some(all) = c.get(0) else { continue };
        let Some((m, style)) = c.get(1).map(|m| (m, Style::Code)).or_else(|| c.get(2).map(|m| (m, Style::Bold))).or_else(|| c.get(3).map(|m| (m, Style::Italic))) else { continue };
        let word = |ch: Option<char>| ch.is_some_and(|ch| ch.is_alphanumeric() || ch == '_' || ch == '*');
        // `a*b*c` is arithmetic, not emphasis
        if style == Style::Italic && (word(s[..all.start()].chars().next_back()) || word(s[all.end()..].chars().next())) {
            continue;
        }
        out.text.push_str(&s[at..all.start()]);
        let start = out.text.len();
        out.text.push_str(m.as_str());
        out.styles.push((start..out.text.len(), style));
        at = all.end();
    }
    out.text.push_str(&s[at..]);
    out
}

fn fence(line: &str) -> Option<(char, usize, &str)> {
    let t = line.trim_start_matches(' ');
    let mark = t.chars().next().filter(|c| *c == '`' || *c == '~')?;
    let n = t.chars().take_while(|c| *c == mark).count();
    (line.len() - t.len() <= 3 && n >= 3).then(|| (mark, n, t[n..].trim()))
}

fn list_item(line: &str) -> Option<(String, &str)> {
    let t = line.trim_start();
    if let Some(rest) = ["- ", "* ", "+ "].iter().find_map(|m| t.strip_prefix(m)) {
        return Some(("•".into(), rest.trim_start()));
    }
    let digits = t.chars().take_while(char::is_ascii_digit).count();
    let rest = t[digits..].strip_prefix(['.', ')'])?.strip_prefix(' ')?;
    (1..=9).contains(&digits).then(|| (format!("{}.", &t[..digits]), rest.trim_start()))
}

/// Split a reply into blocks. A code fence that is still open (streaming) runs to the end.
pub fn blocks(text: &str) -> Vec<Block> {
    fn flush(para: &mut Vec<&str>, out: &mut Vec<Block>) {
        if !para.is_empty() {
            out.push(Block::Para(inline(&para.join("\n"))));
            para.clear();
        }
    }
    let text = text.replace("\r\n", "\n");
    let mut lines = text.split('\n');
    let mut out = vec![];
    let mut para: Vec<&str> = vec![];
    while let Some(line) = lines.next() {
        if let Some((mark, n, info)) = fence(line).filter(|(mark, _, info)| *mark == '~' || !info.contains('`')) {
            flush(&mut para, &mut out);
            let code: Vec<&str> = lines.by_ref().take_while(|l| fence(l).is_none_or(|(m, k, rest)| m != mark || k < n || !rest.is_empty())).collect();
            out.push(Block::Code { lang: info.split_whitespace().next().unwrap_or("").into(), code: code.join("\n") });
            continue;
        }
        let hashes = line.chars().take_while(|c| *c == '#').count();
        if (1..=6).contains(&hashes) && line[hashes..].starts_with(' ') {
            flush(&mut para, &mut out);
            out.push(Block::Heading(inline(line[hashes..].trim().trim_end_matches('#').trim_end())));
        } else if let Some((marker, rest)) = list_item(line) {
            flush(&mut para, &mut out);
            out.push(Block::Item(marker, inline(rest)));
        } else if line.trim().is_empty() {
            flush(&mut para, &mut out);
        } else {
            para.push(line);
        }
    }
    flush(&mut para, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn delta(id: &str, t: &str) -> Value {
        json!({ "id": id, "type": "delta", "text": t })
    }

    #[test]
    fn a_question_streams_to_an_answer() {
        let mut m = AiModel { has_key: Some(true), ..Default::default() };
        assert!(m.begin("  ", None).is_none());
        let ctx = ChatContext { file_name: "a.rs".into(), language: "Rust".into(), selection: "x\ny".into() };
        assert_eq!(ctx.label(), "a.rs · Rust · 2 lines selected");
        let (args, chat) = m.begin(" hi ", Some(ctx)).unwrap();
        assert_eq!(args, json!({ "messages": [{ "role": "user", "content": "hi" }], "context": { "fileName": "a.rs", "language": "Rust", "selection": "x\ny" } }));
        assert!(m.begin("again", None).is_none(), "one request at a time");
        // events can overtake the answer that carries their id
        assert!(!m.on_event(&delta("ai-1", "Hel")));
        assert_eq!(m.started(chat, Ok("ai-1".into())), None);
        assert!(m.on_event(&delta("ai-1", "lo")));
        assert!(!m.on_event(&delta("ai-9", "other")));
        assert!(m.on_event(&json!({ "id": "ai-1", "type": "done", "usage": { "inputTokens": 3, "outputTokens": 5 } })));
        let t = &m.turns[1];
        assert_eq!((t.text.as_str(), t.usage, t.pending, t.cancelled), ("Hello", Some((3, 5)), false, false));
        assert!(!m.on_event(&delta("ai-1", "late")));
        let (args, _) = m.begin("more", None).unwrap();
        assert_eq!(args["messages"].as_array().unwrap().len(), 3);
    }

    #[test]
    fn stop_works_before_and_after_the_id_is_known() {
        let mut m = AiModel::default();
        assert_eq!(m.stop(), None);
        let (_, chat) = m.begin("q", None).unwrap();
        assert_eq!(m.stop(), None);
        assert_eq!(m.started(chat, Ok("ai-2".into())).as_deref(), Some("ai-2"));
        assert_eq!(m.stop().as_deref(), Some("ai-2"));
        m.on_event(&json!({ "id": "ai-2", "type": "done", "cancelled": true }));
        assert!(m.turns[1].cancelled && !m.running());
        let (_, old) = m.begin("q2", None).unwrap();
        assert_eq!(m.new_chat(), None);
        assert!(m.turns.is_empty());
        m.begin("q3", None).unwrap();
        assert_eq!(m.started(old, Ok("ai-3".into())).as_deref(), Some("ai-3"), "the abandoned request is cancelled");
        assert!(m.running() && m.turns[1].id.is_none());
    }

    #[test]
    fn failures_say_whether_the_key_is_the_problem() {
        let mut m = AiModel { has_key: Some(true), ..Default::default() };
        let (_, chat) = m.begin("q", None).unwrap();
        m.started(chat, Err("Set your API key first".into()));
        assert!(m.turns[1].needs_key && !m.running());
        let (args, chat) = m.begin("q", None).unwrap();
        assert_eq!(args["messages"], json!([{ "role": "user", "content": "q\n\nq" }]), "the failed turn is left out");
        m.started(chat, Ok("ai-1".into()));
        m.on_event(&json!({ "id": "ai-1", "type": "error", "text": "rejected", "code": "auth" }));
        assert_eq!((m.turns[3].error.as_deref(), m.turns[3].needs_key, m.has_key), (Some("rejected"), true, None));
        assert!(api_messages(&[Turn { text: "stray".into(), ..Turn::default() }]).is_empty());
    }

    #[test]
    fn the_configured_model_is_always_offered() {
        let mut m = AiModel::default();
        let v = json!({ "models": [{ "id": "a", "name": "A" }, { "id": "b" }, {}] });
        m.set_models(&v, "custom");
        assert_eq!(m.models.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), ["custom", "A", "b"]);
        m.set_models(&v, "a");
        assert_eq!(m.models.len(), 2);
    }

    #[test]
    fn markdown_blocks() {
        let b = blocks("# Title #\nUse `x` and **y**:\n\n- one\n* two\n2. three\n\n```rust\nfn a() {}\n\n```\nend\n~~~\nopen");
        assert_eq!(b[0], Block::Heading(inline("Title")));
        assert_eq!(b[1], Block::Para(Rich { text: "Use x and y:".into(), styles: vec![(4..5, Style::Code), (10..11, Style::Bold)] }));
        assert_eq!(b[2..5], [Block::Item("•".into(), inline("one")), Block::Item("•".into(), inline("two")), Block::Item("2.".into(), inline("three"))]);
        assert_eq!(b[5], Block::Code { lang: "rust".into(), code: "fn a() {}\n".into() });
        assert_eq!(b[6], Block::Para(inline("end")));
        assert_eq!(b[7], Block::Code { lang: String::new(), code: "open".into() });
        assert!(blocks("").is_empty());
        assert_eq!(blocks("#hash\n1.5 is a number").len(), 1);
    }

    #[test]
    fn inline_marks() {
        assert_eq!(inline("a*b*c").text, "a*b*c");
        assert_eq!(inline("an *it* word").styles, [(3..5, Style::Italic)]);
        assert_eq!(inline("é `ü` [l](u)"), Rich { text: "é ü [l](u)".into(), styles: vec![(3..5, Style::Code)] });
    }
}
