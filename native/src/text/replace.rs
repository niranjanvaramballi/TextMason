//! Find and replace of the Search view: JavaScript-style patterns (lookaround, backreferences, named groups), the
//! extended escapes, and replacement templates with groups and case changes.
use fancy_regex::{Captures, Regex};
use std::ops::Range;

/// More matches than this are not collected.
pub const MAX_MATCHES: usize = 200_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mode {
    pub match_case: bool,
    pub whole_word: bool,
    pub regex: bool,
    /// `\n \r \t \0 \xHH \uHHHH \\` in a plain search.
    pub extended: bool,
}

pub fn unescape_extended(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('\\') {
        out.push_str(&rest[..i]);
        rest = &rest[i + 1..];
        let hex = |n: usize| rest.get(1..=n).and_then(|h| u32::from_str_radix(h, 16).ok().filter(|_| !h.starts_with('+'))).and_then(char::from_u32);
        let (c, used) = match rest.chars().next() {
            Some('n') => (Some('\n'), 1),
            Some('r') => (Some('\r'), 1),
            Some('t') => (Some('\t'), 1),
            Some('0') => (Some('\0'), 1),
            Some('\\') => (Some('\\'), 1),
            Some('x') => (hex(2), 3),
            Some('u') => (hex(4), 5),
            _ => (None, 0),
        };
        match c {
            Some(c) => {
                out.push(c);
                rest = &rest[used..];
            }
            None => out.push('\\'),
        }
    }
    out.push_str(rest);
    out
}

pub fn build(find: &str, mode: Mode) -> Result<Regex, String> {
    // the document's text has `\n` line breaks only
    let plain = || if mode.extended { unescape_extended(find).replace("\r\n", "\n") } else { find.to_string() };
    let mut src = if mode.regex { find.to_string() } else { regex::escape(&plain()) };
    if mode.whole_word {
        src = format!(r"(?<![\p{{L}}\p{{N}}_])(?:{src})(?![\p{{L}}\p{{N}}_])");
    }
    let flags = match (mode.match_case, mode.regex) {
        (true, false) => "",
        (true, true) => "(?m)",
        (false, false) => "(?i)",
        (false, true) => "(?im)",
    };
    Regex::new(&format!("{flags}{src}")).map_err(|e| {
        let e = e.to_string();
        format!("Invalid regular expression: {}", e.rfind("error: ").map_or(e.lines().next().unwrap_or(&e), |i| &e[i + 7..]).trim())
    })
}

/// Byte ranges of all matches, empty ones included, with their replacement when a template is given.
pub fn matches(text: &str, re: &Regex, template: Option<(&str, Mode)>) -> Result<Vec<(Range<usize>, String)>, String> {
    let mut out = vec![];
    for c in re.captures_iter(text).take(MAX_MATCHES) {
        let c = c.map_err(|_| "The expression is too complex for this text".to_string())?;
        if let Some(m) = c.get(0) {
            out.push((m.range(), template.map_or_else(String::new, |(t, mode)| expand(t, &c, mode))));
        }
    }
    Ok(out)
}

enum Part {
    Text(String),
    Case(char),
}

