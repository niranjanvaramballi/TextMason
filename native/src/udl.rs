//! Highlighting by a language description instead of a grammar: keywords, comments, strings and numbers. User-defined
//! languages (the `languages` store) and the built-in languages without a tree-sitter grammar use it.
use crate::syntax::{Span, Token};
use regex::Regex;
use ropey::Rope;
use serde_json::Value;
use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Code,
    /// Tags, attributes and entities (HTML, XML).
    Markup,
}

#[derive(Debug)]
pub struct Udl {
    pub id: String,
    pub name: String,
    pub extensions: Vec<String>,
    pub first_line: Option<Regex>,
    pub kind: Kind,
    pub ignore_case: bool,
    pub words: HashMap<String, Token>,
    /// Longest first.
    pub operators: Vec<String>,
    pub line_comment: Option<String>,
    pub block_comment: Option<(String, String)>,
    pub strings: Vec<String>,
    pub escape: Option<char>,
    pub hex_prefix: Option<String>,
    pub hex_suffix: Option<String>,
    pub bin_prefix: Option<String>,
    pub suffixes: Vec<String>,
    pub folding: Vec<(String, String)>,
    /// ---- the Monarch grammar of a language that an extension brings; it replaces the rules above for colours
    pub monarch: Option<Arc<crate::monarch::Monarch>>,
}

fn list(v: &Value) -> Vec<String> {
    v.as_array().into_iter().flatten().filter_map(Value::as_str).filter(|s| !s.is_empty()).map(String::from).collect()
}
fn pair(v: &Value) -> Option<(String, String)> {
    match list(v).as_slice() {
        [a, b] => Some((a.clone(), b.clone())),
        _ => None,
    }
}

/// What is wrong with a definition; empty when it can be used.
pub fn validate(def: &Value) -> Vec<&'static str> {
    if !def.is_object() {
        return vec!["Definition must be an object"];
    }
    let mut errors = vec![];
    let id = def["id"].as_str().unwrap_or("");
    if !id.starts_with(|c: char| c.is_ascii_alphabetic()) || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') || id.len() < 2 {
        errors.push("id must be an identifier");
    }
    if def["name"].as_str().is_none_or(str::is_empty) {
        errors.push("name is required");
    }
    if !def["blockComment"].is_null() && pair(&def["blockComment"]).is_none() {
        errors.push("blockComment must be [open, close]");
    }
    if def["folding"].as_array().into_iter().flatten().any(|f| pair(f).is_none()) {
        errors.push("folding entries must be [open, close]");
    }
    errors
}

pub fn parse(def: &Value) -> Result<Udl, String> {
    let errors = validate(def);
    if !errors.is_empty() {
        let name = def["name"].as_str().or(def["id"].as_str()).unwrap_or("?");
        return Err(format!("Language \"{name}\": {}", errors.join("; ")));
    }
    let text = |v: &Value| v.as_str().filter(|s| !s.is_empty()).map(String::from);
    let ignore_case = def["caseInsensitive"] == true;
    let mut words = HashMap::new();
    for (group, list_of) in def["keywords"].as_object().into_iter().flatten() {
        let token = match group.as_str() {
            "type" => Token::Type,
            "builtin" => Token::Function,
            "constant" => Token::Constant,
            _ => Token::Keyword,
        };
        for w in list(list_of) {
            words.entry(if ignore_case { w.to_lowercase() } else { w }).or_insert(token);
        }
    }
    let mut operators = list(&def["operators"]);
    operators.sort_by_key(|o| std::cmp::Reverse(o.len()));
    let numbers = &def["numbers"];
    Ok(Udl {
        id: text(&def["id"]).unwrap_or_default(),
        name: text(&def["name"]).unwrap_or_default(),
        extensions: list(&def["extensions"]),
        first_line: def["firstLine"].as_str().and_then(|s| Regex::new(s).ok()),
        kind: Kind::Code,
        ignore_case,
        words,
        operators,
        line_comment: text(&def["lineComment"]),
        block_comment: pair(&def["blockComment"]),
        strings: if def["strings"].is_array() { list(&def["strings"]) } else { vec!["\"".into(), "'".into()] },
        escape: def["escape"].as_str().map_or(Some('\\'), |s| s.chars().next()),
        hex_prefix: text(&numbers["hexPrefix"]),
        hex_suffix: text(&numbers["hexSuffix"]),
        bin_prefix: text(&numbers["binPrefix"]),
        suffixes: list(&numbers["suffixes"]),
        folding: def["folding"].as_array().into_iter().flatten().filter_map(pair).collect(),
        monarch: None,
    })
}

