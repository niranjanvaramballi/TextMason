use super::*;

fn m(text: &str) -> EditorModel {
    EditorModel::new(text)
}

/// Render the text with `|` for carets and `[`/`]` around selections, so expectations read like the screen.
fn show(e: &EditorModel) -> String {
    let t: Vec<char> = e.text().chars().collect();
    let mut out = String::new();
    for i in 0..=t.len() {
        for s in e.selections() {
            if s.is_empty() && s.head == i {
                out.push('|');
            } else if !s.is_empty() && s.start() == i {
                out.push('[');
            }
            if !s.is_empty() && s.end() == i {
                out.push(']');
            }
        }
        if i < t.len() {
            out.push(t[i]);
        }
    }
    out
}

/// Build a model from the same notation `show` prints (carets `|`, selections `[..]`, anchor at `[`).
fn at(marked: &str) -> EditorModel {
    let (mut text, mut sels, mut open) = (String::new(), vec![], None);
    let mut n = 0;
    for c in marked.chars() {
        match c {
            '|' => sels.push(Selection::caret(n)),
            '[' => open = Some(n),
            ']' => sels.push(Selection::new(open.take().unwrap(), n)),
            _ => {
                text.push(c);
                n += 1;
            }
        }
    }
    let mut e = EditorModel::new(&text);
    let last = sels.len().saturating_sub(1);
    e.set_selections(sels, last);
    e
}

#[test]
fn new_normalizes_line_breaks_and_reports_lines() {
    let e = m("a\r\nb\rc\n");
    assert_eq!(e.text(), "a\nb\nc\n");
    assert_eq!(e.line_count(), 4);
    assert_eq!(e.line(1), "b");
    assert_eq!(e.line_col(4), (2, 0));
    assert_eq!(e.line_col(999), (3, 0));
    assert_eq!(e.pos(0, 99), 1);
    assert_eq!(e.pos(99, 0), 6);
    assert_eq!(e.slice(2..99), "b\nc\n");
    assert_eq!(e.len_chars(), 6);
    assert!(!e.is_dirty() && !e.can_undo() && !e.can_redo());
    assert_eq!(EditorModel::default().text(), "");
}

#[test]
fn typing_replaces_selections_and_merges_into_one_undo_step() {
    let mut e = at("ab[cd]ef");
    e.type_text("X");
    e.type_text("Y");
    assert_eq!(show(&e), "abXY|ef");
    assert!(e.is_dirty());
    assert!(e.undo());
    assert_eq!(show(&e), "ab[cd]ef");
    assert!(!e.is_dirty());
    assert!(e.redo());
    assert_eq!(show(&e), "abXY|ef");
    assert!(!e.redo());
}

#[test]
fn caret_moves_break_the_typing_group() {
    let mut e = m("");
    e.type_text("a");
    e.move_carets(Motion::Left, false);
    e.move_carets(Motion::Right, false);
    e.type_text("b");
    e.undo();
    assert_eq!(show(&e), "a|");
    e.undo();
    assert_eq!(show(&e), "|");
    assert!(!e.undo());
}

#[test]
fn saving_breaks_the_typing_group_so_dirty_state_is_exact() {
    let mut e = m("");
    e.type_text("a");
    e.mark_saved();
    e.type_text("b");
    assert!(e.is_dirty());
    e.undo();
    assert_eq!(e.text(), "a");
    assert!(!e.is_dirty());
    e.undo();
    assert!(e.is_dirty());
}

#[test]
fn saving_an_older_version_keeps_later_edits_dirty() {
    let mut e = m("");
    e.type_text("a");
    let v = e.version();
    e.type_text("\n");
    e.mark_saved_version(v);
    assert!(e.is_dirty());
    e.undo();
    assert!(!e.is_dirty());
}

#[test]
fn multiple_carets_type_together() {
    let mut e = at("|a\n|b\n|c");
    e.type_text("- ");
    assert_eq!(show(&e), "- |a\n- |b\n- |c");
    e.undo();
    assert_eq!(show(&e), "|a\n|b\n|c");
}

#[test]
fn newline_keeps_indent_and_opens_brackets() {
    let mut e = at("    foo|");
    e.newline();
    assert_eq!(show(&e), "    foo\n    |");
    let mut e = at("fn x() {|}");
    e.newline();
    assert_eq!(show(&e), "fn x() {\n    |\n}");
    let mut e = at("  call(|");
    e.newline();
    assert_eq!(show(&e), "  call(\n      |");
    let mut e = at("a(b)|c");
    e.newline();
    assert_eq!(show(&e), "a(b)\n|c");
}

