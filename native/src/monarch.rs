//! Highlighting with Monarch grammars, the JSON format extensions bring: states with regular expressions that name a
//! token and move between states. Lines are coloured one by one; what a line leaves open is a stack of states.
use crate::syntax::{Span, Token};
use fancy_regex::{Captures, Regex};
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::sync::Mutex;

/// Rules tried per line at most, so that a grammar that goes round in circles cannot hang the editor.
const MAX_STEPS: usize = 20_000;
const MAX_STACK: usize = 100;

#[derive(Debug)]
enum Action {
    /// One token for the whole match.
    Token(Step),
    /// One per group.
    Groups(Vec<Action>),
    /// The first guard that holds decides.
    Cases(Vec<(Guard, Action)>),
}

#[derive(Debug, Default)]
struct Step {
    token: String,
    next: Option<String>,
    switch: Option<String>,
    rematch: bool,
}

#[derive(Debug)]
enum Guard {
    Default,
    /// End of the line.
    Eos,
    Words(Vec<String>),
    Matches(Regex),
}

#[derive(Debug)]
struct Rule {
    regex: Regex,
    /// The pattern started with `^`.
    line_start: bool,
    action: Action,
}

#[derive(Debug)]
pub struct Monarch {
    states: HashMap<String, Vec<Rule>>,
    start: String,
    default_token: String,
    ignore_case: bool,
    /// Every stack of states a line ended in; a line's state is an index into it.
    stacks: Mutex<Vec<Vec<String>>>,
}

pub fn token(name: &str) -> Option<Token> {
    let mut parts = name.split('.');
    let first = parts.next().unwrap_or("");
    let rest: Vec<&str> = parts.collect();
    Some(match first {
        "comment" => Token::Comment,
        "string" if rest.contains(&"escape") => Token::Escape,
        "string" if rest.contains(&"key") => Token::Property,
        "string" | "regexp" => Token::String,
        "number" => Token::Number,
        "keyword" | "metatag" => Token::Keyword,
        "type" | "namespace" | "class" => Token::Type,
        "constant" => Token::Constant,
        "attribute" => Token::Attribute,
        "annotation" => Token::Attribute,
        "tag" => Token::Tag,
        "key" | "variable" | "property" => Token::Property,
        "function" | "predefined" => Token::Function,
        "operator" | "operators" => Token::Operator,
        "delimiter" | "punctuation" => Token::Punctuation,
        "markup" | "heading" => Token::Heading,
        "link" => Token::Link,
        _ => return None,
    })
}

/// `@name` in a pattern stands for the grammar's own pattern of that name.
fn expand(pattern: &str, def: &Map<String, Value>, depth: usize) -> Result<String, String> {
    let mut out = String::new();
    let mut rest = pattern;
    while let Some(i) = rest.find('@') {
        out.push_str(&rest[..i]);
        rest = &rest[i + 1..];
        let n = rest.find(|c: char| !c.is_alphanumeric() && c != '_').unwrap_or(rest.len());
        match def.get(&rest[..n]).and_then(Value::as_str) {
            Some(_) if depth > 10 => return Err(format!("@{} refers to itself", &rest[..n])),
            Some(p) => out.push_str(&format!("(?:{})", expand(p, def, depth + 1)?)),
            None => {
                out.push('@');
                out.push_str(&rest[..n]);
            }
        }
        rest = &rest[n..];
    }
    out.push_str(rest);
    Ok(out)
}

/// JavaScript allows `[` inside a character class and `/` escapes; Rust's engine wants the bracket escaped.
fn to_rust(pattern: &str) -> String {
    let mut out = String::new();
    let mut class = false;
    let mut chars = pattern.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some('/') => out.push('/'),
                Some(e) => {
                    out.push('\\');
                    out.push(e);
                }
                None => out.push_str("\\\\"),
            },
            '[' if class => out.push_str("\\["),
            '[' => {
                class = true;
                out.push('[');
                // `[^]...]` and `[]...]` do not exist in JavaScript the way they do here
                if chars.peek() == Some(&'^') {
                    out.extend(chars.next());
                }
            }
            ']' => {
                class = false;
                out.push(']');
            }
            '&' | '~' if class => {
                // `&&` and `~~` are set operations in Rust's classes
                out.push('\\');
                out.push(c);
            }
            c => out.push(c),
        }
    }
    out
}

fn compile(pattern: &str, def: &Map<String, Value>, ignore_case: bool) -> Result<(Regex, bool), String> {
    let p = expand(pattern, def, 0)?;
    let line_start = p.starts_with('^');
    let body = to_rust(p.strip_prefix('^').unwrap_or(&p));
    // tried only where the tokenizer stands
    let full = format!("{}\\G(?:{body})", if ignore_case { "(?i)" } else { "" });
    Regex::new(&full).map(|r| (r, line_start)).map_err(|e| format!("{pattern}: {e}"))
}

