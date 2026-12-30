//! Case, sorting, cleaning up lines, whitespace, encodings, alignment and the column editor's sequences.
use super::split_lines;
use std::cmp::Ordering;
use std::collections::HashSet;
use unicode_segmentation::UnicodeSegmentation;

fn map_lines(text: &str, f: impl Fn(&str) -> String) -> String {
    let (lines, eol) = split_lines(text);
    lines.into_iter().map(f).collect::<Vec<_>>().join(eol)
}

fn with_lines<'a>(text: &'a str, f: impl FnOnce(Vec<&'a str>) -> Vec<&'a str>) -> String {
    let (lines, eol) = split_lines(text);
    f(lines).join(eol)
}

// ---- case

/// Lower case, with the letters `starts` picks (given the text before them) in upper case.
fn capitalize_where(t: &str, starts: impl Fn(&str) -> bool) -> String {
    let low = t.to_lowercase();
    let mut out = String::with_capacity(low.len());
    for (i, c) in low.char_indices() {
        if c.is_alphabetic() && starts(&low[..i]) {
            out.extend(c.to_uppercase());
        } else {
            out.push(c);
        }
    }
    out
}

pub fn title_case(t: &str) -> String {
    capitalize_where(t, |before| before.chars().next_back().is_none_or(|p| !p.is_alphanumeric() && p != '\'' && p != '’'))
}

pub fn sentence_case(t: &str) -> String {
    capitalize_where(t, |before| {
        let trimmed = before.trim_end();
        trimmed.is_empty() || (trimmed.len() < before.len() && trimmed.ends_with(['.', '!', '?']))
    })
}

pub fn invert_case(t: &str) -> String {
    t.chars().map(|c| if c.to_uppercase().eq(std::iter::once(c)) { c.to_lowercase().collect::<String>() } else { c.to_uppercase().collect() }).collect()
}

// ---- sorting

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SortKey {
    Whole,
    /// 1-based character columns, both included.
    Column(usize, Option<usize>),
    /// 1-based field between delimiters.
    Field(String, usize),
}

#[derive(Clone, Debug, Default)]
pub struct SortOptions {
    pub descending: bool,
    pub case_sensitive: bool,
    pub numeric: bool,
    pub unique: bool,
    /// Up to three; none sorts by the whole line.
    pub keys: Vec<SortKey>,
}

/// The number at the start of a text, like JavaScript's `parseFloat`.
fn leading_number(s: &str) -> Option<f64> {
    let s = s.trim_start();
    let b = s.as_bytes();
    let digits = |mut i: usize| {
        while b.get(i).is_some_and(u8::is_ascii_digit) {
            i += 1;
        }
        i
    };
    let sign = usize::from(matches!(b.first(), Some(b'+' | b'-')));
    if s[sign..].starts_with("Infinity") {
        return Some(if b[0] == b'-' { f64::NEG_INFINITY } else { f64::INFINITY });
    }
    let whole = digits(sign);
    let mut end = whole;
    if b.get(whole) == Some(&b'.') {
        let frac = digits(whole + 1);
        if frac > whole + 1 || whole > sign {
            end = frac;
        }
    }
    if end == sign {
        return None;
    }
    if matches!(b.get(end), Some(b'e' | b'E')) {
        let from = end + 1 + usize::from(matches!(b.get(end + 1), Some(b'+' | b'-')));
        let exp = digits(from);
        if exp > from {
            end = exp;
        }
    }
    s[..end].trim_end_matches('.').parse().ok()
}

fn compare(a: &str, b: &str, numeric: bool) -> Ordering {
    if !numeric {
        return a.cmp(b);
    }
    match (leading_number(a), leading_number(b)) {
        (Some(x), Some(y)) => x.partial_cmp(&y).unwrap_or(Ordering::Equal),
        // lines without a number go after the ones with one
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (None, None) => a.to_lowercase().cmp(&b.to_lowercase()).then_with(|| a.cmp(b)),
    }
}

