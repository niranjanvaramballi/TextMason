//! JSON with comments and trailing commas (package.json and contribution files of extensions).

/// Removes `//` and `/* */` comments and trailing commas, only outside strings. A comment leaves nothing behind
/// (`1/**/2` becomes `12`), exactly like the JavaScript version, so both read the same files the same way.
pub fn strip_json_comments(s: &str) -> String {
    let c: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    let mut in_str = false;
    let mut i = 0;
    while i < c.len() {
        let ch = c[i];
        if in_str {
            out.push(ch);
            if ch == '\\' {
                if let Some(next) = c.get(i + 1) {
                    out.push(*next);
                }
                i += 1;
            } else if ch == '"' {
                in_str = false;
            }
        } else if ch == '"' {
            in_str = true;
            out.push(ch);
        } else if ch == '/' && c.get(i + 1) == Some(&'/') {
            while i < c.len() && c[i] != '\n' {
                i += 1;
            }
            out.push('\n');
        } else if ch == '/' && c.get(i + 1) == Some(&'*') {
            i += 2;
            while i < c.len() && !(c[i] == '*' && c.get(i + 1) == Some(&'/')) {
                i += 1;
            }
            i += 1;
        } else if ch == ',' && trailing_comma(&c, i) {
            // dropped
        } else {
            out.push(ch);
        }
        i += 1;
    }
    out
}

fn trailing_comma(c: &[char], at: usize) -> bool {
    let mut j = at + 1;
    while j < c.len() && c[j].is_whitespace() {
        j += 1;
    }
    matches!(c.get(j), Some('}') | Some(']'))
}

/// Parses a file's text as JSON with comments; a leading byte order mark (common from Windows editors) is ignored.
pub fn parse_jsonc(text: &str) -> Result<serde_json::Value, String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    serde_json::from_str(&strip_json_comments(text)).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_comments_and_trailing_commas_outside_strings_only() {
        let src = "{\n // line\n \"a\": \"x // not a comment, ]\", /* block\n */ \"b\": [1, 2,],\n \"c\": {\"d\": 1,},\n}";
        let v = parse_jsonc(src).unwrap();
        assert_eq!(v["a"], "x // not a comment, ]");
        assert_eq!(v["b"], serde_json::json!([1, 2]));
        assert_eq!(v["c"]["d"], 1);
        assert_eq!(strip_json_comments("1/**/2"), "12");
        assert_eq!(strip_json_comments("\"a\\\"//b\" // tail"), "\"a\\\"//b\" \n");
        assert_eq!(strip_json_comments("\"unterminated \\"), "\"unterminated \\");
        assert_eq!(strip_json_comments("/* never closed"), "");
        assert_eq!(strip_json_comments("[1,\n]"), "[1\n]");
    }

    #[test]
    fn bom_is_ignored_and_bad_json_is_an_error() {
        assert_eq!(parse_jsonc("\u{feff}{\"a\":1}").unwrap()["a"], 1);
        assert!(parse_jsonc("{nope").is_err());
    }
}
