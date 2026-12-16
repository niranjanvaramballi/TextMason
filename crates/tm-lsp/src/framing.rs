//! JSON-RPC over stdio framing: `Content-Length: N\r\n\r\n<N bytes of UTF-8 JSON>`.
use serde_json::Value;

pub const MAX_MESSAGE_BYTES: usize = 256 * 1024 * 1024;

/// JSON-RPC message to bytes with a Content-Length header (the length counts UTF-8 bytes, not characters).
pub fn encode_message(msg: &Value) -> Vec<u8> {
    let body = msg.to_string();
    let mut out = format!("Content-Length: {}\r\n\r\n", body.len()).into_bytes();
    out.extend_from_slice(body.as_bytes());
    out
}

#[derive(Debug, PartialEq)]
pub enum Frame {
    Message(Value),
    /// A bad frame was skipped. `fatal` means the stream cannot be trusted any more and the reader has stopped.
    Error { message: String, fatal: bool },
}

/// Incremental decoder for a Content-Length framed stream. Chunks may split or join messages anywhere (also inside a
/// multi-byte character). Never fails: bad headers, bad JSON and non-object bodies become `Frame::Error`.
pub struct MessageReader {
    buf: Vec<u8>,
    max: usize,
    dead: bool,
}

impl Default for MessageReader {
    fn default() -> Self {
        Self::new(MAX_MESSAGE_BYTES)
    }
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

/// The Content-Length of a header block (field name case-insensitive; other fields such as Content-Type are ignored).
/// `Some(None)` means the field is there but its number does not fit in memory.
fn content_length(header: &str) -> Option<Option<usize>> {
    let lower = header.to_ascii_lowercase();
    let mut from = 0;
    while let Some(at) = lower[from..].find("content-length:") {
        let rest = lower[from + at + "content-length:".len()..].trim_start();
        let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
        if !digits.is_empty() {
            return Some(digits.parse::<usize>().ok());
        }
        from += at + 1;
    }
    None
}

impl MessageReader {
    pub fn new(max: usize) -> Self {
        Self { buf: Vec::new(), max, dead: false }
    }

