use super::*;
use crate::editor::fold::{all_folds, fold_at};

fn lines_of(model: &EditorModel, map: &DisplayMap) -> Vec<String> {
    (0..map.row_count(model.rope()))
        .map(|r| {
            let (line, sub) = map.at_row(r, model.rope());
            let s = map.span(model.rope(), line, sub);
            model.slice(model.pos(line, s.from)..model.pos(line, s.to))
        })
        .collect()
}

fn wrapped(text: &str, cols: usize) -> (EditorModel, DisplayMap) {
    let m = EditorModel::new(text);
    let mut d = DisplayMap::default();
    d.set_wrap(Some(cols), 4, m.rope());
    (m, d)
}

/// The map after a command must be the one a fresh start would give.
fn check(m: &EditorModel, d: &DisplayMap) {
    let mut fresh = DisplayMap::default();
    fresh.set_wrap(d.wrap, d.tab, m.rope());
    fresh.fold(d.folds.clone(), m.rope());
    assert_eq!((&d.widths, &d.rows, &d.sums), (&fresh.widths, &fresh.rows, &fresh.sums), "text {:?}", m.text());
}

#[test]
fn words_wrap_and_long_words_are_cut() {
    let rows = |s: &str, cols| {
        let c: Vec<char> = s.chars().collect();
        let mut p = wrap_points(s, cols, 4);
        p.insert(0, 0);
        p.push(c.len());
        p.windows(2).map(|w| c[w[0]..w[1]].iter().collect::<String>()).collect::<Vec<_>>()
    };
    assert_eq!(rows("", 10), [""]);
    assert_eq!(rows("0123456789", 10), ["0123456789"]);
    assert_eq!(rows("hello big world", 10), ["hello big ", "world"]);
    assert_eq!(rows("abcdefghijklm no", 5), ["abcde", "fghij", "klm ", "no"]);
    assert_eq!(rows("a,b,c,d,e,f", 4), ["a,b,", "c,d,", "e,f"]);
    assert_eq!(rows("\tab cd", 7), ["\tab ", "cd"]);
    assert_eq!(rows("日本語日本語", 5), ["日本", "語日", "本語"]);
    assert_eq!(rows("e\u{301}e\u{301}e\u{301}", 2), ["e\u{301}e\u{301}", "e\u{301}"], "a combining mark stays with its letter");
}

#[test]
fn rows_and_lines_convert_both_ways() {
    let (m, d) = wrapped("hello big world\nx\n0123456789012345678901234\n", 10);
    assert_eq!(lines_of(&m, &d), ["hello big ", "world", "x", "0123456789", "0123456789", "01234", ""]);
    assert_eq!((d.first_row(0), d.first_row(1), d.first_row(2), d.first_row(3)), (0, 2, 3, 6));
    assert_eq!((d.at_row(1, m.rope()), d.at_row(4, m.rope()), d.at_row(99, m.rope())), ((0, 1), (2, 1), (3, 0)));
    let (row, span) = d.row_of(&m, 10);
    assert_eq!((row, span), (1, RowSpan { line: 0, from: 10, to: 15, last: true }), "a wrap position belongs to the row it starts");
    assert_eq!(d.row_of(&m, 9).0, 0);
}

#[test]
fn turning_wrap_off_empties_the_map() {
    let (m, mut d) = wrapped("hello big world", 10);
    assert!(!d.set_wrap(Some(10), 4, m.rope()));
    assert!(d.set_wrap(Some(12), 4, m.rope()));
    assert!(d.set_wrap(Some(1), 8, m.rope()));
    assert_eq!(d.wrap(), Some(MIN_COLS), "very narrow windows still show some text per row");
    assert!(d.set_wrap(None, 4, m.rope()));
    assert!(d.is_identity());
    assert_eq!((d.rows_of(7), d.first_row(7), d.at_row(99, m.rope())), (1, 7, (0, 0)));
}

#[test]
fn folds_hide_their_lines_and_nest() {
    let src = "a {\n    b {\n        c\n    }\n}\nd\n";
    let m = EditorModel::new(src);
    let mut d = DisplayMap::default();
    d.fold(all_folds(m.rope(), 4), m.rope());
    assert_eq!(lines_of(&m, &d), ["a {", "}", "d", ""]);
    assert!(d.is_hidden(2) && d.is_folded(1) && !d.is_folded(4));
    assert_eq!((d.header_of(2), d.header_of(5), d.next_visible(0, m.rope()), d.next_visible(6, m.rope())), (0, 5, Some(4), None));
    assert!(d.unfold(|f| f.start == 0, m.rope()));
    assert_eq!(lines_of(&m, &d), ["a {", "    b {", "    }", "}", "d", ""], "the inner region is still folded");
    assert!(!d.unfold(|f| f.start == 0, m.rope()));
    assert!(d.unfold(|_| true, m.rope()) && d.is_identity());
}