pub fn sort_lines(text: &str, o: &SortOptions) -> String {
    let whole = [SortKey::Whole];
    let keys = if o.keys.is_empty() { &whole[..] } else { &o.keys[..o.keys.len().min(3)] };
    let fold = |s: &str| if o.case_sensitive { s.to_string() } else { s.to_lowercase() };
    let extract = |line: &str, k: &SortKey| match k {
        SortKey::Whole => fold(line),
        SortKey::Column(from, to) => {
            let from = from.saturating_sub(1);
            fold(&line.chars().skip(from).take(to.map_or(usize::MAX, |t| t.saturating_sub(from))).collect::<String>())
        }
        SortKey::Field(delimiter, i) => fold(line.split(delimiter.as_str()).nth(i.saturating_sub(1)).unwrap_or("")),
    };
    with_lines(text, |lines| {
        let mut rows: Vec<(&str, Vec<String>)> = lines.into_iter().map(|l| (l, keys.iter().map(|k| extract(l, k)).collect())).collect();
        rows.sort_by(|a, b| {
            let c = a.1.iter().zip(&b.1).map(|(x, y)| compare(x, y, o.numeric)).find(|c| c.is_ne()).unwrap_or(Ordering::Equal);
            if o.descending { c.reverse() } else { c }
        });
        let mut out: Vec<&str> = rows.into_iter().map(|r| r.0).collect();
        if o.unique {
            let mut seen = HashSet::new();
            out.retain(|l| seen.insert(fold(l)));
        }
        out
    })
}

// ---- cleaning up lines

pub fn remove_duplicates(t: &str) -> String {
    let mut seen = HashSet::new();
    with_lines(t, |mut l| {
        l.retain(|x| seen.insert(*x));
        l
    })
}

pub fn remove_consecutive_duplicates(t: &str) -> String {
    with_lines(t, |mut l| {
        l.dedup();
        l
    })
}

pub fn delete_blank_lines(t: &str) -> String {
    with_lines(t, |mut l| {
        l.retain(|x| !x.trim().is_empty());
        l
    })
}

pub fn trim_trailing(t: &str) -> String {
    map_lines(t, |l| l.trim_end_matches([' ', '\t']).to_string())
}
pub fn trim_leading(t: &str) -> String {
    map_lines(t, |l| l.trim_start_matches([' ', '\t']).to_string())
}
pub fn trim_both(t: &str) -> String {
    map_lines(t, |l| l.trim().to_string())
}

pub fn reverse_lines(t: &str) -> String {
    with_lines(t, |mut l| {
        l.reverse();
        l
    })
}

/// `rand(n)` gives a number below `n`.
pub fn shuffle_lines(t: &str, mut rand: impl FnMut(usize) -> usize) -> String {
    with_lines(t, |mut l| {
        for i in (1..l.len()).rev() {
            l.swap(i, rand(i + 1).min(i));
        }
        l
    })
}

pub fn join_lines(t: &str, sep: &str) -> String {
    split_lines(t).0.into_iter().enumerate().map(|(i, l)| if i == 0 { l.trim_end() } else { l.trim() }).collect::<Vec<_>>().join(sep)
}

/// Break lines longer than `width` characters between words.
pub fn split_lines_at(t: &str, width: usize) -> String {
    let len = |s: &str| s.chars().count();
    map_lines(t, |line| {
        if len(line) <= width {
            return line.to_string();
        }
        let (mut out, mut cur) = (vec![], String::new());
        for piece in line.split_inclusive(char::is_whitespace).flat_map(split_blank) {
            if len(&cur) + len(piece) > width && !cur.trim().is_empty() {
                out.push(cur.trim_end().to_string());
                cur = piece.trim_start().to_string();
            } else {
                cur.push_str(piece);
            }
        }
        if !cur.is_empty() {
            out.push(cur);
        }
        out.join("\n")
    })
}

/// "word " as "word" and " ", so that a blank at the limit never pushes the word before it to the next line.
fn split_blank(piece: &str) -> impl Iterator<Item = &str> {
    let (word, blank) = piece.split_at(piece.trim_end().len());
    [word, blank].into_iter().filter(|p| !p.is_empty())
}

// ---- tabs and spaces

pub fn tabs_to_spaces(t: &str, size: usize) -> String {
    let size = size.max(1);
    map_lines(t, |l| {
        let (mut out, mut col) = (String::with_capacity(l.len()), 0);
        for c in l.chars() {
            let n = if c == '\t' { size - col % size } else { 1 };
            if c == '\t' { out.extend(std::iter::repeat_n(' ', n)) } else { out.push(c) }
            col += n;
        }
        out
    })
}

