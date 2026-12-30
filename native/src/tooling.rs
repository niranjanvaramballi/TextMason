//! User tools: the macros in their command lines, and places in files mentioned in their output.
use regex::Regex;
use serde_json::Value;
use std::sync::OnceLock;

#[derive(Clone, Debug, Default)]
pub struct Context {
    pub file_path: String,
    pub line: Option<usize>,
    pub column: Option<usize>,
    pub word: String,
    pub selection: String,
    pub line_text: String,
    pub workspace: String,
}

/// Expand `$(Name)` macros. Unknown ones are left as they are.
pub fn expand_args(template: &str, c: &Context) -> String {
    let path = c.file_path.as_str();
    let (dir, name) = path.rsplit_once(if path.contains('\\') { '\\' } else { '/' }).unwrap_or(("", path));
    let (stem, ext) = name.rsplit_once('.').filter(|(s, _)| !s.is_empty()).unwrap_or((name, ""));
    let number = |n: Option<usize>| n.map_or(String::new(), |n| n.to_string());
    let (line, column) = (number(c.line), number(c.column));
    let mut out = String::new();
    let mut rest = template;
    while let Some(i) = rest.find("$(") {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let end = rest.find(')');
        let value = match end.map(|e| &rest[2..e]) {
            Some("FilePath") => path,
            Some("FileDir") => dir,
            Some("FileName") => name,
            Some("FileNameNoExt") => stem,
            Some("FileExt") => ext,
            Some("CurLine") => &line,
            Some("CurCol") => &column,
            Some("CurWord") => &c.word,
            Some("SelText") => &c.selection,
            Some("CurLineText") => &c.line_text,
            Some("WorkspaceDir") => &c.workspace,
            _ => {
                out.push_str("$(");
                rest = &rest[2..];
                continue;
            }
        };
        out.push_str(value);
        rest = &rest[end.map_or(rest.len(), |e| e + 1)..];
    }
    out.push_str(rest);
    out
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tool {
    pub id: String,
    pub name: String,
    pub command: String,
    pub cwd: String,
    pub action: String,
    pub save_first: bool,
}

pub fn parse_tools(store: &Value) -> Vec<Tool> {
    let one = |t: &Value| {
        let s = |k: &str| t[k].as_str().map(String::from);
        let command = s("command")?;
        Some(Tool {
            name: s("name").unwrap_or_else(|| command.clone()),
            id: s("id").unwrap_or_default(),
            cwd: s("cwd").filter(|c| !c.is_empty()).unwrap_or_else(|| "$(FileDir)".into()),
            action: s("action").unwrap_or_else(|| "output".into()),
            save_first: t["saveFirst"] == true,
            command,
        })
    };
    store["tools"].as_array().into_iter().flatten().filter_map(one).collect()
}

/// A file mentioned in a tool's output, with 1-based line and column.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mention {
    pub file: String,
    pub line: usize,
    pub column: usize,
}

/// `File "x.py", line 12`, `file(12,5):`, `file:12:5:` and `at f (file:12:5)`.
fn patterns() -> &'static [Regex] {
    static P: OnceLock<Vec<Regex>> = OnceLock::new();
    P.get_or_init(|| {
        [
            r#"^\s*(?:File\s+)?"([^"]+)",\s+line\s+(\d+)()"#,
            r"^\s*((?:[A-Za-z]:)?[^:(\s][^:(]*?)\((\d+)(?:,(\d+))?\)\s*:",
            r"^\s*((?:[A-Za-z]:)?[^:\s][^:]*?):(\d+)(?::(\d+))?(?::|\s|$)",
            r"\bat\s+.*\(((?:[A-Za-z]:)?[^():]+):(\d+):(\d+)\)",
        ]
        .iter()
        .filter_map(|p| Regex::new(p).ok())
        .collect()
    })
}

