//! The cases of the former JavaScript engine's tests, plus a check against a plain dynamic-programming LCS.
use super::diff::*;
use super::merge::{self, has_markers, merge2, merge3, next, parse_markers, previous, strip_markers, Decision, Keep, Kind, Session, Summary};

fn m(a: &[&str], b: &[&str], d: usize) -> Vec<(usize, usize)> {
    matches(a.iter().copied(), b.iter().copied(), d)
}

fn d(a: &str, b: &str, o: Options) -> Vec<Hunk> {
    hunks(&split_lines(a), &split_lines(b), o)
}

fn changes(a: &str, b: &str, o: Options) -> usize {
    stats(&d(a, b, o)).changes
}

const O: Options = Options { ignore_case: false, ignore_whitespace: false, ignore_blank: false, ignore_eol: true };

#[test]
fn lines_keep_their_terminators() {
    let l = split_lines("a\r\nb\nc");
    assert_eq!((l.lines, l.eols), (vec!["a".to_string(), "b".into(), "c".into()], vec!["\r\n", "\n", ""]));
    assert_eq!(split_lines(""), Lines { lines: vec!["".into()], eols: vec![""] });
    assert_eq!(split_lines("x\r").eols, ["\r"]);
}

#[test]
fn keys_follow_the_ignore_options() {
    assert_eq!(line_key("  A  b ", "\n", Options { ignore_whitespace: true, ignore_case: true, ..O }), "a b");
    let strict = Options { ignore_eol: false, ..O };
    assert_ne!(line_key("a", "\r\n", strict), line_key("a", "\n", strict));
    assert_eq!(line_key("a", "\r\n", O), line_key("a", "\n", O));
}

#[test]
fn matches_are_a_longest_common_subsequence() {
    let mut seed = 7u64;
    let mut random = |n: u64| {
        seed = (seed * 1103515245 + 12345) % 2147483648;
        (seed >> 8) % n
    };
    for _ in 0..400 {
        let mut word = || -> Vec<&str> { (0..random(25)).map(|_| ["a", "b", "c", "d"][random(4) as usize]).collect() };
        let (a, b) = (word(), word());
        let got = m(&a, &b, 2000);
        assert!(got.windows(2).all(|w| w[0].0 < w[1].0 && w[0].1 < w[1].1) && got.iter().all(|(i, j)| a[*i] == b[*j]));
        let mut l = vec![vec![0; b.len() + 1]; a.len() + 1];
        for i in (0..a.len()).rev() {
            for j in (0..b.len()).rev() {
                l[i][j] = if a[i] == b[j] { l[i + 1][j + 1] + 1 } else { l[i + 1][j].max(l[i][j + 1]) };
            }
        }
        assert_eq!(got.len(), l[0][0], "{a:?} {b:?}");
    }
}

#[test]
fn very_different_texts() {
    let side = |c: &str| -> Vec<String> { ["s".to_string()].into_iter().chain((0..50).map(|i| format!("{c}{i}"))).chain(["e".into()]).collect() };
    let (a, b) = (side("a"), side("b"));
    assert_eq!(matches(a.iter().map(String::as_str), b.iter().map(String::as_str), 3), [(0, 0), (51, 51)]);
    assert!(m(&[], &["x"], 9).is_empty());
    assert_eq!(m(&["s", "a", "b", "e"], &["s", "c", "d", "e"], 0), [(0, 0), (3, 3)]);
    assert_eq!(m(&["u", "p", "v"], &["v", "q", "u"], 0).len(), 1, "of two crossing anchors one is kept");
    // more than MAX_D edits: lines that are unique on both sides still line up
    let (a, b): (Vec<String>, Vec<String>) = (0..6000).map(|i| (format!("L{i}"), format!("{}{i}", if i % 2 == 1 { "X" } else { "L" }))).unzip();
    let s = stats(&d(&a.join("\n"), &b.join("\n"), O));
    assert_eq!((s.modified, s.changes), (3000, 3000));
}

