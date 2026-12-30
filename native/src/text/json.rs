//! JSON for the text commands. Members keep their order, numbers and strings their exact spelling, so formatting never
//! changes the data.

#[derive(Clone, Debug, PartialEq)]
pub enum Json {
    /// A number, `true`, `false`, `null`, or a string with its quotes, as written.
    Raw(String),
    List(Vec<Json>),
    /// Keys are decoded; the first text is the key as written.
    Map(Vec<(String, String, Json)>),
}

/// Values nested deeper than this are refused rather than overflowing the stack.
const MAX_DEPTH: usize = 500;

/// serde_json's explanation without the position it adds.
pub fn reason(e: &serde_json::Error) -> String {
    let s = e.to_string();
    s.rfind(" at line ").map_or(s.clone(), |i| s[..i].to_string())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    pub message: String,
    /// Byte offset of the first character that is wrong.
    pub at: usize,
}

impl Problem {
    /// 1-based line and column (in characters).
    pub fn line_col(&self, text: &str) -> (usize, usize) {
        line_col(text, self.at)
    }
}

pub(super) fn line_col(text: &str, at: usize) -> (usize, usize) {
    let before = &text[..at.min(text.len())];
    let lines = super::split_lines(before).0;
    (lines.len(), lines.last().map_or(0, |l| l.chars().count()) + 1)
}

struct Reader<'a> {
    text: &'a str,
    at: usize,
}

type Read<T> = Result<T, Problem>;

impl<'a> Reader<'a> {
    fn fail<T>(&self, message: &str) -> Read<T> {
        Err(Problem { message: if self.at >= self.text.len() { "Unexpected end of the text".into() } else { message.into() }, at: self.at.min(self.text.len()) })
    }
    fn peek(&self) -> Option<u8> {
        self.text.as_bytes().get(self.at).copied()
    }
    fn blanks(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.at += 1;
        }
    }

    fn string(&mut self) -> Read<String> {
        let start = self.at;
        self.at += 1;
        loop {
            match self.peek() {
                None => return self.fail("Unterminated string"),
                Some(b'"') => break,
                Some(b'\\') => {
                    self.at += 1;
                    match self.peek() {
                        Some(b'u') => {
                            if !self.text.get(self.at + 1..self.at + 5).is_some_and(|h| h.bytes().all(|b| b.is_ascii_hexdigit())) {
                                return self.fail("Bad Unicode escape");
                            }
                            self.at += 5;
                        }
                        Some(b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't') => self.at += 1,
                        _ => return self.fail("Bad escaped character"),
                    }
                }
                Some(c) if c < 0x20 => return self.fail("Line breaks and control characters must be escaped in a string"),
                Some(_) => self.at += 1,
            }
        }
        self.at += 1;
        Ok(self.text[start..self.at].to_string())
    }

    fn number(&mut self) -> Read<String> {
        let b = self.text.as_bytes();
        let digits = |mut i: usize| {
            while b.get(i).is_some_and(u8::is_ascii_digit) {
                i += 1;
            }
            i
        };
        let first = self.at + usize::from(self.peek() == Some(b'-'));
        let mut end = if b.get(first) == Some(&b'0') { first + 1 } else { digits(first) };
        if end == first {
            return self.fail("Unexpected character");
        }
        if b.get(end) == Some(&b'.') && digits(end + 1) > end + 1 {
            end = digits(end + 1);
        }
        if matches!(b.get(end), Some(b'e' | b'E')) {
            let from = end + 1 + usize::from(matches!(b.get(end + 1), Some(b'+' | b'-')));
            if digits(from) > from {
                end = digits(from);
            }
        }
        let n = self.text[self.at..end].to_string();
        self.at = end;
        Ok(n)
    }

    /// After a member or an item: true when another one follows, false at the closing bracket.
    fn more(&mut self, close: u8) -> Read<bool> {
        self.blanks();
        match self.peek() {
            Some(b',') => {
                self.at += 1;
                self.blanks();
                Ok(true)
            }
            Some(c) if c == close => {
                self.at += 1;
                Ok(false)
            }
            _ => self.fail(if close == b'}' { "Expected \",\" or \"}\"" } else { "Expected \",\" or \"]\"" }),
        }
    }

    fn value(&mut self, depth: usize) -> Read<Json> {
        self.blanks();
        if depth > MAX_DEPTH {
            return self.fail("The JSON is nested too deeply (more than 500 levels)");
        }
        let c = self.peek();
        match c {
            Some(b'{' | b'[') => {
                self.at += 1;
                self.blanks();
                let (is_map, close) = if c == Some(b'{') { (true, b'}') } else { (false, b']') };
                let (mut map, mut list) = (vec![], vec![]);
                let mut go_on = self.peek() != Some(close);
                self.at += usize::from(!go_on);
                while go_on {
                    if is_map {
                        if self.peek() != Some(b'"') {
                            return self.fail("Expected a property name in double quotes");
                        }
                        let raw = self.string()?;
                        self.blanks();
                        if self.peek() != Some(b':') {
                            return self.fail("Expected \":\" after the property name");
                        }
                        self.at += 1;
                        let v = self.value(depth + 1)?;
                        map.push((raw.clone(), decode(&raw), v));
                    } else {
                        list.push(self.value(depth + 1)?);
                    }
                    go_on = self.more(close)?;
                }
                Ok(if is_map { Json::Map(map) } else { Json::List(list) })
            }
            Some(b'"') => Ok(Json::Raw(self.string()?)),
            _ => {
                if let Some(w) = ["true", "false", "null"].into_iter().find(|w| self.text[self.at..].starts_with(w)) {
                    self.at += w.len();
                    return Ok(Json::Raw(w.into()));
                }
                Ok(Json::Raw(self.number()?))
            }
        }
    }
}

