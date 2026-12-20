//! Byte-stream tests for the emulator: each feeds what a program would print and checks the grid.
use super::*;

fn term(cols: usize, rows: usize) -> Terminal {
    Terminal::new(cols, rows, 100)
}

fn feed(t: &mut Terminal, s: &str) {
    t.advance(s.as_bytes());
}

fn rows(t: &Terminal) -> Vec<String> {
    (0..t.rows()).map(|r| t.screen_row(r).text()).collect()
}

fn cell(t: &Terminal, r: usize, c: usize) -> Cell {
    t.screen_row(r).cells[c]
}

#[test]
fn prints_wraps_and_scrolls_into_scrollback() {
    let mut t = term(5, 3);
    feed(&mut t, "hello world\r\nnext\r\nmore\r\nlast");
    assert_eq!(rows(&t), ["next", "more", "last"]);
    assert_eq!(t.history_len(), 3);
    assert_eq!(t.all_text(), "hello world\nnext\nmore\nlast");
    assert!(!t.screen_row(0).wrapped);
    assert_eq!(t.cursor(), (2, 4));
    let mut t = term(4, 2);
    feed(&mut t, "abcd");
    assert_eq!(t.cursor(), (0, 3), "the cursor waits on the last column");
    feed(&mut t, "e");
    assert_eq!(rows(&t), ["abcd", "e"]);
    assert!(t.screen_row(0).wrapped);
}

#[test]
fn split_utf8_and_split_escape_sequences_are_joined() {
    let mut t = term(20, 3);
    let bytes = "é漢\x1b[31mR\x1b[0m".as_bytes();
    for b in bytes {
        t.advance(&[*b]);
    }
    assert_eq!(t.screen_row(0).text(), "é漢R");
    assert_eq!(cell(&t, 0, 3).fg, Color::Indexed(1));
    assert_eq!(cell(&t, 0, 1).flags & WIDE, WIDE);
    assert_eq!(cell(&t, 0, 2).flags & SPACER, SPACER);
    let mut t = term(20, 3);
    t.advance(b"\x1b[3");
    t.advance(b"8;2;1;2");
    t.advance(b";3mX\x1b]0;ti");
    t.advance(b"tle\x07\xe2\x82");
    t.advance(b"\xac");
    assert_eq!(cell(&t, 0, 0).fg, Color::Rgb(1, 2, 3));
    assert_eq!(t.title, "title");
    assert_eq!(t.screen_row(0).text(), "X€");
}

#[test]
fn sgr_colours_and_attributes() {
    let mut t = term(30, 2);
    feed(&mut t, "\x1b[1;3;4;7;9mA\x1b[22;23;24;27;29mB\x1b[2;8mC\x1b[0mD");
    assert_eq!(cell(&t, 0, 0).flags, BOLD | ITALIC | UNDERLINE | INVERSE | STRIKE);
    assert_eq!(cell(&t, 0, 1).flags, 0);
    assert_eq!(cell(&t, 0, 2).flags, DIM | HIDDEN);
    assert_eq!(cell(&t, 0, 3), Cell { c: 'D', ..Cell::default() });
    feed(&mut t, "\x1b[32;45mE\x1b[92;105mF\x1b[39;49mG\x1b[38;5;200;48;5;17mH\x1b[38:2::9:8:7mI\x1b[38:2:6:5:4mJ\x1b[48:5:3mK");
    assert_eq!((cell(&t, 0, 4).fg, cell(&t, 0, 4).bg), (Color::Indexed(2), Color::Indexed(5)));
    assert_eq!((cell(&t, 0, 5).fg, cell(&t, 0, 5).bg), (Color::Indexed(10), Color::Indexed(13)));
    assert_eq!((cell(&t, 0, 6).fg, cell(&t, 0, 6).bg), (Color::Default, Color::Default));
    assert_eq!((cell(&t, 0, 7).fg, cell(&t, 0, 7).bg), (Color::Indexed(200), Color::Indexed(17)));
    assert_eq!(cell(&t, 0, 8).fg, Color::Rgb(9, 8, 7));
    assert_eq!(cell(&t, 0, 9).fg, Color::Rgb(6, 5, 4));
    assert_eq!(cell(&t, 0, 10).bg, Color::Indexed(3));
    feed(&mut t, "\x1b[0m\x1b[4:0;21mL\x1b[4:0mM\x1b[28;38;7mN\x1b[38;2;1mO\x1b[mP");
    assert_eq!(cell(&t, 0, 11).flags, UNDERLINE);
    assert_eq!(cell(&t, 0, 12).flags, 0);
    assert_eq!(cell(&t, 0, 13).fg, Color::Default, "unknown extended colour kind is skipped");
    assert_eq!(cell(&t, 0, 15).flags, 0);
}