#[test]
fn hunks_and_their_statistics() {
    assert_eq!(changes("a\nb\n", "a\nb\n", O), 0);
    assert_eq!(d("a\nc", "a\nb\nc", O)[1], Hunk { kind: HunkKind::Insert, a: 1..1, b: 1..2 });
    assert_eq!(d("a\nb\nc", "a\nc", O)[1].kind, HunkKind::Delete);
    assert_eq!(stats(&d("a\nb\nc", "a\nB\nc\nd\ne", O)), Stats { added: 2, deleted: 0, modified: 1, changes: 2 });
    assert_eq!(stats(&d("a\nb\nc", "a", O)), Stats { added: 0, deleted: 2, modified: 0, changes: 1 });
}

#[test]
fn ignoring_whitespace_case_blank_lines_and_line_endings() {
    assert_eq!(changes("a  b\n", "a b\n", Options { ignore_whitespace: true, ..O }), 0);
    assert_eq!((changes("ABC", "abc", Options { ignore_case: true, ..O }), changes("ABC", "abc", O)), (0, 1));
    let blank = Options { ignore_blank: true, ..O };
    assert_eq!((changes("a\n\n\nb", "a\nb\n\n", blank), changes("a\n\nb", "a\nx\nb", blank)), (0, 1));
    assert_eq!((changes("a\r\nb", "a\nb", Options { ignore_eol: false, ..O }), changes("a\r\nb", "a\nb", O)), (1, 0));
    assert_eq!((changes("a", "a\n", O), changes("a\n", "a", O), changes("a\r\n", "a\n", O)), (1, 1, 0), "a missing final newline counts");
    assert_eq!(d("x\n\ny", "x\ny", blank).iter().map(|h| h.kind).collect::<Vec<_>>(), [HunkKind::Equal, HunkKind::Blank, HunkKind::Equal]);
}

#[test]
fn words_and_characters_inside_a_line() {
    let own = |v: &[(Part, &str)]| v.iter().map(|(p, t)| (*p, t.to_string())).collect::<Vec<_>>();
    use Part::*;
    assert_eq!(inline("the quick fox", "the slow fox", false, false), own(&[(Equal, "the "), (Removed, "quick"), (Added, "slow"), (Equal, " fox")]));
    assert_eq!(inline("cat", "cut", true, false), own(&[(Equal, "c"), (Removed, "a"), (Added, "u"), (Equal, "t")]));
    assert_eq!(inline("Abc", "abc", false, true), own(&[(Equal, "abc")]));
    assert_eq!(inline("a();", "a[];", false, false), own(&[(Equal, "a"), (Removed, "()"), (Added, "[]"), (Equal, ";")]));
    assert!(inline("", "", false, false).is_empty());
}

#[test]
fn rows_leave_out_long_equal_stretches() {
    let a: Vec<String> = (0..20).map(|i| i.to_string()).collect();
    let b = a.join("\n").replace("\n10\n", "\nX\nY\n");
    let h = d(&a.join("\n"), &b, O);
    let r = rows(&h, Some(2));
    assert_eq!(r[0], Row::Skipped(8));
    assert_eq!(&r[3..5], [Row::Change(Some(10), Some(10), 0), Row::Change(None, Some(11), 0)]);
    assert_eq!((r.len(), r.last()), (8, Some(&Row::Skipped(7))));
    assert_eq!(rows(&h, None).len(), 21);
}

#[test]
fn the_html_report() {
    let a = (0..30).map(|i| format!("line {i}")).collect::<Vec<_>>().join("\n");
    let b = a.replace("line 15", "line <15>").replace("line 2\n", "") + "\nextra";
    let html = html_report(("L&R.txt", "right"), (&a, &b), O, Some(2), false);
    for part in ["L&amp;R.txt", "<ins>&lt;</ins>15", "unchanged line", "class=\"add\"", "class=\"del\""] {
        assert!(html.contains(part), "{part}");
    }
    assert!(!html_report(("a", "b"), (&a, &b), O, None, true).contains("unchanged line"));
    assert!(html_report(("a", "b"), ("x", "x"), O, None, false).contains("0 difference"));
}

// ---- merging

fn merge(base: Option<&str>, l: &str, r: &str) -> Session {
    Session::from_texts(base, l, r, O, true)
}

fn kinds(c: &[merge::Chunk]) -> Vec<Kind> {
    c.iter().map(|c| c.kind).collect()
}