/// What a line starts inside of.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum State {
    #[default]
    Normal,
    Comment,
    /// Index into [`Udl::strings`]; in markup, 0 is `"` and 1 is `'`.
    Str(u8),
    Tag,
    /// ---- what a Monarch grammar left open (crate::monarch)
    Monarch(u32),
}

struct Line<'a> {
    text: &'a str,
    at: usize,
    out: Vec<Span>,
}

impl<'a> Line<'a> {
    fn rest(&self) -> &'a str {
        &self.text[self.at..]
    }
    fn push(&mut self, len: usize, token: Token) {
        let r = self.at..self.at + len;
        self.at = r.end;
        match self.out.last_mut() {
            Some((last, t)) if *t == token && last.end == r.start => last.end = r.end,
            _ if r.is_empty() => {}
            _ => self.out.push((r, token)),
        }
    }
    /// Up to and including `end`, or the rest of the line. True when `end` was there.
    fn until(&mut self, end: &str, token: Token) -> bool {
        let found = self.rest().find(end);
        self.push(found.map_or(self.rest().len(), |i| i + end.len()), token);
        found.is_some()
    }
}

fn count(s: &str, f: impl Fn(char) -> bool) -> usize {
    s.find(|c: char| !f(c)).unwrap_or(s.len())
}

impl Udl {
    /// The highlighted parts of one line, and what the next line starts in.
    pub fn line(&self, text: &str, state: State) -> (Vec<Span>, State) {
        if let Some(m) = &self.monarch {
            let (spans, next) = m.line(text, if let State::Monarch(n) = state { n } else { 0 });
            return (spans, State::Monarch(next));
        }
        let mut l = Line { text, at: 0, out: vec![] };
        let end = if self.kind == Kind::Markup { markup(&mut l, state) } else { self.code(&mut l, state) };
        (l.out, end)
    }

    fn code(&self, l: &mut Line, mut state: State) -> State {
        while l.at < l.text.len() {
            state = match state {
                State::Comment => match &self.block_comment {
                    Some((_, close)) if !l.until(close, Token::Comment) => State::Comment,
                    _ => State::Normal,
                },
                State::Str(i) => self.string(l, i),
                _ => self.token(l),
            };
        }
        state
    }

    fn string(&self, l: &mut Line, i: u8) -> State {
        let Some(quote) = self.strings.get(usize::from(i)) else { return State::Normal };
        let rest = l.rest();
        if rest.starts_with(quote.as_str()) {
            l.push(quote.len(), Token::String);
            return State::Normal;
        }
        if let Some(e) = self.escape.filter(|e| rest.starts_with(*e)) {
            let next = rest[e.len_utf8()..].chars().next().map_or(0, char::len_utf8);
            l.push(e.len_utf8() + next, Token::Escape);
            return State::Str(i);
        }
        let stop = rest.char_indices().skip(1).find(|(k, c)| Some(*c) == self.escape || rest[*k..].starts_with(quote.as_str())).map_or(rest.len(), |(k, _)| k);
        l.push(stop, Token::String);
        State::Str(i)
    }

    fn token(&self, l: &mut Line) -> State {
        let rest = l.rest();
        let starts = |o: &Option<String>| o.as_ref().is_some_and(|s| rest.starts_with(s.as_str()));
        if starts(&self.line_comment) {
            l.push(rest.len(), Token::Comment);
            return State::Normal;
        }
        if let Some((open, _)) = self.block_comment.as_ref().filter(|(o, _)| rest.starts_with(o.as_str())) {
            l.push(open.len(), Token::Comment);
            return State::Comment;
        }
        if let Some(i) = self.strings.iter().position(|q| rest.starts_with(q.as_str())) {
            l.push(self.strings[i].len(), Token::String);
            return State::Str(i as u8);
        }
        if let Some(n) = self.number(rest) {
            l.push(n, Token::Number);
            return State::Normal;
        }
        let c = rest.chars().next().unwrap_or(' ');
        if c.is_alphabetic() || c == '_' || c == '$' {
            let n = count(rest, |c| c.is_alphanumeric() || c == '_' || c == '$');
            let word = &rest[..n];
            let known = if self.ignore_case { self.words.get(&word.to_lowercase()) } else { self.words.get(word) };
            match known {
                Some(t) => l.push(n, *t),
                None => l.at += n,
            }
        } else if let Some(o) = self.operators.iter().find(|o| rest.starts_with(o.as_str())) {
            l.push(o.len(), Token::Operator);
        } else if "{}()[]".contains(c) {
            l.push(1, Token::Punctuation);
        } else {
            l.at += c.len_utf8();
        }
        State::Normal
    }

