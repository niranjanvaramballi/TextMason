//! Markdown as blocks and styled text runs, for the preview, hover text and extension pages. HTML in the source is
//! shown as text, and links that could run something (`javascript:`, `vbscript:`, `data:`) lose their target.
use std::ops::Range;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Run {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub code: bool,
    pub link: Option<String>,
    /// An image; `text` is its description and this its address.
    pub image: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub depth: usize,
    /// `[ ]` / `[x]`
    pub task: Option<bool>,
    pub text: Vec<Run>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Block {
    Heading(u8, Vec<Run>),
    Para(Vec<Run>),
    Code { lang: String, text: String },
    Rule,
    Quote(Vec<Block>),
    /// The number of the first item, for ordered lists.
    List { start: Option<usize>, items: Vec<Item> },
    Table { head: Vec<Vec<Run>>, rows: Vec<Vec<Vec<Run>>> },
}

fn safe_url(u: &str) -> Option<String> {
    let u = u.trim();
    let scheme = u.split(':').next().unwrap_or("").to_ascii_lowercase();
    let runs = u.contains(':') && matches!(scheme.as_str(), "javascript" | "vbscript" | "data");
    (!runs || u.to_ascii_lowercase().starts_with("data:image/")).then(|| u.to_string())
}

// ---- inline text

pub fn inline(s: &str) -> Vec<Run> {
    let c: Vec<char> = s.chars().collect();
    let mut out = vec![];
    spans(&c, &Run::default(), &mut out, 0);
    out
}

fn push(out: &mut Vec<Run>, style: &Run, text: &str) {
    if text.is_empty() {
        return;
    }
    let run = Run { text: text.to_string(), ..style.clone() };
    match out.last_mut() {
        Some(l) if l.image.is_none() && Run { text: String::new(), ..l.clone() } == Run { text: String::new(), ..run.clone() } => l.text.push_str(text),
        _ => out.push(run),
    }
}

fn find(c: &[char], from: usize, what: &str) -> Option<usize> {
    let w: Vec<char> = what.chars().collect();
    (from..=c.len().checked_sub(w.len())?).find(|&i| c[i..].starts_with(&w))
}

/// `[label](target "title")` from the bracket at `i`: (label, target, index after it).
fn link(c: &[char], i: usize) -> Option<(Range<usize>, String, usize)> {
    let mut depth = 0;
    let close = (i..c.len()).find(|&k| {
        match c[k] {
            '[' => depth += 1,
            ']' => depth -= 1,
            _ => {}
        }
        depth == 0
    })?;
    if c.get(close + 1) != Some(&'(') {
        return None;
    }
    let mut parens = 0;
    let end = (close + 1..c.len()).find(|&k| {
        match c[k] {
            '(' => parens += 1,
            ')' => parens -= 1,
            _ => {}
        }
        parens == 0
    })?;
    let inner: String = c[close + 2..end].iter().collect();
    let target = inner.split_whitespace().next()?.trim_matches(['<', '>']).to_string();
    Some((i + 1..close, target, end + 1))
}

fn spans(c: &[char], style: &Run, out: &mut Vec<Run>, depth: usize) {
    let mut i = 0;
    let mut plain = String::new();
    macro_rules! flush {
        () => {
            push(out, style, &plain);
            plain.clear();
        };
    }
    while i < c.len() {
        let word_before = i > 0 && (c[i - 1].is_alphanumeric() || c[i - 1] == '_');
        match c[i] {
            '\\' if c.get(i + 1).is_some_and(char::is_ascii_punctuation) => {
                plain.push(c[i + 1]);
                i += 2;
                continue;
            }
            '`' => {
                let ticks = c[i..].iter().take_while(|x| **x == '`').count();
                if let Some(end) = find(c, i + ticks, &"`".repeat(ticks)).filter(|e| *e > i + ticks) {
                    flush!();
                    push(out, &Run { code: true, ..style.clone() }, c[i + ticks..end].iter().collect::<String>().trim_matches(' '));
                    i = end + ticks;
                    continue;
                }
                plain.extend(&c[i..i + ticks]);
                i += ticks;
                continue;
            }
            '!' if c.get(i + 1) == Some(&'[') => {
                if let Some((label, target, next)) = link(c, i + 1) {
                    flush!();
                    out.push(Run { text: c[label].iter().collect(), image: safe_url(&target), ..style.clone() });
                    i = next;
                    continue;
                }
            }
            '[' if depth < 8 => {
                if let Some((label, target, next)) = link(c, i).filter(|l| !l.0.is_empty()) {
                    flush!();
                    spans(&c[label], &Run { link: safe_url(&target), ..style.clone() }, out, depth + 1);
                    i = next;
                    continue;
                }
            }
            '<' => {
                let end = find(c, i, ">").unwrap_or(i);
                let url: String = c[(i + 1).min(end)..end].iter().collect();
                if (url.starts_with("http://") || url.starts_with("https://")) && !url.contains(char::is_whitespace) {
                    flush!();
                    push(out, &Run { link: Some(url.clone()), ..style.clone() }, &url);
                    i = end + 1;
                    continue;
                }
            }
            m @ ('*' | '_' | '~') if depth < 8 => {
                let double = c.get(i + 1) == Some(&m);
                let mark = if double { format!("{m}{m}") } else { m.to_string() };
                let from = i + mark.len();
                let opens = c.get(from).is_some_and(|x| !x.is_whitespace() && *x != m) && !(m == '_' && word_before) && (double || m != '~');
                let end = find(c, from + 1, &mark).filter(|&e| {
                    let after = c.get(e + mark.len());
                    !c[e - 1].is_whitespace() && !(m == '_' && after.is_some_and(|x| x.is_alphanumeric())) && (double || after != Some(&m))
                });
                if let Some(end) = end.filter(|_| opens) {
                    flush!();
                    let mut s = style.clone();
                    match (m, double) {
                        ('~', _) => s.strike = true,
                        (_, true) => s.bold = true,
                        _ => s.italic = true,
                    }
                    spans(&c[from..end], &s, out, depth + 1);
                    i = end + mark.len();
                    continue;
                }
                plain.push_str(&mark);
                i = from;
                continue;
            }
            _ => {}
        }
        plain.push(c[i]);
        i += 1;
    }
    flush!();
}

// ---- blocks

fn fence(l: &str) -> Option<(&'static str, String)> {
    let t = l.trim_start();
    let mark = if t.starts_with("```") { "```" } else if t.starts_with("~~~") { "~~~" } else { return None };
    let info = t.trim_start_matches(mark.chars().next().unwrap_or('`')).trim();
    Some((mark, info.chars().take_while(|c| c.is_alphanumeric() || "_+#-".contains(*c)).collect()))
}

fn heading(l: &str) -> Option<(u8, &str)> {
    let n = l.bytes().take_while(|b| *b == b'#').count();
    let rest = &l[n..];
    if !(1..=6).contains(&n) || !rest.starts_with([' ', '\t']) {
        return None;
    }
    let text = rest.trim();
    let body = text.trim_end_matches('#');
    Some((n as u8, if body.is_empty() || body.ends_with([' ', '\t']) { body.trim_end() } else { text }))
}

fn is_rule(l: &str) -> bool {
    let t: Vec<char> = l.chars().filter(|c| !c.is_whitespace()).collect();
    t.len() >= 3 && "-*_".contains(t[0]) && t.iter().all(|c| *c == t[0])
}

/// (indentation, number of an ordered item, rest of the line)
fn item(l: &str) -> Option<(usize, Option<usize>, &str)> {
    let t = l.trim_start();
    let indent = l[..l.len() - t.len()].chars().map(|c| if c == '\t' { 4 } else { 1 }).sum();
    let digits = t.bytes().take_while(u8::is_ascii_digit).count();
    let (number, rest) = if digits > 0 {
        (Some(t[..digits].parse().unwrap_or(usize::MAX)), t[digits..].strip_prefix(['.', ')'])?)
    } else {
        (None, t.strip_prefix(['-', '*', '+'])?)
    };
    rest.starts_with([' ', '\t']).then(|| (indent, number, rest.trim_start()))
}

fn cells(l: &str) -> Vec<Vec<Run>> {
    let t = l.trim();
    let t = t.strip_prefix('|').unwrap_or(t);
    let t = t.strip_suffix('|').unwrap_or(t);
    let mut out = vec![String::new()];
    let mut escaped = false;
    for c in t.chars() {
        match c {
            '|' if escaped => {
                // `\|` is a bar inside a cell
                out.last_mut().into_iter().for_each(|s| {
                    s.pop();
                    s.push('|');
                });
            }
            '|' => out.push(String::new()),
            _ => out.last_mut().into_iter().for_each(|s| s.push(c)),
        }
        escaped = c == '\\' && !escaped;
    }
    out.iter().map(|s| inline(s.trim())).collect()
}

fn is_table_rule(l: &str) -> bool {
    let t = l.trim().trim_matches('|');
    l.contains('-') && t.split('|').all(|c| {
        let c = c.trim();
        let c = c.strip_prefix(':').unwrap_or(c);
        let c = c.strip_suffix(':').unwrap_or(c);
        c.len() >= 3 && c.bytes().all(|b| b == b'-')
    })
}

pub fn parse(src: &str) -> Vec<Block> {
    let text = src.replace("\r\n", "\n").replace('\r', "\n");
    let lines: Vec<&str> = text.split('\n').collect();
    blocks(&lines, 0)
}

fn blocks(lines: &[&str], depth: usize) -> Vec<Block> {
    let mut out = vec![];
    let mut i = 0;
    while i < lines.len() {
        let l = lines[i];
        if let Some((mark, lang)) = fence(l) {
            let end = (i + 1..lines.len()).find(|&k| lines[k].trim_start().starts_with(mark)).unwrap_or(lines.len());
            out.push(Block::Code { lang, text: lines[i + 1..end].join("\n") });
            i = end + 1;
        } else if let Some((level, text)) = heading(l) {
            out.push(Block::Heading(level, inline(text)));
            i += 1;
        } else if is_rule(l) {
            out.push(Block::Rule);
            i += 1;
        } else if l.trim_start().starts_with('>') && depth < 16 {
            let end = (i..lines.len()).find(|&k| !lines[k].trim_start().starts_with('>')).unwrap_or(lines.len());
            let inner: Vec<&str> = lines[i..end].iter().map(|l| l.trim_start()[1..].strip_prefix(' ').unwrap_or(&l.trim_start()[1..])).collect();
            out.push(Block::Quote(blocks(&inner, depth + 1)));
            i = end;
        } else if l.contains('|') && lines.get(i + 1).is_some_and(|n| is_table_rule(n)) {
            let end = (i + 2..lines.len()).find(|&k| !lines[k].contains('|')).unwrap_or(lines.len());
            out.push(Block::Table { head: cells(l), rows: lines[i + 2..end].iter().map(|r| cells(r)).collect() });
            i = end;
        } else if let Some((_, start, _)) = item(l) {
            let mut items: Vec<Item> = vec![];
            let mut indents: Vec<usize> = vec![];
            while let Some((indent, _, rest)) = lines.get(i).and_then(|l| item(l)) {
                let mut text = rest.to_string();
                i += 1;
                while let Some(more) = lines.get(i).filter(|l| l.starts_with("  ") && !l.trim().is_empty() && item(l).is_none()) {
                    text.push(' ');
                    text.push_str(more.trim());
                    i += 1;
                }
                while indents.last().is_some_and(|x| *x > indent) {
                    indents.pop();
                }
                if indents.last().is_none_or(|x| *x < indent) {
                    indents.push(indent);
                }
                let task = [("[ ] ", false), ("[x] ", true), ("[X] ", true)].into_iter().find(|(m, _)| text.starts_with(m));
                items.push(Item { depth: indents.len() - 1, task: task.map(|t| t.1), text: inline(if task.is_some() { text[4..].trim_start() } else { &text }) });
            }
            out.push(Block::List { start, items });
        } else if l.trim().is_empty() {
            i += 1;
        } else {
            let starts_block = |l: &str| l.trim().is_empty() || heading(l).is_some() || fence(l).is_some() || l.trim_start().starts_with('>') || item(l).is_some();
            let end = (i + 1..lines.len()).find(|&k| starts_block(lines[k])).unwrap_or(lines.len());
            let mut text = String::new();
            for (k, l) in lines[i..end].iter().enumerate() {
                text.push_str(l.trim());
                if i + k + 1 < end {
                    // two spaces at the end of a line keep the line break
                    text.push(if l.ends_with("  ") { '\n' } else { ' ' });
                }
            }
            out.push(Block::Para(inline(&text)));
            i = end;
        }
    }
    out
}

/// The words of some blocks without any styling.
pub fn plain(blocks: &[Block]) -> String {
    let text = |r: &[Run]| r.iter().map(|r| r.text.as_str()).collect::<String>();
    blocks
        .iter()
        .map(|b| match b {
            Block::Heading(_, r) | Block::Para(r) => text(r),
            Block::Code { text, .. } => text.clone(),
            Block::Rule => String::new(),
            Block::Quote(b) => plain(b),
            Block::List { items, .. } => items.iter().map(|i| format!("• {}", text(&i.text))).collect::<Vec<_>>().join("\n"),
            Block::Table { head, rows } => std::iter::once(head).chain(rows).map(|r| r.iter().map(|c| text(c)).collect::<Vec<_>>().join(" | ")).collect::<Vec<_>>().join("\n"),
        })
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(text: &str) -> Run {
        Run { text: text.into(), ..Run::default() }
    }

    #[test]
    fn the_usual_blocks() {
        let b = parse("# Title\n\nSome **bold** and `code` <script>x</script>\n\n- a\n- [x] b\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n```js\nlet x = 1 < 2;\n```\n[link](javascript:alert(1))");
        assert_eq!(b[0], Block::Heading(1, vec![run("Title")]));
        assert_eq!(b[1], Block::Para(vec![run("Some "), Run { bold: true, ..run("bold") }, run(" and "), Run { code: true, ..run("code") }, run(" <script>x</script>")]));
        let Block::List { start: None, items } = &b[2] else { panic!("{:?}", b[2]) };
        assert_eq!((items[0].task, items[1].task, items[1].text[0].text.as_str()), (None, Some(true), "b"));
        assert_eq!(b[3], Block::Table { head: vec![vec![run("a")], vec![run("b")]], rows: vec![vec![vec![run("1")], vec![run("2")]]] });
        assert_eq!(b[4], Block::Code { lang: "js".into(), text: "let x = 1 < 2;".into() });
        assert_eq!(b[5], Block::Para(vec![run("link")]), "the target is dropped");
    }

    #[test]
    fn lists_quotes_images_and_line_breaks() {
        let b = parse("1. one\n2. two\n   continued\n\n> quote **b**\n\n---\n\n![alt](img.png \"T\") <https://x.y> *em* _em2_ ~~del~~ [l](http://a \"t\")\n\n~~~\ncode\n~~~\nline one  \nline two\nthree");
        let Block::List { start: Some(1), items } = &b[0] else { panic!() };
        assert_eq!(items[1].text, [run("two continued")]);
        assert_eq!(b[1], Block::Quote(vec![Block::Para(vec![run("quote "), Run { bold: true, ..run("b") }])]));
        assert_eq!(b[2], Block::Rule);
        let Block::Para(r) = &b[3] else { panic!() };
        assert_eq!(r[0], Run { image: Some("img.png".into()), ..run("alt") });
        assert_eq!(r[2], Run { link: Some("https://x.y".into()), ..run("https://x.y") });
        assert!(r[4].italic && r[6].italic && r[8].strike);
        assert_eq!(r[10], Run { link: Some("http://a".into()), ..run("l") });
        assert_eq!(b[4], Block::Code { lang: String::new(), text: "code".into() });
        assert_eq!(b[5], Block::Para(vec![run("line one\nline two three")]));
        assert_eq!(plain(&b[..2]), "• one\n• two continued\n\nquote b");
    }

    #[test]
    fn nested_lists_keep_their_depth() {
        let Block::List { items, .. } = &parse("- a\n  - b\n    - c\n- d")[0] else { panic!() };
        assert_eq!(items.iter().map(|i| i.depth).collect::<Vec<_>>(), [0, 1, 2, 0]);
    }

    #[test]
    fn inline_edge_cases() {
        assert_eq!(inline("snake_case_name 2*3*4 a * b"), [run("snake_case_name 2"), Run { italic: true, ..run("3") }, run("4 a * b")]);
        assert_eq!(inline(r"\*not\* [x] a ` b"), [run("*not* [x] a ` b")]);
        assert_eq!(inline("**a *b* c**")[1], Run { bold: true, italic: true, ..run("b") });
        assert_eq!(inline("[`f`](x.md)"), [Run { code: true, link: Some("x.md".into()), ..run("f") }]);
        assert_eq!(inline("**open ~~ ``")[0].text, "**open ~~ ``");
        assert_eq!(inline("[x](vbscript:y)"), [run("x")]);
        assert_eq!(inline("![x](data:image/png;base64,AA)")[0].image.as_deref(), Some("data:image/png;base64,AA"));
        assert_eq!(inline("[a](http://x/(b))")[0].link.as_deref(), Some("http://x/(b)"));
        assert!(parse("").is_empty() && inline("").is_empty());
        assert_eq!(parse("```\nopen").len(), 1);
        assert_eq!(parse("#no\n####### no").len(), 1);
        assert_eq!(parse(&">".repeat(200)).len(), 1);
    }
}
