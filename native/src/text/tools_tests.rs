use super::*;

fn sort(t: &str, f: impl FnOnce(&mut SortOptions)) -> String {
    let mut o = SortOptions::default();
    f(&mut o);
    sort_lines(t, &o)
}
fn field(d: &str, i: usize) -> SortKey {
    SortKey::Field(d.into(), i)
}

#[test]
fn case_conversions() {
    assert_eq!(title_case("hello wORLD it's"), "Hello World It's");
    assert_eq!(title_case("élan _x 3d"), "Élan _X 3d");
    assert_eq!(sentence_case("HELLO. WORLD"), "Hello. World");
    assert_eq!(sentence_case("  a.b c?\nd"), "  A.b c?\nD");
    assert_eq!(invert_case("aBc1ß"), "AbC1SS");
}

#[test]
fn sorting() {
    let t = "b,10\na,2\nc,1\na,2";
    assert_eq!(sort(t, |o| (o.numeric, o.keys) = (true, vec![field(",", 2)])), "c,1\na,2\na,2\nb,10");
    assert_eq!(sort(t, |o| o.unique = true), "a,2\nb,10\nc,1");
    assert_eq!(sort("x\r\nB\r\na", |o| o.descending = true), "x\r\nB\r\na");
    assert_eq!(sort("ab3\nzz1\nmm2", |o| o.keys = vec![SortKey::Column(3, Some(3))]), "zz1\nmm2\nab3");
    assert_eq!(sort("b\nA\na", |o| o.case_sensitive = true), "A\na\nb");
    assert_eq!(sort("10\nx\n2\ny", |o| o.numeric = true), "2\n10\nx\ny");
    assert_eq!(sort("10\n2", |o| (o.numeric, o.descending) = (true, true)), "10\n2");
    assert_eq!(sort("b,1\na,1", |o| o.keys = vec![field(",", 2), field(",", 1)]), "a,1\nb,1");
    assert_eq!(sort("a\rb", |_| ()), "a\rb");
    assert_eq!(sort("B\nb\na\na", |o| (o.unique, o.case_sensitive) = (true, true)), "B\na\nb");
    assert_eq!(sort("xb\nya", |o| o.keys = vec![SortKey::Column(2, None)]), "ya\nxb");
}

#[test]
fn numbers_at_the_start_of_a_key() {
    let n = |s| leading_number(s);
    assert_eq!((n(" 12px"), n("-1.5e2x"), n(".5"), n("5."), n("1e"), n("+3")), (Some(12.0), Some(-150.0), Some(0.5), Some(5.0), Some(1.0), Some(3.0)));
    assert_eq!((n("x"), n("-"), n(""), n("."), n("-Infinity")), (None, None, None, None, Some(f64::NEG_INFINITY)));
}

#[test]
fn a_hundred_thousand_lines_sort_quickly() {
    let lines: Vec<String> = (0..100_000).map(|i| format!("k{i},{}", (i * 7919) % 100_000)).collect();
    let sorted = sort(&lines.join("\n"), |o| (o.numeric, o.keys) = (true, vec![field(",", 2)]));
    assert!(sorted.starts_with("k0,0\n") && sorted.ends_with(",99999"));
}

#[test]
fn cleaning_up_lines() {
    assert_eq!(remove_duplicates("a\nb\na\nb\nb"), "a\nb");
    assert_eq!(remove_consecutive_duplicates("a\na\nb\na"), "a\nb\na");
    assert_eq!(delete_blank_lines("a\n  \n\nb"), "a\nb");
    assert_eq!(trim_trailing("a  \nb\t"), "a\nb");
    assert_eq!(trim_leading("  a\n\tb"), "a\nb");
    assert_eq!(trim_both(" a "), "a");
    assert_eq!(reverse_lines("1\n2\n3"), "3\n2\n1");
    assert_eq!(shuffle_lines("a\nb\nc", |_| 0), "b\nc\na");
    assert_eq!(join_lines("a\n  b\n c", " "), "a b c");
    assert_eq!(join_lines("a  \n  b", ""), "ab");
    assert_eq!(split_lines_at("the quick brown fox jumps", 10), "the quick\nbrown fox\njumps");
    assert_eq!(split_lines_at("short", 10), "short");
    assert_eq!(split_lines_at("averyverylongword x", 5), "averyverylongword\nx");
}

