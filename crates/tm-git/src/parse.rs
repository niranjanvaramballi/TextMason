//! Parsers and validators for Git plumbing output. Pure: no process is started here.
//! Log-style formats are used with `-z`: every field ends at a NUL, which no commit message can contain, so a
//! message cannot forge fields. Records whose hash is not a full SHA-1/SHA-256 are dropped, and hashes are unique.
use serde::Serialize;
use serde_json::Value;
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StatusFile {
    pub path: String,
    pub orig: Option<String>,
    pub x: String,
    pub y: String,
    pub conflict: bool,
    pub untracked: bool,
    pub staged: bool,
    pub unstaged: bool,
    pub label: String,
}

fn label_of(c: char) -> Option<&'static str> {
    Some(match c {
        'M' => "modified",
        'A' => "added",
        'D' => "deleted",
        'R' => "renamed",
        'C' => "copied",
        'T' => "type changed",
        'U' => "conflict",
        '?' => "untracked",
        '!' => "ignored",
        _ => return None,
    })
}

/// `git status --porcelain=v1 -z`
pub fn parse_status_z(out: &str) -> Vec<StatusFile> {
    const CONFLICT: [&str; 7] = ["DD", "AU", "UD", "UA", "DU", "AA", "UU"];
    let parts: Vec<&str> = out.split('\0').collect();
    let mut files = Vec::new();
    let mut n = 0;
    while n < parts.len() {
        let e = parts[n];
        n += 1;
        if e.len() < 4 || e.starts_with("## ") {
            continue;
        }
        let mut chars = e.chars();
        let (Some(x), Some(y)) = (chars.next(), chars.next()) else { continue };
        let Some(path) = e.get(3..) else { continue };
        let mut orig = None;
        if x == 'R' || x == 'C' {
            orig = parts.get(n).map(|s| s.to_string()).filter(|s| !s.is_empty());
            n += 1;
        }
        let xy = format!("{x}{y}");
        let conflict = CONFLICT.contains(&xy.as_str());
        let untracked = xy == "??";
        let pick = if conflict { 'U' } else if untracked { '?' } else if y != ' ' { y } else { x };
        files.push(StatusFile {
            path: path.to_string(),
            orig,
            x: x.to_string(),
            y: y.to_string(),
            conflict,
            untracked,
            staged: !conflict && !untracked && x != ' ' && x != '!',
            unstaged: !conflict && xy != "!!" && (untracked || y != ' '),
            label: label_of(pick).map(str::to_string).unwrap_or(xy),
        });
    }
    files
}