/// Leading blanks only: the ones inside a line usually align something.
pub fn spaces_to_tabs(t: &str, size: usize) -> String {
    let size = size.max(1);
    map_lines(t, |l| {
        let indent = crate::editor::text::indent_of(l);
        let width = tabs_to_spaces(indent, size).len();
        format!("{}{}{}", "\t".repeat(width / size), " ".repeat(width % size), &l[indent.len()..])
    })
}

// ---- encoding and decoding

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn base64_encode(t: &str) -> String {
    let mut out = String::new();
    for c in t.as_bytes().chunks(3) {
        let n = (u32::from(c[0]) << 16) | (u32::from(*c.get(1).unwrap_or(&0)) << 8) | u32::from(*c.get(2).unwrap_or(&0));
        for k in 0..4 {
            out.push(if k <= c.len() { B64[(n >> (18 - 6 * k)) as usize & 63] as char } else { '=' });
        }
    }
    out
}

pub fn base64_decode(t: &str) -> Result<String, String> {
    let bad = || "The text is not valid Base64".to_string();
    let clean: Vec<u8> = t.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    let padded = clean.iter().rev().take_while(|b| **b == b'=').count();
    let data = &clean[..clean.len() - padded];
    if padded > 2 || data.len() % 4 == 1 || (padded > 0 && clean.len() % 4 != 0) {
        return Err(bad());
    }
    let mut bytes = Vec::with_capacity(data.len() * 3 / 4);
    for c in data.chunks(4) {
        let mut n = 0u32;
        for k in 0..4 {
            let v = match c.get(k) {
                Some(b) => B64.iter().position(|x| x == b).ok_or_else(bad)? as u32,
                None => 0,
            };
            n = (n << 6) | v;
        }
        bytes.extend_from_slice(&n.to_be_bytes()[1..c.len()]);
    }
    let text = String::from_utf8_lossy(&bytes);
    Ok(text.strip_prefix('\u{feff}').unwrap_or(&text).to_string())
}

fn percent_encode(t: &str, keep: &str) -> String {
    let mut out = String::new();
    for b in t.bytes() {
        if b.is_ascii_alphanumeric() || keep.as_bytes().contains(&b) { out.push(b as char) } else { out.push_str(&format!("%{b:02X}")) }
    }
    out
}

/// Everything a URL gives a meaning to is encoded.
pub fn url_encode_full(t: &str) -> String {
    percent_encode(t, "-_.!~*'()")
}

/// A whole URL stays a URL: `/`, `?`, `&` and the like are kept.
pub fn url_encode_selective(t: &str) -> String {
    percent_encode(t, "-_.!~*'();/?:@&=+$,#")
}

pub fn url_decode(t: &str) -> Result<String, String> {
    let bad = || "The text is not a valid URL encoding".to_string();
    let b = t.as_bytes();
    let (mut out, mut i) = (Vec::with_capacity(b.len()), 0);
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' => {
                let hex = t.get(i + 1..i + 3).filter(|h| h.bytes().all(|x| x.is_ascii_hexdigit())).ok_or_else(bad)?;
                out.push(u8::from_str_radix(hex, 16).map_err(|_| bad())?);
                i += 2;
            }
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8(out).map_err(|_| bad())
}

