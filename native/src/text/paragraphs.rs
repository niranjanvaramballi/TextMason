//! Reflowing and joining paragraphs. A paragraph is split into blocks: a block keeps one line prefix (indentation plus a
//! comment marker), a list item starts a new block with a hanging indent, and comment openers, lines without words and
//! lines with another prefix stay exactly as they are.

enum Block<'a> {
    Verbatim(&'a str),
    Words { prefix: &'a str, first: String, hang: String, words: Vec<&'a str> },
}

/// Indentation, then `//`, `#`, `--`, `;`, `>` or `* `, then one blank.
fn prefix_len(line: &str) -> usize {
    let indent = line.len() - line.trim_start_matches([' ', '\t']).len();
    let rest = &line[indent..];
    let run = |c: char| rest.len() - rest.trim_start_matches(c).len();
    let marker = match rest.chars().next() {
        Some('/') if rest.starts_with("//") => run('/'),
        Some('-') if rest.starts_with("--") => 2,
        Some('*') if rest[1..].is_empty() || rest[1..].starts_with([' ', '\t']) => 1,
        Some(c @ ('#' | ';' | '>')) => run(c),
        _ => return indent,
    };
    indent + marker + usize::from(rest[marker..].starts_with([' ', '\t']))
}

/// "- ", "* ", "+ ", "1. " or "1) " with the blanks after it.
fn list_marker_len(body: &str) -> usize {
    let digits = body.bytes().take_while(u8::is_ascii_digit).count();
    let end = match body.as_bytes().get(digits) {
        Some(b'.' | b')') if digits > 0 => digits + 1,
        Some(b'-' | b'*' | b'+') if digits == 0 => 1,
        _ => return 0,
    };
    let blanks = body[end..].len() - body[end..].trim_start_matches([' ', '\t']).len();
    if blanks == 0 { 0 } else { end + blanks }
}

fn blocks<'a>(lines: &[&'a str]) -> Vec<Block<'a>> {
    let mut out: Vec<Block> = vec![];
    for line in lines {
        let (pre, body) = line.split_at(prefix_len(line));
        let start = line.trim_start_matches([' ', '\t']);
        if start.starts_with("/*") || start.starts_with("*/") || body.trim().is_empty() {
            out.push(Block::Verbatim(line));
            continue;
        }
        let marker = list_marker_len(body);
        if let Some(Block::Words { prefix, hang, words, .. }) = out.last_mut().filter(|_| marker == 0) {
            if pre == *prefix || pre == hang {
                words.extend(body.split_whitespace());
                continue;
            }
        }
        let hang = format!("{pre}{}", " ".repeat(body[..marker].chars().count()));
        out.push(Block::Words { prefix: pre, first: format!("{pre}{}", &body[..marker]), hang, words: body[marker..].split_whitespace().collect() });
    }
    out
}

fn width(s: &str, tab: usize) -> usize {
    s.chars().fold(0, |w, c| if c == '\t' { w + tab - w % tab } else { w + 1 })
}

/// `f` on the blocks of every paragraph; the blank lines between paragraphs are kept as they are.
fn each_block(t: &str, f: impl Fn(&str, &str, &[&str], &str) -> String) -> String {
    let eol = if t.contains("\r\n") { "\r\n" } else { "\n" };
    let lines: Vec<&str> = t.split('\n').collect();
    let mut out: Vec<String> = vec![];
    let mut i = 0;
    while i < lines.len() {
        // a paragraph ends before the next blank line; blank lines keep even their own line breaks
        let end = (i..lines.len()).find(|&k| lines[k].trim().is_empty()).unwrap_or(lines.len());
        if end == i {
            out.push(lines[i].to_string());
            i += 1;
            continue;
        }
        let last_cr = end < lines.len() && lines[end - 1].ends_with('\r');
        let para: Vec<&str> = lines[i..end].iter().map(|l| l.strip_suffix('\r').unwrap_or(l)).collect();
        let text: Vec<String> = blocks(&para)
            .iter()
            .map(|b| match b {
                Block::Verbatim(l) => l.to_string(),
                Block::Words { first, hang, words, .. } => f(first, hang, words, eol),
            })
            .collect();
        out.push(format!("{}{}", text.join(eol), if last_cr { "\r" } else { "" }));
        i = end;
    }
    out.join("\n")
}

/// Wrap each paragraph again at `max` columns.
pub fn reflow(t: &str, max: usize, tab: usize) -> String {
    let tab = tab.max(1);
    each_block(t, |first, hang, words, eol| {
        let (mut out, mut cur, mut lead) = (vec![], first.to_string(), first.len());
        for w in words {
            if cur.len() > lead && width(&cur, tab) + 1 + width(w, tab) > max {
                out.push(std::mem::replace(&mut cur, format!("{hang}{w}")));
                lead = hang.len();
            } else {
                if cur.len() > lead {
                    cur.push(' ');
                }
                cur.push_str(w);
            }
        }
        out.push(cur);
        out.join(eol)
    })
}

/// One line per paragraph (and per list item).
pub fn join(t: &str) -> String {
    each_block(t, |first, _, words, _| format!("{first}{}", words.join(" ")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(t: &str, max: usize) -> String {
        reflow(t, max, 4)
    }

    #[test]
    fn reflow_keeps_prefixes_and_blank_lines() {
        assert_eq!(r("// aaa bbb ccc ddd eee\n// fff ggg\n\nhello world foo bar", 12), "// aaa bbb\n// ccc ddd\n// eee fff\n// ggg\n\nhello world\nfoo bar");
        assert_eq!(r("  * one two\n  * three", 80), "  * one two three");
        assert_eq!(r("averyveryverylongword x", 5), "averyveryverylongword\nx");
        assert_eq!(r("a\r\nb", 80), "a b");
        assert_eq!(r("a b c\r\nd", 3), "a b\r\nc d");
        assert_eq!(r("\n\n", 10), "\n\n");
        assert_eq!(r("x", 80), "x");
        assert_eq!(r("a b\r\n\r\nc", 80), "a b\r\n\r\nc");
    }

    #[test]
    fn reflow_keeps_lists_comment_delimiters_headings_and_code() {
        assert_eq!(r("/**\n * hello world foo\n * bar baz\n */", 12), "/**\n * hello\n * world foo\n * bar baz\n */");
        assert_eq!(r("**bold** x\n*it* y", 80), "**bold** x *it* y");
        assert_eq!(r("- one two three four\n- five six", 12), "- one two\n  three four\n- five six");
        assert_eq!(r("1. one two three four\n   five\n2. next", 12), "1. one two\n   three\n   four five\n2. next");
        assert_eq!(r("# Title\nbody text here", 80), "# Title\nbody text here");
        assert_eq!(r("//\n// hi\n//\n// there", 80), "//\n// hi\n//\n// there");
        assert_eq!(r("a\n    indented code\nb", 80), "a\n    indented code\nb");
        assert_eq!(r("\tfoo bar", 8), "\tfoo\n\tbar", "a tab counts to the next tab stop");
    }

    #[test]
    fn joining() {
        assert_eq!(join("// a\n// b\n\n- x\n  y\n- z"), "// a b\n\n- x y\n- z");
        assert_eq!(join("a\nb\nc\n\n\nd\ne"), "a b c\n\n\nd e");
        assert_eq!(join("a  \r\n\r\nb"), "a\r\n\r\nb");
    }
}
