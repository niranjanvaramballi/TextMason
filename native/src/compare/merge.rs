//! Two-way and three-way merges as a list of chunks with a decision for each, undo, and Git's conflict markers.
//! Nothing here knows about the UI; an unresolved conflict always shows as markers and blocks saving.
use super::diff::{line_key, matches, split_lines, Lines, Options};
use std::ops::Range;

const MAX_D: usize = 2000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Stable,
    /// Only this side changed the lines.
    Left,
    Right,
    /// Both sides made the same change.
    Both,
    Conflict,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Decision {
    Left,
    Right,
    /// Left, then right.
    Both,
    BothRl,
    Base,
    Manual(Vec<String>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chunk {
    pub kind: Kind,
    pub base: Vec<String>,
    pub left: Vec<String>,
    pub right: Vec<String>,
    /// There is no common ancestor for this chunk.
    pub two_way: bool,
    pub decision: Option<Decision>,
    /// Decided without the user, because only one side changed.
    pub auto: bool,
}

impl Chunk {
    fn new(kind: Kind, base: &[String], left: &[String], right: &[String], two_way: bool) -> Self {
        Self { kind, base: base.to_vec(), left: left.to_vec(), right: right.to_vec(), two_way, decision: None, auto: false }
    }

    pub fn is_unresolved(&self) -> bool {
        self.kind != Kind::Stable && self.decision.is_none()
    }
}

fn pairs(a: &[String], b: &[String]) -> Vec<(usize, usize)> {
    matches(a.iter().map(String::as_str), b.iter().map(String::as_str), MAX_D)
}

pub fn merge3(base: &[String], left: &[String], right: &[String], o: Options) -> Vec<Chunk> {
    let keys = |l: &[String]| -> Vec<String> { l.iter().map(|x| line_key(x, "", o)).collect() };
    let (kb, kl, kr) = (keys(base), keys(left), keys(right));
    let to = |k: &[String]| {
        let mut m = vec![None; base.len()];
        pairs(&kb, k).into_iter().for_each(|(i, j)| m[i] = Some(j));
        m
    };
    let (ml, mr) = (to(&kl), to(&kr));
    let mut out = vec![];
    let (mut i, mut j, mut r) = (0, 0, 0);
    loop {
        let same = (i..base.len()).take_while(|k| ml[*k] == Some(j + k - i) && mr[*k] == Some(r + k - i)).count();
        if same > 0 {
            out.push(Chunk::new(Kind::Stable, &base[i..i + same], &left[j..j + same], &right[r..r + same], false));
            (i, j, r) = (i + same, j + same, r + same);
        }
        if i >= base.len() && j >= left.len() && r >= right.len() {
            return out;
        }
        let next = (i..base.len()).find_map(|k| Some((k, ml[k]?, mr[k]?))).unwrap_or((base.len(), left.len(), right.len()));
        let (b, l, h) = (&kb[i..next.0], &kl[j..next.1], &kr[r..next.2]);
        let kind = match (b == l, b == h) {
            (true, true) => Kind::Stable,
            (true, false) => Kind::Right,
            (false, true) => Kind::Left,
            _ if l == h => Kind::Both,
            _ => Kind::Conflict,
        };
        out.push(Chunk::new(kind, &base[i..next.0], &left[j..next.1], &right[r..next.2], false));
        (i, j, r) = next;
    }
}

/// Without a common ancestor every difference is a decision.
pub fn merge2(left: &[String], right: &[String], o: Options) -> Vec<Chunk> {
    let keys = |l: &[String]| -> Vec<String> { l.iter().map(|x| line_key(x, "", o)).collect() };
    let mut out: Vec<Chunk> = vec![];
    let (mut pl, mut pr) = (0, 0);
    for (i, j) in pairs(&keys(left), &keys(right)).into_iter().chain([(left.len(), right.len())]) {
        if i > pl || j > pr {
            out.push(Chunk::new(Kind::Conflict, &[], &left[pl..i], &right[pr..j], true));
        }
        if i < left.len() && j < right.len() {
            match out.last_mut().filter(|c| c.kind == Kind::Stable) {
                Some(c) => {
                    c.base.push(left[i].clone());
                    c.left.push(left[i].clone());
                    c.right.push(right[j].clone());
                }
                None => out.push(Chunk::new(Kind::Stable, &left[i..=i], &left[i..=i], &right[j..=j], true)),
            }
        }
        (pl, pr) = (i + 1, j + 1);
    }
    out
}

// ---- conflict markers

const START: &str = "<<<<<<<";
const BASE: &str = "|||||||";
const SEPARATOR: &str = "=======";
const END: &str = ">>>>>>>";

fn is_mark(line: &str, mark: &str) -> bool {
    line.strip_prefix(mark).is_some_and(|r| r.is_empty() || r.starts_with(' '))
}

pub fn has_markers(text: &str) -> bool {
    let has = |f: &dyn Fn(&str) -> bool| text.split(['\r', '\n']).any(f);
    has(&|l| is_mark(l, START)) && has(&|l| is_mark(l, END)) && has(&|l| l == SEPARATOR)
}

/// The two names after the first markers, for the titles of the sides.
pub type Labels = (String, String);

/// Read conflict blocks (merge and diff3 style). A block that does not end is an error.
pub fn parse_markers(text: &str) -> Result<(Vec<Chunk>, Labels), String> {
    let lines = split_lines(text).lines;
    let mut out: Vec<Chunk> = vec![];
    let mut labels: Option<Labels> = None;
    let mut stable: Vec<String> = vec![];
    let mut n = 0;
    while n < lines.len() {
        if !is_mark(&lines[n], START) {
            stable.push(lines[n].clone());
            n += 1;
            continue;
        }
        if !stable.is_empty() {
            out.push(Chunk::new(Kind::Stable, &stable, &stable, &stable, false));
            stable.clear();
        }
        let first = n;
        let label = |l: &str| l.get(8..).unwrap_or_default().to_string();
        let mut c = Chunk::new(Kind::Conflict, &[], &[], &[], true);
        let mut part = 0; // left, base, right
        loop {
            n += 1;
            let Some(l) = lines.get(n) else { return Err(format!("Unterminated conflict block starting at line {}", first + 1)) };
            match part {
                0 if is_mark(l, BASE) => (part, c.two_way) = (1, false),
                0 | 1 if l == SEPARATOR => part = 2,
                2 if is_mark(l, END) => break,
                0 => c.left.push(l.clone()),
                1 => c.base.push(l.clone()),
                _ => c.right.push(l.clone()),
            }
        }
        labels.get_or_insert_with(|| (label(&lines[first]), label(&lines[n])));
        out.push(c);
        n += 1;
    }
    if !stable.is_empty() {
        out.push(Chunk::new(Kind::Stable, &stable, &stable, &stable, false));
    }
    Ok((out, labels.unwrap_or_default()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Keep {
    Left,
    Right,
    Both,
    Base,
}

pub fn strip_markers(text: &str, keep: Keep) -> Result<String, String> {
    let Lines { eols, .. } = split_lines(text);
    let eol = eols.iter().find(|e| !e.is_empty()).copied().unwrap_or("\n");
    let mut out: Vec<String> = vec![];
    for c in parse_markers(text)?.0 {
        match (c.kind, keep) {
            (Kind::Stable, _) | (_, Keep::Left) => out.extend(c.left),
            (_, Keep::Right) => out.extend(c.right),
            (_, Keep::Both) => out.extend(c.left.into_iter().chain(c.right)),
            (_, Keep::Base) => out.extend(c.base),
        }
    }
    let mut s = out.join(eol);
    if text.ends_with(['\r', '\n']) {
        s.push_str(eol);
    }
    Ok(s)
}

// ---- the session

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Summary {
    pub stable: usize,
    pub auto_merged: usize,
    pub conflicts: usize,
    pub unresolved: usize,
    pub left: usize,
    pub right: usize,
    pub both: usize,
    pub base: usize,
    pub manual: usize,
}

type Before = (usize, Option<Decision>, bool);

pub struct Session {
    pub chunks: Vec<Chunk>,
    pub three_way: bool,
    pub labels: Labels,
    pub eol: &'static str,
    pub final_eol: bool,
    pub dirty: bool,
    undo: Vec<Vec<Before>>,
}

fn dominant_eol(eols: &[&'static str]) -> &'static str {
    let n = |e: &str| eols.iter().filter(|x| **x == e).count();
    let (crlf, lf, cr) = (n("\r\n"), n("\n"), n("\r"));
    if crlf > lf && crlf >= cr { "\r\n" } else if cr > lf { "\r" } else { "\n" }
}

impl Session {
    pub fn new(chunks: Vec<Chunk>, three_way: bool, auto_merge: bool) -> Self {
        let mut s = Self { chunks, three_way, labels: ("left".into(), "right".into()), eol: "\n", final_eol: false, dirty: false, undo: vec![] };
        for c in s.chunks.iter_mut().filter(|_| auto_merge) {
            let decision = match c.kind {
                Kind::Left | Kind::Both => Decision::Left,
                Kind::Right => Decision::Right,
                Kind::Stable | Kind::Conflict => continue,
            };
            (c.decision, c.auto) = (Some(decision), true);
        }
        s
    }

    /// Two-way without `base`. The result keeps the left text's line ending and final newline.
    pub fn from_texts(base: Option<&str>, left: &str, right: &str, o: Options, auto_merge: bool) -> Self {
        let (l, r) = (split_lines(left), split_lines(right));
        let mut s = match base {
            Some(b) => Self::new(merge3(&split_lines(b).lines, &l.lines, &r.lines, o), true, auto_merge),
            None => Self::new(merge2(&l.lines, &r.lines, o), false, auto_merge),
        };
        s.eol = dominant_eol(&l.eols);
        s.final_eol = l.eols.last().is_some_and(|e| !e.is_empty());
        s
    }

    pub fn from_markers(text: &str) -> Result<Self, String> {
        let (chunks, labels) = parse_markers(text)?;
        let eols = split_lines(text).eols;
        let three_way = chunks.iter().any(|c| c.kind == Kind::Conflict && !c.two_way);
        let mut s = Self::new(chunks, three_way, false);
        let or = |l: String, d: &str| if l.is_empty() { d.to_string() } else { l };
        s.labels = (or(labels.0, "ours"), or(labels.1, "theirs"));
        s.eol = dominant_eol(&eols);
        s.final_eol = eols.last().is_some_and(|e| !e.is_empty());
        Ok(s)
    }

    pub fn changes(&self) -> Vec<usize> {
        (0..self.chunks.len()).filter(|i| self.chunks[*i].kind != Kind::Stable).collect()
    }

    pub fn conflicts(&self) -> Vec<usize> {
        (0..self.chunks.len()).filter(|i| self.chunks[*i].kind == Kind::Conflict).collect()
    }

    pub fn unresolved(&self) -> usize {
        self.chunks.iter().filter(|c| c.is_unresolved()).count()
    }

    pub fn lines_of(&self, c: &Chunk) -> Vec<String> {
        let join = |a: &[String], b: &[String]| a.iter().chain(b).cloned().collect();
        match &c.decision {
            _ if c.kind == Kind::Stable => c.left.clone(),
            Some(Decision::Left) => c.left.clone(),
            Some(Decision::Right) => c.right.clone(),
            Some(Decision::Both) => join(&c.left, &c.right),
            Some(Decision::BothRl) => join(&c.right, &c.left),
            Some(Decision::Base) => c.base.clone(),
            Some(Decision::Manual(l)) => l.clone(),
            None => {
                let mut out = vec![format!("{START} {}", self.labels.0)];
                out.extend(c.left.iter().cloned());
                if self.three_way && !c.two_way {
                    out.push(format!("{BASE} base"));
                    out.extend(c.base.iter().cloned());
                }
                out.push(SEPARATOR.into());
                out.extend(c.right.iter().cloned());
                out.push(format!("{END} {}", self.labels.1));
                out
            }
        }
    }

    /// The result, and which of its lines each chunk gave.
    pub fn layout(&self) -> (Vec<String>, Vec<Range<usize>>) {
        let (mut lines, mut ranges) = (vec![], vec![]);
        for c in &self.chunks {
            let start = lines.len();
            lines.extend(self.lines_of(c));
            ranges.push(start..lines.len());
        }
        (lines, ranges)
    }

    pub fn result(&self, eol: &str) -> String {
        let lines = self.layout().0;
        let mut s = lines.join(eol);
        if self.final_eol && !lines.is_empty() {
            s.push_str(eol);
        }
        s
    }

    fn remember(&self, i: usize) -> Before {
        (i, self.chunks[i].decision.clone(), self.chunks[i].auto)
    }

    /// False when there is nothing to decide at `i`.
    pub fn resolve(&mut self, i: usize, d: Decision) -> bool {
        if self.chunks.get(i).is_none_or(|c| c.kind == Kind::Stable) {
            return false;
        }
        self.undo.push(vec![self.remember(i)]);
        (self.chunks[i].decision, self.chunks[i].auto, self.dirty) = (Some(d), false, true);
        true
    }

    /// The same decision for every change, as one undo step. Returns how many there were.
    pub fn resolve_all(&mut self, d: &Decision) -> usize {
        let all = self.changes();
        if !all.is_empty() {
            self.undo.push(all.iter().map(|i| self.remember(*i)).collect());
            self.dirty = true;
        }
        all.iter().for_each(|i| (self.chunks[*i].decision, self.chunks[*i].auto) = (Some(d.clone()), false));
        all.len()
    }

    pub fn undo(&mut self) -> bool {
        let Some(batch) = self.undo.pop() else { return false };
        batch.into_iter().for_each(|(i, d, auto)| (self.chunks[i].decision, self.chunks[i].auto) = (d, auto));
        self.dirty = true;
        true
    }

    /// Why the result must not be written yet.
    pub fn cannot_save(&self) -> Option<String> {
        if self.unresolved() > 0 {
            return Some(format!("{} unresolved conflict(s)", self.unresolved()));
        }
        let left = self.layout().0.iter().position(|l| is_mark(l, START) || is_mark(l, END))?;
        Some(format!("Conflict marker left on result line {}", left + 1))
    }

    pub fn summary(&self) -> Summary {
        let mut s = Summary::default();
        for c in &self.chunks {
            if c.kind == Kind::Stable {
                s.stable += 1;
                continue;
            }
            s.conflicts += usize::from(c.kind == Kind::Conflict);
            *match &c.decision {
                _ if c.auto => &mut s.auto_merged,
                None => &mut s.unresolved,
                Some(Decision::Left) => &mut s.left,
                Some(Decision::Right) => &mut s.right,
                Some(Decision::Both | Decision::BothRl) => &mut s.both,
                Some(Decision::Base) => &mut s.base,
                Some(Decision::Manual(_)) => &mut s.manual,
            } += 1;
        }
        s
    }
}

/// The entry of `list` after `from`, going round at the end.
pub fn next(from: Option<usize>, list: &[usize]) -> Option<usize> {
    list.iter().find(|i| from.is_none_or(|f| **i > f)).or(list.first()).copied()
}

pub fn previous(from: Option<usize>, list: &[usize]) -> Option<usize> {
    list.iter().rev().find(|i| from.is_some_and(|f| **i < f)).or(list.last()).copied()
}
