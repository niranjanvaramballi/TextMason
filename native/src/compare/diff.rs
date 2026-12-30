//! Line, word and character diff: common ends are trimmed, then Myers' O(ND) shortest edit script (1986). Texts that
//! differ too much for it are split at lines that are unique in both, and the gaps are compared on their own.
use std::collections::HashMap;
use std::ops::Range;

const MAX_D: usize = 2000;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Lines {
    pub lines: Vec<String>,
    /// The terminator of each line; empty after the last line when the text does not end with one.
    pub eols: Vec<&'static str>,
}

pub fn split_lines(text: &str) -> Lines {
    let mut out = Lines::default();
    let mut rest = text;
    while let Some(i) = rest.find(['\r', '\n']) {
        let eol = if rest[i..].starts_with("\r\n") { "\r\n" } else if rest[i..].starts_with('\r') { "\r" } else { "\n" };
        out.lines.push(rest[..i].to_string());
        out.eols.push(eol);
        rest = &rest[i + eol.len()..];
    }
    if !rest.is_empty() || out.lines.is_empty() {
        out.lines.push(rest.to_string());
        out.eols.push("");
    }
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Options {
    pub ignore_case: bool,
    pub ignore_whitespace: bool,
    pub ignore_blank: bool,
    pub ignore_eol: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self { ignore_case: false, ignore_whitespace: false, ignore_blank: false, ignore_eol: true }
    }
}

/// What a line is compared by.
pub fn line_key(line: &str, eol: &str, o: Options) -> String {
    let mut k = if o.ignore_whitespace { line.split_whitespace().collect::<Vec<_>>().join(" ") } else { line.to_string() };
    if o.ignore_case {
        k = k.to_lowercase();
    }
    if !o.ignore_eol {
        k.push('\0');
        k.push_str(eol);
    }
    k
}

/// Index pairs of a longest common subsequence.
pub fn matches<'a>(a: impl IntoIterator<Item = &'a str>, b: impl IntoIterator<Item = &'a str>, max_d: usize) -> Vec<(usize, usize)> {
    let mut ids: HashMap<&'a str, u32> = HashMap::new();
    let mut id = |s: &'a str| {
        let next = ids.len() as u32;
        *ids.entry(s).or_insert(next)
    };
    let a: Vec<u32> = a.into_iter().map(&mut id).collect();
    let b: Vec<u32> = b.into_iter().map(&mut id).collect();
    let start = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let end = a[start..].iter().rev().zip(b[start..].iter().rev()).take_while(|(x, y)| x == y).count();
    let mut out: Vec<(usize, usize)> = (0..start).map(|i| (i, i)).collect();
    out.extend(middle(&a[start..a.len() - end], &b[start..b.len() - end], max_d).into_iter().map(|(i, j)| (i + start, j + start)));
    out.extend((0..end).rev().map(|k| (a.len() - 1 - k, b.len() - 1 - k)));
    out
}

fn middle(a: &[u32], b: &[u32], max_d: usize) -> Vec<(usize, usize)> {
    if let Some(m) = myers(a, b, max_d) {
        return m;
    }
    let anchors = unique_anchors(a, b);
    let mut out = vec![];
    if anchors.is_empty() {
        return out;
    }
    let (mut pa, mut pb) = (0, 0);
    for (i, j) in anchors.into_iter().chain([(a.len(), b.len())]) {
        out.extend(myers(&a[pa..i], &b[pb..j], max_d).unwrap_or_default().into_iter().map(|(x, y)| (x + pa, y + pb)));
        if i < a.len() {
            out.push((i, j));
        }
        (pa, pb) = (i + 1, j + 1);
    }
    out
}

