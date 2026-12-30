//! File locations in terminal output: `path:line[:col]`, `path(line[,col])` and Python tracebacks.
use fancy_regex::Regex;
use std::ops::Range;
use std::sync::OnceLock;

/// `range` counts characters of the line; `line` and `column` start at 1.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    pub range: Range<usize>,
    pub file: String,
    pub line: usize,
    pub column: usize,
}

/// A path starts where a word does (so `https://host:80` and times never match) and has a letter.
const PATH: &str = r"(?<![A-Za-z0-9_.~@+\-\\/:])((?:\b[A-Za-z]:)?[A-Za-z0-9_.~@+\-\\/]*[A-Za-z][A-Za-z0-9_.~@+\-\\/]*)";

fn patterns() -> &'static [(Regex, bool); 3] {
    static ALL: OnceLock<[(Regex, bool); 3]> = OnceLock::new();
    ALL.get_or_init(|| {
        let new = |s: String| Regex::new(&s).expect("constant pattern");
        [
            (new(r#"File "([^"]+)", line (\d+)"#.into()), false),
            (new(format!(r"{PATH}:(\d+)(?::(\d+))?")), true),
            (new(format!(r"{PATH}\((\d+)(?:,\s*(\d+))?\)")), true),
        ]
    })
}

fn looks_like_file(p: &str) -> bool {
    p.contains(['/', '\\']) || p.rsplit_once('.').is_some_and(|(_, e)| !e.is_empty() && e.bytes().all(|b| b.is_ascii_alphanumeric()))
}

/// The locations in one line, in order and without overlaps.
pub fn find(text: &str) -> Vec<Link> {
    let mut out: Vec<Link> = vec![];
    for (re, check) in patterns() {
        // a line on which matching takes too long has no links
        for m in re.captures_iter(text).map_while(Result::ok) {
            let (Some(all), Some(file)) = (m.get(0), m.get(1)) else { continue };
            let number = |i: usize| m.get(i).and_then(|n| n.as_str().parse::<usize>().ok());
            let Some(line) = number(2) else { continue };
            if *check && !looks_like_file(file.as_str()) {
                continue;
            }
            let start = text[..all.start()].chars().count();
            let range = start..start + all.as_str().chars().count();
            if out.iter().any(|l| range.start < l.range.end && range.end > l.range.start) {
                continue;
            }
            out.push(Link { range, file: file.as_str().into(), line, column: number(3).unwrap_or(1) });
        }
    }
    out.sort_by_key(|l| l.range.start);
    out
}

/// The absolute path of a link, from the terminal's folder or the home folder.
pub fn resolve(file: &str, cwd: Option<&str>, home: Option<&str>, windows: bool) -> Option<String> {
    let sep = if windows { '\\' } else { '/' };
    let b = file.as_bytes();
    let drive = b.len() > 2 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'/' | b'\\');
    if drive || file.starts_with(r"\\") || (!windows && file.starts_with('/')) {
        return Some(file.into());
    }
    if let (Some(rest), Some(home)) = (file.strip_prefix("~/").or_else(|| file.strip_prefix(r"~\")), home) {
        return Some(format!("{home}{sep}{rest}"));
    }
    let rest = file.strip_prefix("./").or_else(|| file.strip_prefix(r".\")).unwrap_or(file);
    Some(format!("{}{sep}{rest}", cwd?.trim_end_matches(['/', '\\'])))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(text: &str) -> Vec<(String, usize, usize)> {
        find(text).into_iter().map(|l| (l.file, l.line, l.column)).collect()
    }

    #[test]
    fn locations_but_no_addresses_and_times() {
        let l = found(r#"src/a.js:12:5 x  C:\p\b.cs(3,7): error  File "/x/y.py", line 9  https://h.io:8080/z 12:30:45 Makefile:3 note:4"#);
        assert_eq!(l, [("src/a.js".into(), 12, 5), (r"C:\p\b.cs".into(), 3, 7), ("/x/y.py".into(), 9, 1)]);
        assert_eq!(find("  at f (./lib/m.mjs:4)"), [Link { range: 8..21, file: "./lib/m.mjs".into(), line: 4, column: 1 }]);
        let py = find(r#"File "a/b.py", line 2 b.py:3"#);
        assert_eq!(py.iter().map(|l| (l.range.clone(), l.file.as_str(), l.line)).collect::<Vec<_>>(), [(0..21, "a/b.py", 2), (22..28, "b.py", 3)]);
        assert_eq!(found("main.c(10)"), [("main.c".into(), 10, 1)]);
        assert_eq!(found(r#"File "q.py", line 5"#).len(), 1);
        assert_eq!(find("漢字 a.rs:7")[0].range, 3..9);
        assert!(find("a.rs:99999999999999999999999").is_empty());
    }

    #[test]
    fn paths_from_the_folder_of_the_terminal() {
        assert_eq!(resolve("src/a.js", Some("/w/"), None, false).unwrap(), "/w/src/a.js");
        assert_eq!(resolve("./a.js", Some(r"C:\w"), None, true).unwrap(), r"C:\w\a.js");
        assert_eq!(resolve("/abs/a", Some("/w"), None, false).unwrap(), "/abs/a");
        assert_eq!(resolve("D:/x.c", None, None, true).unwrap(), "D:/x.c");
        assert_eq!(resolve(r"\\srv\x.c", None, None, true).unwrap(), r"\\srv\x.c");
        assert_eq!(resolve("~/n.txt", None, Some("/home/u"), false).unwrap(), "/home/u/n.txt");
        assert_eq!(resolve("~/n.txt", None, None, false), None);
        assert_eq!(resolve("a.js", None, None, false), None);
    }
}