#[test]
fn cursor_movement_and_positioning() {
    let mut t = term(10, 5);
    feed(&mut t, "\x1b[3;4HX\x1b[2AY\x1b[5BZ\x1b[20CW\x1b[3D\x1b[1GQ");
    assert_eq!(rows(&t), ["    Y", "", "   X", "", "Q    Z   W"]);
    feed(&mut t, "\x1b[2;2H\x1b[E.\x1b[F,\x1b[4d!\x1b[7`?\x1b[2e+\x1b[a-");
    assert_eq!(rows(&t), ["    Y", ",", ".  X", " !    ?", "Q    Z + -"]);
    feed(&mut t, "\x1b[H\x08\x08A");
    assert_eq!(t.cursor(), (0, 1));
    assert_eq!(t.screen_row(0).text(), "A   Y");
}

#[test]
fn erase_display_and_line() {
    let mut t = term(5, 3);
    feed(&mut t, "aaaaa\r\nbbbbb\r\nccccc\x1b[2;3H\x1b[K");
    assert_eq!(rows(&t), ["aaaaa", "bb", "ccccc"]);
    feed(&mut t, "\x1b[1K");
    assert_eq!(rows(&t), ["aaaaa", "", "ccccc"]);
    feed(&mut t, "\x1b[1;3H\x1b[0J");
    assert_eq!(rows(&t), ["aa", "", ""]);
    feed(&mut t, "\x1b[3;1Hzz\x1b[1J");
    assert_eq!(rows(&t), ["", "", ""]);
    feed(&mut t, "xyz\x1b[2K");
    assert_eq!(rows(&t), ["", "", ""]);
    feed(&mut t, "q\x1b[2J");
    assert_eq!(rows(&t), ["", "", ""]);
    let mut t = term(4, 2);
    feed(&mut t, "1\r\n2\r\n3\r\n4");
    assert_eq!(t.history_len(), 2);
    feed(&mut t, "\x1b[3J");
    assert_eq!(t.history_len(), 0);
    assert_eq!(rows(&t), ["3", "4"]);
    feed(&mut t, "\x1b[44m\x1b[2K");
    assert_eq!(cell(&t, 1, 0).bg, Color::Indexed(4), "erase uses the current background");
    feed(&mut t, "\x1b[9K\x1b[9J\x1b[?2K\x1b[?0J");
}

#[test]
fn insert_delete_lines_and_characters() {
    let mut t = term(6, 4);
    feed(&mut t, "1\r\n2\r\n3\r\n4\x1b[2;1H\x1b[L");
    assert_eq!(rows(&t), ["1", "", "2", "3"]);
    feed(&mut t, "\x1b[2M");
    assert_eq!(rows(&t), ["1", "3", "", ""]);
    let mut t = term(6, 2);
    feed(&mut t, "abcdef\x1b[1;3H\x1b[2@");
    assert_eq!(t.screen_row(0).text(), "ab  cd");
    feed(&mut t, "\x1b[3P");
    assert_eq!(t.screen_row(0).text(), "abd");
    feed(&mut t, "\x1b[1;1H\x1b[2X");
    assert_eq!(t.screen_row(0).text(), "  d");
    feed(&mut t, "\x1b[4h12\x1b[4l");
    assert_eq!(t.screen_row(0).text(), "12  d");
    let mut t = term(6, 4);
    feed(&mut t, "a\r\nb\r\nc\r\nd\x1b[2;3r\x1b[4;1H\x1b[L\x1b[M");
    assert_eq!(rows(&t), ["a", "b", "c", "d"], "lines outside the region are not edited");
}