/// Elements that occur once on each side, as the longest run that is in the same order on both.
fn unique_anchors(a: &[u32], b: &[u32]) -> Vec<(usize, usize)> {
    let mut count: HashMap<u32, (usize, usize, usize)> = HashMap::new();
    a.iter().for_each(|x| count.entry(*x).or_default().0 += 1);
    for (j, x) in b.iter().enumerate() {
        if let Some(c) = count.get_mut(x) {
            (c.1, c.2) = (c.1 + 1, j);
        }
    }
    let found: Vec<(usize, usize)> = a.iter().enumerate().filter_map(|(i, x)| count.get(x).filter(|c| c.0 == 1 && c.1 == 1).map(|c| (i, c.2))).collect();
    let mut tails: Vec<usize> = vec![];
    let mut previous: Vec<Option<usize>> = vec![];
    for (k, f) in found.iter().enumerate() {
        let at = tails.partition_point(|t| found[*t].1 < f.1);
        previous.push(at.checked_sub(1).map(|p| tails[p]));
        if at == tails.len() { tails.push(k) } else { tails[at] = k }
    }
    let mut out: Vec<(usize, usize)> = std::iter::successors(tails.last().copied(), |k| previous[*k]).map(|k| found[k]).collect();
    out.reverse();
    out
}

/// `None` when the texts are more than `max_d` edits apart.
fn myers(a: &[u32], b: &[u32], max_d: usize) -> Option<Vec<(usize, usize)>> {
    let (n, m) = (a.len() as isize, b.len() as isize);
    if n == 0 || m == 0 {
        return Some(vec![]);
    }
    let max = n + m;
    // no diagonal further out than the last round is ever read
    let off = max.min(max_d as isize) + 1;
    let mut v = vec![0isize; 2 * off as usize + 1];
    let mut trace: Vec<Vec<isize>> = vec![];
    for d in 0..=max.min(max_d as isize) {
        for k in (-d..=d).step_by(2) {
            let at = |k: isize| v[(off + k) as usize];
            let mut x = if k == -d || (k != d && at(k - 1) < at(k + 1)) { at(k + 1) } else { at(k - 1) + 1 };
            while x < n && x - k < m && a[x as usize] == b[(x - k) as usize] {
                x += 1;
            }
            v[(off + k) as usize] = x;
            if x >= n && x - k >= m {
                trace.push(v[(off - d) as usize..=(off + d) as usize].to_vec());
                return Some(backtrack(&trace, n, m));
            }
        }
        trace.push(v[(off - d) as usize..=(off + d) as usize].to_vec());
    }
    None
}