    fn number(&self, s: &str) -> Option<usize> {
        let suffix = |n: usize| n + self.suffixes.iter().find(|x| s[n..].starts_with(x.as_str())).map_or(0, String::len);
        for (prefix, digit) in [(&self.hex_prefix, 16), (&self.bin_prefix, 2)] {
            if let Some(p) = prefix.as_ref().filter(|p| s.starts_with(p.as_str())) {
                let n = count(&s[p.len()..], |c| c.is_digit(digit) || c == '_');
                if n > 0 {
                    return Some(suffix(p.len() + n));
                }
            }
        }
        let digits = count(s, |c| c.is_ascii_digit());
        if digits == 0 {
            return None;
        }
        if let Some(h) = &self.hex_suffix {
            let n = count(s, |c| c.is_ascii_hexdigit());
            if s[n..].starts_with(h.as_str()) {
                return Some(n + h.len());
            }
        }
        let mut n = digits;
        let more = |from: usize| s.get(from..).map_or(0, |t| count(t, |c| c.is_ascii_digit()));
        if s[n..].starts_with('.') && more(n + 1) > 0 {
            n += 1 + more(n + 1);
        }
        if s[n..].starts_with(['e', 'E']) {
            let sign = usize::from(s[n + 1..].starts_with(['+', '-']));
            if more(n + 1 + sign) > 0 {
                n += 1 + sign + more(n + 1 + sign);
            }
        }
        Some(suffix(n))
    }

    /// Regions between the words of [`Udl::folding`], as (first line, last line), 0-based.
    pub fn folds(&self, rope: &Rope) -> Vec<(usize, usize)> {
        let edge = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric() && c != '_');
        let is_word = |w: &str| w.chars().all(|c| c.is_alphanumeric() || c == '_');
        let find = |line: &str, w: &str| -> Vec<usize> {
            let w = if self.ignore_case && is_word(w) { w.to_lowercase() } else { w.to_string() };
            line.match_indices(w.as_str()).map(|(i, _)| i).filter(|i| !is_word(&w) || (edge(line[..*i].chars().next_back()) && edge(line[i + w.len()..].chars().next()))).collect()
        };
        let (mut out, mut stack) = (vec![], Vec::<(usize, usize)>::new());
        if self.folding.is_empty() {
            return out;
        }
        for (n, raw) in rope.lines().enumerate() {
            let raw = raw.to_string();
            let line = self.line_comment.as_ref().and_then(|c| raw.find(c.as_str())).map_or(raw.as_str(), |i| &raw[..i]);
            let line = if self.ignore_case { line.to_lowercase() } else { line.to_string() };
            let mut events: Vec<(usize, usize, bool)> = vec![];
            for (i, (open, close)) in self.folding.iter().enumerate() {
                events.extend(find(&line, open).into_iter().map(|p| (p, i, true)));
                events.extend(find(&line, close).into_iter().map(|p| (p, i, false)));
            }
            events.sort_by_key(|e| e.0);
            for (_, i, open) in events {
                if open {
                    stack.push((i, n));
                } else if let Some(k) = stack.iter().rposition(|(x, _)| *x == i) {
                    let (_, start) = stack.remove(k);
                    if n > start {
                        out.push((start, n));
                    }
                }
            }
        }
        out.sort_unstable();
        out
    }
}

fn markup(l: &mut Line, mut state: State) -> State {
    while l.at < l.text.len() {
        let rest = l.rest();
        state = match state {
            State::Comment => if l.until("-->", Token::Comment) { State::Normal } else { State::Comment },
            State::Str(q) => if l.until(if q == 0 { "\"" } else { "'" }, Token::String) { State::Tag } else { State::Str(q) },
            State::Tag => {
                let c = rest.chars().next().unwrap_or(' ');
                if let Some(q) = ['"', '\''].iter().position(|x| *x == c) {
                    l.push(1, Token::String);
                    State::Str(q as u8)
                } else if c == '>' || rest.starts_with("/>") || rest.starts_with("?>") {
                    l.push(if c == '>' { 1 } else { 2 }, Token::Punctuation);
                    State::Normal
                } else {
                    let n = count(rest, |c| c.is_alphanumeric() || matches!(c, '-' | '_' | ':' | '.' | '@'));
                    if n > 0 { l.push(n, Token::Attribute) } else { l.at += c.len_utf8() }
                    State::Tag
                }
            }
            // ---- only the grammar itself continues such a line
            State::Monarch(_) => State::Normal,
            State::Normal if rest.starts_with("<!--") => {
                l.push(4, Token::Comment);
                State::Comment
            }
            State::Normal if rest.starts_with('<') => {
                let sign = 1 + usize::from(rest[1..].starts_with(['/', '?', '!']));
                l.push(sign, Token::Punctuation);
                l.push(count(l.rest(), |c| c.is_alphanumeric() || matches!(c, '-' | '_' | ':' | '.')), Token::Tag);
                State::Tag
            }
            State::Normal if rest.starts_with('&') => {
                let n = rest.find(';').filter(|n| rest[1..*n].chars().all(|c| c.is_ascii_alphanumeric() || c == '#')).map_or(1, |n| n + 1);
                if n > 1 { l.push(n, Token::Escape) } else { l.at += 1 }
                State::Normal
            }
            State::Normal => {
                l.at += rest.find(['<', '&']).unwrap_or(rest.len());
                State::Normal
            }
        };
    }
    state
}