/// The place an output line names. `custom` replaces the built-in patterns (groups: file, line, column).
pub fn parse_output_line(line: &str, custom: Option<&Regex>) -> Option<Mention> {
    let of = |re: &Regex| {
        let m = re.captures(line)?;
        let file = m.get(1)?.as_str().trim();
        let web = ["http", "https", "ftp"].iter().any(|s| file.eq_ignore_ascii_case(s));
        if file.is_empty() || web || file.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        Some(Mention { file: file.to_string(), line: m.get(2)?.as_str().parse().ok()?, column: m.get(3).and_then(|c| c.as_str().parse().ok()).unwrap_or(1) })
    };
    custom.map_or_else(|| patterns().iter().find_map(of), of)
}

/// Output without terminal colours and other escape sequences.
pub fn strip_ansi(s: &str) -> String {
    static RE: OnceLock<Option<Regex>> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\x1b\[[0-9;?]*[ -/]*[@-~]|\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)|\x1b[@-Z\\-_]").ok()).as_ref().map_or_else(|| s.to_string(), |re| re.replace_all(s, "").into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn argument_macros() {
        let c = Context { file_path: r"C:\proj\src\main.py".into(), line: Some(4), column: Some(2), word: "foo".into(), selection: "sel".into(), ..Default::default() };
        assert_eq!(expand_args(r#"python "$(FilePath)" $(FileNameNoExt) $(FileDir) $(CurLine) $(Nope)"#, &c), r#"python "C:\proj\src\main.py" main C:\proj\src 4 $(Nope)"#);
        let c = Context { file_path: "/p/x.tar.gz".into(), selection: "s".into(), line_text: "l".into(), workspace: "/w".into(), word: "w".into(), column: Some(3), line: None };
        assert_eq!(expand_args("$(FileDir)|$(FileName)|$(FileExt)|$(SelText)|$(CurLineText)|$(WorkspaceDir)|$(CurWord)|$(CurCol)", &c), "/p|x.tar.gz|gz|s|l|/w|w|3");
        let c = Context { file_path: "/p/Makefile".into(), ..Default::default() };
        assert_eq!(expand_args("$(FileNameNoExt)$(FileExt)$(", &c), "Makefile$(");
        assert_eq!(expand_args("$(FilePath)|$(CurLine)", &Context::default()), "|");
    }

    #[test]
    fn places_in_output() {
        let p = |l: &str| parse_output_line(l, None).map(|m| (m.file, m.line, m.column));
        let at = |f: &str, l, c| Some((f.to_string(), l, c));
        assert_eq!(p("src/app.ts:12:5: error TS1005"), at("src/app.ts", 12, 5));
        assert_eq!(p(r"C:\a\b.cs(10,3): error CS1002"), at(r"C:\a\b.cs", 10, 3));
        assert_eq!(p("  File \"x.py\", line 7, in <module>"), at("x.py", 7, 1));
        assert_eq!(p(r"    at foo (C:\src\x.js:3:9)"), at(r"C:\src\x.js", 3, 9));
        assert_eq!(p("main.c:7: warning"), at("main.c", 7, 1));
        assert_eq!((p("https://example.com:443/x"), p("12:30:00 build ok"), p("plain text")), (None, None, None));
        let own = Regex::new(r"([\w.]+)#(\d+)").unwrap();
        assert_eq!(parse_output_line("ERR x.py#12", Some(&own)), Some(Mention { file: "x.py".into(), line: 12, column: 1 }));
    }

    #[test]
    fn tools_and_colours() {
        let t = parse_tools(&json!({"tools": [{"id": "a", "name": "A", "command": "x", "action": "filter", "saveFirst": true}, {"command": "y"}, {"name": "no command"}]}));
        assert_eq!((t.len(), t[0].save_first, t[1].name.as_str(), t[1].cwd.as_str(), t[1].action.as_str()), (2, true, "y", "$(FileDir)", "output"));
        assert_eq!(strip_ansi("\x1b[1;31mred\x1b[0m \x1b]0;title\x07ok"), "red ok");
    }
}
