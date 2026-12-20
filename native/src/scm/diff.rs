//! Line diff for the Source Control diff view, computed with `similar` (Myers, with a time limit so a huge file
//! cannot freeze the window). The view draws these rows; nothing here knows about GPUI.
use similar::{Algorithm, DiffOp};
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Same,
    Removed,
    Added,
    /// Side by side only: a removed line opposite the added line that replaced it.
    Changed,
}

/// One side-by-side row: the old line on the left, the new one on the right (1-based numbers).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SideRow {
    pub left: Option<(usize, String)>,
    pub right: Option<(usize, String)>,
    pub kind: Kind,
}

/// One inline row: unchanged lines carry both numbers, removed lines the old one, added lines the new one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InlineRow {
    pub old: Option<usize>,
    pub new: Option<usize>,
    pub text: String,
    pub kind: Kind,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Diff {
    pub side: Vec<SideRow>,
    pub inline: Vec<InlineRow>,
    pub added: usize,
    pub removed: usize,
}

fn lines(text: &str) -> Vec<&str> {
    if text.is_empty() {
        return vec![];
    }
    let t = text.strip_suffix('\n').unwrap_or(text);
    t.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)).collect()
}

pub fn compute(old: &str, new: &str) -> Diff {
    let (a, b) = (lines(old), lines(new));
    let deadline = std::time::Instant::now().checked_add(Duration::from_secs(2));
    let ops = similar::capture_diff_slices_deadline(Algorithm::Myers, &a, &b, deadline);
    let mut d = Diff::default();
    let mut removed: Vec<usize> = vec![];
    let mut added: Vec<usize> = vec![];
    let flush = |d: &mut Diff, removed: &mut Vec<usize>, added: &mut Vec<usize>| {
        for k in 0..removed.len().max(added.len()) {
            let l = removed.get(k).map(|&i| (i + 1, a[i].to_string()));
            let r = added.get(k).map(|&i| (i + 1, b[i].to_string()));
            let kind = match (&l, &r) {
                (Some(_), Some(_)) => Kind::Changed,
                (Some(_), None) => Kind::Removed,
                _ => Kind::Added,
            };
            d.side.push(SideRow { left: l, right: r, kind });
        }
        d.inline.extend(removed.iter().map(|&i| InlineRow { old: Some(i + 1), new: None, text: a[i].to_string(), kind: Kind::Removed }));
        d.inline.extend(added.iter().map(|&i| InlineRow { old: None, new: Some(i + 1), text: b[i].to_string(), kind: Kind::Added }));
        d.removed += removed.len();
        d.added += added.len();
        removed.clear();
        added.clear();
    };
    for op in ops {
        match op {
            DiffOp::Equal { old_index, new_index, len } => {
                flush(&mut d, &mut removed, &mut added);
                for k in 0..len {
                    let (o, n) = (old_index + k, new_index + k);
                    d.side.push(SideRow { left: Some((o + 1, a[o].to_string())), right: Some((n + 1, b[n].to_string())), kind: Kind::Same });
                    d.inline.push(InlineRow { old: Some(o + 1), new: Some(n + 1), text: b[n].to_string(), kind: Kind::Same });
                }
            }
            DiffOp::Delete { old_index, old_len, .. } => removed.extend(old_index..old_index + old_len),
            DiffOp::Insert { new_index, new_len, .. } => added.extend(new_index..new_index + new_len),
            DiffOp::Replace { old_index, old_len, new_index, new_len } => {
                removed.extend(old_index..old_index + old_len);
                added.extend(new_index..new_index + new_len);
            }
        }
    }
    flush(&mut d, &mut removed, &mut added);
    d
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pairs_changes_side_by_side_and_lists_them_inline() {
        let d = compute("a\nb\nc\nd\n", "a\nB\nc\nd\ne\n");
        assert_eq!((d.added, d.removed), (2, 1));
        assert_eq!(d.side.len(), 5);
        assert_eq!(d.side[1], SideRow { left: Some((2, "b".into())), right: Some((2, "B".into())), kind: Kind::Changed });
        assert_eq!(d.side[4], SideRow { left: None, right: Some((5, "e".into())), kind: Kind::Added });
        let kinds: Vec<Kind> = d.inline.iter().map(|r| r.kind).collect();
        assert_eq!(kinds, [Kind::Same, Kind::Removed, Kind::Added, Kind::Same, Kind::Same, Kind::Added]);
        assert_eq!(d.inline[1], InlineRow { old: Some(2), new: None, text: "b".into(), kind: Kind::Removed });
        assert_eq!(d.inline[3], InlineRow { old: Some(3), new: Some(3), text: "c".into(), kind: Kind::Same });
    }

    #[test]
    fn removals_new_files_crlf_and_empty_texts() {
        let d = compute("x\r\ny\r\nz\r\n", "x\r\nz\r\n");
        assert_eq!((d.added, d.removed), (0, 1));
        assert_eq!(d.side[1], SideRow { left: Some((2, "y".into())), right: None, kind: Kind::Removed });
        let n = compute("", "one\ntwo");
        assert_eq!((n.added, n.removed, n.side.len()), (2, 0, 2));
        assert!(n.side.iter().all(|r| r.kind == Kind::Added && r.left.is_none()));
        assert_eq!(compute("", ""), Diff::default());
        assert_eq!(compute("\n", "").side.len(), 1);
        let blank = compute("\n\n", "\n");
        assert_eq!((blank.removed, blank.added), (1, 0));
        assert_eq!(lines("a\n\nb"), ["a", "", "b"]);
    }
}