#[test]
fn backspace_and_delete_with_carets_and_selections() {
    let mut e = at("a|bc[de]f|");
    e.backspace();
    assert_eq!(show(&e), "|bc|");
    let mut e = at("|ab|");
    e.backspace();
    assert_eq!(show(&e), "|a|");
    let mut e = at("a|b|c");
    e.delete_forward();
    assert_eq!(show(&e), "a|");
    let mut e = at("ab|");
    e.delete_forward();
    assert_eq!(show(&e), "ab|");
    assert!(!e.can_undo());
}

#[test]
fn word_deletion_and_movement() {
    let mut e = at("foo.bar  baz|");
    e.delete_word_left();
    assert_eq!(show(&e), "foo.bar  |");
    e.delete_word_left();
    assert_eq!(show(&e), "foo.|");
    e.delete_word_left();
    assert_eq!(show(&e), "foo|");
    let mut e = at("|foo  bar");
    e.delete_word_right();
    assert_eq!(show(&e), "|  bar");
    e.delete_word_right();
    assert_eq!(show(&e), "|");
    let mut e = at("a\n|b");
    e.move_carets(Motion::WordLeft, false);
    assert_eq!(show(&e), "a|\nb");
    e.move_carets(Motion::WordRight, false);
    assert_eq!(show(&e), "a\n|b");
    e.move_carets(Motion::WordRight, false);
    assert_eq!(show(&e), "a\nb|");
    e.move_carets(Motion::WordRight, false);
    assert_eq!(show(&e), "a\nb|");
    let mut e = at("|x");
    e.move_carets(Motion::WordLeft, false);
    assert_eq!(show(&e), "|x");
}

#[test]
fn horizontal_motion_collapses_or_extends() {
    let mut e = at("a[bc]d");
    e.move_carets(Motion::Left, false);
    assert_eq!(show(&e), "a|bcd");
    let mut e = at("a[bc]d");
    e.move_carets(Motion::Right, false);
    assert_eq!(show(&e), "abc|d");
    let mut e = at("a|bcd");
    e.move_carets(Motion::Right, true);
    e.move_carets(Motion::Right, true);
    assert_eq!(show(&e), "a[bc]d");
    assert_eq!(e.primary(), Selection::new(1, 3));
    e.move_carets(Motion::LineEnd, true);
    assert_eq!(show(&e), "a[bcd]");
    e.move_carets(Motion::DocStart, false);
    e.move_carets(Motion::Left, false);
    assert_eq!(show(&e), "|abcd");
    e.move_carets(Motion::DocEnd, false);
    e.move_carets(Motion::Right, false);
    assert_eq!(show(&e), "abcd|");
}

#[test]
fn vertical_motion_keeps_the_goal_column() {
    let mut e = at("abcdef|\nab\nabcdefgh");
    e.move_carets(Motion::Down, false);
    assert_eq!(show(&e), "abcdef\nab|\nabcdefgh");
    e.move_carets(Motion::Down, false);
    assert_eq!(show(&e), "abcdef\nab\nabcdef|gh");
    e.move_carets(Motion::Down, false);
    assert_eq!(show(&e), "abcdef\nab\nabcdefgh|");
    e.move_carets(Motion::PageUp(10), false);
    assert_eq!(show(&e), "|abcdef\nab\nabcdefgh");
    let mut e = at("a|b\ncd");
    e.move_carets(Motion::PageDown(1), true);
    assert_eq!(show(&e), "a[b\nc]d");
    e.move_carets(Motion::Up, false);
    assert_eq!(show(&e), "a|b\ncd");
    let mut e = at("a[b\nc]d");
    e.move_carets(Motion::Down, false);
    assert_eq!(show(&e), "ab\ncd|");
}

#[test]
fn vertical_motion_uses_screen_columns_across_tabs() {
    let mut e = at("\tx|\nabcdefg");
    e.move_carets(Motion::Down, false);
    assert_eq!(show(&e), "\tx\nabcde|fg");
    e.move_carets(Motion::Up, false);
    assert_eq!(show(&e), "\tx|\nabcdefg");
    assert_eq!(e.display_col(e.primary().head), 5);
}

