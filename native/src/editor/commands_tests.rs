use super::*;

fn m(text: &str, sels: &[(usize, usize)]) -> EditorModel {
    let mut m = EditorModel::new(text);
    m.set_selections(sels.iter().map(|(a, h)| Selection::new(*a, *h)).collect(), sels.len() - 1);
    m
}
fn sels(m: &EditorModel) -> Vec<(usize, usize)> {
    m.selections().iter().map(|s| (s.anchor, s.head)).collect()
}
/// The text after a command; one undo must bring the old text back.
fn after(m: &mut EditorModel) -> String {
    let (t, s) = (m.text(), sels(m));
    assert!(m.undo());
    assert!(!m.can_undo(), "one step");
    assert!(m.redo());
    assert_eq!((m.text(), sels(m)), (t.clone(), s));
    t
}

#[test]
fn what_a_command_works_on() {
    let x = m("ab\ncd\nef\n", &[(1, 4)]);
    assert_eq!((x.reach(Reach::Selection), x.reach(Reach::Lines)), (vec![1..4], vec![0..5]));
    assert_eq!(m("ab\ncd\n", &[(0, 3)]).reach(Reach::Lines), [0..2], "column 0 is not part of the next line");
    assert_eq!(m("ab cd", &[(0, 1), (3, 4)]).reach(Reach::Lines), [0..5]);
    assert!(m("ab", &[(1, 1)]).reach(Reach::Lines).is_empty());
}

#[test]
fn replacing_and_inserting() {
    let mut x = m("ab cd", &[(0, 2), (3, 5)]);
    x.replace_ranges(vec![(0..2, "XYZ".into()), (3..5, "".into())]);
    assert_eq!((after(&mut x), sels(&x)), ("XYZ ".into(), vec![(0, 3), (4, 4)]));
    let mut x = m("ab cd", &[(0, 2), (4, 4)]);
    x.insert_each(|s| format!("<{s}>\r\n"));
    assert_eq!((after(&mut x), sels(&x)), ("<ab>\n c<>\nd".into(), vec![(5, 5), (10, 10)]));
}

#[test]
fn overtype_stops_at_the_line_end() {
    let mut x = m("abc\nd", &[(1, 1)]);
    for c in ["x", "y", "z"] {
        x.type_over(c);
    }
    assert_eq!(after(&mut x), "axyz\nd");
    let mut x = m("abc", &[(0, 2)]);
    x.type_over("x");
    assert_eq!(x.text(), "xc");
}

#[test]
fn lines() {
    let mut x = m("ab cd", &[(0, 2)]);
    x.duplicate();
    assert_eq!((after(&mut x), sels(&x)), ("abab cd".into(), vec![(0, 2)]));
    let mut x = m("ab\ncd", &[(1, 1)]);
    x.duplicate();
    assert_eq!(after(&mut x), "ab\nab\ncd");
    let mut x = m("ab\n\ncd", &[(1, 5)]);
    x.indent_lines();
    assert_eq!(after(&mut x), "    ab\n    \n    cd");
    let mut x = m("  ab", &[(3, 3)]);
    x.insert_line(true);
    assert_eq!((after(&mut x), sels(&x)), ("  ab\n  ".into(), vec![(7, 7)]));
    let mut x = m("  ab", &[(3, 3)]);
    x.insert_line(false);
    assert_eq!((after(&mut x), sels(&x)), ("  \n  ab".into(), vec![(2, 2)]));
    let mut x = m("ab  \n  cd\nef", &[(0, 0), (6, 6)]);
    x.join_next_line();
    assert_eq!((after(&mut x), sels(&x)), ("ab cd ef".into(), vec![(2, 2), (5, 5)]));
    let mut x = m("last", &[(0, 0)]);
    x.join_next_line();
    assert!(!x.can_undo());
    let mut x = m("a\nb\nc\nd", &[(0, 0)]);
    x.remove_lines(&[1, 2]);
    assert_eq!(after(&mut x), "a\nd");
    let mut x = m("a\nb\nc\nd", &[(0, 0)]);
    x.remove_lines(&[0, 3]);
    assert_eq!(after(&mut x), "b\nc");
    let mut x = m("a", &[(0, 0)]);
    x.remove_lines(&[0]);
    assert_eq!(after(&mut x), "");
    let mut x = m("ab\ncd\nef", &[(1, 1)]);
    x.select_lines();
    assert_eq!(sels(&x), [(0, 3)]);
    x.select_lines();
    assert_eq!(sels(&x), [(0, 6)]);
}

#[test]
fn transposing_lines() {
    let mut x = m("a\nb\nc", &[(2, 2)]);
    x.transpose_lines();
    assert_eq!((after(&mut x), sels(&x)), ("b\na\nc".into(), vec![(4, 4)]));
    let mut x = m("a\nb\nc", &[(2, 2), (4, 4)]);
    x.transpose_lines();
    assert_eq!(after(&mut x), "b\na\nc");
    let mut x = m("a\nb", &[(0, 0)]);
    x.transpose_lines();
    assert!(!x.can_undo());
    let mut x = m("ab\nx\ncd", &[(1, 1), (3, 3), (6, 6)]);
    x.transpose_on_lines(crate::text::tools::transpose_chars);
    assert_eq!((after(&mut x), sels(&x)), ("ba\nx\ndc".into(), vec![(2, 2), (3, 3), (7, 7)]));
}

