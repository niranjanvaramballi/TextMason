//! DAP wire format: `Content-Length: N\r\n\r\n` followed by N bytes of UTF-8 JSON.
use serde_json::Value;

pub const MAX_HEADER: usize = 64 * 1024;
pub const MAX_MESSAGE: usize = 256 * 1024 * 1024;

pub fn encode_message(msg: &Value) -> Vec<u8> {
    let body = serde_json::to_vec(msg).unwrap_or_default();
    let mut out = format!("Content-Length: {}\r\n\r\n", body.len()).into_bytes();
    out.extend_from_slice(&body);
    out
}

/// What one chunk of input produced: complete messages (objects only) and problems that were skipped.
#[derive(Debug, Default, PartialEq)]
pub struct Pushed {
    pub messages: Vec<Value>,
    pub errors: Vec<String>,
}

/// Incremental reader. Content-Length counts bytes, so a message may be split anywhere, even inside a multi-byte character.
#[derive(Default)]
pub struct MessageReader {
    buf: Vec<u8>,
    need: Option<usize>,
}

fn content_length(header: &str) -> Option<&str> {
    // ASCII lowercasing keeps byte offsets, so the index is valid in the original header
    let at = header.to_ascii_lowercase().find("content-length:")? + "content-length:".len();
    let rest = header[at..].trim_start();
    let digits = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    (digits > 0).then(|| &rest[..digits])
}

impl MessageReader {
    pub fn new() -> Self {
        Self::default()
    }

    fn reset(&mut self, pushed: &mut Pushed, message: String) {
        self.buf.clear();
        self.need = None;
        pushed.errors.push(message);
    }

    pub fn push(&mut self, chunk: &[u8]) -> Pushed {
        self.buf.extend_from_slice(chunk);
        let mut pushed = Pushed::default();
        let mut pos = 0;
        loop {
            if self.need.is_none() {
                if pos >= self.buf.len() {
                    break;
                }
                let window = &self.buf[pos..self.buf.len().min(pos + MAX_HEADER)];
                let Some(end) = window.windows(4).position(|w| w == b"\r\n\r\n") else {
                    if self.buf.len() - pos >= MAX_HEADER {
                        pos = 0;
                        self.reset(&mut pushed, "DAP header too long".into());
                    }
                    break;
                };
                let header = String::from_utf8_lossy(&window[..end]).into_owned();
                pos += end + 4;
                let Some(digits) = content_length(&header) else {
                    pushed.errors.push(format!("DAP header without Content-Length: {}", header.chars().take(200).collect::<String>()));
                    continue;
                };
                match digits.parse::<usize>() {
                    Ok(n) if n <= MAX_MESSAGE => self.need = Some(n),
                    _ => {
                        pos = 0;
                        self.reset(&mut pushed, format!("DAP message too large ({digits} bytes)"));
                        break;
                    }
                }
            }
            let need = self.need.unwrap_or(0);
            if self.buf.len() - pos < need {
                break;
            }
            let text = String::from_utf8_lossy(&self.buf[pos..pos + need]).into_owned();
            pos += need;
            self.need = None;
            match serde_json::from_str::<Value>(&text) {
                Ok(v) if v.is_object() => pushed.messages.push(v),
                Ok(_) => pushed.errors.push("DAP message is not an object".into()),
                Err(e) => pushed.errors.push(format!("Invalid DAP message: {e}")),
            }
        }
        self.buf.drain(..pos);
        pushed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn seqs(p: &Pushed) -> Vec<i64> {
        p.messages.iter().filter_map(|m| m["seq"].as_i64()).collect()
    }

    #[test]
    fn content_length_counts_bytes_and_messages_survive_any_split() {
        let a = encode_message(&json!({"seq": 1, "type": "event", "body": {"output": "héllo ✓"}}));
        let b = encode_message(&json!({"seq": 2}));
        let head = String::from_utf8_lossy(&a).split("\r\n\r\n").next().unwrap().to_string();
        let body_len = a.len() - head.len() - 4;
        assert_eq!(head, format!("Content-Length: {body_len}"));
        let all: Vec<u8> = a.iter().chain(&b).copied().collect();
        let mut r = MessageReader::new();
        let mut out = vec![];
        for piece in all.chunks(7) {
            out.extend(r.push(piece).messages);
        }
        assert_eq!(out.iter().map(|m| m["seq"].as_i64().unwrap()).collect::<Vec<_>>(), [1, 2]);
        assert_eq!(out[0]["body"]["output"], "héllo ✓");
        assert_eq!(seqs(&r.push(&all)), [1, 2]);
        let big = encode_message(&json!({"seq": 3, "body": "x".repeat(200_000)}));
        let mut r = MessageReader::new();
        let got: Vec<Value> = big.chunks(1000).flat_map(|c| r.push(c).messages).collect();
        assert_eq!(got[0]["body"].as_str().unwrap().len(), 200_000);
    }

    #[test]
    fn headers_without_length_and_invalid_json_are_reported_and_skipped() {
        let mut input = b"X-Other: 1\r\n\r\n".to_vec();
        input.extend_from_slice(b"Content-Length: 3\r\ncontent-type: x\r\n\r\n{x}");
        input.extend(encode_message(&json!({"seq": 9})));
        let p = MessageReader::new().push(&input);
        assert_eq!(p.messages, [json!({"seq": 9})]);
        assert_eq!(p.errors.len(), 2);
        assert!(p.errors[0].contains("without Content-Length"));
        assert!(p.errors[1].contains("Invalid DAP message"));
        assert_eq!(MessageReader::new().push(b"Content-Length: 10\r\n\r\n{\"a\"").messages.len(), 0);
        assert_eq!(MessageReader::new().push(b"X: 1\r\n\r\n").errors.len(), 1);
        assert_eq!(MessageReader::new().push(b"Content-Length: abc\r\n\r\n").errors.len(), 1);
    }

    #[test]
    fn non_objects_and_oversized_input_are_rejected_and_the_reader_recovers() {
        let mut r = MessageReader::new();
        let mut input = vec![];
        for v in [json!(null), json!([1]), json!(5), json!({"seq": 1})] {
            input.extend(encode_message(&v));
        }
        let p = r.push(&input);
        assert_eq!(seqs(&p), [1]);
        assert_eq!(p.errors.iter().filter(|e| e.contains("not an object")).count(), 3);
        let p = r.push(format!("Content-Length: {}\r\n\r\n", MAX_MESSAGE + 1).as_bytes());
        assert!(p.errors[0].contains("too large"));
        let p = r.push(format!("Content-Length: {}\r\n\r\n", "9".repeat(40)).as_bytes());
        assert!(p.errors[0].contains("too large"));
        let p = r.push(&vec![b'A'; MAX_HEADER]);
        assert!(p.errors[0].contains("header too long"));
        assert_eq!(seqs(&r.push(&encode_message(&json!({"seq": 2})))), [2]);
    }

    #[test]
    fn header_name_is_case_insensitive_and_whitespace_tolerant() {
        let mut input = b"content-length:   2\r\n\r\n{}".to_vec();
        input.extend(b"Content-Length:2\r\n\r\n[]");
        let p = MessageReader::new().push(&input);
        assert_eq!(p.messages, [json!({})]);
        assert_eq!(p.errors, ["DAP message is not an object"]);
    }
}
