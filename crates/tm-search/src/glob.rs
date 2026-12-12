//! Minimal glob and .gitignore support, a line-for-line port of src/indexer/globs.mjs (same dialect, same quirks).
use regex::Regex;

/// Body of the regex for a glob, plus whether the glob is anchored to the start of the relative path.
fn glob_body(glob: &str) -> Result<(String, bool), String> {
    let mut g = glob.trim().replace('\\', "/");
    if let Some(rest) = g.strip_prefix("./") {
        g = rest.to_string();
    }
    let c: Vec<char> = g.chars().collect();
    let mut re = String::new();
    let mut in_group = false;
    let mut i = 0;
    while i < c.len() {
        match c[i] {
            '*' => {
                if c.get(i + 1) == Some(&'*') {
                    if c.get(i + 2) == Some(&'/') {
                        re.push_str("(?:.*/)?");
                        i += 2;
                    } else {
                        re.push_str(".*");
                        i += 1;
                    }
                } else {
                    re.push_str("[^/]*");
                }
            }
            '?' => re.push_str("[^/]"),
            '{' => {
                re.push_str("(?:");
                in_group = true;
            }
            '}' if in_group => {
                re.push(')');
                in_group = false;
            }
            ',' if in_group => re.push('|'),
            '[' => match c[i + 1..].iter().position(|&x| x == ']') {
                Some(rel) if rel > 0 => {
                    let j = i + 1 + rel;
                    re.push('[');
                    for (k, &x) in c[i + 1..j].iter().enumerate() {
                        match x {
                            '!' if k == 0 => re.push('^'),
                            // set operators and nested classes are plain characters in a glob
                            '[' | '&' | '~' | '\\' => {
                                re.push('\\');
                                re.push(x);
                            }
                            _ => re.push(x),
                        }
                    }
                    re.push(']');
                    i = j;
                }
                _ => re.push_str("\\["),
            },
            x => re.push_str(&regex::escape(&x.to_string())),
        }
        i += 1;
    }
    let anchored = g.contains('/') && !g.starts_with("**");
    Ok((re, anchored))
}

fn compile(src: String, ci: bool) -> Result<Regex, String> {
    let src = if ci { format!("(?i){src}") } else { src };
    Regex::new(&src).map_err(|e| format!("Invalid glob: {}", crate::matcher::short_error(&e.to_string())))
}

/// Convert a glob (`**`, `*`, `?`, `{a,b}`, `[abc]`) to a regex matched against a `/`-separated relative path.
/// `ci` is true on Windows, where paths are case-insensitive.
pub fn glob_to_regex(glob: &str, ci: bool) -> Result<Regex, String> {
    let (body, anchored) = glob_body(glob)?;
    compile(format!("{}{}$", if anchored { "^" } else { "(?:^|/)" }, body), ci)
}

struct Rule {
    neg: bool,
    dir_only: bool,
    re: Regex,
}

/// A parsed .gitignore: negation, directory-only rules, anchoring; the last matching rule wins.
pub struct Gitignore {
    rules: Vec<Rule>,
}

impl Gitignore {
    pub fn parse(text: &str, ci: bool) -> Gitignore {
        let mut rules = Vec::new();
        for raw in text.split('\n') {
            let raw = raw.strip_suffix('\r').unwrap_or(raw);
            if raw.trim().is_empty() || raw.starts_with('#') {
                continue;
            }
            let mut line = raw.trim_end().to_string();
            let neg = line.starts_with('!');
            if neg {
                line.remove(0);
            }
            let dir_only = line.ends_with('/');
            if dir_only {
                line.pop();
            }
            let inner = &line[..line.len().saturating_sub(1)];
            let anchored = line.starts_with('/') || inner.contains('/');
            if line.starts_with('/') {
                line.remove(0);
            }
            let compiled = if anchored {
                glob_body(&line).and_then(|(body, _)| compile(format!("^{body}$"), ci))
            } else {
                glob_to_regex(&format!("**/{line}"), ci)
            };
            // an unparsable rule is skipped rather than failing the whole search
            if let Ok(re) = compiled {
                rules.push(Rule { neg, dir_only, re });
            }
        }
        Gitignore { rules }
    }

    /// `rel` is the path relative to the folder that holds the .gitignore, `/`-separated.
    pub fn ignored(&self, rel: &str, is_dir: bool) -> bool {
        let mut ignored = false;
        for r in &self.rules {
            if r.dir_only && !is_dir {
                continue;
            }
            if r.re.is_match(rel) {
                ignored = !r.neg;
            }
        }
        ignored
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn g(p: &str) -> Regex {
        glob_to_regex(p, false).unwrap()
    }

    #[test]
    fn globs() {
        assert!(g("*.java").is_match("src/A.java"));
        assert!(g("src/**/*.ts").is_match("src/a/b/c.ts"));
        assert!(g("src/**/*.ts").is_match("src/c.ts"));
        assert!(!g("src/**/*.ts").is_match("lib/c.ts"));
        assert!(g("*.{md,txt}").is_match("README.md"));
        assert!(g("./src/?.ts").is_match("src/a.ts"));
        assert!(g("[ab]*.md").is_match("a1.md"));
        assert!(g("[!a].md").is_match("b.md"));
        assert!(!g("[!a].md").is_match("a.md"));
        assert!(g("a[b").is_match("a[b"));
        assert!(g("**/x").is_match("deep/er/x"));
        assert!(g("x\\y").is_match("x/y"));
        assert!(g("a**b").is_match("a/q/b"));
        assert!(g("a.b+c").is_match("a.b+c") && !g("a.b").is_match("axb"));
        assert!(g("[a&&b]").is_match("&"));
        assert!(glob_to_regex("*.MD", true).unwrap().is_match("x.md"));
        assert!(glob_to_regex("{a", false).is_err());
    }

    #[test]
    fn gitignore_rules() {
        let ig = Gitignore::parse("node_modules/\n*.log\n!keep.log\n/build\n", false);
        assert!(ig.ignored("node_modules", true));
        assert!(!ig.ignored("node_modules", false));
        assert!(ig.ignored("a/b.log", false));
        assert!(!ig.ignored("keep.log", false));
        assert!(ig.ignored("build", true));
        assert!(!ig.ignored("src/build", true));
        let ig = Gitignore::parse("# comment\n\n/dist/\nsrc/gen\r\n  \n**/tmp\n", false);
        assert!(ig.ignored("dist", true) && !ig.ignored("dist", false));
        assert!(ig.ignored("src/gen", true) && !ig.ignored("x/src/gen", true));
        assert!(ig.ignored("a/b/tmp", true) && ig.ignored("tmp", false));
        assert!(Gitignore::parse("[\n*.ok", false).ignored("a.ok", false));
    }
}