#[test]
fn scroll_regions_index_and_reverse_index() {
    let mut t = term(4, 5);
    feed(&mut t, "1\r\n2\r\n3\r\n4\r\n5\x1b[2;4r");
    assert_eq!(t.cursor(), (0, 0));
    feed(&mut t, "\x1b[4;1H\n");
    assert_eq!(rows(&t), ["1", "3", "4", "", "5"]);
    assert_eq!(t.history_len(), 0, "a partial region does not feed the scrollback");
    feed(&mut t, "\x1b[2;1H\x1bM");
    assert_eq!(rows(&t), ["1", "", "3", "4", "5"]);
    feed(&mut t, "\x1b[2S");
    assert_eq!(rows(&t), ["1", "4", "", "", "5"]);
    feed(&mut t, "\x1b[T");
    assert_eq!(rows(&t), ["1", "", "4", "", "5"]);
    feed(&mut t, "\x1b[r\x1b[5;1H\x1bD\x1bEx");
    assert_eq!(t.history_len(), 2);
    assert_eq!(t.screen_row(4).text(), "x");
    feed(&mut t, "\x1b[1;1H\x1bM");
    assert_eq!(t.screen_row(0).text(), "");
    feed(&mut t, "\x1b[3;3r\x1b[?6h");
    assert_eq!(t.cursor(), (0, 0), "a one-line region is refused");
    feed(&mut t, "\x1b[2;3r\x1b[?6h\x1b[9;1H");
    assert_eq!(t.cursor(), (2, 0), "origin mode clamps to the region");
    feed(&mut t, "\x1b[6n");
    assert_eq!(t.take_responses(), b"\x1b[2;1R");
    feed(&mut t, "\x1b[?6l\x1b[4;1H\x1b[5A");
    assert_eq!(t.cursor(), (1, 0), "moving up stops at the top margin");
    feed(&mut t, "\x1b[5;1H\x1b[9A\x1b[1;1H\x1b[9B");
    assert_eq!(t.cursor(), (2, 0), "moving down stops at the bottom margin");
    feed(&mut t, "\x1b[5;1H\x1b[B");
    assert_eq!(t.cursor(), (4, 0));
}

#[test]
fn modes_alt_screen_and_saved_cursor() {
    let mut t = term(10, 3);
    feed(&mut t, "shell$ \x1b[?1049h\x1b[2J\x1b[Hvim\x1b[?1h\x1b[?2004h\x1b[?25l");
    assert!(t.alt_screen());
    assert!(t.modes.app_cursor && t.modes.bracketed_paste && !t.modes.cursor_visible);
    assert_eq!(t.screen_row(0).text(), "vim");
    feed(&mut t, "\x1b[?1049l\x1b[?1l\x1b[?2004l\x1b[?25h");
    assert!(!t.alt_screen());
    assert_eq!(t.screen_row(0).text(), "shell$");
    assert_eq!(t.cursor(), (0, 7), "1049 restores the cursor");
    feed(&mut t, "\x1b[?47hA\x1b[?47l\x1b[?1047hB\x1b[?1047h\x1b[?1047l");
    assert_eq!(t.screen_row(0).text(), "shell$");
    feed(&mut t, "\x1b[2;3H\x1b7\x1b[H\x1b8X\x1b[s\x1b[H\x1b[uY\x1b[?1048h\x1b[H\x1b[?1048lZ");
    assert_eq!(t.screen_row(1).text(), "  XYZ");
    feed(&mut t, "\x1b[?1000h");
    assert_eq!(t.modes.mouse, MouseMode::Click);
    feed(&mut t, "\x1b[?1002h\x1b[?1006h\x1b[?1004h");
    assert_eq!(t.modes.mouse, MouseMode::Drag);
    assert!(t.modes.mouse_sgr && t.modes.focus_events);
    feed(&mut t, "\x1b[?1003h");
    assert_eq!(t.modes.mouse, MouseMode::Motion);
    feed(&mut t, "\x1b[?1003l\x1b=");
    assert_eq!(t.modes.mouse, MouseMode::Off);
    assert!(t.modes.app_keypad);
    feed(&mut t, "\x1b>\x1b[20h\x1b[?12h\x1b[99h");
    assert!(!t.modes.app_keypad && t.modes.newline);
    feed(&mut t, "\x1b[3;1Ha\nb");
    assert_eq!(t.screen_row(2).text(), "b", "LNM: line feed returns the carriage");
    feed(&mut t, "\x1b[?7l\x1b[1;1H0123456789AB");
    assert_eq!(t.screen_row(0).text(), "012345678B", "without autowrap the last column is overwritten");
}

