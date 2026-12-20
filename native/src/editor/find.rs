//! Find and replace over the rope. Plain text, whole-word and case options all compile to one regex so the three
//! modes share a single code path.
use regex::{Regex, RegexBuilder};
use ropey::Rope;
use std::ops::Range;

/// Stop counting after this many matches: highlighting more is useless and a pathological pattern stays responsive.
pub const MAX_MATCHES: usize = 100_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FindOptions {
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub regex: bool,
}

pub fn compile(query: &str, opts: FindOptions) -> Result<Option<Regex>, String> {
    if query.is_empty() {
        return Ok(None);
    }
    let body = if opts.regex { query.to_string() } else { regex::escape(query) };
    let pattern = if opts.whole_word { format!(r"\b(?:{body})\b") } else { body };
    RegexBuilder::new(&pattern)
        .case_insensitive(!opts.case_sensitive)
        .multi_line(true)
        .size_limit(10 << 20)
        .build()
        .map(Some)
        .map_err(|e| match e {
            regex::Error::Syntax(s) => format!("Invalid regular expression: {}", s.lines().last().unwrap_or("")),
            other => other.to_string(),
        })
}

/// Character ranges of all non-empty matches.
pub fn find_all(rope: &Rope, query: &str, opts: FindOptions) -> Result<Vec<Range<usize>>, String> {
    let Some(re) = compile(query, opts)? else { return Ok(vec![]) };
    let text = rope.to_string();
    Ok(re
        .find_iter(&text)
        .filter(|m| !m.is_empty())
        .take(MAX_MATCHES)
        .map(|m| rope.byte_to_char(m.start())..rope.byte_to_char(m.end()))
        .collect())
}

/// Every match with its replacement text; in regex mode `$1`/`${name}` expand to capture groups.
pub fn replacements(rope: &Rope, query: &str, replacement: &str, opts: FindOptions) -> Result<Vec<(Range<usize>, String)>, String> {
    let Some(re) = compile(query, opts)? else { return Ok(vec![]) };
    let text = rope.to_string();
    let mut out = vec![];
    for caps in re.captures_iter(&text).take(MAX_MATCHES) {
        let Some(m) = caps.get(0).filter(|m| !m.is_empty()) else { continue };
        let mut with = String::new();
        if opts.regex {
            caps.expand(replacement, &mut with);
        } else {
            with.push_str(replacement);
        }
        out.push((rope.byte_to_char(m.start())..rope.byte_to_char(m.end()), with));
    }
    Ok(out)
}

/// Index of the first match starting at or after `pos`, wrapping to the first match.
pub fn next_index(matches: &[Range<usize>], pos: usize) -> Option<usize> {
    if matches.is_empty() {
        return None;
    }
    Some(matches.iter().position(|m| m.start >= pos).unwrap_or(0))
}

/// Index of the last match ending at or before `pos`, wrapping to the last match.
pub fn prev_index(matches: &[Range<usize>], pos: usize) -> Option<usize> {
    if matches.is_empty() {
        return None;
    }
    Some(matches.iter().rposition(|m| m.end <= pos).unwrap_or(matches.len() - 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn o(case_sensitive: bool, whole_word: bool, regex: bool) -> FindOptions {
        FindOptions { case_sensitive, whole_word, regex }
    }

    #[test]
    fn plain_search_escapes_and_ignores_case_by_default() {
        let r = Rope::from_str("a.b A.B axb\nä.b");
        assert_eq!(find_all(&r, "a.b", FindOptions::default()).unwrap(), vec![0..3, 4..7]);
        assert_eq!(find_all(&r, "a.b", o(true, false, false)).unwrap(), vec![0..3]);
        assert_eq!(find_all(&r, "ä", FindOptions::default()).unwrap(), vec![12..13]);
        assert!(find_all(&r, "", FindOptions::default()).unwrap().is_empty());
    }

    #[test]
    fn whole_word_and_regex() {
        let r = Rope::from_str("cat concat cat_x cat\n");
        assert_eq!(find_all(&r, "cat", o(false, true, false)).unwrap(), vec![0..3, 17..20]);
        assert_eq!(find_all(&r, "^c\\w+", o(false, false, true)).unwrap(), vec![0..3]);
        assert_eq!(find_all(&r, "x*", o(false, false, true)).unwrap(), vec![15..16]);
        let err = find_all(&r, "(", o(false, false, true)).unwrap_err();
        assert!(err.starts_with("Invalid regular expression"), "{err}");
    }

    #[test]
    fn replacement_expands_groups_only_in_regex_mode() {
        let r = Rope::from_str("k=1, j=2");
        let got = replacements(&r, r"(\w)=(\d)", "$2=$1", o(false, false, true)).unwrap();
        assert_eq!(got, vec![(0..3, "1=k".to_string()), (5..8, "2=j".to_string())]);
        let got = replacements(&r, "k=1", "$1", FindOptions::default()).unwrap();
        assert_eq!(got, vec![(0..3, "$1".to_string())]);
        assert!(replacements(&r, "", "x", FindOptions::default()).unwrap().is_empty());
        assert!(replacements(&r, "z*", "x", o(false, false, true)).unwrap().is_empty());
    }

    #[test]
    fn next_and_previous_wrap() {
        let m = vec![2..4, 8..9];
        assert_eq!(next_index(&m, 0), Some(0));
        assert_eq!(next_index(&m, 3), Some(1));
        assert_eq!(next_index(&m, 9), Some(0));
        assert_eq!(prev_index(&m, 9), Some(1));
        assert_eq!(prev_index(&m, 5), Some(0));
        assert_eq!(prev_index(&m, 1), Some(1));
        assert_eq!(next_index(&[], 0), None);
        assert_eq!(prev_index(&[], 0), None);
    }
}