/// The highlighting of one document. The state at the start of each line is remembered as far as it was needed.
pub struct LineSyntax {
    pub language: Arc<Udl>,
    states: RefCell<Vec<State>>,
    /// Regions of the whole text, worked out when they are asked for.
    folds: RefCell<Option<Vec<(usize, usize)>>>,
}

impl LineSyntax {
    pub fn new(language: Arc<Udl>) -> Self {
        Self { language, states: RefCell::new(vec![State::Normal]), folds: RefCell::new(None) }
    }

    /// The text changed from this line on.
    pub fn changed(&self, line: usize) {
        self.states.borrow_mut().truncate(line + 1);
        self.folds.replace(None);
    }

    /// The regions the language's own words mark, or `None` when it goes by indentation.
    pub fn folds(&self, rope: &Rope) -> Option<std::cell::Ref<'_, Vec<(usize, usize)>>> {
        if self.language.folding.is_empty() {
            return None;
        }
        if self.folds.borrow().is_none() {
            // the line with the closing word stays in view
            let all = self.language.folds(rope).into_iter().map(|(a, b)| (a, if b - 1 > a { b - 1 } else { b })).collect();
            self.folds.replace(Some(all));
        }
        std::cell::Ref::filter_map(self.folds.borrow(), Option::as_ref).ok()
    }

    fn state_at(&self, rope: &Rope, line: usize) -> State {
        let mut states = self.states.borrow_mut();
        while states.len() <= line {
            let n = states.len() - 1;
            let next = self.language.line(&crate::editor::text::line_text(rope, n), states[n]).1;
            states.push(next);
        }
        states[line]
    }

    /// Spans of a whole line, in bytes from its start.
    pub fn highlight(&self, rope: &Rope, line: usize) -> Vec<Span> {
        self.language.line(&crate::editor::text::line_text(rope, line), self.state_at(rope, line)).0
    }

    /// Is this byte inside a comment or a string?
    pub fn is_literal(&self, rope: &Rope, byte: usize) -> bool {
        let line = rope.byte_to_line(byte.min(rope.len_bytes()));
        let at = byte - rope.line_to_byte(line);
        self.highlight(rope, line).iter().any(|(r, t)| r.contains(&at) && is_literal(*t))
    }
}

pub fn is_literal(t: Token) -> bool {
    matches!(t, Token::Comment | Token::String | Token::Escape)
}

