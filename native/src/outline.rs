//! Function list and Go to Symbol: names found with a few patterns per language. Comments are not told apart, which is
//! good enough for finding one's way.
use fancy_regex::Regex;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Symbol {
    pub name: String,
    pub kind: &'static str,
    /// 0-based.
    pub line: usize,
    pub indent: usize,
}

type Rule = (&'static str, &'static str);

const JAVASCRIPT: &[Rule] = &[
    (r"(?m)^\s*(?:export\s+)?(?:default\s+)?(?:async\s+)?function\s*\*?\s*([\w$]+)", "function"),
    (r"(?m)^\s*(?:export\s+)?(?:default\s+)?class\s+([\w$]+)", "class"),
    (r"(?m)^\s*(?:export\s+)?(?:const|let|var)\s+([\w$]+)\s*=\s*(?:async\s*)?(?:function|\([^)]*\)\s*=>|[\w$]+\s*=>)", "function"),
    (r"(?m)^\s+(?:static\s+)?(?:async\s+)?(?!if\b|for\b|while\b|switch\b|catch\b|return\b)([\w$]+)\s*\([^)]*\)\s*\{", "method"),
];
const C: &[Rule] = &[(r"(?m)^[\w*\s]+?\b(\w+)\s*\([^;]*\)\s*\{?\s*$", "function"), (r"(?m)^\s*(?:typedef\s+)?struct\s+(\w+)", "struct")];
const CSS: &[Rule] = &[(r"(?m)^\s*([^{}@/][^{]*?)\s*\{", "rule")];

