//! Folding regions from indentation: a line folds when the lines after it are indented deeper, up to the next line that
//! is not. It works the same for every language, for plain text and for files too large to parse.
use ropey::Rope;

/// Lines `start + 1 ..= end` hide behind line `start`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fold {
    pub start: usize,
    pub end: usize,
}

/// Screen columns of leading blanks; `None` for a line with nothing else on it.
fn indent(rope: &Rope, line: usize, tab: usize) -> Option<usize> {
    let tab = tab.max(1);
    let mut w = 0;
    for c in rope.line(line).chars() {
        match c {
            ' ' => w += 1,
            '\t' => w += tab - w % tab,
            c if c.is_whitespace() => return None,
            _ => return Some(w),
        }
    }
    None
}

/// Cheap test for the arrow in the gutter: is the next line with text indented deeper?
pub fn is_foldable(rope: &Rope, line: usize, tab: usize) -> bool {
    /// More blank lines than this in a row end a region.
    const MAX_GAP: usize = 100;
    let Some(own) = (line < rope.len_lines()).then(|| indent(rope, line, tab)).flatten() else { return false };
    (line + 1..rope.len_lines()).take(MAX_GAP).find_map(|l| indent(rope, l, tab)).is_some_and(|next| next > own)
}

pub fn fold_at(rope: &Rope, line: usize, tab: usize) -> Option<Fold> {
    if !is_foldable(rope, line, tab) {
        return None;
    }
    let own = indent(rope, line, tab)?;
    let mut end = line;
    for l in line + 1..rope.len_lines() {
        match indent(rope, l, tab) {
            Some(i) if i <= own => break,
            Some(_) => end = l,
            None => {}
        }
    }
    Some(Fold { start: line, end })
}

/// The innermost region that `line` starts or lies in.
pub fn fold_around(rope: &Rope, line: usize, tab: usize) -> Option<Fold> {
    if let Some(f) = fold_at(rope, line, tab) {
        return Some(f);
    }
    // a blank line belongs to the region of the text before it
    let from = (0..=line).rev().find(|l| indent(rope, *l, tab).is_some())?;
    let mut depth = indent(rope, from, tab)?;
    if from < line {
        depth += 1;
    }
    for l in (0..=from).rev() {
        let Some(i) = indent(rope, l, tab).filter(|i| *i < depth) else { continue };
        if let Some(f) = fold_at(rope, l, tab).filter(|f| f.end >= line) {
            return Some(f);
        }
        depth = i;
    }
    None
}

/// Every region of the text, by start line, in one pass.
pub fn all_folds(rope: &Rope, tab: usize) -> Vec<Fold> {
    let mut out: Vec<Fold> = vec![];
    // (line, indent) of the lines whose region is still open
    let mut open: Vec<(usize, usize)> = vec![];
    let mut last_text = 0;
    let close = |open: &mut Vec<(usize, usize)>, down_to: usize, last: usize, out: &mut Vec<Fold>| {
        while let Some((start, _)) = open.pop_if(|(_, i)| *i >= down_to) {
            if last > start {
                out.push(Fold { start, end: last });
            }
        }
    };
    for l in 0..rope.len_lines() {
        let Some(i) = indent(rope, l, tab) else { continue };
        close(&mut open, i, last_text, &mut out);
        open.push((l, i));
        last_text = l;
    }
    close(&mut open, 0, last_text, &mut out);
    out.sort_by_key(|f| f.start);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const SRC: &str = "fn a() {\n    if x {\n        y\n    }\n\n    z\n}\n\nfn b() {}\nlist:\n\t- one\n\n\n";

    #[test]
    fn regions_follow_indentation() {
        let r = Rope::from_str(SRC);
        assert_eq!(fold_at(&r, 0, 4), Some(Fold { start: 0, end: 5 }));
        assert_eq!(fold_at(&r, 1, 4), Some(Fold { start: 1, end: 2 }));
        for l in [2, 3, 4, 6, 8, 10, 99] {
            assert_eq!(fold_at(&r, l, 4), None, "line {l}");
        }
        assert_eq!(fold_at(&r, 9, 4), Some(Fold { start: 9, end: 10 }), "blank lines at the end stay visible");
        assert_eq!(all_folds(&r, 4), vec![Fold { start: 0, end: 5 }, Fold { start: 1, end: 2 }, Fold { start: 9, end: 10 }]);
        for f in all_folds(&r, 4) {
            assert_eq!(fold_at(&r, f.start, 4), Some(f));
        }
    }

    #[test]
    fn the_region_around_a_line() {
        let r = Rope::from_str(SRC);
        assert_eq!(fold_around(&r, 2, 4), Some(Fold { start: 1, end: 2 }));
        assert_eq!(fold_around(&r, 3, 4), Some(Fold { start: 0, end: 5 }));
        assert_eq!(fold_around(&r, 4, 4), Some(Fold { start: 0, end: 5 }), "a blank line inside");
        assert_eq!(fold_around(&r, 6, 4), None);
        assert_eq!(fold_around(&r, 8, 4), None);
        assert_eq!(fold_around(&Rope::from_str("\n\n"), 1, 4), None);
    }
}