/// The part of `spans` inside `part`, counted from its start.
pub fn clip(spans: &[Span], part: Range<usize>) -> Vec<Span> {
    spans.iter().filter(|(r, _)| r.end > part.start && r.start < part.end).map(|(r, t)| (r.start.max(part.start) - part.start..r.end.min(part.end) - part.start, *t)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample() -> Value {
        json!({
            "id": "textmasonini", "name": "TextMason Sample (INI-like)", "extensions": [".kini"], "caseInsensitive": true, "lineComment": ";", "strings": ["\""],
            "keywords": { "keyword": ["section", "end", "include"], "constant": ["true", "false"] }, "operators": ["="], "numbers": { "hexPrefix": "0x", "suffixes": ["k", "m"] }, "folding": [["section", "end"]],
        })
    }

    fn show(u: &Udl, text: &str, state: State) -> (Vec<(String, Token)>, State) {
        let (s, end) = u.line(text, state);
        (s.into_iter().map(|(r, t)| (text[r].to_string(), t)).collect(), end)
    }
    fn toks(v: &[(&str, Token)]) -> Vec<(String, Token)> {
        v.iter().map(|(s, t)| (s.to_string(), *t)).collect()
    }

    #[test]
    fn definitions_are_checked() {
        assert!(validate(&sample()).is_empty());
        assert_eq!(validate(&json!({ "id": "1x" })).len(), 2);
        assert_eq!(validate(&json!(null)).len(), 1);
        assert_eq!(validate(&json!({ "id": "ok", "name": "N", "blockComment": ["x"], "folding": [["a"]] })).len(), 2);
        assert_eq!(parse(&json!({ "id": "1x", "name": "N" })).unwrap_err(), "Language \"N\": id must be an identifier");
    }

    #[test]
    fn a_line_in_tokens() {
        use Token::*;
        let u = parse(&sample()).unwrap();
        assert_eq!(show(&u, "Section x = 0x1Fk 12m \"a\\\"b\" TRUE ; end", State::Normal).0, toks(&[("Section", Keyword), ("=", Operator), ("0x1Fk", Number), ("12m", Number), ("\"a", String), ("\\\"", Escape), ("b\"", String), ("TRUE", Constant), ("; end", Comment)]));
        let all = json!({ "id": "x2", "name": "X", "keywords": { "keyword": ["If"], "type": ["int"], "builtin": ["print"], "custom": ["zz"] }, "operators": ["=", "=="], "lineComment": "#", "blockComment": ["{-", "-}"], "strings": ["\""], "escape": "", "numbers": { "binPrefix": "0b", "hexSuffix": "h" } });
        let u = parse(&all).unwrap();
        assert_eq!(show(&u, "If if int print zz == 0b01 1Fh 1.5e3 (é)", State::Normal).0, toks(&[("If", Keyword), ("int", Type), ("print", Function), ("zz", Keyword), ("==", Operator), ("0b01", Number), ("1Fh", Number), ("1.5e3", Number), ("(", Punctuation), (")", Punctuation)]));
        assert_eq!(show(&u, "\"a\\\" {- x", State::Normal), (toks(&[("\"a\\\"", String), ("{- x", Comment)]), State::Comment));
        assert_eq!(show(&u, "y -} If", State::Comment), (toks(&[("y -}", Comment), ("If", Keyword)]), State::Normal));
        assert_eq!(show(&u, "\"open", State::Normal).1, State::Str(0));
    }

    #[test]
    fn markup_lines() {
        use Token::*;
        let mut u = parse(&json!({ "id": "xml", "name": "XML" })).unwrap();
        u.kind = Kind::Markup;
        assert_eq!(show(&u, "é<a b=\"1\">x &amp; & y</a><!-- c", State::Normal), (toks(&[("<", Punctuation), ("a", Tag), ("b", Attribute), ("\"1\"", String), (">", Punctuation), ("&amp;", Escape), ("</", Punctuation), ("a", Tag), (">", Punctuation), ("<!-- c", Comment)]), State::Comment));
        assert_eq!(show(&u, "d --><b", State::Comment).1, State::Tag);
        assert_eq!(show(&u, "c='x", State::Tag).1, State::Str(1));
    }

    #[test]
    fn folding_by_words() {
        let u = parse(&sample()).unwrap();
        assert_eq!(u.folds(&Rope::from_str("section a\n x=1\n section b\n  y=2\n end\nEND ; end")), [(0, 5), (2, 4)]);
        let d = parse(&json!({ "id": "x2", "name": "X", "lineComment": "#", "folding": [["If", "End"], ["(", ")"]] })).unwrap();
        assert_eq!(d.folds(&Rope::from_str("If a # If ignored\n (x\n )\nEnd")), [(0, 3), (1, 2)]);
        assert!(d.folds(&Rope::from_str("End\nIfx")).is_empty());
    }

    #[test]
    fn states_follow_edits() {
        let s = LineSyntax::new(Arc::new(parse(&json!({ "id": "x2", "name": "X", "blockComment": ["/*", "*/"] })).unwrap()));
        let rope = Rope::from_str("a /*\nb\nc */ d\n\"x\"");
        assert_eq!(s.highlight(&rope, 1), [(0..1, Token::Comment)]);
        assert_eq!(s.highlight(&rope, 3), [(0..3, Token::String)]);
        assert!(s.is_literal(&rope, 5) && !s.is_literal(&rope, 0));
        let rope = Rope::from_str("a\nb\nc */ d\n\"x\"");
        s.changed(0);
        assert!(s.highlight(&rope, 1).is_empty());
        assert_eq!(clip(&[(0..4, Token::String), (6..9, Token::Number)], 2..7), [(0..2, Token::String), (4..5, Token::Number)]);
    }
}