#[test]
fn tabs_and_tab_stops() {
    let mut t = term(30, 2);
    feed(&mut t, "a\tb\tc");
    assert_eq!(t.screen_row(0).text(), "a       b       c");
    feed(&mut t, "\r\x1b[3g\x1b[4G\x1bH\x1b[1G\tX\x1b[Z\x1b[2IY");
    assert_eq!(t.cursor(), (0, 29));
    feed(&mut t, "\x1b[2;1H\x1b[5G\x1b[g\x1b[1G\tQ");
    assert_eq!(t.screen_row(1).text(), "   Q");
    feed(&mut t, "\x1b[Z\x1b[Z");
    assert_eq!(t.cursor(), (1, 0));
}

#[test]
fn wide_characters_occupy_two_cells_and_never_split() {
    let mut t = term(5, 3);
    feed(&mut t, "ab漢字");
    assert_eq!(t.screen_row(0).text(), "ab漢");
    assert_eq!(t.screen_row(1).text(), "字");
    assert!(t.screen_row(0).wrapped);
    assert_eq!(cell(&t, 0, 4).c, ' ');
    feed(&mut t, "\x1b[1;4HX");
    assert_eq!(t.screen_row(0).text(), "ab X", "overwriting the second half blanks the first");
    feed(&mut t, "\x1b[2;1HY");
    assert_eq!(t.screen_row(1).text(), "Y", "overwriting the first half blanks the second");
    feed(&mut t, "\x1b[3;1H😀e\u{301}");
    assert_eq!(t.screen_row(2).text(), "😀e", "zero-width marks are not given a cell");
    assert_eq!(t.cursor(), (2, 3));
    feed(&mut t, "\x1b[3;1H\x1b[P");
    assert_eq!(t.screen_row(2).text(), " e");
    feed(&mut t, "\x1b[?7l\x1b[1;5H中");
    assert_eq!(t.screen_row(0).text(), "ab 中");
    let mut one = term(1, 2);
    feed(&mut one, "中a");
    assert_eq!(one.screen_row(0).text(), "a");
}

#[test]
fn line_drawing_charset_osc_and_device_reports() {
    let mut t = term(20, 3);
    feed(&mut t, "\x1b(0lqk\x1b(Bq\x0e\x0fx\x1b)0\x0eq\x0f");
    assert_eq!(t.screen_row(0).text(), "┌─┐qx─");
    feed(&mut t, "\x1b]2;my \x01title\x1b\\\x1b]7;file://host/home/a%20b\x07\x1b]8;;http://x\x07");
    assert_eq!(t.title, "my title");
    assert_eq!(t.cwd.as_deref(), Some("/home/a b"));
    feed(&mut t, "\x1b[5n\x1b[c\x1b[>c\x1b[1c\x1b[7n");
    assert_eq!(t.take_responses(), b"\x1b[0n\x1b[?1;2c\x1b[>0;10;1c");
    feed(&mut t, "\x07");
    assert!(t.bell);
    feed(&mut t, "\x1b#8");
    assert_eq!(t.screen_row(2).text(), "E".repeat(20));
    assert_eq!(osc7_path("file:///C:/Users/x"), Some("C:/Users/x".into()));
    assert_eq!(osc7_path("file://h/bad%zz%4"), Some("/bad%zz%4".into()));
    assert_eq!(osc7_path("http://h/x"), None);
    assert_eq!(osc7_path("file://nohost"), None);
    feed(&mut t, "\x1b]\x07\x1b]xyz;1\x07");
    assert_eq!(t.title, "my title");
}