#[test]
fn smart_home_toggles_between_indent_and_column_zero() {
    let mut e = at("    ab|c");
    e.move_carets(Motion::LineStart, false);
    assert_eq!(show(&e), "    |abc");
    e.move_carets(Motion::LineStart, false);
    assert_eq!(show(&e), "|    abc");
    e.move_carets(Motion::LineStart, false);
    assert_eq!(show(&e), "    |abc");
}

#[test]
fn mouse_style_selection_helpers() {
    let mut e = m("hello world");
    e.set_caret(2);
    e.extend_primary_to(7);
    assert_eq!(show(&e), "he[llo w]orld");
    e.toggle_caret(10);
    assert_eq!(show(&e), "he[llo w]orl|d");
    assert_eq!(e.primary_index(), 1);
    e.toggle_caret(10);
    assert_eq!(show(&e), "he[llo w]orld");
    e.collapse_to_primary();
    assert_eq!(e.selections().len(), 1);
    let mut e = m("ab");
    e.toggle_caret(0);
    assert_eq!(show(&e), "|ab");
    e.select_all();
    assert_eq!(show(&e), "[ab]");
    e.set_caret(99);
    assert_eq!(show(&e), "ab|");
}

#[test]
fn add_caret_above_and_below() {
    let mut e = at("abc\na|bc\nabc");
    e.add_caret_vertical(true);
    e.add_caret_vertical(false);
    assert_eq!(show(&e), "a|bc\na|bc\na|bc");
    let mut e = at("|a");
    e.add_caret_vertical(false);
    e.add_caret_vertical(true);
    assert_eq!(e.selections().len(), 1);
    let mut e = at("abcd|\nx\nabcd");
    e.add_caret_vertical(true);
    e.add_caret_vertical(true);
    assert_eq!(show(&e), "abcd|\nx|\nabcd|");
}

#[test]
fn select_next_and_all_occurrences() {
    let mut e = at("fo|o bar foo foo");
    e.select_next_occurrence();
    assert_eq!(show(&e), "[foo] bar foo foo");
    e.select_next_occurrence();
    e.select_next_occurrence();
    assert_eq!(show(&e), "[foo] bar [foo] [foo]");
    e.select_next_occurrence();
    assert_eq!(e.selections().len(), 3);
    e.type_text("x");
    assert_eq!(show(&e), "x| bar x| x|");
    let mut e = at("foo bar [foo] foo");
    e.select_next_occurrence();
    assert_eq!(show(&e), "foo bar [foo] [foo]");
    e.select_next_occurrence();
    assert_eq!(show(&e), "[foo] bar [foo] [foo]");
    let mut e = at("a | b");
    e.select_next_occurrence();
    assert_eq!(show(&e), "a | b");
    let mut e = at("x foo foox fo|o");
    e.select_all_occurrences();
    assert_eq!(show(&e), "x [foo] foox [foo]");
    assert_eq!(e.primary(), Selection::new(11, 14));
    let mut e = at("x [fo]o foo");
    e.select_all_occurrences();
    assert_eq!(show(&e), "x [fo]o [fo]o");
    let mut e = at("| ");
    e.select_all_occurrences();
    assert_eq!(show(&e), "| ");
}

#[test]
fn word_at_finds_neighbouring_words() {
    let e = m("ab cd");
    assert_eq!(e.word_at(0), 0..2);
    assert_eq!(e.word_at(2), 0..2);
    assert_eq!(e.word_at(3), 3..5);
    assert_eq!(e.word_at(5), 3..5);
    assert_eq!(m("a  b").word_at(2), 2..2);
}

#[test]
fn paste_distributes_lines_over_carets() {
    let mut e = at("|\n|\n|");
    e.paste("one\r\ntwo\nthree\n");
    assert_eq!(show(&e), "one|\ntwo|\nthree|");
    let mut e = at("|x|");
    e.paste("a\nb\nc");
    assert_eq!(show(&e), "a\nb\nc|xa\nb\nc|");
    e.type_text("!");
    e.undo();
    assert_eq!(show(&e), "a\nb\nc|xa\nb\nc|");
}

