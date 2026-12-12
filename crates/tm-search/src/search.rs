//! Find in Files (port of `search` in src/indexer/engine.mjs). Events are shaped exactly as the UI expects.
use crate::enc::{decode_file, is_binary};
use crate::matcher::{next_boundary, utf16_len, utf16_slice, Matcher};
use crate::walk::{WalkOptions, Walker};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use tm_core::Host;

#[derive(Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SearchQuery {
    pub query: String,
    pub is_regex: bool,
    pub match_case: bool,
    pub whole_word: bool,
    pub folders: Vec<String>,
    pub include: Vec<String>,
    pub exclude_globs: Vec<String>,
    pub exclude: Vec<String>,
    pub use_gitignore: bool,
    pub include_hidden: bool,
    pub max_results: u64,
    pub max_file_size: u64,
    pub fallback_encoding: String,
}

impl Default for SearchQuery {
    fn default() -> Self {
        SearchQuery {
            query: String::new(),
            is_regex: false,
            match_case: false,
            whole_word: false,
            folders: vec![],
            include: vec![],
            exclude_globs: vec![],
            exclude: vec![],
            use_gitignore: true,
            include_hidden: true,
            max_results: 20000,
            max_file_size: 64 * 1024 * 1024,
            fallback_encoding: "windows1252".into(),
        }
    }
}

/// Ids of searches (and large-file searches) the user cancelled; shared with the Large File Viewer.
pub fn cancelled() -> &'static Mutex<HashSet<u64>> {
    static C: OnceLock<Mutex<HashSet<u64>>> = OnceLock::new();
    C.get_or_init(Default::default)
}

pub fn is_cancelled(id: u64) -> bool {
    cancelled().lock().map(|c| c.contains(&id)).unwrap_or(false)
}

pub fn clear_cancel(id: u64) {
    if let Ok(mut c) = cancelled().lock() {
        c.remove(&id);
    }
}

/// `%VAR%`, `$VAR`, `${VAR}` and a leading `~` in folder names.
pub fn expand_env(p: &str, env: &dyn Fn(&str) -> Option<String>) -> String {
    static PCT: OnceLock<regex::Regex> = OnceLock::new();
    static DOLLAR: OnceLock<regex::Regex> = OnceLock::new();
    let pct = PCT.get_or_init(|| regex::Regex::new(r"%([^%]+)%").expect("static pattern"));
    let dollar = DOLLAR.get_or_init(|| regex::Regex::new(r"\$\{?([A-Za-z_][A-Za-z0-9_]*)\}?").expect("static pattern"));
    let step1 = pct.replace_all(p, |c: &regex::Captures| env(&c[1]).unwrap_or_else(|| c[0].to_string()));
    let step2 = dollar.replace_all(&step1, |c: &regex::Captures| env(&c[1]).unwrap_or_else(|| c[0].to_string())).into_owned();
    let rest = step2.strip_prefix('~').filter(|r| r.is_empty() || r.starts_with('/') || r.starts_with('\\'));
    match rest {
        Some(r) => format!("{}{}", env("HOME").or_else(|| env("USERPROFILE")).unwrap_or_else(|| "~".into()), r),
        None => step2,
    }
}

fn process_env(k: &str) -> Option<String> {
    std::env::var(k).ok()
}

struct Sink<'a, H: Host> {
    host: &'a H,
    id: u64,
    batch: Vec<Value>,
    last: Instant,
}

impl<H: Host> Sink<'_, H> {
    fn flush(&mut self) {
        if !self.batch.is_empty() {
            self.host.emit("search:event", json!({ "id": self.id, "type": "batch", "results": std::mem::take(&mut self.batch) }));
        }
        self.last = Instant::now();
    }
}

/// Matches of one file; `budget` is how many more matches may be reported.
fn scan(text: &str, re: &Matcher, budget: u64, count: &mut u64) -> Vec<Value> {
    let mut out = Vec::new();
    let max = *count + budget;
    let mut lines = SplitLines { rest: Some(text) };
    let mut n = 0u64;
    while *count < max {
        let Some(line) = lines.next() else { break };
        n += 1;
        let mut pos = 0;
        while let Some((s, e)) = re.find_at(line, pos) {
            let index = utf16_len(&line[..s]);
            let length = utf16_len(&line[s..e]);
            let long = utf16_len(line) > 400;
            let (shown, offset) = if long { (utf16_slice(line, index.saturating_sub(100), index + 300), index.min(100)) } else { (line, index) };
            out.push(json!({ "line": n, "column": index + 1, "length": length, "text": shown, "offsetInText": offset }));
            *count += 1;
            pos = if e == s { next_boundary(line, e) } else { e };
            if *count >= max {
                break;
            }
        }
    }
    out
}

/// Lines split on CRLF, CR or LF, like `text.split(/\r\n|\r|\n/)`.
struct SplitLines<'a> {
    rest: Option<&'a str>,
}