#[test]
fn paragraphs() {
    let t = "a\nb\n\nc";
    assert_eq!([m(t, &[(2, 2)]).paragraph(), m(t, &[(4, 4)]).paragraph(), m(t, &[(5, 5)]).paragraph(), m(t, &[(2, 5)]).paragraph()], [Some(0..3), None, Some(5..6), Some(2..6)]);
}

#[test]
fn block_comments_toggle() {
    let toggle = |x: &mut EditorModel| x.toggle_block_comment("/*", "*/");
    let mut x = m("a bc d", &[(2, 4)]);
    toggle(&mut x);
    assert_eq!((after(&mut x), sels(&x)), ("a /* bc */ d".into(), vec![(5, 7)]));
    toggle(&mut x);
    assert_eq!((x.text(), sels(&x)), ("a bc d".into(), vec![(2, 4)]));
    let mut x = m("/* bc */", &[(0, 8)]);
    toggle(&mut x);
    assert_eq!(after(&mut x), "bc");
    let mut x = m("a", &[(1, 1)]);
    toggle(&mut x);
    assert_eq!((after(&mut x), sels(&x)), ("a/*  */".into(), vec![(4, 4)]));
    toggle(&mut x);
    assert_eq!(x.text(), "a");
    let mut x = m("/* a */ b /* c */", &[(8, 9)]);
    toggle(&mut x);
    assert_eq!(x.text(), "/* a */ /* b */ /* c */");
}

#[test]
fn boxes() {
    let mut x = m("abcd\na\n\tb\nabcd", &[(0, 0)]);
    x.select_box((0, 1), (3, 3));
    assert_eq!(sels(&x), [(1, 3), (6, 6), (7, 8), (11, 13)]);
    x.select_box((3, 3), (0, 2));
    assert_eq!(sels(&x), [(3, 2), (8, 8), (13, 12)], "the short line is left out");
    assert_eq!(x.primary(), Selection::new(3, 2), "the caret is at the corner being moved");
    x.select_box((0, 3), (9, 3));
    assert_eq!(x.selections().len(), 4);
}

#[test]
fn columns() {
    let v = |n: usize| (1..=n).map(|i| i.to_string()).collect::<Vec<_>>();
    let mut x = m("abc\na\nabc", &[(2, 2)]);
    assert_eq!(x.column_len(), 3);
    x.insert_column(v(3));
    assert_eq!(after(&mut x), "ab1c\na 2\nab3c");
    let mut x = m("abc\nabc\nabc", &[(1, 5)]);
    assert_eq!(x.column_len(), 2);
    x.insert_column(v(2));
    assert_eq!(after(&mut x), "a1bc\na2bc\nabc");
    let mut x = m("ab cd", &[(0, 2), (3, 3)]);
    x.insert_column(v(x.column_len()));
    assert_eq!(after(&mut x), "1 2cd");
}

#[test]
fn statistics_of_text_and_selection() {
    let s = m("one two\n\n it's", &[(0, 3), (4, 8)]).statistics();
    assert_eq!(s, Statistics { characters: 14, without_blanks: 10, words: 3, lines: 3, filled_lines: 2, selected: Some((7, 1, 2)) });
    assert_eq!(m("a", &[(0, 0)]).statistics().selected, None);
}

#[test]
fn read_only_text_does_not_change() {
    let mut x = m("ab", &[(0, 0)]);
    x.type_text("x");
    x.read_only = true;
    x.type_text("y");
    assert!(x.take_refused() && !x.take_refused());
    assert!(!x.undo() && x.take_refused());
    assert_eq!(x.text(), "xab");
}

#[test]
fn a_group_is_one_undo_step() {
    let mut x = m("", &[(0, 0)]);
    x.type_text("a");
    x.begin_group();
    x.type_text("b");
    x.set_caret(0);
    x.type_text("c");
    x.type_text("\n");
    x.end_group();
    assert_eq!(x.text(), "c\nab");
    x.undo();
    assert_eq!(x.text(), "a");
    x.redo();
    assert_eq!((x.text(), sels(&x)), ("c\nab".into(), vec![(2, 2)]));
    x.undo();
    x.undo();
    x.begin_group();
    x.end_group();
    assert_eq!((x.text().as_str(), x.can_undo()), ("", false));
}

#[test]
fn undoing_to_the_last_save() {
    let mut x = m("a", &[(1, 1)]);
    x.type_text("b");
    x.mark_saved();
    x.newline();
    x.type_text("c");
    x.undo_to_saved();
    assert_eq!((x.text().as_str(), x.is_dirty()), ("ab", false));
}