fn action(v: &Value, next: Option<&str>, def: &Map<String, Value>, ignore_case: bool) -> Result<Action, String> {
    match v {
        Value::String(t) => Ok(Action::Token(Step { token: t.clone(), next: next.map(String::from), ..Step::default() })),
        Value::Array(a) => Ok(Action::Groups(a.iter().map(|x| action(x, None, def, ignore_case)).collect::<Result<_, _>>()?)),
        Value::Object(o) => {
            if let Some(cases) = o.get("cases").and_then(Value::as_object) {
                let mut out = vec![];
                // the JSON object is sorted; `@default` matches everything and has to come last
                let (last, first): (Vec<_>, Vec<_>) = cases.iter().partition(|(k, _)| *k == "@default");
                for (k, x) in first.into_iter().chain(last) {
                    let guard = match k.as_str() {
                        "@default" => Guard::Default,
                        "@eos" => Guard::Eos,
                        k => match k.strip_prefix('@').and_then(|n| def.get(n)) {
                            Some(Value::Array(w)) => Guard::Words(w.iter().filter_map(Value::as_str).map(|w| if ignore_case { w.to_lowercase() } else { w.to_string() }).collect()),
                            _ => Guard::Matches(Regex::new(&format!("^(?:{})$", to_rust(&expand(k.trim_start_matches('~'), def, 0)?))).map_err(|e| format!("{k}: {e}"))?),
                        },
                    };
                    out.push((guard, action(x, next, def, ignore_case)?));
                }
                return Ok(Action::Cases(out));
            }
            let text = |k: &str| o.get(k).and_then(Value::as_str).map(String::from);
            let token = text("token").unwrap_or_default();
            Ok(Action::Token(Step { rematch: token == "@rematch", token, next: text("next").or(next.map(String::from)), switch: text("switchTo") }))
        }
        _ => Err("an action must be a token, a list or an object".into()),
    }
}

impl Monarch {
    pub fn new(def: &Value) -> Result<Self, String> {
        let def = def.as_object().ok_or("a grammar must be an object")?;
        let tokenizer = def.get("tokenizer").and_then(Value::as_object).ok_or("tokenizer is missing")?;
        let ignore_case = def.get("ignoreCase") == Some(&Value::Bool(true));
        let mut states = HashMap::new();
        for name in tokenizer.keys() {
            let mut rules = vec![];
            collect(name, tokenizer, def, ignore_case, &mut rules, 0)?;
            states.insert(name.clone(), rules);
        }
        let text = |k: &str| def.get(k).and_then(Value::as_str).map(String::from);
        // sorted keys do not tell which state came first in the file: `root` is the custom
        let start = text("start").filter(|s| states.contains_key(s)).or_else(|| states.contains_key("root").then(|| "root".into())).or_else(|| tokenizer.keys().next().cloned()).ok_or("tokenizer has no states")?;
        Ok(Self { stacks: Mutex::new(vec![vec![start.clone()]]), states, start, default_token: text("defaultToken").unwrap_or_default(), ignore_case })
    }

    /// The number of a stack, for the start of the next line.
    fn remember(&self, stack: Vec<String>) -> u32 {
        let mut all = self.stacks.lock().unwrap_or_else(|e| e.into_inner());
        let i = all.iter().position(|s| *s == stack).unwrap_or_else(|| {
            all.push(stack);
            all.len() - 1
        });
        i as u32
    }