impl<'a> Iterator for SplitLines<'a> {
    type Item = &'a str;
    fn next(&mut self) -> Option<&'a str> {
        let r = self.rest?;
        match r.find(['\r', '\n']) {
            None => {
                self.rest = None;
                Some(r)
            }
            Some(i) => {
                let skip = if r[i..].starts_with("\r\n") { 2 } else { 1 };
                self.rest = Some(&r[i + skip..]);
                Some(&r[..i])
            }
        }
    }
}

/// Blocking: walks the folders, scans files, emits `search:event` messages.
pub fn run<H: Host>(host: &H, id: u64, mut q: SearchQuery) {
    let env: &dyn Fn(&str) -> Option<String> = &process_env;
    q.folders = q.folders.iter().map(|f| expand_env(f, env)).collect();
    let max = if q.max_results == 0 { 20000 } else { q.max_results };
    let max_size = if q.max_file_size == 0 { 64 * 1024 * 1024 } else { q.max_file_size };
    let error = |message: String| host.emit("search:event", json!({ "id": id, "type": "error", "message": message }));
    let re = match Matcher::new(&q.query, q.is_regex, q.match_case, q.whole_word) {
        Ok(r) => r,
        Err(e) => {
            clear_cancel(id);
            return error(e);
        }
    };
    let (mut count, mut files) = (0u64, 0u64);
    let mut sink = Sink { host, id, batch: vec![], last: Instant::now() };
    let ci = host.platform() == "win32";
    'folders: for folder in &q.folders {
        let walker = Walker::new(
            Path::new(folder),
            WalkOptions {
                exclude: q.exclude.clone(),
                use_gitignore: q.use_gitignore,
                include: q.include.clone(),
                exclude_globs: q.exclude_globs.clone(),
                include_hidden: q.include_hidden,
                case_insensitive: ci,
            },
        );
        let walker = match walker {
            Ok(w) => w,
            Err(e) => {
                sink.flush();
                clear_cancel(id);
                return error(e);
            }
        };
        for file in walker {
            if is_cancelled(id) {
                break;
            }
            files += 1;
            let Ok(md) = std::fs::metadata(&file) else { continue };
            if md.len() > max_size {
                continue;
            }
            let Ok(buf) = std::fs::read(&file) else { continue };
            if is_binary(&buf) {
                continue;
            }
            let text = decode_file(&buf, &q.fallback_encoding);
            let matches = scan(&text, &re, max - count, &mut count);
            if !matches.is_empty() {
                sink.batch.push(json!({ "file": file.to_string_lossy(), "matches": matches }));
            }
            if sink.batch.len() >= 50 || sink.last.elapsed() > Duration::from_millis(60) {
                sink.flush();
            }
            if count >= max {
                break 'folders;
            }
        }
        if count >= max || is_cancelled(id) {
            break;
        }
    }
    sink.flush();
    host.emit("search:event", json!({ "id": id, "type": "done", "count": count, "files": files, "truncated": count >= max, "cancelled": is_cancelled(id) }));
    clear_cancel(id);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_lines_like_js() {
        let v: Vec<_> = SplitLines { rest: Some("a\r\nb\rc\n\nd") }.collect();
        assert_eq!(v, ["a", "b", "c", "", "d"]);
        assert_eq!(SplitLines { rest: Some("") }.collect::<Vec<_>>(), [""]);
        assert_eq!(SplitLines { rest: Some("x\n") }.collect::<Vec<_>>(), ["x", ""]);
    }

    #[test]
    fn env_expansion() {
        let env = |k: &str| match k {
            "A" => Some("/a".to_string()),
            "HOME" => Some("/home/u".to_string()),
            _ => None,
        };
        assert_eq!(expand_env("%A%/x", &env), "/a/x");
        assert_eq!(expand_env("$A/x", &env), "/a/x");
        assert_eq!(expand_env("${A}/x", &env), "/a/x");
        assert_eq!(expand_env("$NOPE/x %NOPE%", &env), "$NOPE/x %NOPE%");
        assert_eq!(expand_env("~", &env), "/home/u");
        assert_eq!(expand_env("~/p", &env), "/home/u/p");
        assert_eq!(expand_env("~user", &env), "~user");
        let none = |_: &str| None;
        assert_eq!(expand_env("~", &none), "~");
        assert_eq!(expand_env("~", &|k: &str| (k == "USERPROFILE").then(|| "C:\\U".to_string())), "C:\\U");
    }

    #[test]
    fn long_lines_are_windowed_and_columns_are_utf16() {
        let re = Matcher::new("needle", false, true, false).unwrap();
        let line = format!("😀{}needle{}", "x".repeat(300), "y".repeat(500));
        let mut count = 0;
        let m = scan(&line, &re, 10, &mut count);
        assert_eq!(m[0]["column"], 303);
        assert_eq!(m[0]["offsetInText"], 100);
        assert_eq!(m[0]["length"], 6);
        assert_eq!(utf16_len(m[0]["text"].as_str().unwrap()), 400);
        let empty = Matcher::new("z*", true, true, false).unwrap();
        let mut c = 0;
        assert_eq!(scan("ab", &empty, 100, &mut c).len(), 3);
    }
}
