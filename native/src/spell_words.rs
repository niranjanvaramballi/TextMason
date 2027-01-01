//! Which words of a text are worth a spell check.
use regex::Regex;
use std::ops::Range;
use std::sync::OnceLock;

/// Languages that are prose are checked everywhere, code only in its comments and strings.
pub fn is_prose(language: &str) -> bool {
    matches!(language, "plaintext" | "markdown" | "text" | "log" | "restructuredtext" | "asciidoc" | "latex" | "tex" | "html" | "xml")
}

/// Character ranges of the `code` in a line of Markdown: between two runs of equally many backticks.
pub fn inline_code(line: &str) -> Vec<Range<usize>> {
    let mut runs: Vec<Range<usize>> = vec![];
    for (i, _) in line.chars().enumerate().filter(|(_, c)| *c == '`') {
        match runs.last_mut().filter(|r| r.end == i) {
            Some(r) => r.end = i + 1,
            None => runs.push(i..i + 1),
        }
    }
    let (mut out, mut k) = (vec![], 0);
    while k < runs.len() {
        match (k + 1..runs.len()).find(|j| runs[*j].len() == runs[k].len()) {
            Some(j) => {
                out.push(runs[k].end..runs[j].start);
                k = j + 1;
            }
            None => k += 1,
        }
    }
    out
}

const MIN_LETTERS: usize = 3;

/// Words with their character ranges. Identifiers in camelCase and snake_case are split into their parts; words with
/// digits, words in capitals, very short ones, and web and e-mail addresses are left out.
pub fn words(text: &str) -> Vec<(String, Range<usize>)> {
    static ADDRESS: OnceLock<Option<Regex>> = OnceLock::new();
    let mut chars: Vec<char> = text.chars().collect();
    if text.contains(['@', ':']) || text.contains("www.") || text.contains("WWW.") {
        let re = ADDRESS.get_or_init(|| Regex::new(r"(?i)\b(?:[a-z][a-z+.-]*://|www\.)\S+|\S+@\S+\.\S+").ok());
        for m in re.iter().flat_map(|re| re.find_iter(text)) {
            let start = text[..m.start()].chars().count();
            chars[start..start + m.as_str().chars().count()].fill(' ');
        }
    }
    let quote = |c: char| c == '\'' || c == '’';
    let mark = |c: char| matches!(c, '\u{300}'..='\u{36f}' | '\u{1ab0}'..='\u{1aff}' | '\u{20d0}'..='\u{20ff}');
    let in_token = |c: char| c.is_alphanumeric() || c == '_' || quote(c) || mark(c);
    let mut out = vec![];
    let mut i = 0;
    while i < chars.len() {
        let start = i;
        while i < chars.len() && in_token(chars[i]) {
            i += 1;
        }
        if i == start {
            i += 1;
            continue;
        }
        if !chars[start..i].iter().any(|c| c.is_numeric()) {
            parts(&chars, start..i, &mut out);
        }
    }
    out
}

fn parts(chars: &[char], token: Range<usize>, out: &mut Vec<(String, Range<usize>)>) {
    let lower = |i: usize| i < token.end && chars[i].is_lowercase();
    let run = |mut i: usize| {
        while lower(i) {
            i += 1;
        }
        i
    };
    let mut i = token.start;
    while i < token.end {
        let letters = if chars[i].is_uppercase() { i + 1 } else { i };
        if !lower(letters) {
            i += 1;
            continue;
        }
        let mut end = run(letters);
        // "isn't" is one word
        if end < token.end && matches!(chars[end], '\'' | '’') && lower(end + 1) {
            end = run(end + 1);
        }
        if end - i >= MIN_LETTERS {
            out.push((chars[i..end].iter().collect(), i..end));
        }
        i = end;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(t: &str) -> Vec<String> {
        words(t).into_iter().map(|w| w.0).collect()
    }

    #[test]
    fn identifiers_are_split_and_codes_skipped() {
        let t = "The quikc fox isn't parseHTTPRequest snake_case see https://x.com/abc a@b.com ID 42abc Éclair go";
        assert_eq!(w(t), ["The", "quikc", "fox", "isn't", "parse", "Request", "snake", "case", "see", "Éclair"]);
        assert_eq!(words(t)[1].1, 4..9);
        assert_eq!(w("'quoted'"), ["quoted"]);
        assert_eq!(words("é www.site.org/abc then").last().unwrap().1, 19..23);
        assert!(w("ab CD").is_empty());
    }

    #[test]
    fn code_in_a_line_of_markdown() {
        assert_eq!(inline_code("é `ab` x ``c`d`` `open"), [3..5, 11..14]);
        assert!(inline_code("none ``` here").is_empty());
    }

    #[test]
    fn prose() {
        assert!(is_prose("markdown") && is_prose("plaintext") && !is_prose("java"));
    }
}