fn rules(language: &str) -> &'static [Rule] {
    match language {
        "javascript" | "typescript" | "typescriptreact" => JAVASCRIPT,
        "python" => &[(r"(?m)^\s*(?:async\s+)?def\s+(\w+)", "function"), (r"(?m)^\s*class\s+(\w+)", "class")],
        "java" => &[
            (r"(?m)^\s*(?:[\w@]+\s+)*(?:class|interface|enum|record)\s+(\w+)", "class"),
            (r"(?m)^\s*(?:(?:public|protected|private|static|final|abstract|synchronized|native|default)\s+)*(?:<[^>]+>\s+)?[\w<>\[\],.? ]+\s+(\w+)\s*\([^;]*$", "method"),
        ],
        "csharp" => &[
            (r"(?m)^\s*(?:[\w]+\s+)*(?:class|interface|struct|enum|record)\s+(\w+)", "class"),
            (r"(?m)^\s*(?:(?:public|protected|private|internal|static|virtual|override|async|abstract|sealed)\s+)+[\w<>\[\],.? ]+\s+(\w+)\s*\(", "method"),
        ],
        "c" | "cpp" | "objectivec" => C,
        "go" => &[(r"(?m)^func\s+(?:\([^)]*\)\s*)?(\w+)", "function"), (r"(?m)^type\s+(\w+)", "type")],
        "rust" => &[(r"(?m)^\s*(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?fn\s+(\w+)", "function"), (r"(?m)^\s*(?:pub\s+)?(?:struct|enum|trait|impl)\s+(\w+)", "type")],
        "php" => &[(r"(?m)^\s*(?:(?:public|protected|private|static|abstract|final)\s+)*function\s+(\w+)", "function"), (r"(?m)^\s*(?:abstract\s+|final\s+)?class\s+(\w+)", "class")],
        "ruby" => &[(r"(?m)^\s*def\s+([\w.?!]+)", "method"), (r"(?m)^\s*(?:class|module)\s+([\w:]+)", "class")],
        "kotlin" => &[(r"(?m)^\s*(?:[\w]+\s+)*fun\s+(?:<[^>]+>\s*)?(?:[\w.]+\.)?(\w+)", "function"), (r"(?m)^\s*(?:[\w]+\s+)*(?:class|interface|object)\s+(\w+)", "class")],
        "swift" => &[(r"(?m)^\s*(?:[\w@]+\s+)*func\s+(\w+)", "function"), (r"(?m)^\s*(?:[\w@]+\s+)*(?:class|struct|enum|protocol|extension)\s+(\w+)", "type")],
        "dart" => &[(r"(?m)^\s*(?:abstract\s+)?class\s+(\w+)", "class"), (r"(?m)^\s*(?:static\s+)?(?:Future<[^>]*>|void|[A-Z]\w*(?:<[^>]*>)?|int|double|bool|String)\s+(\w+)\s*\(", "function")],
        "markdown" => &[(r"(?m)^(#{1,6}[ \t]+.+)$", "heading")],
        "sql" => &[(r#"(?mi)^\s*create\s+(?:or\s+replace\s+)?(?:table|view|procedure|function|trigger)\s+([\w.\[\]"]+)"#, "object")],
        "shell" => &[(r"(?m)^\s*(?:function\s+)?([\w-]+)\s*\(\)\s*\{?", "function")],
        "powershell" => &[(r"(?mi)^\s*function\s+([\w-]+)", "function")],
        "css" | "scss" | "less" => CSS,
        "ini" => &[(r"(?m)^\s*\[([^\]]+)\]", "section")],
        "yaml" => &[(r"(?m)^([\w-]+):", "key")],
        _ => &[],
    }
}

fn compiled(src: &'static str) -> Option<Arc<Regex>> {
    static CACHE: OnceLock<Mutex<HashMap<&'static str, Option<Arc<Regex>>>>> = OnceLock::new();
    let mut c = CACHE.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
    c.entry(src).or_insert_with(|| Regex::new(src).ok().map(Arc::new)).clone()
}

/// The symbols of a text in the order of their lines.
pub fn outline(text: &str, language: &str) -> Vec<Symbol> {
    let starts: Vec<usize> = std::iter::once(0).chain(text.match_indices('\n').map(|(i, _)| i + 1)).collect();
    let (mut out, mut seen) = (vec![], HashSet::new());
    for (src, kind) in rules(language) {
        let Some(re) = compiled(src) else { continue };
        for c in re.captures_iter(text).map_while(Result::ok) {
            let (Some(all), Some(m)) = (c.get(0), c.get(1)) else { continue };
            let name = m.as_str().trim();
            if name.is_empty() || matches!(name, "if" | "for" | "while" | "switch" | "return" | "else" | "new" | "catch") {
                continue;
            }
            let line = starts.partition_point(|s| *s <= m.start()) - 1;
            if seen.insert((line, name.to_string())) {
                let from = starts[line].max(all.start());
                let indent = text[from..].chars().take_while(|c| c.is_whitespace()).map(|c| if c == '\t' { 4 } else { 1 }).sum();
                out.push(Symbol { name: name.to_string(), kind, line, indent });
            }
        }
    }
    out.sort_by_key(|s| s.line);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(t: &str, l: &str) -> Vec<String> {
        outline(t, l).into_iter().map(|s| s.name).collect()
    }

    #[test]
    fn symbols_in_line_order() {
        assert_eq!(names("class A {\n  foo(x) {\n  }\n}\nfunction bar() {}\nconst baz = () => 1;", "javascript"), ["A", "foo", "bar", "baz"]);
        let py = outline("def f():\n  pass\n\nclass C:\n\tdef m(self): pass", "python");
        assert_eq!(py.iter().map(|s| (s.name.as_str(), s.line, s.indent, s.kind)).collect::<Vec<_>>(), [("f", 0, 0, "function"), ("C", 3, 0, "class"), ("m", 4, 4, "function")]);
        assert!(names("if (x) {\n}", "c").is_empty(), "keywords are not symbols");
        assert!(names("x", "unknown").is_empty());
    }

    #[test]
    fn every_rule_set_finds_something() {
        for (lang, src) in [
            ("java", "public class A {\n  public void run(int x) {\n  }\n}"),
            ("csharp", "public class B {\n  public static void Main(string[] a) {}\n}"),
            ("c", "int main(int c) {\n}\nstruct S {"),
            ("go", "func (r *R) Do() {}\ntype T struct{}"),
            ("rust", "pub fn go() {}\nstruct S;"),
            ("php", "class C {\n public function f() {}\n}"),
            ("ruby", "class K\n  def m?\n  end\nend"),
            ("kotlin", "class K {\n  fun go() {}\n}"),
            ("swift", "struct S {\n  func f() {}\n}"),
            ("dart", "class W {\n  void build() {}\n}"),
            ("markdown", "# Title\n## Sub"),
            ("sql", "CREATE TABLE users (id int);\ncreate view v as select 1"),
            ("powershell", "function Get-X {}\nFunction Set-Y {}"),
            ("css", ".a, .b {\n}\nh1 { }"),
            ("ini", "[section]\na=1\n[b]"),
            ("yaml", "key: 1\nother:"),
            ("typescript", "export async function f() {}\nclass X {}"),
        ] {
            assert_eq!(names(src, lang).len(), 2, "{lang}: {:?}", names(src, lang));
        }
        assert_eq!(names("deploy() {\n}", "shell"), ["deploy"]);
    }
}