fn backtrack(trace: &[Vec<isize>], n: isize, m: isize) -> Vec<(usize, usize)> {
    let mut out = vec![];
    let (mut x, mut y) = (n, m);
    for d in (1..trace.len() as isize).rev() {
        let at = |k: isize| trace[d as usize - 1][(k + d - 1) as usize];
        let k = x - y;
        let from = if k == -d || (k != d && at(k - 1) < at(k + 1)) { k + 1 } else { k - 1 };
        let (px, py) = (at(from), at(from) - from);
        while x > px && y > py {
            (x, y) = (x - 1, y - 1);
            out.push((x as usize, y as usize));
        }
        (x, y) = (px, py);
    }
    while x > 0 && y > 0 {
        (x, y) = (x - 1, y - 1);
        out.push((x as usize, y as usize));
    }
    out.reverse();
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HunkKind {
    Equal,
    Insert,
    Delete,
    Replace,
    /// Only blank lines differ and those are ignored.
    Blank,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hunk {
    pub kind: HunkKind,
    pub a: Range<usize>,
    pub b: Range<usize>,
}

impl Hunk {
    pub fn is_change(&self) -> bool {
        !matches!(self.kind, HunkKind::Equal | HunkKind::Blank)
    }
}

pub fn hunks(a: &Lines, b: &Lines, o: Options) -> Vec<Hunk> {
    let blank = |s: &String| s.trim().is_empty();
    let keys = |l: &Lines| -> Vec<String> { l.lines.iter().zip(&l.eols).map(|(x, e)| line_key(x, e, o)).collect() };
    let (mut ka, mut kb) = (keys(a), keys(b));
    // a missing final newline is a difference even when CRLF and LF are the same (not when blank lines are)
    let ends = |l: &Lines| l.eols.last().is_some_and(|e| !e.is_empty());
    if !o.ignore_blank && ends(a) != ends(b) {
        let k = if ends(a) { &mut kb } else { &mut ka };
        k.last_mut().into_iter().for_each(|s| s.push_str("\u{1}no-eol"));
    }
    let kept = |l: &Lines| -> Vec<usize> { (0..l.lines.len()).filter(|i| !o.ignore_blank || !blank(&l.lines[*i])).collect() };
    let (ia, ib) = (kept(a), kept(b));
    let pairs = matches(ia.iter().map(|i| ka[*i].as_str()), ib.iter().map(|i| kb[*i].as_str()), MAX_D);
    let mut out: Vec<Hunk> = vec![];
    let (mut pa, mut pb) = (0, 0);
    for (i, j) in pairs.into_iter().map(|(i, j)| (ia[i], ib[j])).chain([(a.lines.len(), b.lines.len())]) {
        if i > pa || j > pb {
            let only_blank = o.ignore_blank && a.lines[pa..i].iter().all(blank) && b.lines[pb..j].iter().all(blank);
            let kind = if only_blank { HunkKind::Blank } else if i == pa { HunkKind::Insert } else if j == pb { HunkKind::Delete } else { HunkKind::Replace };
            out.push(Hunk { kind, a: pa..i, b: pb..j });
        }
        if i < a.lines.len() && j < b.lines.len() {
            match out.last_mut().filter(|h| h.kind == HunkKind::Equal && h.a.end == i && h.b.end == j) {
                Some(h) => (h.a.end, h.b.end) = (i + 1, j + 1),
                None => out.push(Hunk { kind: HunkKind::Equal, a: i..i + 1, b: j..j + 1 }),
            }
        }
        (pa, pb) = (i + 1, j + 1);
    }
    out
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    pub added: usize,
    pub deleted: usize,
    pub modified: usize,
    pub changes: usize,
}

pub fn stats(hunks: &[Hunk]) -> Stats {
    let mut s = Stats::default();
    for h in hunks.iter().filter(|h| h.is_change()) {
        let both = h.a.len().min(h.b.len());
        s.changes += 1;
        s.modified += both;
        s.deleted += h.a.len() - both;
        s.added += h.b.len() - both;
    }
    s
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Equal,
    Removed,
    Added,
}

fn tokens(s: &str, chars: bool) -> Vec<&str> {
    let class = |c: char| if c.is_whitespace() { 0 } else if c.is_alphanumeric() || c == '_' { 1 } else { 2 };
    let mut out = vec![];
    let mut start = 0;
    let mut previous = None;
    for (i, c) in s.char_indices() {
        let k = class(c);
        // a punctuation character is a word of its own
        if previous.is_some_and(|p| chars || p != k || k == 2) {
            out.push(&s[start..i]);
            start = i;
        }
        previous = Some(k);
    }
    if start < s.len() {
        out.push(&s[start..]);
    }
    out
}

/// The parts of two versions of a line, by words or by characters.
pub fn inline(a: &str, b: &str, chars: bool, ignore_case: bool) -> Vec<(Part, String)> {
    let (ta, tb) = (tokens(a, chars), tokens(b, chars));
    let key = |t: &[&str]| -> Vec<String> { t.iter().map(|x| if ignore_case { x.to_lowercase() } else { x.to_string() }).collect() };
    let (ka, kb) = (key(&ta), key(&tb));
    let mut out: Vec<(Part, String)> = vec![];
    let mut push = |p: Part, t: String| match out.last_mut() {
        _ if t.is_empty() => {}
        Some((last, text)) if *last == p => text.push_str(&t),
        _ => out.push((p, t)),
    };
    let (mut pa, mut pb) = (0, 0);
    for (i, j) in matches(ka.iter().map(String::as_str), kb.iter().map(String::as_str), 4000).into_iter().chain([(ta.len(), tb.len())]) {
        push(Part::Removed, ta[pa..i].concat());
        push(Part::Added, tb[pb..j].concat());
        if i < ta.len() {
            push(Part::Equal, tb[j].to_string());
        }
        (pa, pb) = (i + 1, j + 1);
    }
    out
}

/// One line of a side-by-side comparison; `None` where that side has no line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Row {
    Same(Option<usize>, Option<usize>),
    /// Lines left out between changes.
    Skipped(usize),
    /// A line of change number `.2`.
    Change(Option<usize>, Option<usize>, usize),
}

/// The rows of a comparison. With `context` only that many equal lines stay around each change.
pub fn rows(hunks: &[Hunk], context: Option<usize>) -> Vec<Row> {
    let mut out = vec![];
    let mut change = 0;
    for (n, h) in hunks.iter().enumerate() {
        let (la, lb) = (h.a.len(), h.b.len());
        let pair = |k: usize| ((k < la).then(|| h.a.start + k), (k < lb).then(|| h.b.start + k));
        match h.kind {
            HunkKind::Equal => {
                let c = context.unwrap_or(0);
                let head = if n == 0 { 0 } else { c };
                let tail = if n + 1 == hunks.len() { 0 } else { c };
                let skip = context.is_some() && la > head + tail + 1;
                for k in 0..la {
                    if skip && k >= head && k < la - tail {
                        if k == head {
                            out.push(Row::Skipped(la - head - tail));
                        }
                        continue;
                    }
                    let (x, y) = pair(k);
                    out.push(Row::Same(x, y));
                }
            }
            HunkKind::Blank => out.extend((0..la.max(lb)).map(pair).map(|(x, y)| Row::Same(x, y))),
            _ => {
                out.extend((0..la.max(lb)).map(pair).map(|(x, y)| Row::Change(x, y, change)));
                change += 1;
            }
        }
    }
    out
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// A comparison as one HTML page without any outside files.
pub fn html_report(names: (&str, &str), texts: (&str, &str), o: Options, context: Option<usize>, chars: bool) -> String {
    let (a, b) = (split_lines(texts.0), split_lines(texts.1));
    let h = hunks(&a, &b, o);
    let st = stats(&h);
    let mut out = String::new();
    let mut row = |class: &str, na: Option<usize>, l: &str, nb: Option<usize>, r: &str| {
        let n = |n: Option<usize>| n.map(|n| (n + 1).to_string()).unwrap_or_default();
        out.push_str(&format!("<tr class=\"{class}\"><td class=\"n\">{}</td><td class=\"t\">{l}</td><td class=\"n\">{}</td><td class=\"t\">{r}</td></tr>\n", n(na), n(nb)));
    };
    let text = |l: &Lines, i: Option<usize>| i.map(|i| escape(&l.lines[i])).unwrap_or_default();
    for r in rows(&h, context) {
        match r {
            Row::Same(x, y) => row("eq", x, &text(&a, x), y, &text(&b, y)),
            Row::Skipped(n) => row("skip", None, &format!("⋯ {n} unchanged line(s)"), None, ""),
            Row::Change(Some(x), Some(y), _) => {
                let parts = inline(&a.lines[x], &b.lines[y], chars, o.ignore_case);
                let side = |mine: Part, tag: &str| {
                    parts.iter().filter(|(p, _)| *p == mine || *p == Part::Equal).map(|(p, t)| if *p == mine { format!("<{tag}>{}</{tag}>", escape(t)) } else { escape(t) }).collect::<String>()
                };
                row("mod", Some(x), &side(Part::Removed, "del"), Some(y), &side(Part::Added, "ins"));
            }
            Row::Change(x, None, _) => row("del", x, &text(&a, x), None, ""),
            Row::Change(None, y, _) => row("add", None, "", y, &text(&b, y)),
        }
    }
    let (l, r) = (escape(names.0), escape(names.1));
    format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>Comparison: {l} vs {r}</title><style>\n{REPORT_STYLE}</style></head><body><h1>Comparison report</h1>\n<p><b>Left:</b> {l}<br><b>Right:</b> {r}</p>\n<p class=\"sum\"><span>{} difference(s)</span><span>{} added</span><span>{} deleted</span><span>{} modified</span></p>\n<table>{out}</table><p style=\"color:#888\">Generated by TextMason.</p></body></html>",
        st.changes, st.added, st.deleted, st.modified
    )
}

const REPORT_STYLE: &str = "body{font:13px/1.45 system-ui,sans-serif;margin:20px;color:#222}h1{font-size:18px}table{border-collapse:collapse;width:100%;table-layout:fixed}
td{vertical-align:top;padding:1px 6px;font-family:Consolas,Menlo,monospace;white-space:pre-wrap;word-break:break-all}td.n{width:48px;color:#888;text-align:right}
tr.add td.t:last-child,tr.add td.n:nth-child(3){background:#e6ffec}tr.del td.t:nth-child(2),tr.del td.n:first-child{background:#ffebe9}
tr.mod td{background:#fff8e6}del{background:#ffc7c2;text-decoration:none}ins{background:#b4f0c0;text-decoration:none}tr.skip td{color:#888;background:#f4f4f4;font-style:italic}
.sum span{margin-right:16px}
";
