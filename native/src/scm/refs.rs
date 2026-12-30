//! Small rules of the Git commands: names, ages, what a commit looks like in a list, and the plan of an interactive
//! rebase.
use serde_json::{json, Value};

pub const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

/// A branch or tag name Git and TextMason accept.
pub fn check_name(name: &str) -> Result<(), String> {
    let chars = !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || "_./-".contains(c));
    let shape = !name.starts_with(['-', '.', '/']) && !name.ends_with(['.', '/']) && !name.contains("..") && !name.contains("//") && !name.ends_with(".lock");
    if chars && shape { Ok(()) } else { Err("That is not a valid name.".into()) }
}

/// A full hash cut to seven digits; other names stay as they are.
pub fn short(rev: &str) -> &str {
    if rev.len() == 40 && rev.bytes().all(|b| b.is_ascii_hexdigit()) { &rev[..7] } else { rev }
}

pub fn ago(now: u64, then: u64) -> String {
    let d = now.saturating_sub(then);
    for (n, unit) in [(31_536_000, "year"), (2_592_000, "month"), (86_400, "day"), (3600, "hour"), (60, "minute")] {
        if d >= n {
            let k = d / n;
            return format!("{k} {unit}{} ago", if k > 1 { "s" } else { "" });
        }
    }
    "just now".into()
}

/// (label, detail) of a commit in a list.
pub fn commit_label(c: &Value) -> (String, String) {
    let s = |k: &str| c[k].as_str().unwrap_or_default();
    (format!("{}  {}", s("short"), s("subject")), format!("{} · {}", s("author"), s("date").get(..10).unwrap_or_default()))
}

/// What went wrong, without the marks tm-git puts in front of some messages.
pub fn clean_error(e: &str) -> String {
    if e == "Cancelled" {
        return "Git operation cancelled.".into();
    }
    if e.starts_with("[untrusted]") {
        return "Not done: this repository is not trusted. TextMason only reads untrusted repositories.".into();
    }
    e.trim_start_matches("[tty] ").trim_start_matches("[refused] ").to_string()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Pick,
    Reword,
    Edit,
    Squash,
    Fixup,
    Drop,
}

impl Action {
    pub const ALL: [Action; 6] = [Action::Pick, Action::Reword, Action::Edit, Action::Squash, Action::Fixup, Action::Drop];

    pub fn name(self) -> &'static str {
        tm_git::REBASE_ACTIONS[self as usize]
    }

    /// The letter Git uses for it in a plan.
    pub fn from_key(k: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|a| a.name().starts_with(k) && k.len() == 1)
    }

    pub fn next(self) -> Self {
        Self::ALL[(self as usize + 1) % 6]
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    pub action: Action,
    pub hash: String,
    pub short: String,
    pub subject: String,
    /// The new message of a reworded commit.
    pub message: Option<String>,
}

pub fn plan(commits: &Value) -> Vec<Step> {
    let list = commits.as_array().into_iter().flatten();
    list.map(|c| {
        let s = |k: &str| c[k].as_str().unwrap_or_default().to_string();
        Step { action: Action::Pick, hash: s("hash"), short: s("short"), subject: s("subject"), message: None }
    })
    .collect()
}

/// The arguments of `rebaseInteractive` after the base: the steps and the new messages by hash.
pub fn plan_args(steps: &[Step]) -> (Value, Value) {
    let items: Vec<Value> = steps.iter().map(|s| json!({ "action": s.action.name(), "hash": s.hash, "subject": s.subject })).collect();
    let messages = steps.iter().filter(|s| s.action == Action::Reword).filter_map(|s| Some((s.hash.clone(), json!(s.message.as_ref().filter(|m| !m.trim().is_empty())?)))).collect();
    (Value::Array(items), Value::Object(messages))
}

/// Blame of one document: the text at the end of the first line of each run of lines from one commit, and what
/// hovering a line tells.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Blame {
    /// The document version these lines are for.
    pub version: u64,
    /// By line: (annotation, commit text as Markdown).
    pub lines: Vec<(Option<String>, String)>,
}