#[test]
fn indent_and_outdent() {
    let mut e = at("ab|");
    e.indent();
    assert_eq!(show(&e), "ab  |");
    e.insert_spaces = false;
    e.indent();
    assert_eq!(show(&e), "ab  \t|");
    let mut e = at("[a\n\nb\n]c");
    e.indent();
    assert_eq!(e.text(), "    a\n\n    b\nc");
    assert_eq!(show(&e), "[    a\n\n    b\n]c");
    e.outdent();
    assert_eq!(e.text(), "a\n\nb\nc");
    let mut e = at("\tx\n  y|\nz");
    e.add_caret_vertical(false);
    e.outdent();
    assert_eq!(e.text(), "x\ny\nz");
    let mut e = at("x|");
    e.outdent();
    assert!(!e.can_undo());
}

#[test]
fn copy_cut_and_delete_lines() {
    let e = at("a[bc]d\ne[f]");
    assert_eq!(e.copy_text(), "bc\nf");
    let mut e = at("one\nt|wo\nthree");
    assert_eq!(e.copy_text(), "two\n");
    assert_eq!(e.cut(), "two\n");
    assert_eq!(show(&e), "one\n|three");
    let mut e = at("a[bc]d");
    assert_eq!(e.cut(), "bc");
    assert_eq!(show(&e), "a|d");
    let mut e = at("one\ntw|o");
    e.delete_lines();
    assert_eq!(show(&e), "one|");
    let mut e = at("o|nly");
    e.delete_lines();
    assert_eq!(show(&e), "|");
    let e = at("|a\n|a");
    assert_eq!(e.copy_text(), "a\na\n");
}

#[test]
fn replace_all_text_is_undoable_and_keeps_the_caret_in_range() {
    let mut e = at("hello|");
    e.replace_all_text("hi\r\n");
    assert_eq!(show(&e), "hi\n|");
    e.undo();
    assert_eq!(e.text(), "hello");
}

#[test]
fn find_next_previous_and_replace() {
    let mut e = at("|cat cat cat");
    let o = FindOptions::default();
    assert_eq!(e.find_next("cat", o, false).unwrap(), Some((0, 3)));
    assert_eq!(show(&e), "[cat] cat cat");
    assert_eq!(e.find_next("cat", o, false).unwrap(), Some((1, 3)));
    assert_eq!(e.find_next("cat", o, true).unwrap(), Some((0, 3)));
    assert_eq!(e.find_next("cat", o, true).unwrap(), Some((2, 3)));
    assert_eq!(e.find_next("dog", o, false).unwrap(), None);
    assert!(e.find_next("(", FindOptions { regex: true, ..o }, false).is_err());
    e.set_caret(0);
    assert_eq!(e.replace_next("cat", "dog", o).unwrap(), Some((0, 3)));
    assert_eq!(e.text(), "cat cat cat");
    assert_eq!(e.replace_next("cat", "dog", o).unwrap(), Some((0, 2)));
    assert_eq!(show(&e), "dog [cat] cat");
    assert_eq!(e.replace_all("cat", "bird", o).unwrap(), 2);
    assert_eq!(e.text(), "dog bird bird");
    e.undo();
    assert_eq!(e.text(), "dog cat cat");
    assert_eq!(e.replace_all("zzz", "x", o).unwrap(), 0);
}

#[test]
fn byte_edits_describe_each_change_for_the_parser() {
    let mut e = m("aé\nb");
    e.set_caret(2);
    e.type_text("x\ny");
    let be = e.take_byte_edits();
    assert_eq!(be, vec![ByteEdit { start_byte: 3, old_end_byte: 3, new_end_byte: 6, start: (0, 3), old_end: (0, 3), new_end: (1, 1) }]);
    assert!(e.take_byte_edits().is_empty());
    e.select_all();
    e.backspace();
    let be = e.take_byte_edits();
    assert_eq!(be[0].old_end, (2, 1));
    assert_eq!((be[0].start_byte, be[0].old_end_byte, be[0].new_end_byte), (0, 8, 0));
}

#[test]
fn map_pos_through_edits() {
    let edits = vec![Edit::new(1..1, "xx"), Edit::new(3..5, "")];
    assert_eq!(map_pos(0, &edits), 0);
    assert_eq!(map_pos(1, &edits), 3);
    assert_eq!(map_pos(4, &edits), 3 + 2);
    assert_eq!(map_pos(6, &edits), 6);
    assert_eq!(map_pos_before(1, &edits), 1);
    assert_eq!(map_pos_before(4, &edits), 5);
    assert_eq!(map_pos_before(5, &edits), 5);
}