#[test]
fn edits_keep_the_map_in_step() {
    let src = "one two three four\nif a:\n    body body body\n    more\nend\nlast line of the text\n";
    let (mut m, mut d) = wrapped(src, 10);
    d.fold(fold_at(m.rope(), 1, 4), m.rope());
    let mut step = |f: &mut dyn FnMut(&mut EditorModel), folded: bool| {
        f(&mut m);
        let edits: Vec<LineEdit> = m.take_changes().iter().map(LineEdit::from).collect();
        d.edited(&edits, m.rope());
        check(&m, &d);
        assert_eq!(!d.folds.is_empty(), folded, "after {:?}", m.text());
    };
    step(&mut |m| { m.set_caret(0); m.type_text("zero zero zero ") }, true);
    step(&mut |m| m.type_text("\n\n"), true);
    step(&mut |m| { m.undo(); }, true);
    step(&mut |m| { let p = m.pos(1, 0); m.set_caret(p); m.newline() }, true);
    step(&mut |m| { let p = m.pos(2, 5); m.set_caret(p); m.type_text("x") }, true);
    step(&mut |m| { m.set_caret(m.len_chars()); m.type_text("the end is here\nor here") }, true);
    step(&mut |m| { m.set_selections(vec![Selection::caret(0), Selection::caret(m.pos(6, 0))], 0); m.type_text("many\nmore ") }, true);
    step(&mut |m| { m.undo(); }, true);
    step(&mut |m| { let p = m.pos(4, 6); m.set_caret(p); m.type_text("inside") }, false);
    step(&mut |m| { m.select_all(); m.backspace() }, false);
}

#[test]
fn very_many_edits_rebuild_the_map() {
    let (mut m, mut d) = wrapped(&"aa bb cc dd\n".repeat(600), 10);
    m.replace_all("bb", "b\nb", Default::default()).unwrap();
    let edits: Vec<LineEdit> = m.take_changes().iter().map(LineEdit::from).collect();
    d.edited(&edits, m.rope());
    check(&m, &d);
    assert_eq!(d.row_count(m.rope()), 1201);
}

#[test]
fn lines_are_followed_through_edits() {
    let e = |start, old_end, new_end, leading, deletion| LineEdit { start, old_end, new_end, leading, deletion };
    let enter_at_start = e(3, 3, 4, true, false);
    assert_eq!([2, 3, 4].map(|l| map_line(l, &enter_at_start)), [Some(2), Some(4), Some(5)]);
    let enter_in_middle = e(3, 3, 4, false, false);
    assert_eq!([3, 4].map(|l| map_line(l, &enter_in_middle)), [Some(3), Some(5)]);
    let lines_3_and_4_deleted = e(3, 5, 3, true, true);
    assert_eq!([2, 3, 4, 5, 6].map(|l| map_line(l, &lines_3_and_4_deleted)), [Some(2), None, None, Some(3), Some(4)]);
    let joined = e(3, 4, 3, false, true);
    assert_eq!([3, 4, 5].map(|l| map_line(l, &joined)), [Some(3), Some(3), Some(4)]);
    let replaced = e(3, 6, 4, true, false);
    assert_eq!([3, 4, 5, 6, 7].map(|l| map_line(l, &replaced)), [Some(3), Some(4), Some(4), Some(4), Some(5)]);
}

#[test]
fn the_caret_moves_by_rows() {
    let (mut m, d) = wrapped("hello big world\nab\n0123456789012345\n", 10);
    let mut go = |motion, extend| {
        m.move_carets_on(&d, motion, extend);
        let s = m.primary();
        (m.line_col(s.head), s.range().len())
    };
    assert_eq!(go(Motion::LineEnd, false), ((0, 9), 0), "end of the first row");
    assert_eq!(go(Motion::LineEnd, false), ((0, 15), 0), "then of the line");
    assert_eq!(go(Motion::LineStart, false), ((0, 10), 0));
    assert_eq!(go(Motion::LineStart, false), ((0, 0), 0));
    for _ in 0..4 {
        go(Motion::Right, false);
    }
    assert_eq!(go(Motion::Down, false), ((0, 14), 0), "the second row of the same line");
    assert_eq!(go(Motion::Down, false), ((1, 2), 0), "a short line");
    assert_eq!(go(Motion::Down, true), ((2, 4), 5), "the column is remembered");
    assert_eq!(go(Motion::Down, false), ((2, 14), 0));
    assert_eq!(go(Motion::Down, false), ((3, 0), 0));
    assert_eq!(go(Motion::Down, false), ((3, 0), 0));
    assert_eq!(go(Motion::PageUp(3), false), ((1, 2), 0));
    assert_eq!(go(Motion::PageUp(9), false), ((0, 0), 0));
    assert_eq!(go(Motion::PageDown(2), false), ((1, 2), 0));
    assert_eq!(go(Motion::DocEnd, false), ((3, 0), 0));
}

#[test]
fn a_row_that_is_shorter_than_the_column_keeps_the_caret_on_it() {
    let (mut m, d) = wrapped("aaaaaaaaa\nbb cccccccccc", 10);
    m.set_caret(9);
    m.move_carets_on(&d, Motion::Down, false);
    assert_eq!(m.line_col(m.primary().head), (1, 2), "not at 3, which is already the next row");
}

/// The quick way for plain ASCII and the general one must agree.
#[test]
fn both_ways_of_wrapping_agree() {
    let pieces = ["a", "word", " ", "  ", "-", "),", "/", "longer_identifier", "x.y", ";"];
    let mut seed = 7usize;
    for _ in 0..500 {
        let line: String = (0..seed % 23)
            .map(|_| {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345) % 2_147_483_648;
                pieces[seed / 7 % pieces.len()]
            })
            .collect();
        seed = seed.wrapping_add(1);
        let quick = wrap_points(&line, 10, 4);
        // one wide character at the end sends the same text through the general way
        let slow: Vec<usize> = wrap_points(&format!("{line}é"), 10, 4);
        let common = quick.len().min(slow.len().saturating_sub(1));
        assert_eq!(quick[..common], slow[..common], "{line:?}");
        assert!(slow.len() <= quick.len() + 1, "{line:?}");
    }
}