pub fn html_encode(t: &str) -> String {
    let mut out = String::with_capacity(t.len());
    for c in t.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

/// Numeric entities and the common named ones; unknown names stay as they are.
pub fn html_decode(t: &str) -> Result<String, String> {
    let mut out = String::with_capacity(t.len());
    let mut rest = t;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let Some(end) = rest.find(';').filter(|e| *e > 1) else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let name = &rest[1..end];
        let number = name.strip_prefix('#').and_then(|n| match n.strip_prefix(['x', 'X']) {
            Some(h) if !h.is_empty() && h.bytes().all(|b| b.is_ascii_hexdigit()) => Some(u32::from_str_radix(h, 16).unwrap_or(u32::MAX)),
            None if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) => Some(n.parse().unwrap_or(u32::MAX)),
            _ => None,
        });
        let c = match (number, name.to_ascii_lowercase().as_str()) {
            (Some(n), _) => Some(char::from_u32(n).ok_or_else(|| format!("&{name}; is not a character"))?),
            (_, "amp") => Some('&'),
            (_, "lt") => Some('<'),
            (_, "gt") => Some('>'),
            (_, "quot") => Some('"'),
            (_, "apos") => Some('\''),
            (_, "nbsp") => Some('\u{a0}'),
            (_, "copy") => Some('©'),
            (_, "reg") => Some('®'),
            (_, "euro") => Some('€'),
            (_, "hellip") => Some('…'),
            (_, "mdash") => Some('—'),
            (_, "ndash") => Some('–'),
            _ => None,
        };
        match c {
            Some(c) => {
                out.push(c);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    Ok(out)
}

pub fn json_escape(t: &str) -> String {
    let s = serde_json::Value::from(t).to_string();
    s[1..s.len() - 1].to_string()
}

/// The text inside a JSON string; quotes that are not escaped are taken as they are.
pub fn json_unescape(t: &str) -> Result<String, String> {
    let (mut quoted, mut escaped) = (String::from("\""), false);
    for c in t.chars() {
        if c == '"' && !escaped {
            quoted.push('\\');
        }
        escaped = c == '\\' && !escaped;
        quoted.push(c);
    }
    quoted.push('"');
    serde_json::from_str(&quoted).map_err(|e| format!("The text is not a valid JSON string: {}", super::json::reason(&e)))
}

// ---- alignment and columns

/// Put the first `token` of every line in one column.
pub fn align_on(t: &str, token: &str) -> String {
    let (lines, eol) = split_lines(t);
    let parts: Vec<Option<(&str, &str)>> = lines.iter().map(|l| l.split_once(token).map(|(a, b)| (a.trim_end(), b.trim_start()))).collect();
    let Some(col) = parts.iter().flatten().map(|(a, _)| a.chars().count()).max() else { return t.to_string() };
    let aligned = lines.iter().zip(&parts).map(|(l, p)| match p {
        Some((a, b)) => format!("{a}{} {token} {b}", " ".repeat(col - a.chars().count())),
        None => l.to_string(),
    });
    aligned.collect::<Vec<_>>().join(eol)
}

#[derive(Clone, Copy, Debug)]
pub struct Sequence {
    pub start: i64,
    pub step: i64,
    pub pad: usize,
    pub radix: u32,
}

/// The column editor's numbers, one per line.
pub fn column_sequence(count: usize, s: Sequence) -> Vec<String> {
    (0..count)
        .map(|i| {
            let n = i128::from(s.start) + i as i128 * i128::from(s.step);
            let abs = n.unsigned_abs();
            let digits = match s.radix {
                2 => format!("{abs:b}"),
                8 => format!("{abs:o}"),
                16 => format!("{abs:X}"),
                _ => abs.to_string(),
            };
            format!("{}{digits:0>pad$}", if n < 0 { "-" } else { "" }, pad = s.pad)
        })
        .collect()
}

// ---- transposing; columns count characters from 0

/// Swap the characters around the caret, or the last two at the end of the line. Accents stay with their letter.
pub fn transpose_chars(line: &str, col: usize) -> Option<(String, usize)> {
    let mut g: Vec<&str> = line.graphemes(true).collect();
    if g.len() < 2 || col < 1 {
        return None;
    }
    let before: String = line.chars().take(col).collect();
    let i = before.graphemes(true).count().min(g.len() - 1);
    g.swap(i - 1, i);
    Some((g.concat(), g[..=i].iter().map(|s| s.chars().count()).sum()))
}

/// Swap the word at (or before) the caret with the next one, the last word with the one before it.
pub fn transpose_words(line: &str, col: usize) -> Option<(String, usize)> {
    let chars: Vec<char> = line.chars().collect();
    let is_word = |i: usize| chars.get(i).is_some_and(|c| c.is_alphanumeric() || *c == '_');
    let mut words = vec![];
    let mut i = 0;
    while i < chars.len() {
        let start = i;
        while is_word(i) {
            i += 1;
        }
        if i > start {
            words.push(start..i);
        } else {
            i += 1;
        }
    }
    if words.len() < 2 {
        return None;
    }
    let k = words.iter().rposition(|w| w.start <= col).unwrap_or(0).min(words.len() - 2);
    let (a, b) = (words[k].clone(), words[k + 1].clone());
    let out = [&chars[..a.start], &chars[b.clone()], &chars[a.end..b.start], &chars[a], &chars[b.end..]].concat();
    Some((out.into_iter().collect(), b.end))
}

#[cfg(test)]
#[path = "tools_tests.rs"]
mod tests;