    pub fn feed(&mut self, chunk: &[u8]) -> Vec<Frame> {
        let mut out = Vec::new();
        if self.dead {
            return out;
        }
        self.buf.extend_from_slice(chunk);
        let mut at = 0;
        loop {
            let rest = &self.buf[at..];
            let Some(end) = find_header_end(rest) else { break };
            let header = String::from_utf8_lossy(&rest[..end]);
            let Some(len) = content_length(&header) else {
                out.push(Frame::Error { message: "LSP message header without Content-Length".into(), fatal: false });
                at += end + 4;
                continue;
            };
            let len = match len {
                Some(n) if n <= self.max => n,
                other => {
                    self.dead = true;
                    self.buf = Vec::new();
                    let shown = other.map_or_else(|| "an impossible number of".to_string(), |n| n.to_string());
                    out.push(Frame::Error { message: format!("LSP message of {shown} bytes exceeds the {}-byte limit", self.max), fatal: true });
                    return out;
                }
            };
            let total = end + 4 + len;
            if rest.len() < total {
                break;
            }
            let body = String::from_utf8_lossy(&rest[end + 4..total]);
            match serde_json::from_str::<Value>(&body) {
                Ok(v) if v.is_object() => out.push(Frame::Message(v)),
                Ok(_) => out.push(Frame::Error { message: "LSP message is not an object".into(), fatal: false }),
                Err(e) => out.push(Frame::Error { message: e.to_string(), fatal: false }),
            }
            at += total;
        }
        self.buf.drain(..at);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn frame(v: &Value) -> Vec<u8> {
        encode_message(v)
    }

    fn msgs(frames: Vec<Frame>) -> Vec<Value> {
        frames.into_iter().filter_map(|f| if let Frame::Message(m) = f { Some(m) } else { None }).collect()
    }

    #[test]
    fn encode_counts_utf8_bytes() {
        let msg = json!({"jsonrpc": "2.0", "method": "x", "params": {"t": "héllo 😀 日本"}});
        let out = String::from_utf8(encode_message(&msg)).unwrap();
        let (head, body) = out.split_once("\r\n\r\n").unwrap();
        assert_eq!(head, format!("Content-Length: {}", body.len()));
        assert_ne!(body.len(), body.chars().count());
        assert_eq!(serde_json::from_str::<Value>(body).unwrap(), msg);
    }

    #[test]
    fn partial_chunks_joined_messages_and_split_code_points() {
        let mut all = frame(&json!({"id": 1, "result": "ä😀"}));
        all.extend(frame(&json!({"id": 2, "result": "b"})));
        all.extend(frame(&json!({"id": 3, "result": "日本語"})));
        for size in [1, 2, 3, 5, 7] {
            let mut r = MessageReader::default();
            let mut got = vec![];
            for c in all.chunks(size) {
                got.extend(msgs(r.feed(c)));
            }
            assert_eq!(got.iter().map(|m| m["result"].clone()).collect::<Vec<_>>(), vec![json!("ä😀"), json!("b"), json!("日本語")], "chunk size {size}");
        }
        let mut r = MessageReader::default();
        assert_eq!(msgs(r.feed(&all)).iter().map(|m| m["id"].clone()).collect::<Vec<_>>(), vec![json!(1), json!(2), json!(3)]);
        let got = msgs(r.feed(b"Content-Type: application/vscode-jsonrpc; charset=utf-8\r\ncontent-length: 2\r\n\r\n{}"));
        assert_eq!(got, vec![json!({})]);
    }

    #[test]
    fn bad_header_and_bad_json_are_reported_and_skipped() {
        let mut r = MessageReader::default();
        let mut input = b"X-Foo: 1\r\n\r\nContent-Length: 3\r\n\r\n{{{".to_vec();
        input.extend(frame(&json!({"ok": 1})));
        let frames = r.feed(&input);
        assert_eq!(frames.len(), 3);
        assert_eq!(frames[0], Frame::Error { message: "LSP message header without Content-Length".into(), fatal: false });
        assert!(matches!(&frames[1], Frame::Error { fatal: false, .. }));
        assert_eq!(frames[2], Frame::Message(json!({"ok": 1})));
        // a Content-Length field without digits is not a length
        let frames = r.feed(b"Content-Length: x\r\n\r\n");
        assert!(matches!(&frames[0], Frame::Error { message, .. } if message.contains("Content-Length")));
    }

    #[test]
    fn non_object_bodies_and_invalid_utf8() {
        let mut r = MessageReader::default();
        let mut input = b"Content-Length: 4\r\n\r\nnull".to_vec();
        input.extend(frame(&json!([1])));
        input.extend(b"Content-Length: 10\r\n\r\n{\"a\":\"\xff\xfe\"}");
        let frames = r.feed(&input);
        assert_eq!(frames[0], Frame::Error { message: "LSP message is not an object".into(), fatal: false });
        assert_eq!(frames[1], Frame::Error { message: "LSP message is not an object".into(), fatal: false });
        assert_eq!(frames[2], Frame::Message(json!({"a": "\u{fffd}\u{fffd}"})));
    }

    #[test]
    fn oversized_message_is_fatal_and_stops_the_reader() {
        let mut r = MessageReader::new(10);
        assert!(r.feed(b"Content-Length: 1").is_empty());
        let frames = r.feed(b"1\r\n\r\n");
        assert_eq!(frames.len(), 1);
        match &frames[0] {
            Frame::Error { message, fatal } => assert!(*fatal && message.contains("exceeds the 10-byte limit")),
            f => panic!("{f:?}"),
        }
        assert!(r.feed(&frame(&json!({"a": 1}))).is_empty());
        let mut r = MessageReader::default();
        let frames = r.feed(b"Content-Length: 999999999999999999999999999\r\n\r\n");
        assert!(matches!(&frames[0], Frame::Error { fatal: true, message } if message.contains("impossible")));
        assert_eq!(MAX_MESSAGE_BYTES, 256 * 1024 * 1024);
    }
}