fn lines(s: &str) -> Vec<String> {
    s.split('\n').filter(|_| !s.is_empty()).map(String::from).collect()
}

#[test]
fn changes_on_one_side_merge_by_themselves() {
    let s = merge(Some("a\nb\nc\nd\ne"), "a\nB\nc\nd\ne", "a\nb\nc\nD\ne");
    assert_eq!(kinds(&s.chunks), [Kind::Stable, Kind::Left, Kind::Stable, Kind::Right, Kind::Stable]);
    assert_eq!((s.result("\n").as_str(), s.unresolved(), s.cannot_save()), ("a\nB\nc\nD\ne", 0, None));
    assert_eq!(merge(Some("a\nb"), "a\nX\nb", "a\nX\nb").chunks[1].kind, Kind::Both);
}

#[test]
fn overlapping_changes_are_conflicts_until_decided() {
    let mut s = merge(Some("a\nb\nc"), "a\nX\nc", "a\nY\nc");
    s.labels = ("mine".into(), "theirs".into());
    assert_eq!(s.conflicts(), [1]);
    assert_eq!(s.result("\n"), "a\n<<<<<<< mine\nX\n||||||| base\nb\n=======\nY\n>>>>>>> theirs\nc");
    assert_eq!(s.cannot_save().as_deref(), Some("1 unresolved conflict(s)"));
    for (d, want) in [(Decision::Left, "a\nX\nc"), (Decision::Right, "a\nY\nc"), (Decision::Both, "a\nX\nY\nc"), (Decision::BothRl, "a\nY\nX\nc"), (Decision::Base, "a\nb\nc")] {
        assert!(s.resolve(1, d));
        assert_eq!((s.result("\n").as_str(), s.unresolved()), (want, 0));
    }
    s.resolve(1, Decision::Manual(vec!["hand".into(), "made".into()]));
    assert_eq!((s.result("\r\n").as_str(), s.cannot_save()), ("a\r\nhand\r\nmade\r\nc", None));
    assert_eq!(s.summary(), Summary { stable: 2, conflicts: 1, manual: 1, ..Default::default() });
    assert!(s.undo());
    assert_eq!(s.result("\n"), "a\nb\nc");
    while s.undo() {}
    assert_eq!((s.unresolved(), s.undo()), (1, false));
    assert!(!s.resolve(0, Decision::Left) && !s.resolve(99, Decision::Left));
}

#[test]
fn markers_typed_by_hand_block_saving() {
    let mut s = merge(Some("a"), "b", "c");
    s.resolve(0, Decision::Manual(vec!["<<<<<<< x".into(), "b".into()]));
    assert_eq!(s.cannot_save().as_deref(), Some("Conflict marker left on result line 1"));
    let mut t = merge(Some("1\n2\n3\n4"), "L\n2\n3\nL4", "R\n2\n3\nR4");
    t.resolve(0, Decision::Left);
    t.resolve(2, Decision::BothRl);
    assert_eq!((t.summary().left, t.summary().both), (1, 1));
}

#[test]
fn deciding_everything_is_one_undo_step() {
    let mut s = merge(Some("1\n2\n3\n4\n5"), "L1\n2\n3\n4\nL5", "R1\n2\n3\n4\n5");
    assert_eq!((s.resolve_all(&Decision::Left), s.result("\n").as_str()), (2, "L1\n2\n3\n4\nL5"));
    s.resolve_all(&Decision::Base);
    assert_eq!(s.result("\n"), "1\n2\n3\n4\n5");
    s.undo();
    assert_eq!(s.result("\n"), "L1\n2\n3\n4\nL5");
    assert_eq!(merge(Some("a"), "a", "a").resolve_all(&Decision::Left), 0);
}

#[test]
fn moving_between_changes_goes_round() {
    let s = Session::from_texts(Some("1\n2\n3\n4\n5"), "L1\n2\n3\n4\n5", "1\n2\n3\n4\nR5", O, false);
    assert_eq!((s.unresolved(), s.changes(), s.summary().unresolved), (2, vec![0, 2], 2));
    let c = s.changes();
    assert_eq!((next(None, &c), next(Some(0), &c), next(Some(2), &c)), (Some(0), Some(2), Some(0)));
    assert_eq!((previous(Some(0), &c), previous(Some(2), &c), previous(None, &c)), (Some(2), Some(0), Some(2)));
    assert_eq!((next(None, &s.conflicts()), previous(Some(5), &s.conflicts())), (None, None));
}

