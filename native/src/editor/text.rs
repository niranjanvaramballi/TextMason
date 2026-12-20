//! Character-level helpers shared by the editor model: character classes for word movement and tab-aware columns.
use ropey::{Rope, RopeSlice};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CharClass {
    Space,
    Word,
    Punct,
    Newline,
}

pub fn class(c: char) -> CharClass {
    if c == '\n' {
        CharClass::Newline
    } else if c.is_whitespace() {
        CharClass::Space
    } else if c.is_alphanumeric() || c == '_' {
        CharClass::Word
    } else {
        CharClass::Punct
    }
}

/// Text of line `line` without its line break.
pub fn line_text(rope: &Rope, line: usize) -> String {
    let mut s: String = line_slice(rope, line).chars().collect();
    if s.ends_with('\n') {
        s.pop();
    }
    s
}

fn line_slice(rope: &Rope, line: usize) -> RopeSlice<'_> {
    rope.line(line.min(rope.len_lines().saturating_sub(1)))
}

/// Number of characters on `line`, excluding the line break.
pub fn line_len(rope: &Rope, line: usize) -> usize {
    let s = line_slice(rope, line);
    let n = s.len_chars();
    if n > 0 && s.char(n - 1) == '\n' {
        n - 1
    } else {
        n
    }
}

/// Column on screen of character `col` in `line` when tabs advance to the next multiple of `tab`.
pub fn display_col(line: &str, col: usize, tab: usize) -> usize {
    let tab = tab.max(1);
    line.chars().take(col).fold(0, |d, c| if c == '\t' { d + tab - d % tab } else { d + 1 })
}

/// Character index in `line` closest to screen column `target` (a click inside a tab lands on the nearer edge).
pub fn char_col_for_display(line: &str, target: usize, tab: usize) -> usize {
    let tab = tab.max(1);
    let mut d = 0;
    for (i, c) in line.chars().enumerate() {
        let w = if c == '\t' { tab - d % tab } else { 1 };
        if target < d + w {
            return if target - d > (w - 1) / 2 && w > 1 { i + 1 } else { i };
        }
        d += w;
    }
    line.chars().count()
}

/// Leading spaces and tabs of a line.
pub fn indent_of(line: &str) -> &str {
    let end = line.find(|c: char| c != ' ' && c != '\t').unwrap_or(line.len());
    &line[..end]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classes() {
        assert_eq!(class('a'), CharClass::Word);
        assert_eq!(class('_'), CharClass::Word);
        assert_eq!(class('é'), CharClass::Word);
        assert_eq!(class(' '), CharClass::Space);
        assert_eq!(class('\t'), CharClass::Space);
        assert_eq!(class('\n'), CharClass::Newline);
        assert_eq!(class('('), CharClass::Punct);
    }

    #[test]
    fn lines_without_breaks() {
        let r = Rope::from_str("ab\ncd\n");
        assert_eq!(line_text(&r, 0), "ab");
        assert_eq!(line_text(&r, 2), "");
        assert_eq!(line_text(&r, 99), "");
        assert_eq!(line_len(&r, 0), 2);
        assert_eq!(line_len(&r, 2), 0);
        assert_eq!(line_len(&Rope::from_str("xyz"), 0), 3);
    }

    #[test]
    fn tab_columns_round_trip() {
        assert_eq!(display_col("\tab", 1, 4), 4);
        assert_eq!(display_col("a\tb", 2, 4), 4);
        assert_eq!(display_col("a\tb", 3, 4), 5);
        assert_eq!(display_col("abc", 2, 0), 2);
        assert_eq!(char_col_for_display("\tab", 0, 4), 0);
        assert_eq!(char_col_for_display("\tab", 1, 4), 0);
        assert_eq!(char_col_for_display("\tab", 3, 4), 1);
        assert_eq!(char_col_for_display("\tab", 4, 4), 1);
        assert_eq!(char_col_for_display("\tab", 5, 4), 2);
        assert_eq!(char_col_for_display("\tab", 50, 4), 3);
        assert_eq!(char_col_for_display("abc", 1, 4), 1);
    }

    #[test]
    fn indentation() {
        assert_eq!(indent_of("  \tx y"), "  \t");
        assert_eq!(indent_of("    "), "    ");
        assert_eq!(indent_of("x"), "");
    }
}