#[test]
fn repeat_resets_and_ignored_sequences() {
    let mut t = term(10, 2);
    feed(&mut t, "\x1b[3b-\x1b[3b");
    assert_eq!(t.screen_row(0).text(), "----");
    feed(&mut t, "\x1b[1;31m\x1b[2;5r\x1b[?7l\x1b[!p");
    assert!(t.modes.autowrap);
    feed(&mut t, "Z");
    assert_eq!(cell(&t, 0, 4).fg, Color::Default);
    feed(&mut t, "\x1bc");
    assert_eq!(rows(&t), ["", ""]);
    assert_eq!(t.cursor(), (0, 0));
    feed(&mut t, "\x1bP1$qm\x1b\\\x1b[?u\x1b[>4;1m\x1b[1 q\x1b[8;1;1tok");
    assert_eq!(t.screen_row(0).text(), "ok");
    let mut big = term(4, 2);
    let many = format!("\x1b[{}m", vec!["1"; 40].join(";"));
    feed(&mut big, &many);
    feed(&mut big, "y");
    assert_eq!(big.screen_row(0).text(), "y");
}

#[test]
fn scrollback_limit_and_stable_points() {
    let mut t = Terminal::new(4, 2, 3);
    for i in 0..10 {
        feed(&mut t, &format!("{i}\r\n"));
    }
    assert_eq!(t.history_len(), 3);
    assert_eq!(t.first_visible_line(), 9);
    assert_eq!(t.all_text(), "6\n7\n8\n9");
    let mut zero = Terminal::new(4, 2, 0);
    feed(&mut zero, "a\r\nb\r\nc");
    assert_eq!(zero.history_len(), 0);
    assert_eq!(zero.all_text(), "b\nc");
}

#[test]
fn scrolling_the_view_follows_and_holds() {
    let mut t = term(4, 2);
    feed(&mut t, "1\r\n2\r\n3\r\n4");
    t.scroll_view(1);
    assert_eq!(t.visible().map(|(_, r)| r.text()).collect::<Vec<_>>(), ["2", "3"]);
    feed(&mut t, "\r\n5");
    assert_eq!(t.visible().map(|(_, r)| r.text()).collect::<Vec<_>>(), ["2", "3"], "new output does not move a scrolled view");
    t.scroll_view(100);
    assert_eq!(t.display_offset, t.history_len());
    t.scroll_view(-100);
    assert_eq!(t.display_offset, 0);
    assert_eq!(t.visible().map(|(l, r)| (l, r.text())).collect::<Vec<_>>(), [(3, "4".into()), (4, "5".into())]);
}

#[test]
fn selection_text_words_and_clear() {
    let mut t = term(6, 3);
    feed(&mut t, "foo barbaz\r\nqux");
    // "foo ba" / "rbaz" (wrapped) / "qux"
    let base = t.first_visible_line();
    let sel = Selection { anchor: Point { line: base + 2, col: 2 }, head: Point { line: base, col: 4 } };
    t.selection = Some(sel);
    assert_eq!(t.selection_text().as_deref(), Some("barbaz\nqu"));
    assert!(sel.contains(base + 1, 0) && !sel.contains(base + 2, 2) && !sel.contains(base, 3));
    assert_eq!(t.word_at(Point { line: base + 1, col: 1 }), Selection { anchor: Point { line: base + 1, col: 0 }, head: Point { line: base + 1, col: 4 } });
    assert_eq!(t.word_at(Point { line: base, col: 1 }).head.col, 3);
    assert_eq!(t.word_at(Point { line: base, col: 3 }), Selection { anchor: Point { line: base, col: 3 }, head: Point { line: base, col: 4 } });
    assert_eq!(t.word_at(Point { line: base + 50, col: 0 }).anchor.line, base + 50);
    t.selection = Some(Selection { anchor: Point { line: base, col: 0 }, head: Point { line: base, col: 0 } });
    assert_eq!(t.selection_text(), None);
    let mut wide = term(6, 1);
    feed(&mut wide, "a漢b");
    assert_eq!(wide.word_at(Point { line: 0, col: 2 }).head.col, 4);
    let mut t = term(10, 3);
    feed(&mut t, "a\r\nb\r\nc\r\nprompt$ ");
    let before = t.first_visible_line();
    t.clear();
    assert_eq!(rows(&t), ["prompt$", "", ""]);
    assert_eq!(t.cursor(), (0, 8));
    assert_eq!(t.history_len(), 0);
    assert!(t.first_visible_line() > before);
    assert_eq!(t.text_between(Point { line: 0, col: 0 }, Point { line: 1, col: 0 }), "");
}