/// The text a JSON string stands for (an unpaired surrogate escape becomes a replacement character).
fn decode(raw: &str) -> String {
    serde_json::from_str(raw).unwrap_or_else(|_| raw.trim_matches('"').to_string())
}

pub fn parse(text: &str) -> Read<Json> {
    let mut r = Reader { text, at: 0 };
    let v = r.value(0)?;
    r.blanks();
    if r.at < text.len() {
        return r.fail("Unexpected text after the value");
    }
    Ok(v)
}

impl Json {
    pub fn string(s: &str) -> Self {
        Json::Raw(serde_json::Value::from(s).to_string())
    }

    pub fn entry(key: &str, v: Json) -> (String, String, Json) {
        (serde_json::Value::from(key).to_string(), key.to_string(), v)
    }

    /// What a scalar looks like as text: strings without quotes and escapes, `null` as nothing.
    pub fn plain(&self) -> String {
        match self {
            Json::Raw(r) if r == "null" => String::new(),
            Json::Raw(r) if r.starts_with('"') => decode(r),
            Json::Raw(r) => r.clone(),
            other => other.print(0),
        }
    }

    /// `indent` spaces per level, or everything on one line for 0.
    pub fn print(&self, indent: usize) -> String {
        let mut out = String::new();
        self.write(indent, 0, &mut out);
        out
    }

    fn write(&self, indent: usize, depth: usize, out: &mut String) {
        let new_line = |out: &mut String, depth: usize| {
            if indent > 0 {
                out.push('\n');
                out.extend(std::iter::repeat_n(' ', indent * depth));
            }
        };
        let (open, close, n) = match self {
            Json::Raw(r) => return out.push_str(r),
            Json::List(l) => ('[', ']', l.len()),
            Json::Map(m) => ('{', '}', m.len()),
        };
        out.push(open);
        for i in 0..n {
            if i > 0 {
                out.push(',');
            }
            new_line(out, depth + 1);
            match self {
                Json::Map(m) => {
                    out.push_str(&m[i].0);
                    out.push_str(if indent > 0 { ": " } else { ":" });
                    m[i].2.write(indent, depth + 1, out);
                }
                Json::List(l) => l[i].write(indent, depth + 1, out),
                Json::Raw(_) => {}
            }
        }
        if n > 0 {
            new_line(out, depth);
        }
        out.push(close);
    }
}

fn explained(text: &str, p: Problem) -> String {
    let (line, col) = p.line_col(text);
    format!("{} (line {line}, column {col})", p.message)
}

pub fn pretty(text: &str, indent: usize) -> Result<String, String> {
    parse(text).map(|v| v.print(indent.max(1))).map_err(|p| explained(text, p))
}

pub fn minify(text: &str) -> Result<String, String> {
    parse(text).map(|v| v.print(0)).map_err(|p| explained(text, p))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formatting_keeps_order_and_spelling() {
        assert_eq!(pretty(r#"{"a":[1,2]}"#, 2).unwrap(), "{\n  \"a\": [\n    1,\n    2\n  ]\n}");
        assert_eq!(minify("{ \"a\" : [ 1 ] }").unwrap(), r#"{"a":[1]}"#);
        assert_eq!(minify(r#"{"z": 1.0, "2": 12345678901234567890, "a": "\u0041", "e": {}, "l": [ ] }"#).unwrap(), r#"{"z":1.0,"2":12345678901234567890,"a":"\u0041","e":{},"l":[]}"#);
        assert_eq!(pretty("[]", 2).unwrap(), "[]");
        assert_eq!(pretty("[1,]", 2).unwrap_err(), "Unexpected character (line 1, column 4)");
    }

    #[test]
    fn errors_name_the_place() {
        let at = |t: &str| parse(t).unwrap_err().at;
        assert_eq!([at(r#"{"a":1,}"#), at("[1,2"), at(r#"{"a" 1}"#), at(r#"{"a":"x\q"}"#), at("[1] 2"), at(r#"{"a":01}"#), at(r#"{"a":[true,nul]}"#)], [7, 4, 5, 8, 4, 6, 11]);
        let p = parse("{\n  \"a\": 1,\n}").unwrap_err();
        assert_eq!(p.line_col("{\n  \"a\": 1,\n}"), (3, 1));
        assert!(parse("[").is_err() && parse("").is_err() && parse("\"a\nb\"").is_err() && parse("\"\\u12\"").is_err() && parse("-").is_err());
        assert!(parse(&"[".repeat(5000)).unwrap_err().message.contains("too deeply"));
        assert!(parse(" [1.5e-3, -0, 1E5, null] ").is_ok());
    }
}