/// `$& $1..$99 $<name> $$`, `\1..\9`, `\n \t \r \\` and `\U \L \E \u \l`. The case changes apply to the output, but text
/// taken from the document is never read as an escape.
pub fn expand(template: &str, m: &Captures, mode: Mode) -> String {
    if !mode.regex {
        return if mode.extended { unescape_extended(template) } else { template.to_string() };
    }
    let group = |i: usize| m.get(i).map_or(String::new(), |g| g.as_str().to_string());
    let t: Vec<char> = template.chars().collect();
    let digit = |i: usize| t.get(i).and_then(|c| c.to_digit(10)).map(|d| d as usize);
    let mut parts: Vec<Part> = vec![];
    let mut i = 0;
    while i < t.len() {
        let next = t.get(i + 1).copied();
        let (part, used) = match (t[i], next) {
            ('$', Some('$')) => (Part::Text("$".into()), 2),
            ('$', Some('&')) => (Part::Text(group(0)), 2),
            ('$', Some('<')) => match t[i..].iter().position(|c| *c == '>') {
                Some(end) => (Part::Text(m.name(&t[i + 2..i + end].iter().collect::<String>()).map_or(String::new(), |g| g.as_str().into())), end + 1),
                None => (Part::Text("$".into()), 1),
            },
            ('$', Some('0'..='9')) => {
                let one = digit(i + 1).unwrap_or(0);
                let two = digit(i + 2).map(|d| one * 10 + d).filter(|n| *n < m.len());
                match (two, one < m.len()) {
                    (Some(n), _) => (Part::Text(group(n)), 3),
                    (None, true) => (Part::Text(group(one)), 2),
                    _ => (Part::Text("$".into()), 1),
                }
            }
            ('\\', Some('1'..='9')) if digit(i + 1).is_some_and(|n| n < m.len()) => (Part::Text(group(digit(i + 1).unwrap_or(0))), 2),
            ('\\', Some('n')) => (Part::Text("\n".into()), 2),
            ('\\', Some('t')) => (Part::Text("\t".into()), 2),
            ('\\', Some('r')) => (Part::Text("\r".into()), 2),
            ('\\', Some('\\')) => (Part::Text("\\".into()), 2),
            ('\\', Some(c @ ('U' | 'L' | 'E' | 'u' | 'l'))) => (Part::Case(c), 2),
            (c, _) => (Part::Text(c.into()), 1),
        };
        parts.push(part);
        i += used;
    }
    let (mut out, mut mode, mut once) = (String::new(), 'E', None);
    for p in parts {
        match p {
            Part::Case(c @ ('u' | 'l')) => once = Some(c),
            Part::Case(c) => mode = c,
            Part::Text(s) => {
                let s = match mode {
                    'U' => s.to_uppercase(),
                    'L' => s.to_lowercase(),
                    _ => s,
                };
                let mut chars = s.chars();
                match (once, chars.next()) {
                    (Some(o), Some(c)) => {
                        if o == 'u' { out.extend(c.to_uppercase()) } else { out.extend(c.to_lowercase()) }
                        once = None;
                        out.push_str(chars.as_str());
                    }
                    _ => out.push_str(&s),
                }
            }
        }
    }
    out
}

/// `text` with every match replaced, and how many there were.
pub fn replace_all(text: &str, re: &Regex, template: &str, mode: Mode) -> Result<(String, usize), String> {
    let found = matches(text, re, Some((template, mode)))?;
    let (mut out, mut at) = (String::with_capacity(text.len()), 0);
    for (r, with) in &found {
        out.push_str(&text[at..r.start]);
        out.push_str(with);
        at = r.end;
    }
    out.push_str(&text[at..]);
    Ok((out, found.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const RE: Mode = Mode { match_case: true, whole_word: false, regex: true, extended: false };

    fn r(text: &str, find: &str, template: &str) -> String {
        replace_all(text, &build(find, RE).unwrap(), template, RE).unwrap().0
    }

    #[test]
    fn regular_expressions_use_the_real_match() {
        assert_eq!(r("cab ab", "(?<=a)b", "X"), "caX aX");
        assert_eq!(r("a\nb", "^", "> "), "> a\n> b");
        assert_eq!(r("foo bar", r"\bba", "BA"), "foo BAr");
        assert_eq!(r("foo bar", r"(?<x>\w+) (\w+)", r"$2 $<x> \U$1\E $& $$ \2"), "bar foo FOO foo bar $ bar");
        assert_eq!(r("ab", "(a)(b)", r"$12|$3|\n|\t|\r|\\|\u$2|\Lx\E"), "a2|$3|\n|\t|\r|\\|B|x");
        assert_eq!(r("m", "m", "$<missing>|$9|$"), "|$9|$");
        assert_eq!(r("C:\\Users", "(.+)", "$1"), "C:\\Users", "captured text is not an escape");
        assert_eq!(r("abab", r"(ab)\1", "x"), "x");
        assert_eq!(r("ABC x", r"(\w)(\w+)", r"\l$1$2 \L$2"), "aBC bc x");
    }

    #[test]
    fn plain_extended_and_whole_word() {
        let plain = Mode { match_case: false, ..Mode::default() };
        let run = |t: &str, f: &str, w: &str, m: Mode| replace_all(t, &build(f, m).unwrap(), w, m).unwrap();
        assert_eq!(run("A.b axb", "a.B", "$1", plain), ("$1 axb".into(), 1));
        let ext = Mode { extended: true, ..plain };
        assert_eq!(run("a\tb\nc", r"\n", r"\t", ext), ("a\tb\tc".into(), 1));
        assert_eq!(run("cat concat éà cat_", "cat", "dog", Mode { whole_word: true, ..plain }), ("dog concat éà cat_".into(), 1));
        assert_eq!(unescape_extended(r"a\tb\n\x41"), "a\tb\nA");
        assert_eq!(unescape_extended(r"\r\0\\\u0041\q\x4"), "\r\0\\A\\q\\x4");
        assert!(build("(", RE).unwrap_err().starts_with("Invalid regular expression: "));
    }
}