fn is_hash(s: &str) -> bool {
    (s.len() == 40 || s.len() == 64) && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn records_z(out: &str, n: usize) -> Vec<Vec<&str>> {
    let t: Vec<&str> = out.split('\0').collect();
    let mut rows = Vec::new();
    let mut seen = HashSet::new();
    let mut i = 0;
    while i + n <= t.len() {
        let mut r: Vec<&str> = t[i..i + n].to_vec();
        r[0] = r[0].strip_prefix('\n').unwrap_or(r[0]);
        if is_hash(r[0]) && seen.insert(r[0]) {
            rows.push(r);
        }
        i += n;
    }
    rows
}

pub const LOG_FORMAT: &str = "%H%x00%h%x00%an%x00%aI%x00%s";
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LogEntry {
    pub hash: String,
    pub short: String,
    pub author: String,
    pub date: String,
    pub subject: String,
}
pub fn parse_log(out: &str) -> Vec<LogEntry> {
    records_z(out, 5).into_iter().map(|r| LogEntry { hash: r[0].into(), short: r[1].into(), author: r[2].into(), date: r[3].into(), subject: r[4].into() }).collect()
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct NameStatus {
    pub status: String,
    pub path: Option<String>,
    pub orig: Option<String>,
}
pub fn parse_name_status_z(out: &str) -> Vec<NameStatus> {
    let p: Vec<&str> = out.split('\0').collect();
    let at = |i: usize| p.get(i).map(|s| s.to_string());
    let mut files = Vec::new();
    let mut n = 0;
    while n < p.len() {
        let s = p[n];
        if !s.is_empty() {
            let status: String = s.chars().take(1).collect();
            if status == "R" || status == "C" {
                files.push(NameStatus { status, orig: at(n + 1), path: at(n + 2) });
                n += 2;
            } else {
                files.push(NameStatus { status, orig: None, path: at(n + 1) });
                n += 1;
            }
        }
        n += 1;
    }
    files
}

pub const BRANCH_FORMAT: &str = "%(refname)%1f%(HEAD)";
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Branch {
    pub name: String,
    pub current: bool,
    pub remote: bool,
}
pub fn parse_branches(out: &str) -> Vec<Branch> {
    out.split('\n')
        .filter(|l| !l.is_empty())
        .filter_map(|l| {
            let mut it = l.split('\x1f');
            let (r, head) = (it.next()?, it.next().unwrap_or(""));
            let is_remote_head = r.strip_prefix("refs/remotes/").is_some_and(|rest| rest.split_once('/').is_some_and(|(a, b)| !a.is_empty() && b == "HEAD"));
            if !r.starts_with("refs/") || is_remote_head {
                return None;
            }
            let name = r.strip_prefix("refs/heads/").or_else(|| r.strip_prefix("refs/remotes/")).unwrap_or(r);
            Some(Branch { name: name.into(), current: head == "*", remote: r.starts_with("refs/remotes/") })
        })
        .collect()
}

/// Revision names that are safe to pass to git as arguments (no options, no ranges, no pathspec).
pub fn is_safe_rev(rev: &str) -> bool {
    !rev.is_empty()
        && rev.chars().count() < 256
        && rev.chars().all(|c| c.is_alphabetic() || c.is_numeric() || "_./@{}~^-".contains(c))
        && !rev.starts_with(['-', '^', '/'])
        && !rev.contains("..")
        && !rev.contains("@{-")
}

/// Branch names git accepts (a subset of `git check-ref-format --branch`), never an option.
pub fn is_safe_ref_name(name: &str) -> bool {
    !name.is_empty()
        && name.chars().count() < 200
        && name.chars().all(|c| c.is_alphabetic() || c.is_numeric() || "_./-".contains(c))
        && !name.starts_with(['-', '.', '/'])
        && !name.ends_with(['.', '/'])
        && !name.contains("..")
        && !name.contains("//")
        && !name.contains("/.")
        && !name.ends_with(".lock")
        && !name.contains(".lock/")
        && name != "HEAD"
}

pub fn is_safe_remote_name(name: &str) -> bool {
    let b = name.as_bytes();
    !b.is_empty()
        && b.len() <= 100
        && (b[0].is_ascii_alphanumeric() || b[0] == b'_')
        && b.iter().all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(c))
        && !name.ends_with(".lock")
}

/// Length of a leading URL scheme (`[a-z][a-z0-9+.-]*`), or 0.
fn scheme_len(u: &str) -> usize {
    let b = u.as_bytes();
    if b.is_empty() || !b[0].is_ascii_alphabetic() {
        return 0;
    }
    b.iter().position(|c| !(c.is_ascii_alphanumeric() || b"+.-".contains(c))).unwrap_or(b.len())
}

/// Remote URLs and local paths. Refused: option-looking values, transport helpers (`name::address`, which includes
/// `ext::`), an embedded password, and characters that a Windows command line would interpret ("%^&|<> and control
/// characters) because Git puts the host into credential prompts.
pub fn is_safe_remote_url(url: &str) -> bool {
    if url.is_empty() || url.chars().count() >= 2048 || url.starts_with('-') {
        return false;
    }
    if url.chars().any(|c| "\"%^&|<>`".contains(c) || (c as u32) < 0x20 || c as u32 == 0x7f) {
        return false;
    }
    let s = scheme_len(url);
    if s > 0 && url[s..].starts_with("::") {
        return false;
    }
    if s > 0 && url[s..].starts_with("://") {
        let rest = &url[s + 3..];
        if let Some(at) = rest.find('@') {
            let before = &rest[..at];
            if !before.contains('/') && before.contains(':') {
                return false;
            }
        }
    }
    true
}

pub const TRACK_FORMAT: &str = "%(upstream:short)%1f%(upstream:track,nobracket)";
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Tracking {
    pub upstream: Option<String>,
    pub ahead: u64,
    pub behind: u64,
    pub gone: bool,
}
pub fn parse_tracking(out: &str) -> Tracking {
    let out = out.strip_suffix('\n').unwrap_or(out);
    let mut it = out.split('\x1f');
    let upstream = it.next().unwrap_or("");
    let track = it.next().unwrap_or("");
    let n = |k: &str| {
        track.find(k).map_or(0, |i| {
            let d: String = track[i + k.len()..].chars().take_while(char::is_ascii_digit).collect();
            d.parse().unwrap_or(0)
        })
    };
    Tracking { upstream: (!upstream.is_empty()).then(|| upstream.to_string()), ahead: n("ahead "), behind: n("behind "), gone: track == "gone" }
}

pub const GRAPH_FORMAT: &str = "%H%x00%P%x00%D%x00%an%x00%ae%x00%aI%x00%s";
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct GraphCommit {
    pub hash: String,
    pub short: String,
    pub parents: Vec<String>,
    pub refs: Vec<String>,
    pub author: String,
    pub email: String,
    pub date: String,
    pub subject: String,
}
pub fn parse_graph_log(out: &str) -> Vec<GraphCommit> {
    records_z(out, 7)
        .into_iter()
        .map(|r| GraphCommit {
            hash: r[0].into(),
            short: r[0][..7].into(),
            parents: if r[1].is_empty() { vec![] } else { r[1].split(' ').filter(|h| is_hash(h)).map(String::from).collect() },
            refs: if r[2].is_empty() { vec![] } else { r[2].split(", ").map(|x| x.strip_prefix("tag: ").map_or(x.to_string(), |t| format!("tag:{t}"))).collect() },
            author: r[3].into(),
            email: r[4].into(),
            date: r[5].into(),
            subject: r[6].into(),
        })
        .collect()
}

/// `git show -s -z --format=%H%x00%B <hashes>` -> {hash: message}
pub fn parse_messages(out: &str) -> HashMap<String, String> {
    records_z(out, 2).into_iter().map(|r| (r[0].to_string(), r[1].trim().to_string())).collect()
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BlameLine {
    pub line: u64,
    pub hash: String,
    pub author: String,
    pub email: String,
    pub time: u64,
    pub summary: String,
}

/// `git blame --porcelain`: one entry per final line (1-based).
pub fn parse_blame(out: &str) -> Vec<BlameLine> {
    let mut commits: HashMap<String, BlameLine> = HashMap::new();
    let mut lines = Vec::new();
    let mut cur: Option<(u64, String)> = None;
    for l in out.split('\n') {
        if l.starts_with('\t') {
            if let Some((line, hash)) = &cur {
                if let Some(c) = commits.get(hash) {
                    lines.push(BlameLine { line: *line, ..c.clone() });
                }
            }
            continue;
        }
        if let Some((hash, line)) = blame_head(l) {
            commits.entry(hash.to_string()).or_insert_with(|| BlameLine { line: 0, hash: hash.to_string(), author: String::new(), email: String::new(), time: 0, summary: String::new() });
            cur = Some((line, hash.to_string()));
            continue;
        }
        let Some((k, v)) = l.split_once(' ') else { continue };
        let Some((_, hash)) = &cur else { continue };
        let Some(c) = commits.get_mut(hash) else { continue };
        match k {
            "author" => c.author = v.to_string(),
            "author-mail" => {
                let v = v.strip_prefix('<').unwrap_or(v);
                c.email = v.strip_suffix('>').unwrap_or(v).to_string();
            }
            "author-time" => c.time = v.trim().parse().unwrap_or(0),
            "summary" => c.summary = v.to_string(),
            _ => {}
        }
    }
    lines
}

/// `<hash> <orig line> <final line> [<group size>]`
fn blame_head(l: &str) -> Option<(&str, u64)> {
    let mut it = l.splitn(3, ' ');
    let (hash, orig, rest) = (it.next()?, it.next()?, it.next()?);
    if !is_hash(hash) || orig.is_empty() || !orig.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    Some((hash, digits.parse().ok()?))
}

pub const STASH_FORMAT: &str = "%H%x00%gd%x00%gs%x00%aI";
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StashEntry {
    pub index: u64,
    #[serde(rename = "ref")]
    pub ref_name: String,
    pub hash: String,
    pub message: String,
    pub date: String,
}
pub fn parse_stash_list(out: &str) -> Vec<StashEntry> {
    records_z(out, 4)
        .into_iter()
        .filter_map(|r| {
            let idx = r[1].strip_prefix("stash@{")?.strip_suffix('}')?;
            if idx.is_empty() || !idx.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            Some(StashEntry { index: idx.parse().ok()?, ref_name: r[1].into(), hash: r[0].into(), message: r[2].into(), date: r[3].into() })
        })
        .collect()
}

pub const TAG_FORMAT: &str = "%(refname:short)%00%(objecttype)%00%(contents:subject)";
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Tag {
    pub name: String,
    pub annotated: bool,
    pub subject: String,
}
pub fn parse_tags(out: &str) -> Vec<Tag> {
    out.split('\n')
        .filter(|l| !l.is_empty())
        .map(|l| {
            let mut it = l.split('\0');
            let (name, ty, subject) = (it.next().unwrap_or(""), it.next().unwrap_or(""), it.next().unwrap_or(""));
            Tag { name: name.into(), annotated: ty == "tag", subject: if ty == "tag" { subject.into() } else { String::new() } }
        })
        .collect()
}

/// A URL without the password part of user:password@ (stored credentials never reach the UI).
pub fn mask_url(u: &str) -> String {
    let s = scheme_len(u);
    if s > 0 && u[s..].starts_with("://") {
        let rest = &u[s + 3..];
        let user_end = rest.find(['/', '@', ':']).unwrap_or(rest.len());
        if rest[user_end..].starts_with(':') {
            let after = &rest[user_end + 1..];
            let pw_end = after.find(['/', '@']).unwrap_or(after.len());
            if after[pw_end..].starts_with('@') {
                return format!("{}://{}:***@{}", &u[..s], &rest[..user_end], &after[pw_end + 1..]);
            }
        }
    }
    u.to_string()
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Remote {
    pub name: String,
    pub fetch_url: String,
    pub push_url: String,
}
pub fn parse_remotes(out: &str) -> Vec<Remote> {
    let mut list: Vec<Remote> = Vec::new();
    for l in out.split('\n') {
        let Some((name, rest)) = l.split_once('\t') else { continue };
        if name.is_empty() || name.contains(char::is_whitespace) {
            continue;
        }
        let (url, kind) = if let Some(u) = rest.strip_suffix(" (fetch)") { (u, true) } else if let Some(u) = rest.strip_suffix(" (push)") { (u, false) } else { continue };
        if url.is_empty() {
            continue;
        }
        let at = list.iter().position(|r| r.name == name).unwrap_or_else(|| {
            list.push(Remote { name: name.into(), fetch_url: String::new(), push_url: String::new() });
            list.len() - 1
        });
        if kind { list[at].fetch_url = mask_url(url) } else { list[at].push_url = mask_url(url) }
    }
    list
}

/// Undo Git's C-style quoting of unusual path names ("a\tb", octal UTF-8 bytes).
pub fn unquote_path(p: &str) -> String {
    if p.len() < 2 || !p.starts_with('"') || !p.ends_with('"') {
        return p.to_string();
    }
    let s = &p.as_bytes()[1..p.len() - 1];
    let mut bytes = Vec::new();
    let mut i = 0;
    while i < s.len() {
        if s[i] != b'\\' {
            bytes.push(s[i]);
            i += 1;
            continue;
        }
        i += 1;
        let Some(&c) = s.get(i) else { break };
        if (b'0'..=b'7').contains(&c) {
            let mut v = 0u32;
            let mut k = 0;
            while k < 3 && s.get(i + k).is_some_and(|d| (b'0'..=b'7').contains(d)) {
                v = v * 8 + u32::from(s[i + k] - b'0');
                k += 1;
            }
            bytes.push(v as u8);
            i += k;
        } else {
            bytes.push(match c {
                b'a' => 7,
                b'b' => 8,
                b't' => 9,
                b'n' => 10,
                b'v' => 11,
                b'f' => 12,
                b'r' => 13,
                other => other,
            });
            i += 1;
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// `git clean -n` -> paths that would be removed
pub fn parse_clean_preview(out: &str) -> Vec<String> {
    out.split('\n').filter_map(|l| l.strip_prefix("Would remove ").filter(|r| !r.is_empty()).map(unquote_path)).collect()
}

/// Split a command line into arguments without a shell: whitespace separates, '…' is literal, "…" honours \" and \\.
pub fn split_args(line: &str) -> Result<Vec<String>, String> {
    let chars: Vec<char> = line.chars().collect();
    let (mut out, mut cur, mut has, mut q) = (Vec::new(), String::new(), false, None::<char>);
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        match q {
            Some('\'') => {
                if c == '\'' { q = None } else { cur.push(c) }
            }
            Some(_) => {
                if c == '"' {
                    q = None;
                } else if c == '\\' && matches!(chars.get(i + 1), Some('"' | '\\')) {
                    i += 1;
                    cur.push(chars[i]);
                } else {
                    cur.push(c);
                }
            }
            None => {
                if c == '\'' || c == '"' {
                    q = Some(c);
                    has = true;
                } else if c.is_whitespace() {
                    if has {
                        out.push(std::mem::take(&mut cur));
                    }
                    cur.clear();
                    has = false;
                } else {
                    cur.push(c);
                    has = true;
                }
            }
        }
        i += 1;
    }
    if let Some(q) = q {
        return Err(format!("Unterminated {q} quote"));
    }
    if has {
        out.push(cur);
    }
    Ok(out)
}

/// `-abc` style flag cluster (single dash, not `--long`) whose leading letters include `ch`.
fn cluster_has(a: &str, ch: char) -> bool {
    let Some(rest) = a.strip_prefix('-') else { return false };
    rest.chars().take_while(char::is_ascii_alphabetic).any(|c| c == ch)
}

fn interactive_options(sub: &str) -> &'static [&'static str] {
    match sub {
        "add" => &["-i", "--interactive", "-p", "--patch", "-e", "--edit"],
        "checkout" | "reset" | "restore" | "stash" => &["-p", "--patch"],
        "commit" => &["-p", "--patch", "--interactive", "-e", "--edit"],
        "rebase" => &["-i", "--interactive", "--edit-todo"],
        "clean" | "am" => &["-i", "--interactive"],
        "merge" | "tag" => &["-e", "--edit"],
        _ => &[],
    }
}

fn message_given(a: &str) -> bool {
    let long = |name: &str| a == name || a.strip_prefix(name).is_some_and(|r| r.starts_with('='));
    (!a.starts_with("--") && cluster_has(a, 'm'))
        || long("--message")
        || a.starts_with("-F")
        || long("--file")
        || a.starts_with("-C")
        || long("--reuse-message")
        || a == "--no-edit"
        || long("--fixup")
}

/// Why a `git <args>` command cannot run without a terminal, or None when it can.
pub fn tty_only_reason(args: &[String]) -> Option<String> {
    let Some(at) = args.iter().position(|a| !a.starts_with('-')) else {
        return Some("Type a Git subcommand, for example: log --oneline -5".into());
    };
    let sub = args[at].as_str();
    let rest = &args[at + 1..];
    const TTY: [&str; 9] = ["gui", "citool", "gitk", "difftool", "mergetool", "help", "credential", "daemon", "instaweb"];
    if TTY.contains(&sub) || sub == "shell" || sub == "web--browse" {
        return Some(format!("\"git {sub}\" opens an interactive program."));
    }
    if rest.iter().any(|a| interactive_options(sub).contains(&a.as_str())) {
        return Some(format!("\"git {sub}\" with an interactive option needs a terminal."));
    }
    if sub == "commit" && !rest.iter().any(|a| message_given(a)) {
        return Some("\"git commit\" without -m opens an editor; use the commit box in Source Control.".into());
    }
    if sub == "tag" && rest.iter().any(|a| a == "-a" || a == "-s" || a == "--annotate") && !rest.iter().any(|a| message_given(a)) {
        return Some("An annotated tag without -m opens an editor.".into());
    }
    None
}

const REFUSED_COMMANDS: [&str; 19] = [
    "config", "clone", "init", "filter-branch", "filter-repo", "send-email", "upload-pack", "receive-pack", "upload-archive", "remote-ext", "remote-fd", "fast-import", "bisect", "var", "hook", "submodule",
    "maintenance", "worktree", "bundle",
];
const REFUSED_OPTIONS: [&str; 18] = [
    "--exec", "--exec-path", "--upload-pack", "--receive-pack", "--ext-diff", "--extcmd", "--tool", "--open-files-in-pager", "--config", "--config-env", "--template", "--git-dir", "--work-tree", "--namespace",
    "--super-prefix", "--remote", "--output", "--sequence-editor",
];

fn short_refused(sub: &str, a: &str) -> bool {
    match sub {
        "rebase" => cluster_has(a, 'x'),
        "fetch" | "pull" | "ls-remote" => cluster_has(a, 'u'),
        "archive" | "format-patch" => cluster_has(a, 'o'),
        "grep" => a.starts_with("-O"),
        _ => false,
    }
}

/// "Run Git Command…" accepts ordinary subcommands only: nothing that names a program to run, changes config,
/// points Git at another repository or writes outside it. Returns why `args` is refused, or None.
pub fn raw_refusal(args: &[String]) -> Option<String> {
    const GLOBAL_OK: [&str; 4] = ["--no-pager", "-P", "--no-replace-objects", "--literal-pathspecs"];
    let at = args.iter().position(|a| !a.starts_with('-'));
    let globals = &args[..at.unwrap_or(args.len())];
    if let Some(bad) = globals.iter().find(|a| !GLOBAL_OK.contains(&a.as_str())) {
        return Some(format!("The option {bad} cannot be used here."));
    }
    let at = at?;
    let sub = args[at].as_str();
    if REFUSED_COMMANDS.contains(&sub) || sub.starts_with("credential") {
        return Some(format!("\"git {sub}\" cannot be run from TextMason; use the terminal."));
    }
    let refused_long = |a: &str| REFUSED_OPTIONS.iter().any(|o| a == *o || a.strip_prefix(o).is_some_and(|r| r.starts_with('=')));
    args[at + 1..].iter().find(|a| refused_long(a) || short_refused(sub, a)).map(|opt| {
        format!("The option {opt} cannot be used here: it can make Git run another program or write outside the repository.")
    })
}

/// Each run of line breaks becomes one space (a todo line must stay one line).
fn one_line(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_break = false;
    for c in s.chars() {
        if c == '\r' || c == '\n' {
            if !in_break {
                out.push(' ');
            }
            in_break = true;
        } else {
            in_break = false;
            out.push(c);
        }
    }
    out
}

pub const REBASE_ACTIONS: [&str; 6] = ["pick", "reword", "edit", "squash", "fixup", "drop"];

/// Interactive rebase todo text from `[{action, hash, subject}]` (oldest first).
pub fn build_todo(items: &Value) -> Result<String, String> {
    let list = match items.as_array() {
        Some(l) if !l.is_empty() => l,
        _ => return Err("The rebase plan is empty".into()),
    };
    let action_of = |it: &Value| it.get("action").and_then(Value::as_str).unwrap_or("").to_string();
    let first_kept = list.iter().position(|x| action_of(x) != "drop");
    let mut lines = Vec::new();
    for (i, it) in list.iter().enumerate() {
        let action = action_of(it);
        if !REBASE_ACTIONS.contains(&action.as_str()) {
            let shown = it.get("action").map_or("undefined".to_string(), |v| v.as_str().map_or(v.to_string(), String::from));
            return Err(format!("Unknown rebase action: {shown}"));
        }
        let hash = it.get("hash").and_then(Value::as_str).unwrap_or("");
        if !(7..=64).contains(&hash.len()) || !hash.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
            let shown: String = it.get("hash").map_or("undefined".to_string(), |v| v.as_str().map_or(v.to_string(), String::from)).chars().take(40).collect();
            return Err(format!("Invalid commit: {shown}"));
        }
        if Some(i) == first_kept && (action == "squash" || action == "fixup") {
            return Err("The first kept commit cannot be squashed or fixed up: there is no earlier commit to combine it with".into());
        }
        let subject = it.get("subject").and_then(Value::as_str).unwrap_or("");
        lines.push(format!("{action} {hash} {}", one_line(subject)));
    }
    Ok(lines.join("\n") + "\n")
}