#[test]
fn two_way_merges_decide_every_difference() {
    let mut s = merge(None, "a\nb\nc", "a\nc\nd");
    assert_eq!((s.three_way, kinds(&s.chunks)), (false, vec![Kind::Stable, Kind::Conflict, Kind::Stable, Kind::Conflict]));
    assert_eq!(s.result("\n"), "a\n<<<<<<< left\nb\n=======\n>>>>>>> right\nc\n<<<<<<< left\n=======\nd\n>>>>>>> right");
    s.resolve(1, Decision::Left);
    s.resolve(3, Decision::Right);
    assert_eq!(s.result("\n"), "a\nb\nc\nd");
    assert_eq!(kinds(&merge2(&lines("x\ny"), &lines("x\ny"), O)), [Kind::Stable]);
}

#[test]
fn three_way_edge_cases() {
    let k = |b: &str, l: &str, r: &str, o| kinds(&merge3(&lines(b), &lines(l), &lines(r), o));
    assert_eq!(k("a ", "a", "a  ", Options { ignore_whitespace: true, ..O }), [Kind::Stable]);
    assert_eq!(k("", "x", "y", O), [Kind::Conflict]);
    assert!(k("", "", "", O).is_empty());
    assert_eq!(k("a\nb", "a\nb\nc", "a\nb", O), [Kind::Stable, Kind::Left]);
}

#[test]
fn conflict_markers() {
    let text = "x\n<<<<<<< HEAD\nmine\n||||||| base\norig\n=======\ntheirs\n>>>>>>> feat\ny\n";
    assert!(has_markers(text) && !has_markers("<<<<<<< only"));
    let (c, labels) = parse_markers(text).unwrap();
    assert_eq!((kinds(&c), labels), (vec![Kind::Stable, Kind::Conflict, Kind::Stable], ("HEAD".into(), "feat".into())));
    assert_eq!((&c[1].left[0], &c[1].base[0], &c[1].right[0], c[1].two_way), (&"mine".to_string(), &"orig".to_string(), &"theirs".to_string(), false));
    let strip = |k| strip_markers(text, k).unwrap();
    assert_eq!((strip(Keep::Right).as_str(), strip(Keep::Both).as_str(), strip(Keep::Base).as_str()), ("x\ntheirs\ny\n", "x\nmine\ntheirs\ny\n", "x\norig\ny\n"));
    assert_eq!(strip_markers("<<<<<<<\r\na\r\n=======\r\nb\r\n>>>>>>>", Keep::Left).unwrap(), "a");
    assert_eq!(parse_markers("<<<<<<< a\n1\n=======\n2").unwrap_err(), "Unterminated conflict block starting at line 1");
    assert!(Session::from_markers(text).unwrap().result("\n").contains("||||||| base"));
    let mut two = Session::from_markers("x\r\n<<<<<<< a\r\n1\r\n=======\r\n2\r\n>>>>>>>\r\n").unwrap();
    assert_eq!((two.three_way, two.labels.1.as_str()), (false, "theirs"));
    two.resolve(1, Decision::Right);
    assert_eq!(two.result(two.eol), "x\r\n2\r\n");
}

#[test]
fn line_endings_and_size() {
    let own = |s: &Session| s.result(s.eol);
    assert_eq!(own(&merge(Some("a\r\nb\r\n"), "a\r\nB\r\n", "a\r\nb\r\n")), "a\r\nB\r\n");
    assert_eq!(own(&merge(None, "a\rb", "a\rb")), "a\rb");
    assert_eq!(own(&merge(Some(""), "", "")), "");
    let big: Vec<String> = (0..300_000).map(|i| format!("x{i}")).collect();
    let mut s = Session::new(merge2(&big, &[], O), false, true);
    s.resolve_all(&Decision::Left);
    assert_eq!(s.layout().0.len(), 300_000);
    let mut t = merge(Some("a"), "b", "c");
    t.resolve(0, Decision::Left);
    t.dirty = false;
    t.undo();
    assert!(t.dirty);
}
