//! Pattern matching with JavaScript-compatible positions: columns and lengths reported to the UI are UTF-16 code
//! units (Monaco's unit), while Rust works in UTF-8 bytes.
use fancy_regex::Regex as Fancy;
use regex::Regex;

pub fn utf16_len(s: &str) -> usize {
    if s.is_ascii() {
        s.len()
    } else {
        s.encode_utf16().count()
    }
}

/// The part of `s` between UTF-16 offsets `a` (inclusive) and `b` (exclusive); a character cut in half is dropped.
pub fn utf16_slice(s: &str, a: usize, b: usize) -> &str {
    if s.is_ascii() {
        return &s[a.min(s.len())..b.min(s.len()).max(a.min(s.len()))];
    }
    let (mut unit, mut start, mut end) = (0usize, s.len(), s.len());
    let mut found_start = false;
    for (i, ch) in s.char_indices() {
        if !found_start && unit >= a {
            start = i;
            found_start = true;
        }
        if unit + ch.len_utf16() > b {
            end = i;
            break;
        }
        unit += ch.len_utf16();
    }
    &s[start.min(end)..end]
}

/// Strip the multi-line decoration `regex` puts in its error text, leaving the short reason.
pub fn short_error(e: &str) -> String {
    match e.rfind("error: ") {
        Some(i) => e[i + 7..].trim().to_string(),
        None => e.lines().next().unwrap_or(e).trim().to_string(),
    }
}

enum Engine {
    Fast(Regex),
    /// Lookaround and backreferences, which the linear-time engine does not support.
    Backtracking(Fancy),
}

pub struct Matcher {
    engine: Engine,
    /// Whole-word search for a literal query: matches must not touch a letter, digit or underscore.
    check_bounds: bool,
}

fn is_word(c: char) -> bool {
    c == '_' || c.is_alphanumeric()
}

impl Matcher {
    /// Build the matcher the way the JS `buildMatcher` did: literal queries are escaped, whole-word wraps the
    /// pattern in Unicode word-boundary lookarounds.
    pub fn new(query: &str, is_regex: bool, match_case: bool, whole_word: bool) -> Result<Matcher, String> {
        let flags = if match_case { "" } else { "(?i)" };
        if !is_regex {
            let src = format!("{flags}{}", regex::escape(query));
            let re = Regex::new(&src).map_err(|e| invalid(&e.to_string()))?;
            return Ok(Matcher { engine: Engine::Fast(re), check_bounds: whole_word });
        }
        if whole_word {
            // alternation inside the pattern must be able to backtrack to a bounded alternative, so use lookarounds
            let src = format!(r"{flags}(?<![\p{{L}}\p{{N}}_])(?:{query})(?![\p{{L}}\p{{N}}_])");
            let re = Fancy::new(&src).map_err(|e| invalid(&e.to_string()))?;
            return Ok(Matcher { engine: Engine::Backtracking(re), check_bounds: false });
        }
        let src = format!("{flags}{query}");
        match Regex::new(&src) {
            Ok(re) => Ok(Matcher { engine: Engine::Fast(re), check_bounds: false }),
            Err(fast_err) => match Fancy::new(&src) {
                Ok(re) => Ok(Matcher { engine: Engine::Backtracking(re), check_bounds: false }),
                Err(_) => Err(invalid(&fast_err.to_string())),
            },
        }
    }

    fn raw_find(&self, hay: &str, pos: usize) -> Option<(usize, usize)> {
        match &self.engine {
            Engine::Fast(re) => re.find_at(hay, pos).map(|m| (m.start(), m.end())),
            // a pattern that exceeds the backtracking limit counts as "no match" instead of aborting the search
            Engine::Backtracking(re) => re.find_from_pos(hay, pos).ok().flatten().map(|m| (m.start(), m.end())),
        }
    }