#[test]
fn overlapping_deletes_from_several_carets_merge() {
    let mut e = at("ab|c|d");
    e.delete_word_left();
    assert_eq!(show(&e), "|d");
    e.undo();
    assert_eq!(e.text(), "abcd");
}

#[test]
fn history_is_bounded() {
    let mut e = m("");
    for i in 0..HISTORY_LIMIT + 10 {
        e.set_caret(i);
        e.type_text("a");
    }
    let mut n = 0;
    while e.undo() {
        n += 1;
    }
    assert_eq!(n, HISTORY_LIMIT);
    assert_eq!(e.len_chars(), 10);
}

#[test]
fn large_documents_edit_quickly() {
    let big = "let x = 1;\n".repeat(200_000);
    let mut e = m(&big);
    assert_eq!(e.line_count(), 200_001);
    let p = e.pos(150_000, 4);
    e.set_caret(p);
    e.type_text("y");
    assert_eq!(e.line(150_000), "let yx = 1;");
    e.undo();
    assert_eq!(e.len_chars(), big.chars().count());
}

#[test]
fn a_save_that_started_before_the_last_keystroke_leaves_it_unsaved() {
    let mut e = m("");
    e.type_text("a");
    let saving = e.version();
    e.type_text("b");
    e.mark_saved_version(saving);
    assert!(e.is_dirty(), "'b' joined the undo step of 'a' but is not on disk");
    e.mark_saved_version(e.version());
    assert!(!e.is_dirty());
    e.undo();
    assert!(e.is_dirty());
    e.redo();
    assert!(!e.is_dirty());
}

#[test]
fn undoing_to_a_dropped_step_is_not_the_saved_text() {
    let mut e = m("");
    for _ in 0..=HISTORY_LIMIT {
        e.type_text("\n");
    }
    while e.undo() {}
    assert_eq!(e.text(), "\n");
    assert!(e.is_dirty(), "the first step can no longer be undone, so this is not the text on disk");
}

#[test]
fn moving_lines_keeps_the_selection_on_them() {
    let mut e = at("one\nt|wo\nthree\nfour");
    e.move_lines(false);
    assert_eq!(show(&e), "t|wo\none\nthree\nfour");
    e.move_lines(false);
    assert_eq!(show(&e), "t|wo\none\nthree\nfour", "already at the top");
    e.move_lines(true);
    e.move_lines(true);
    e.move_lines(true);
    assert_eq!(show(&e), "one\nthree\nfour\nt|wo");
    e.move_lines(true);
    assert_eq!(show(&e), "one\nthree\nfour\nt|wo");
    e.undo();
    assert_eq!(e.text(), "one\nthree\ntwo\nfour");
    let mut e = at("a\n[b\nc\n]d\ne");
    e.move_lines(true);
    assert_eq!(show(&e), "a\nd\n[b\nc\n]e", "a selection that ends at the start of a line does not include that line");
    let mut e = at("a\n|b\nc\n|d");
    e.move_lines(false);
    assert_eq!(show(&e), "|b\na\n|d\nc");
}

#[test]
fn copying_lines() {
    let mut e = at("o|ne\ntwo");
    e.copy_lines(true);
    assert_eq!(show(&e), "one\no|ne\ntwo");
    e.copy_lines(false);
    assert_eq!(show(&e), "one\no|ne\none\ntwo");
    let mut e = at("a\nb|");
    e.copy_lines(false);
    assert_eq!(show(&e), "a\nb|\nb");
    e.copy_lines(true);
    assert_eq!(show(&e), "a\nb\nb|\nb");
}

#[test]
fn comments_toggle() {
    let slashes = CommentStyle::for_file("a.rs").unwrap();
    let mut e = at("  [a\n\n    b]\nc");
    e.toggle_comment(slashes.clone());
    assert_eq!(e.text(), "  // a\n\n  //   b\nc");
    e.toggle_comment(slashes.clone());
    assert_eq!(e.text(), "  a\n\n    b\nc");
    let mut e = at("[// a\nb]");
    e.toggle_comment(slashes.clone());
    assert_eq!(e.text(), "// // a\n// b", "mixed lines are all commented");
    let mut e = at("//x|");
    e.toggle_comment(slashes.clone());
    assert_eq!(show(&e), "x|");
    let mut e = at("|");
    e.toggle_comment(slashes.clone());
    assert_eq!(show(&e), "// |");
    let html = CommentStyle::for_file("C:\\w\\index.HTML").unwrap();
    let mut e = at(" <b>é</b>|");
    e.toggle_comment(html.clone());
    assert_eq!(e.text(), " <!-- <b>é</b> -->");
    e.toggle_comment(html.clone());
    assert_eq!(e.text(), " <b>é</b>");
    let mut e = at("<!-- -->|");
    e.toggle_comment(html.clone());
    assert_eq!(e.text(), "");
    for (f, open) in [("Makefile", "#"), (".gitignore", "#"), ("q.sql", "--"), ("x.css", "/*"), ("run.bat", "rem")] {
        assert_eq!(CommentStyle::for_file(f).unwrap().open, open, "{f}");
    }
    assert!(CommentStyle::for_file("notes.txt").is_none());
}

