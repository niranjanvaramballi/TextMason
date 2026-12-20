//! Selections are character offsets into the rope. `anchor` stays put while extending, `head` is where the caret is
//! drawn; `goal` remembers the screen column for vertical movement across short lines.
use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Selection {
    pub anchor: usize,
    pub head: usize,
    pub goal: Option<usize>,
}

impl Selection {
    pub fn caret(pos: usize) -> Self {
        Self { anchor: pos, head: pos, goal: None }
    }
    pub fn new(anchor: usize, head: usize) -> Self {
        Self { anchor, head, goal: None }
    }
    pub fn start(&self) -> usize {
        self.anchor.min(self.head)
    }
    pub fn end(&self) -> usize {
        self.anchor.max(self.head)
    }
    pub fn range(&self) -> Range<usize> {
        self.start()..self.end()
    }
    pub fn is_empty(&self) -> bool {
        self.anchor == self.head
    }
    pub fn reversed(&self) -> bool {
        self.head < self.anchor
    }
    /// Move the caret; without `extend` the selection collapses onto it.
    pub fn moved(&self, head: usize, extend: bool) -> Self {
        Self { anchor: if extend { self.anchor } else { head }, head, goal: None }
    }
}

/// Sort selections and merge the ones that overlap (or carets that sit on the same spot). Returns the new index of
/// the primary selection.
pub fn normalize(sels: &mut Vec<Selection>, primary: usize) -> usize {
    if sels.is_empty() {
        sels.push(Selection::caret(0));
        return 0;
    }
    let primary_sel = sels[primary.min(sels.len() - 1)];
    let mut order: Vec<Selection> = std::mem::take(sels);
    order.sort_by_key(|s| (s.start(), s.end()));
    let mut new_primary = 0;
    for s in order {
        let is_primary = s == primary_sel;
        if let Some(last) = sels.last_mut() {
            let touches = s.start() < last.end() || (s.start() == last.end() && (s.is_empty() || last.is_empty()));
            if touches {
                let (start, end) = (last.start(), last.end().max(s.end()));
                *last = if last.reversed() { Selection::new(end, start) } else { Selection::new(start, end) };
                if is_primary {
                    new_primary = sels.len() - 1;
                }
                continue;
            }
        }
        sels.push(s);
        if is_primary {
            new_primary = sels.len() - 1;
        }
    }
    new_primary
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn basics() {
        let s = Selection::new(5, 2);
        assert_eq!((s.start(), s.end(), s.range()), (2, 5, 2..5));
        assert!(s.reversed() && !s.is_empty());
        assert_eq!(s.moved(7, true), Selection::new(5, 7));
        assert_eq!(s.moved(7, false), Selection::caret(7));
    }

    #[test]
    fn normalize_sorts_and_merges() {
        let mut v = vec![Selection::caret(9), Selection::new(1, 4), Selection::new(3, 6), Selection::caret(9)];
        let p = normalize(&mut v, 0);
        assert_eq!(v, vec![Selection::new(1, 6), Selection::caret(9)]);
        assert_eq!(p, 1);
    }

    #[test]
    fn normalize_keeps_touching_non_empty_selections_apart_and_direction() {
        let mut v = vec![Selection::new(5, 2), Selection::new(5, 8)];
        assert_eq!(normalize(&mut v, 1), 1);
        assert_eq!(v.len(), 2);
        let mut v = vec![Selection::new(6, 2), Selection::new(4, 9)];
        normalize(&mut v, 0);
        assert_eq!(v, vec![Selection::new(9, 2)]);
        let mut v = vec![Selection::new(2, 5), Selection::caret(5)];
        assert_eq!(normalize(&mut v, 1), 0);
        assert_eq!(v, vec![Selection::new(2, 5)]);
    }

    #[test]
    fn normalize_never_leaves_no_selection() {
        let mut v = vec![];
        assert_eq!(normalize(&mut v, 3), 0);
        assert_eq!(v, vec![Selection::caret(0)]);
    }
}