    /// The highlighted parts of one line that starts in `state` (0: the beginning of the text), and the next state.
    pub fn line(&self, text: &str, state: u32) -> (Vec<Span>, u32) {
        let mut stack = self.stacks.lock().unwrap_or_else(|e| e.into_inner()).get(state as usize).cloned().unwrap_or_else(|| vec![self.start.clone()]);
        let mut out: Vec<Span> = vec![];
        let mut put = |from: usize, to: usize, name: &str| {
            let Some(t) = token(name).filter(|_| from < to) else { return };
            match out.last_mut() {
                Some((r, last)) if *last == t && r.end == from => r.end = to,
                _ => out.push((from..to, t)),
            }
        };
        let mut at = 0;
        let mut steps = 0;
        while (at < text.len() || (text.is_empty() && steps == 0)) && steps < MAX_STEPS {
            let current = stack.last().cloned().unwrap_or_else(|| self.start.clone());
            // `string.quote` is state `string` with an argument
            let rules = self.states.get(&current).or_else(|| self.states.get(current.split('.').next().unwrap_or("")));
            let mut hit = None;
            for r in rules.into_iter().flatten() {
                steps += 1;
                if r.line_start && at > 0 {
                    continue;
                }
                // an expression that is too costly for a line counts as not matching
                if let Ok(Some(c)) = r.regex.captures_from_pos(text, at) {
                    hit = Some((r, c));
                    break;
                }
            }
            let Some((rule, c)) = hit else {
                let end = at + text[at..].chars().next().map_or(1, char::len_utf8);
                put(at, end.min(text.len()), &self.default_token);
                at = end;
                steps += 1;
                continue;
            };
            let end = c.get(0).map_or(at, |m| m.end());
            let before = (at, stack.len(), current.clone());
            let mut next = end;
            match &rule.action {
                Action::Groups(list) => {
                    for (i, a) in list.iter().enumerate() {
                        let Some(g) = c.get(i + 1) else { continue };
                        if let Some(s) = self.decide(a, g.as_str(), text.len() == g.end()) {
                            put(g.start(), g.end(), &fill(&s.token, &c, &current));
                            go(&mut stack, s, &c, &current);
                        }
                    }
                }
                a => {
                    if let Some(s) = self.decide(a, &text[at..end], end == text.len()) {
                        if s.rematch {
                            next = at;
                        } else {
                            put(at, end, &fill(&s.token, &c, &current));
                        }
                        go(&mut stack, s, &c, &current);
                    }
                }
            }
            at = next;
            // neither the place nor the state changed: go on one character further
            if (at, stack.len(), stack.last().cloned().unwrap_or_default()) == before {
                at += text[at..].chars().next().map_or(1, char::len_utf8);
            }
        }
        (out, self.remember(stack))
    }

    fn decide<'a>(&self, a: &'a Action, matched: &str, at_end: bool) -> Option<&'a Step> {
        match a {
            Action::Token(s) => Some(s),
            Action::Groups(_) => None,
            Action::Cases(list) => {
                let word = if self.ignore_case { matched.to_lowercase() } else { matched.to_string() };
                let (_, a) = list.iter().find(|(g, _)| match g {
                    Guard::Default => true,
                    Guard::Eos => at_end,
                    Guard::Words(w) => w.contains(&word),
                    Guard::Matches(r) => r.is_match(&word).unwrap_or(false),
                })?;
                self.decide(a, matched, at_end)
            }
        }
    }
}

fn collect(state: &str, tokenizer: &Map<String, Value>, def: &Map<String, Value>, ignore_case: bool, out: &mut Vec<Rule>, depth: usize) -> Result<(), String> {
    if depth > 20 {
        return Err(format!("state {state} includes itself"));
    }
    let list = tokenizer.get(state).and_then(Value::as_array).ok_or_else(|| format!("state {state} does not exist"))?;
    for r in list {
        if let Some(name) = r["include"].as_str() {
            collect(name.trim_start_matches('@'), tokenizer, def, ignore_case, out, depth + 1)?;
            continue;
        }
        let (pattern, act, next) = if r.is_array() { (&r[0], &r[1], r[2].as_str()) } else { (&r["regex"], &r["action"], None) };
        let pattern = pattern.as_str().ok_or_else(|| format!("a rule of state {state} has no regular expression"))?;
        let (regex, line_start) = compile(pattern, def, ignore_case).map_err(|e| format!("state {state}: {e}"))?;
        out.push(Rule { regex, line_start, action: action(act, next, def, ignore_case)? });
    }
    Ok(())
}

/// `$0`–`$9` are the match and its groups, `$S0`–`$S9` the state and its arguments.
fn fill(s: &str, c: &Captures, state: &str) -> String {
    if !s.contains('$') {
        return s.to_string();
    }
    let mut out = s.to_string();
    for i in 0..10 {
        let part = if i == 0 { Some(state) } else { state.split('.').nth(i - 1) };
        out = out.replace(&format!("$S{i}"), part.unwrap_or("")).replace(&format!("${i}"), c.get(i).map_or("", |m| m.as_str()));
    }
    out
}

