//! Path arithmetic for either platform's rules, independent of the platform the code runs on, so the Windows
//! behaviour can be unit-tested on Linux. These are pure string functions; nothing here touches the disk.

pub fn sep(win: bool) -> char {
    if win {
        '\\'
    } else {
        '/'
    }
}

fn is_sep(c: char, win: bool) -> bool {
    c == '/' || (win && c == '\\')
}

/// Split into (root prefix, rooted, rest). Windows prefixes are a drive letter or `\\server\share`.
fn split_root(p: &str, win: bool) -> (String, bool, String) {
    if !win {
        let rooted = p.starts_with('/');
        return (String::new(), rooted, p.trim_start_matches('/').to_string());
    }
    let s = p.replace('/', "\\");
    let b = s.as_bytes();
    if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' {
        let rest = &s[2..];
        return (s[..2].to_string(), rest.starts_with('\\'), rest.trim_start_matches('\\').to_string());
    }
    if s.starts_with("\\\\") && s.len() > 2 {
        let mut parts = s[2..].splitn(3, '\\');
        let server = parts.next().unwrap_or("");
        let share = parts.next().unwrap_or("");
        let rest = parts.next().unwrap_or("");
        let prefix = if share.is_empty() { format!("\\\\{server}") } else { format!("\\\\{server}\\{share}") };
        return (prefix, true, rest.trim_start_matches('\\').to_string());
    }
    (String::new(), s.starts_with('\\'), s.trim_start_matches('\\').to_string())
}

pub fn is_absolute(p: &str, win: bool) -> bool {
    if !win {
        return p.starts_with('/');
    }
    let b = p.as_bytes();
    let drive = b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/');
    drive || p.starts_with('\\') || p.starts_with('/')
}

/// Resolve `.`, `..` and repeated separators (like Node's `path.normalize`, minus trailing separators).
pub fn normalize(p: &str, win: bool) -> String {
    let (prefix, rooted, rest) = split_root(p, win);
    let mut segs: Vec<&str> = Vec::new();
    for seg in rest.split(|c| is_sep(c, win)) {
        match seg {
            "" | "." => {}
            ".." => {
                if segs.last().is_some_and(|s| *s != "..") {
                    segs.pop();
                } else if !rooted {
                    segs.push("..");
                }
            }
            s => segs.push(s),
        }
    }
    let sp = sep(win);
    let joined = segs.join(&sp.to_string());
    match (rooted, joined.is_empty()) {
        (true, true) => format!("{prefix}{sp}"),
        (true, false) => format!("{prefix}{sp}{joined}"),
        (false, true) if prefix.is_empty() => ".".to_string(),
        (false, true) => format!("{prefix}."),
        (false, false) => format!("{prefix}{joined}"),
    }
}

pub fn join(parts: &[&str], win: bool) -> String {
    let all: Vec<&str> = parts.iter().copied().filter(|p| !p.is_empty()).collect();
    if all.is_empty() {
        return ".".into();
    }
    normalize(&all.join(&sep(win).to_string()), win)
}

/// `path.resolve(base, p)` for an absolute `base`.
pub fn resolve(base: &str, p: &str, win: bool) -> String {
    if is_absolute(p, win) {
        normalize(p, win)
    } else {
        join(&[base, p], win)
    }
}

pub fn dirname(p: &str, win: bool) -> String {
    let s = if win { p.replace('/', "\\") } else { p.to_string() };
    let (prefix, rooted, rest) = split_root(&s, win);
    let sp = sep(win);
    let root = format!("{prefix}{}", if rooted { sp.to_string() } else { String::new() });
    let rest = rest.trim_end_matches(|c| is_sep(c, win));
    match rest.rfind(|c| is_sep(c, win)) {
        Some(i) => format!("{root}{}", rest[..i].trim_end_matches(|c| is_sep(c, win))),
        None if root.is_empty() => ".".to_string(),
        None => root,
    }
}

pub fn basename(p: &str, win: bool) -> String {
    let (_, _, rest) = split_root(p, win);
    rest.trim_end_matches(|c| is_sep(c, win)).rsplit(|c| is_sep(c, win)).next().unwrap_or("").to_string()
}

/// The extension including its dot (`.cmd`), or an empty string.
pub fn extname(p: &str, win: bool) -> String {
    let name = basename(p, win);
    match name.rfind('.') {
        Some(i) if i > 0 => name[i..].to_string(),
        _ => String::new(),
    }
}

