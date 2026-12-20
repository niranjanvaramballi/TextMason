//! Server-sent events, as the Messages API streams them: `event:` / `data:` lines, a blank line ends an event.
//! Bytes are split into lines before decoding, so a UTF-8 character cut across two network chunks stays intact.

/// One complete event. `data` joins multiple `data:` lines with "\n", as the SSE format specifies.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    pub event: String,
    pub data: String,
}

/// Longest line we keep buffering; a reply stream line is a single small JSON object, so this only stops a
/// misbehaving server from filling memory.
const MAX_LINE: usize = 8 * 1024 * 1024;

#[derive(Default)]
pub struct Parser {
    line: Vec<u8>,
    event: String,
    data: Vec<String>,
}

impl Parser {
    pub fn push(&mut self, bytes: &[u8]) -> Result<Vec<Event>, String> {
        let mut out = Vec::new();
        let mut rest = bytes;
        while let Some(i) = rest.iter().position(|&b| b == b'\n') {
            self.line.extend_from_slice(&rest[..i]);
            rest = &rest[i + 1..];
            let mut line = std::mem::take(&mut self.line);
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            if let Some(ev) = self.feed(&String::from_utf8_lossy(&line)) {
                out.push(ev);
            }
        }
        self.line.extend_from_slice(rest);
        if self.line.len() > MAX_LINE {
            return Err("The reply stream sent a line that is too long".into());
        }
        Ok(out)
    }

    fn feed(&mut self, line: &str) -> Option<Event> {
        if line.is_empty() {
            let event = std::mem::take(&mut self.event);
            if self.data.is_empty() {
                return None;
            }
            return Some(Event { event, data: std::mem::take(&mut self.data).join("\n") });
        }
        if line.starts_with(':') {
            return None;
        }
        let (field, value) = match line.split_once(':') {
            Some((f, v)) => (f, v.strip_prefix(' ').unwrap_or(v)),
            None => (line, ""),
        };
        match field {
            "event" => self.event = value.to_string(),
            "data" => self.data.push(value.to_string()),
            _ => {}
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(chunks: &[&[u8]]) -> Vec<Event> {
        let mut p = Parser::default();
        chunks.iter().flat_map(|c| p.push(c).unwrap()).collect()
    }

    #[test]
    fn parses_events_split_anywhere() {
        let raw = b"event: message_start\ndata: {\"a\":1}\n\nevent: ping\ndata: {\"type\":\"ping\"}\n\n";
        let whole = all(&[raw]);
        assert_eq!(whole.len(), 2);
        assert_eq!(whole[0], Event { event: "message_start".into(), data: "{\"a\":1}".into() });
        for cut in 1..raw.len() {
            assert_eq!(all(&[&raw[..cut], &raw[cut..]]), whole, "cut at {cut}");
        }
        let bytewise: Vec<&[u8]> = raw.chunks(1).collect();
        assert_eq!(all(&bytewise), whole);
    }

    #[test]
    fn keeps_multibyte_characters_cut_between_chunks() {
        let raw = "data: héllo → 世界\n\n".as_bytes();
        for cut in 1..raw.len() {
            let ev = all(&[&raw[..cut], &raw[cut..]]);
            assert_eq!(ev[0].data, "héllo → 世界", "cut at {cut}");
        }
    }

    #[test]
    fn handles_crlf_comments_multiline_data_and_odd_fields() {
        let ev = all(&[b": keep-alive\r\nevent:x\r\ndata:one\r\ndata: two\r\nid: 5\r\ndata\r\n\r\n\n\nevent: lonely\n\n"]);
        assert_eq!(ev, vec![Event { event: "x".into(), data: "one\ntwo\n".into() }]);
    }

    #[test]
    fn unterminated_event_is_not_dispatched() {
        assert!(all(&[b"data: {}\n"]).is_empty());
    }

    #[test]
    fn refuses_endless_lines() {
        let mut p = Parser::default();
        let big = vec![b'a'; MAX_LINE];
        assert!(p.push(&big).is_ok());
        assert!(p.push(b"aa").is_err());
    }
}