#[test]
fn resize_reflows_lines_and_keeps_the_cursor() {
    let mut t = term(10, 3);
    feed(&mut t, "0123456789abcde\r\n$ ");
    assert_eq!(rows(&t), ["0123456789", "abcde", "$"]);
    t.resize(5, 3);
    assert_eq!(t.all_text(), "0123456789abcde\n$");
    assert_eq!(rows(&t), ["56789", "abcde", "$"]);
    assert_eq!(t.cursor(), (2, 2));
    assert_eq!(t.history_len(), 1);
    t.resize(20, 3);
    assert_eq!(rows(&t)[0], "0123456789abcde");
    assert_eq!(t.cursor(), (1, 2));
    t.resize(20, 5);
    assert_eq!(t.rows(), 5);
    assert_eq!(t.cursor(), (1, 2));
    t.resize(20, 2);
    assert_eq!(t.cursor(), (1, 2), "blank rows below the cursor are dropped first");
    assert_eq!(rows(&t), ["0123456789abcde", "$"]);
    // wide characters move whole, and a cursor on a pending wrap stays after the text
    let mut w = term(4, 2);
    feed(&mut w, "a漢字");
    assert_eq!(w.all_text(), "a漢字");
    w.resize(3, 3);
    assert_eq!((0..3).map(|r| w.screen_row(r).text()).collect::<Vec<_>>(), ["a漢", "字", ""]);
    assert_eq!(w.cursor(), (1, 2));
    let mut p = term(3, 2);
    feed(&mut p, "abc");
    p.resize(6, 2);
    assert_eq!(p.cursor(), (0, 3));
    p.resize(3, 2);
    assert_eq!(p.cursor(), (0, 2));
    feed(&mut p, "d");
    assert_eq!(p.all_text(), "abcd");
    let mut one = term(3, 1);
    feed(&mut one, "漢");
    one.resize(1, 1);
    assert_eq!(one.screen_row(0).text(), "");
}

#[test]
fn resize_on_the_alternate_screen() {
    let mut t = term(6, 4);
    feed(&mut t, "main\r\n$ \x1b[?1049h\x1b[4;1Hbottom");
    t.resize(4, 2);
    assert_eq!(t.screen_row(1).text(), "bott");
    assert_eq!(t.cursor(), (1, 3));
    feed(&mut t, "\x1b[1;1Htop");
    t.resize(4, 1);
    assert_eq!(t.screen_row(0).text(), "top");
    t.resize(8, 3);
    feed(&mut t, "\x1b[?1049l");
    assert_eq!(t.screen_row(t.cursor().0).text(), "$");
    assert_eq!(t.cursor().1, 2);
    t.resize(0, 0);
    assert_eq!((t.cols(), t.rows()), (1, 1));
}

#[test]
fn carriage_return_backspace_and_form_feeds() {
    let mut t = term(8, 2);
    feed(&mut t, "abc\rX\x08\x08Y\x0bZ\x0cW");
    assert_eq!(rows(&t), [" Z", "  W"]);
    assert_eq!(t.all_text(), "Ybc\n Z\n  W");
}