pub fn blame(answer: &Value, version: u64, now: u64) -> Blame {
    let mut previous = String::new();
    let mut lines = vec![];
    for l in answer["lines"].as_array().into_iter().flatten() {
        let s = |k: &str| l[k].as_str().unwrap_or_default();
        let hash = s("hash");
        let mine = hash.bytes().all(|b| b == b'0');
        let time = l["time"].as_u64().unwrap_or(0);
        let note = if mine { "You · uncommitted".to_string() } else { format!("{}, {} · {}", s("author"), ago(now, time), s("summary")) };
        let more = if mine {
            "Not committed yet".to_string()
        } else {
            let message = answer["messages"][hash].as_str().unwrap_or(s("summary"));
            format!("**{}** {}  \n{} · `{}`\n\n{}", escape(s("author")), escape(&format!("<{}>", s("email"))), ago(now, time), &hash[..hash.len().min(10)], escape(message).replace('\n', "  \n"))
        };
        lines.push(((hash != previous).then(|| note.chars().take(116).collect()), more));
        previous = hash.to_string();
    }
    Blame { version, lines }
}

fn escape(s: &str) -> String {
    s.chars().flat_map(|c| c.is_ascii_punctuation().then_some('\\').into_iter().chain([c])).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_hashes_and_ages() {
        for ok in ["topic", "feature/a-1", "über", "v1.0"] {
            assert!(check_name(ok).is_ok(), "{ok}");
        }
        for bad in ["", "-x", "a b", "a..b", "x.lock", "/a", "a/", "a//b", "a~1"] {
            assert!(check_name(bad).is_err(), "{bad}");
        }
        assert_eq!((short(EMPTY_TREE), short("main")), ("4b825dc", "main"));
        assert_eq!([ago(100, 90), ago(200, 100), ago(90_000, 0), ago(0, 5), ago(70_000_000, 0)], ["just now", "1 minute ago", "1 day ago", "just now", "2 years ago"]);
    }

    #[test]
    fn errors_are_readable() {
        assert_eq!(clean_error("[tty] Needs a terminal."), "Needs a terminal.");
        assert_eq!(clean_error("[refused] No."), "No.");
        assert!(clean_error("[untrusted] x").contains("not trusted"));
        assert_eq!(clean_error("Cancelled"), "Git operation cancelled.");
    }

    #[test]
    fn a_rebase_plan() {
        let mut p = plan(&json!([{ "hash": "a1", "short": "a", "subject": "one" }, { "hash": "b2", "short": "b", "subject": "two" }]));
        assert_eq!(Action::from_key("s"), Some(Action::Squash));
        assert_eq!((Action::from_key("x"), Action::from_key("pick"), Action::Drop.next()), (None, None, Action::Pick));
        p[0].action = Action::Reword;
        p[0].message = Some("new".into());
        p[1].message = Some("not used".into());
        p.swap(0, 1);
        let (items, messages) = plan_args(&p);
        assert_eq!(items[1], json!({ "action": "reword", "hash": "a1", "subject": "one" }));
        assert_eq!(messages, json!({ "a1": "new" }));
    }

    #[test]
    fn blame_marks_the_first_line_of_a_commit() {
        let l = |hash: &str| json!({ "hash": hash, "author": "A*", "email": "a@b", "time": 100, "summary": "did it" });
        let b = blame(&json!({ "lines": [l("abc1234567890"), l("abc1234567890"), l("0000")], "messages": { "abc1234567890": "did it\n\nbody" } }), 7, 160);
        assert_eq!(b.lines.iter().map(|l| l.0.as_deref()).collect::<Vec<_>>(), [Some("A*, 1 minute ago · did it"), None, Some("You · uncommitted")]);
        assert!(b.lines[1].1.contains("abc1234567") && b.lines[1].1.contains(r"A\*") && b.lines[1].1.contains("body"));
        assert_eq!((b.lines[2].1.as_str(), b.version), ("Not committed yet", 7));
    }
}