#[test]
fn tabs_and_spaces() {
    assert_eq!(tabs_to_spaces("\tx\ty", 4), "    x   y");
    assert_eq!(spaces_to_tabs("      x", 4), "\t  x");
    assert_eq!(spaces_to_tabs("  \tx  y", 4), "\tx  y");
}

#[test]
fn encodings_round_trip() {
    let s = "Grüße & <tag> \"x\" ✓";
    assert_eq!(base64_decode(&base64_encode(s)).unwrap(), s);
    for t in ["", "a", "ab", "abc", "abcd"] {
        assert_eq!(base64_decode(&base64_encode(t)).unwrap(), t);
    }
    assert_eq!(base64_encode("ab"), "YWI=");
    assert_eq!((base64_decode("YW I").unwrap().as_str(), base64_decode("a").is_err(), base64_decode("YW=").is_err(), base64_decode("Y!==").is_err()), ("ab", true, true, true));
    assert_eq!(url_decode(&url_encode_full(s)).unwrap(), s);
    assert_eq!((url_encode_selective("a b/c"), url_decode("a+b%21").unwrap()), ("a%20b/c".to_string(), "a b!".to_string()));
    assert!(url_decode("%zz").is_err() && url_decode("%").is_err() && url_decode("%ff").is_err() && url_decode("%é").is_err());
    assert_eq!(html_decode(&html_encode(s)).unwrap(), s);
    assert_eq!(html_decode("&#x41;&#66;&copy;").unwrap(), "AB©");
    assert_eq!(html_decode("&nbsp;&unknown;&AMP; & a;&;").unwrap(), "\u{a0}&unknown;& & a;&;");
    assert!(html_decode("&#x110000;").is_err());
    assert_eq!(json_unescape(&json_escape("a\n\"b\"\t\\")).unwrap(), "a\n\"b\"\t\\");
    assert_eq!(json_unescape("say \"\"").unwrap(), "say \"\"");
    assert!(json_unescape("\\q").is_err());
}

#[test]
fn alignment_and_sequences() {
    assert_eq!(align_on("a = 1\nlonger=2", "="), "a      = 1\nlonger = 2");
    assert_eq!(align_on("no token here", "="), "no token here");
    assert_eq!(align_on("a=1\nnone\nbb=2", "="), "a  = 1\nnone\nbb = 2");
    let seq = |n, start, step, pad, radix| column_sequence(n, Sequence { start, step, pad, radix });
    assert_eq!(seq(3, 8, 1, 3, 10), ["008", "009", "010"]);
    assert_eq!(seq(2, 255, 1, 0, 16), ["FF", "100"]);
    assert_eq!(seq(2, -1, 1, 0, 10), ["-1", "0"]);
    assert_eq!((seq(1, 5, 0, 0, 2), seq(1, 9, 0, 0, 8)), (vec!["101".to_string()], vec!["11".to_string()]));
}

#[test]
fn transposing() {
    let c = |l: &str, i| transpose_chars(l, i);
    assert_eq!(c("abc", 1), Some(("bac".into(), 2)));
    assert_eq!(c("abc", 3), Some(("acb".into(), 3)), "at the end of the line: the last two");
    assert_eq!(c("a😀b", 1), Some(("😀ab".into(), 2)));
    assert_eq!((c("ab", 0), c("a", 1)), (None, None));
    assert_eq!(c("e\u{301}x", 3), Some(("xe\u{301}".into(), 3)), "an accent stays with its letter");
    let w = |l: &str, i| transpose_words(l, i);
    assert_eq!(w("one two three", 1), Some(("two one three".into(), 7)));
    assert_eq!(w("one two three", 13), Some(("one three two".into(), 13)));
    assert_eq!(w("one, two", 5), Some(("two, one".into(), 8)));
    assert_eq!(w("  a b", 0), Some(("  b a".into(), 5)));
    assert_eq!(w("single", 2), None);
}