fn go(stack: &mut Vec<String>, s: &Step, c: &Captures, state: &str) {
    if let Some(to) = &s.switch {
        let to = fill(to.trim_start_matches('@'), c, state);
        if let Some(top) = stack.last_mut() {
            *top = to;
        }
    }
    match s.next.as_deref() {
        None => {}
        Some("@pop") => {
            if stack.len() > 1 {
                stack.pop();
            }
        }
        Some("@popall") => stack.truncate(1),
        Some("@push") => stack.push(state.to_string()),
        Some(to) => stack.push(fill(to.trim_start_matches('@'), c, state)),
    }
    if stack.len() > MAX_STACK {
        stack.remove(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn parts(m: &Monarch, lines: &[&str]) -> Vec<Vec<(String, Token)>> {
        let mut state = 0;
        lines
            .iter()
            .map(|l| {
                let (spans, next) = m.line(l, state);
                state = next;
                spans.into_iter().map(|(r, t)| (l[r].to_string(), t)).collect()
            })
            .collect()
    }

    fn own(v: &[(&str, Token)]) -> Vec<(String, Token)> {
        v.iter().map(|(s, t)| (s.to_string(), *t)).collect()
    }

    #[test]
    fn the_toml_sample_extension() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../docs/examples/extensions/toml-language/syntaxes/toml.monarch.json");
        let m = Monarch::new(&serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()).unwrap();
        use Token::*;
        let got = parts(&m, &["[table] # note", "key.sub = \"a\\n\" ", "n = 0x1F", "t = \"\"\"", "still 'text'", "end\"\"\" ", "ok = true"]);
        assert_eq!(got[0], own(&[("[table]", Type), ("# note", Comment)]));
        assert_eq!(got[1], own(&[("key", Attribute), (".", Punctuation), ("sub", Attribute), ("=", Operator), ("\"a", String), ("\\n", Escape), ("\"", String)]));
        assert_eq!(got[2], own(&[("n", Attribute), ("=", Operator), ("0x1F", Number)]));
        assert_eq!((got[4].clone(), got[5].clone()), (own(&[("still 'text'", String)]), own(&[("end\"\"\"", String)])));
        assert_eq!(got[6], own(&[("ok", Attribute), ("=", Operator), ("true", Constant)]));
    }

    #[test]
    fn words_groups_includes_and_states() {
        let m = Monarch::new(&json!({
            "ignoreCase": true, "words": ["if", "END"], "id": "[a-z]\\w*", "defaultToken": "invalid",
            "tokenizer": {
                "root": [
                    { "include": "@space" },
                    ["(def)(\\s+)(@id)", ["keyword", "", { "token": "function" }]],
                    ["@id", { "cases": { "@default": "identifier", "@words": "keyword", "x.*": "variable" } }],
                    ["<([a-z]+)>", { "token": "tag", "next": "@body.$1" }],
                    ["\\{", { "token": "delimiter", "next": "@push" }], ["\\}", { "token": "delimiter", "next": "@pop" }],
                ],
                "space": [["\\s+", ""], ["^#.*$", "comment"]],
                "body": [["</[a-z]+>", { "token": "@rematch", "next": "@close" }], ["[^<]+", "string"], ["</", "string"]],
                "close": [["</[a-z]+>", { "token": "tag", "next": "@popall" }]],
            }
        }))
        .unwrap();
        use Token::*;
        let got = parts(&m, &["DEF foo If other xy", "#c", " #c", "<b>text", "more</b> end", ""]);
        assert_eq!(got[0], own(&[("DEF", Keyword), ("foo", Function), ("If", Keyword), ("xy", Property)]));
        assert_eq!((got[1].clone(), got[2].clone()), (own(&[("#c", Comment)]), vec![]));
        assert_eq!(got[3], own(&[("<b>", Tag), ("text", String)]));
        assert_eq!(got[4], own(&[("more", String), ("</b>", Tag), ("end", Keyword)]));
    }

    #[test]
    fn bad_grammars_are_refused_and_loops_end() {
        for (bad, why) in [(json!([]), "object"), (json!({}), "tokenizer"), (json!({ "tokenizer": { "root": [["(", "x"]] } }), "state root"), (json!({ "tokenizer": { "root": [{ "include": "@root" }] } }), "includes itself"), (json!({ "tokenizer": { "root": [{ "include": "@no" }] } }), "does not exist"), (json!({ "a": "@a", "tokenizer": { "root": [["@a", "x"]] } }), "refers to itself")] {
            let e = Monarch::new(&bad).unwrap_err();
            assert!(e.contains(why), "{e}");
        }
        let m = Monarch::new(&json!({ "tokenizer": { "root": [["(?=.)", { "token": "@rematch", "next": "@root" }]] } })).unwrap();
        assert!(m.line(&"x".repeat(5000), 0).0.is_empty());
        let empty = Monarch::new(&json!({ "tokenizer": { "root": [["", "keyword"], ["a", "number"]] } })).unwrap();
        assert!(empty.line("aaa", 0).0.is_empty());
    }

    #[test]
    fn javascript_expressions() {
        assert_eq!(to_rust(r"[^[\]]\/[&~]"), r"[^\[\]]/[\&\~]");
    }
}