#[test]
fn brackets_match_in_both_directions() {
    let e = m("f(a[1], \")\") {x}");
    let string = |b: usize| (8..11).contains(&b);
    assert_eq!(e.matching_bracket(1, string), Some((1, 11)));
    assert_eq!(e.matching_bracket(2, string), Some((1, 11)), "after the bracket");
    assert_eq!(e.matching_bracket(12, string), Some((11, 1)));
    assert_eq!(e.matching_bracket(5, string), Some((5, 3)));
    assert_eq!(e.matching_bracket(9, string), None, "inside the string");
    assert_eq!(e.matching_bracket(0, string), None);
    assert_eq!(m("((").matching_bracket(0, |_| false), None);
    assert_eq!(m("))").matching_bracket(1, |_| false), None);
    assert_eq!(m("").matching_bracket(0, |_| false), None);
}

#[test]
fn a_reload_changes_only_the_lines_that_differ() {
    let mut e = at("a\nb\nc|c\nd\n");
    e.replace_all_text("new\na\nb\ncc\nD\n");
    assert_eq!(show(&e), "new\na\nb\nc|c\nD\n");
    let c = e.take_changes();
    assert_eq!(c.len(), 2, "{c:?}");
    assert_eq!((c[0].start, c[0].end, c[0].text.as_str(), c[0].leading), ((3, 0), (4, 0), "D\n", true));
    let v = e.version();
    e.replace_all_text("new\r\na\r\nb\r\ncc\r\nD\r\n");
    assert_eq!(e.version(), v, "the same text is no change");
}

#[test]
fn positions_in_utf16() {
    let e = m("a😀b\nü");
    assert_eq!((e.utf16_pos(2), e.utf16_pos(4), e.utf16_pos(99)), ((0, 3), (1, 0), (1, 1)));
    assert_eq!((e.pos_from_utf16(0, 3), e.pos_from_utf16(0, 99), e.pos_from_utf16(1, 1), e.pos_from_utf16(9, 0)), (2, 3, 5, 5));
}

#[test]
fn completions_replace_the_word_at_every_matching_caret() {
    let mut e = at("pr|\npr|\nxx|");
    e.set_selections(e.selections().to_vec(), 0);
    e.complete(2, 0, "print()", 6..6);
    assert_eq!(show(&e), "print(|)\nprint(|)\nxx|");
    e.undo();
    assert_eq!(show(&e), "pr|\npr|\nxx|");
    let mut e = at("a|bc");
    e.complete(1, 2, "xyz", 1..2);
    assert_eq!(show(&e), "x[y]z");
}

#[test]
fn server_edits_apply_together() {
    let mut e = at("a\nb|");
    e.apply_edits(vec![(0..0, "use x;\r\n".into()), (0..1, "A".into()), (0..1, "overlaps".into())]);
    assert_eq!(show(&e), "use x;\nA\nb|");
}

#[test]
fn tidying_before_a_save() {
    let mut e = at("a  \n\t\n b |x\t \nend|");
    e.tidy(true, true);
    assert_eq!(show(&e), "a\n\n b |x\nend|\n");
    let v = e.version();
    e.tidy(true, true);
    assert_eq!(e.version(), v, "nothing left to do");
    e.undo();
    assert_eq!(e.text(), "a  \n\t\n b x\t \nend");
    for (text, trim, newline, want) in [("a ", false, true, "a \n"), ("a ", true, true, "a\n"), ("a\n  ", true, true, "a\n"), ("", true, true, ""), ("a\n", false, true, "a\n"), ("a ", false, false, "a ")] {
        let mut e = m(text);
        e.tidy(trim, newline);
        assert_eq!(e.text(), want, "{text:?} {trim} {newline}");
    }
}