fn parts(p: &str, win: bool) -> (String, Vec<String>) {
    let (prefix, _, rest) = split_root(&normalize(p, win), win);
    let fold = |s: &str| if win { s.to_lowercase() } else { s.to_string() };
    (fold(&prefix), rest.split(|c| is_sep(c, win)).filter(|s| !s.is_empty()).map(fold).collect())
}

/// True when `child` is `parent` or lies below it (case-insensitive on Windows).
pub fn is_within(child: &str, parent: &str, win: bool) -> bool {
    let (cp, cs) = parts(child, win);
    let (pp, ps) = parts(parent, win);
    cp == pp && cs.len() >= ps.len() && cs[..ps.len()] == ps[..]
}

pub fn same_path(a: &str, b: &str, win: bool) -> bool {
    parts(a, win) == parts(b, win)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn posix_arithmetic() {
        assert_eq!(normalize("/a//b/./c/../d/", false), "/a/b/d");
        assert_eq!(normalize("/../a", false), "/a");
        assert_eq!(normalize("../a/..", false), "..");
        assert_eq!(normalize("", false), ".");
        assert_eq!(normalize("/", false), "/");
        assert_eq!(join(&["/a", "b", "../c"], false), "/a/c");
        assert_eq!(join(&[], false), ".");
        assert_eq!(resolve("/w", "x/y", false), "/w/x/y");
        assert_eq!(resolve("/w", "/x/../y", false), "/y");
        assert_eq!(dirname("/a/b", false), "/a");
        assert_eq!(dirname("/a", false), "/");
        assert_eq!(dirname("/", false), "/");
        assert_eq!(dirname("a", false), ".");
        assert_eq!(dirname("/a/b/", false), "/a");
        assert_eq!(basename("/a/b.txt", false), "b.txt");
        assert_eq!(basename("/a/b/", false), "b");
        assert_eq!(extname("/a/b.tar.gz", false), ".gz");
        assert_eq!(extname("/a/.bashrc", false), "");
        assert_eq!(extname("/a/x", false), "");
        assert!(is_absolute("/a", false) && !is_absolute("a", false) && !is_absolute("C:\\a", false));
        assert!(is_within("/w/a/b", "/w", false) && is_within("/w", "/w", false) && !is_within("/wx", "/w", false) && !is_within("/W/a", "/w", false));
        assert!(same_path("/a/./b", "/a/b/", false));
    }

    #[test]
    fn windows_arithmetic() {
        assert_eq!(normalize("C:/a\\b/../c", true), "C:\\a\\c");
        assert_eq!(normalize("C:\\", true), "C:\\");
        assert_eq!(normalize("C:", true), "C:.");
        assert_eq!(normalize("\\\\server\\share\\a\\..\\b", true), "\\\\server\\share\\b");
        assert_eq!(normalize("\\\\server", true), "\\\\server\\");
        assert_eq!(join(&["C:\\npm", "node_modules\\x\\cli.mjs"], true), "C:\\npm\\node_modules\\x\\cli.mjs");
        assert_eq!(dirname("C:\\Users\\me\\a.ts", true), "C:\\Users\\me");
        assert_eq!(dirname("C:\\a", true), "C:\\");
        assert_eq!(dirname("C:\\", true), "C:\\");
        assert_eq!(dirname("\\\\s\\share\\a", true), "\\\\s\\share\\");
        assert_eq!(dirname("rel\\x", true), "rel");
        assert_eq!(basename("C:\\Program Files\\x\\ls.cmd", true), "ls.cmd");
        assert_eq!(basename("C:\\", true), "");
        assert_eq!(extname("C:\\x\\python3.12", true), ".12");
        assert!(is_absolute("C:\\a", true) && is_absolute("C:/a", true) && is_absolute("\\\\s\\x", true) && !is_absolute("C:a", true) && !is_absolute("a\\b", true));
        assert!(is_within("c:\\Proj\\SRC\\a.ts", "C:\\proj", true));
        assert!(!is_within("D:\\proj\\a", "C:\\proj", true));
        assert!(same_path("C:\\A\\b", "c:/a/B", true));
        assert_eq!(resolve("C:\\w", "..\\x", true), "C:\\x");
    }
}