    /// Next match at or after byte offset `pos`, like `RegExp.exec` with `lastIndex`.
    pub fn find_at(&self, hay: &str, mut pos: usize) -> Option<(usize, usize)> {
        loop {
            if pos > hay.len() {
                return None;
            }
            let (s, e) = self.raw_find(hay, pos)?;
            if !self.check_bounds {
                return Some((s, e));
            }
            let before_ok = !hay[..s].chars().next_back().is_some_and(is_word);
            let after_ok = !hay[e..].chars().next().is_some_and(is_word);
            if before_ok && after_ok {
                return Some((s, e));
            }
            pos = s + hay[s..].chars().next().map_or(1, char::len_utf8);
        }
    }

    pub fn is_match(&self, hay: &str) -> bool {
        self.find_at(hay, 0).is_some()
    }
}

fn invalid(e: &str) -> String {
    format!("Invalid regular expression: {}", short_error(e))
}

/// Byte offset of the character after the one starting at `pos` (an empty match must still advance).
pub fn next_boundary(hay: &str, pos: usize) -> usize {
    pos + hay[pos.min(hay.len())..].chars().next().map_or(1, char::len_utf8)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf16_positions() {
        assert_eq!(utf16_len("abc"), 3);
        assert_eq!(utf16_len("a😀b"), 4);
        assert_eq!(utf16_slice("abcdef", 1, 4), "bcd");
        assert_eq!(utf16_slice("abc", 5, 9), "");
        assert_eq!(utf16_slice("a😀bc", 1, 3), "😀");
        assert_eq!(utf16_slice("a😀bc", 2, 4), "b");
        assert_eq!(utf16_slice("a😀bc", 3, 5), "bc");
        assert_eq!(utf16_slice("a😀bc", 1, 2), "");
        assert_eq!(utf16_slice("é😀", 0, 10), "é😀");
    }

    #[test]
    fn literal_case_and_whole_word() {
        let m = Matcher::new("a.b", false, true, false).unwrap();
        assert!(m.is_match("xa.by") && !m.is_match("axb") && !m.is_match("A.B"));
        assert!(Matcher::new("a.b", false, false, false).unwrap().is_match("A.B"));
        let w = Matcher::new("TOD", false, true, true).unwrap();
        assert!(!w.is_match("TODO") && w.is_match("a TOD b") && w.is_match("TOD") && !w.is_match("éTOD"));
        assert_eq!(w.find_at("TODO TOD", 0), Some((5, 8)));
    }

    #[test]
    fn regex_fast_path_and_fancy_fallback() {
        assert!(Matcher::new("TODO (one|two)", true, true, false).unwrap().is_match("TODO two"));
        let look = Matcher::new(r"(?<=a)b", true, true, false).unwrap();
        assert_eq!(look.find_at("cab", 0), Some((2, 3)));
        let back = Matcher::new(r"(a)\1", true, true, false).unwrap();
        assert!(back.is_match("xaa") && !back.is_match("xab"));
        let ww = Matcher::new("foo|foobar", true, true, true).unwrap();
        assert_eq!(ww.find_at("foobar", 0), Some((0, 6)));
        assert!(Matcher::new("(", true, true, false).err().unwrap().starts_with("Invalid regular expression: "));
        assert!(Matcher::new("(", true, true, true).is_err());
    }

    #[test]
    fn empty_matches_advance_by_character() {
        let m = Matcher::new("x*", true, true, false).unwrap();
        let s = "éx";
        let (a, b) = m.find_at(s, 0).unwrap();
        assert_eq!((a, b), (0, 0));
        assert_eq!(next_boundary(s, 0), 2);
        assert_eq!(m.find_at(s, 2), Some((2, 3)));
        assert_eq!(m.find_at(s, 3), Some((3, 3)));
        assert_eq!(m.find_at(s, 4), None);
        assert_eq!(next_boundary("", 0), 1);
    }

    #[test]
    fn backtracking_limit_is_no_match() {
        let m = Matcher::new(r"(a+)+\1b", true, true, false).unwrap();
        assert!(!m.is_match(&"a".repeat(40)));
    }

    #[test]
    fn error_text_is_short() {
        assert_eq!(short_error("regex parse error:\n    (\n    ^\nerror: unclosed group"), "unclosed group");
        assert_eq!(short_error("plain"), "plain");
    }
}
