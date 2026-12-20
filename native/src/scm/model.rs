//! The Source Control view-model: repository state from `git:root` / `git:status`, the four file groups, running
//! operations (`git:progress`), the commit box and the small prompts (credentials from `git:askpass`, switching and
//! creating branches). Plain Rust; the GPUI view renders it and runs the service calls.
use crate::editor::{EditorModel, Motion};
use crate::state::EditCmd;
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    Conflicts,
    Staged,
    Changes,
    Untracked,
}

impl Group {
    pub const ALL: [Group; 4] = [Group::Conflicts, Group::Staged, Group::Changes, Group::Untracked];
    pub fn title(self) -> &'static str {
        match self {
            Group::Conflicts => "Merge Conflicts",
            Group::Staged => "Staged Changes",
            Group::Changes => "Changes",
            Group::Untracked => "Untracked",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileEntry {
    /// Repository-relative, with forward slashes (as Git prints it).
    pub path: String,
    pub orig: Option<String>,
    /// The status letter shown next to the name (M, A, D, R, U, ! …).
    pub code: char,
    pub label: String,
}

impl FileEntry {
    pub fn name(&self) -> &str {
        self.path.trim_end_matches('/').rsplit('/').next().unwrap_or(&self.path)
    }
    pub fn dir(&self) -> &str {
        let p = self.path.trim_end_matches('/');
        p.rfind('/').map_or("", |i| &p[..i])
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Status {
    pub branch: String,
    pub upstream: Option<String>,
    pub ahead: u64,
    pub behind: u64,
    pub detached: bool,
    /// "merge", "rebase", "cherry-pick" … while one is in progress.
    pub state: Option<String>,
    pub groups: BTreeMap<Group, Vec<FileEntry>>,
}

impl Status {
    pub fn files(&self, g: Group) -> &[FileEntry] {
        self.groups.get(&g).map_or(&[], Vec::as_slice)
    }
    pub fn is_clean(&self) -> bool {
        self.groups.values().all(Vec::is_empty)
    }
    /// "↓2 ↑1" against the upstream, or "Publish" when the branch has none.
    pub fn sync_label(&self) -> String {
        if self.upstream.is_some() { format!("↓{} ↑{}", self.behind, self.ahead) } else { "Publish".into() }
    }
}

fn letter(s: &str) -> char {
    s.chars().next().filter(|c| *c != ' ').unwrap_or('M')
}

/// The `git:status` answer, split into groups. A file with staged and unstaged edits is in both.
pub fn parse_status(v: &Value) -> Status {
    let mut groups: BTreeMap<Group, Vec<FileEntry>> = BTreeMap::new();
    for f in v["files"].as_array().map(Vec::as_slice).unwrap_or_default() {
        let Some(path) = f["path"].as_str() else { continue };
        let entry = |code: char| FileEntry { path: path.to_string(), orig: f["orig"].as_str().map(String::from), code, label: f["label"].as_str().unwrap_or("").to_string() };
        let flag = |k: &str| f[k].as_bool().unwrap_or(false);
        let (x, y) = (f["x"].as_str().unwrap_or(" "), f["y"].as_str().unwrap_or(" "));
        if flag("conflict") {
            groups.entry(Group::Conflicts).or_default().push(entry('!'));
            continue;
        }
        if flag("untracked") {
            groups.entry(Group::Untracked).or_default().push(entry('U'));
            continue;
        }
        if flag("staged") {
            groups.entry(Group::Staged).or_default().push(entry(letter(x)));
        }
        if flag("unstaged") {
            groups.entry(Group::Changes).or_default().push(entry(letter(y)));
        }
    }
    Status {
        branch: v["branch"].as_str().unwrap_or("").to_string(),
        upstream: v["upstream"].as_str().map(String::from),
        ahead: v["ahead"].as_u64().unwrap_or(0),
        behind: v["behind"].as_u64().unwrap_or(0),
        detached: v["detached"].as_bool().unwrap_or(false),
        state: v["state"].as_str().map(String::from),
        groups,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Repo {
    NoFolder,
    Loading,
    /// Git is not installed or not found; the message carries the install hint.
    NoGit(String),
    NotRepo,
    Ready,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Progress {
    pub title: String,
    pub text: Option<String>,
}

/// What Commit should do once the checks pass.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommitPlan {
    pub message: String,
    /// Stage everything first (nothing was staged); the view asks before doing so.
    pub all: bool,
    pub push: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PromptKind {
    Askpass { id: u64, secret: bool },
    SwitchBranch,
    CreateBranch,
}

/// A small modal: a text field, and for branch switching a filtered list below it.
pub struct Prompt {
    pub kind: PromptKind,
    pub title: String,
    pub input: EditorModel,
    pub items: Vec<String>,
    pub shown: Vec<usize>,
    pub selected: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    /// `git:askpassReply`; `None` cancels the prompt (Git then fails the operation).
    Askpass { id: u64, answer: Option<String> },
    Checkout(String),
    Create(String),
}

impl Prompt {
    /// A `git:askpass` event: `{id, prompt, secret}`.
    pub fn askpass(payload: &Value) -> Option<Self> {
        let id = payload["id"].as_u64()?;
        let title = payload["prompt"].as_str().unwrap_or("Git needs a password").trim().to_string();
        let secret = payload["secret"].as_bool().unwrap_or(true);
        Some(Self { kind: PromptKind::Askpass { id, secret }, title, input: EditorModel::default(), items: vec![], shown: vec![], selected: 0 })
    }

    /// Switch Branch: local branches first, then remote ones; the current branch is left out.
    pub fn switch_branch(branches: &Value) -> Self {
        let list = branches.as_array().map(Vec::as_slice).unwrap_or_default();
        let mut local: Vec<String> = vec![];
        let mut remote: Vec<String> = vec![];
        for b in list {
            let (Some(name), current, is_remote) = (b["name"].as_str(), b["current"].as_bool().unwrap_or(false), b["remote"].as_bool().unwrap_or(false)) else { continue };
            if current {
                continue;
            }
            if is_remote { remote.push(name.to_string()) } else { local.push(name.to_string()) }
        }
        local.extend(remote);
        let mut p = Self { kind: PromptKind::SwitchBranch, title: "Switch to branch".into(), input: EditorModel::default(), items: local, shown: vec![], selected: 0 };
        p.refilter();
        p
    }

    pub fn create_branch() -> Self {
        Self { kind: PromptKind::CreateBranch, title: "Name of the new branch (created from the current one)".into(), input: EditorModel::default(), items: vec![], shown: vec![], selected: 0 }
    }

    pub fn is_secret(&self) -> bool {
        matches!(self.kind, PromptKind::Askpass { secret: true, .. })
    }

    pub fn refilter(&mut self) {
        let titles: Vec<&str> = self.items.iter().map(String::as_str).collect();
        self.shown = crate::workspace::filter(&titles, &self.input.text());
        self.selected = 0;
    }

    pub fn move_selection(&mut self, down: bool) {
        let n = self.shown.len().max(1);
        self.selected = if down { (self.selected + 1) % n } else { (self.selected + n - 1) % n };
    }

    /// Enter: the answer, or `None` when there is nothing to accept (empty name, no matching branch).
    pub fn accept(&self) -> Option<Answer> {
        let text = self.input.text();
        match self.kind {
            PromptKind::Askpass { id, .. } => Some(Answer::Askpass { id, answer: Some(text) }),
            PromptKind::SwitchBranch => self.shown.get(self.selected).and_then(|&i| self.items.get(i)).map(|b| Answer::Checkout(b.clone())),
            PromptKind::CreateBranch => Some(text.trim().to_string()).filter(|t| !t.is_empty()).map(Answer::Create),
        }
    }

    /// Escape: credential prompts must still be answered (with "cancel") so Git does not wait forever.
    pub fn cancel(&self) -> Option<Answer> {
        match self.kind {
            PromptKind::Askpass { id, .. } => Some(Answer::Askpass { id, answer: None }),
            _ => None,
        }
    }

    /// What the field shows: dots for secrets.
    pub fn display_text(&self) -> String {
        let t = self.input.text();
        if self.is_secret() { "•".repeat(t.chars().count()) } else { t }
    }
}

/// Keyboard editing in the commit box (multi-line) and the prompt field (single line).
pub fn edit_text(m: &mut EditorModel, cmd: EditCmd, multiline: bool) {
    match cmd {
        EditCmd::Enter | EditCmd::ShiftEnter if multiline => m.newline(),
        EditCmd::Move(motion @ (Motion::Up | Motion::Down | Motion::PageUp(_) | Motion::PageDown(_)), ext) if multiline => {
            let motion = match motion {
                Motion::PageUp(_) => Motion::PageUp(10),
                Motion::PageDown(_) => Motion::PageDown(10),
                other => other,
            };
            m.move_carets(motion, ext)
        }
        EditCmd::Move(motion @ (Motion::DocStart | Motion::DocEnd), ext) if multiline => m.move_carets(motion, ext),
        EditCmd::Tab if multiline => m.type_text("    "),
        _ => crate::state::field_edit(m, cmd),
    }
}

#[derive(Default)]
pub struct ScmModel {
    pub folder: Option<String>,
    pub root: Option<String>,
    pub repo: Option<Repo>,
    pub status: Status,
    pub message: EditorModel,
    pub selected: Option<(Group, String)>,
    pub progress: BTreeMap<u64, Progress>,
    pub error: Option<String>,
    pub prompt: Option<Prompt>,
    /// Answers to `git:askpass` events that arrived while another prompt was open.
    pub queued: Vec<Value>,
    /// Incremented per refresh, so a slow answer for an older folder is ignored.
    pub generation: u64,
}

impl ScmModel {
    pub fn repo(&self) -> Repo {
        self.repo.clone().unwrap_or(if self.folder.is_some() { Repo::Loading } else { Repo::NoFolder })
    }

    pub fn set_folder(&mut self, folder: Option<String>) -> bool {
        if self.folder == folder {
            return false;
        }
        self.folder = folder;
        self.root = None;
        self.repo = None;
        self.status = Status::default();
        self.selected = None;
        true
    }

    /// The `git:root` answer for the open folder.
    pub fn apply_root(&mut self, r: &Result<Value, String>) {
        match r {
            Err(e) if e.starts_with("Git was not found") => {
                self.root = None;
                self.repo = Some(Repo::NoGit(e.clone()));
            }
            Err(e) => {
                self.root = None;
                self.repo = Some(Repo::NotRepo);
                self.error = Some(e.clone());
            }
            Ok(Value::String(root)) => {
                self.root = Some(root.clone());
                if self.repo != Some(Repo::Ready) {
                    self.repo = Some(Repo::Loading);
                }
            }
            Ok(_) => {
                self.root = None;
                self.repo = Some(Repo::NotRepo);
                self.status = Status::default();
            }
        }
    }

    pub fn apply_status(&mut self, r: &Result<Value, String>) {
        match r {
            Ok(v) => {
                self.status = parse_status(v);
                self.repo = Some(Repo::Ready);
                self.error = None;
                if let Some((g, p)) = &self.selected {
                    if !self.status.files(*g).iter().any(|f| &f.path == p) {
                        self.selected = None;
                    }
                }
            }
            Err(e) if e.starts_with("Git was not found") => self.repo = Some(Repo::NoGit(e.clone())),
            Err(e) => self.error = Some(e.clone()),
        }
    }

    /// A `git:progress` event: `{op, state: "start"|"progress"|"end", title?, text?}`.
    pub fn apply_progress(&mut self, p: &Value) {
        let Some(op) = p["op"].as_u64() else { return };
        match p["state"].as_str() {
            Some("start") => {
                self.progress.insert(op, Progress { title: p["title"].as_str().unwrap_or("Git").to_string(), text: None });
            }
            Some("progress") => {
                if let Some(e) = self.progress.get_mut(&op) {
                    e.text = p["text"].as_str().map(String::from);
                }
            }
            Some("end") => {
                self.progress.remove(&op);
            }
            _ => {}
        }
    }

    /// "Pushing… Writing objects: 40%" for the newest running operation.
    pub fn progress_label(&self) -> Option<String> {
        let (_, p) = self.progress.iter().next_back()?;
        Some(match &p.text {
            Some(t) => format!("{}… {t}", p.title),
            None => format!("{}…", p.title),
        })
    }

    /// An askpass event opens a prompt, or waits behind the one already open.
    pub fn on_askpass(&mut self, payload: &Value) {
        if self.prompt.is_some() {
            self.queued.push(payload.clone());
        } else {
            self.prompt = Prompt::askpass(payload);
        }
    }

    /// Close the prompt; the next queued credential request (if any) takes its place.
    pub fn close_prompt(&mut self) {
        self.prompt = None;
        while self.prompt.is_none() && !self.queued.is_empty() {
            let next = self.queued.remove(0);
            self.prompt = Prompt::askpass(&next);
        }
    }

    /// An absolute path for a repository-relative one (Git accepts `/` on every platform).
    pub fn abs(&self, rel: &str) -> Option<String> {
        let root = self.root.as_ref()?;
        Some(format!("{}/{}", root.trim_end_matches(['/', '\\']), rel))
    }

    pub fn commit_plan(&self, push: bool) -> Result<CommitPlan, String> {
        let message = self.message.text();
        if message.trim().is_empty() {
            return Err("Type a commit message first.".into());
        }
        let staged = !self.status.files(Group::Staged).is_empty();
        let changed = [Group::Changes, Group::Untracked].iter().any(|g| !self.status.files(*g).is_empty());
        if !staged && !changed {
            return Err("There are no changes to commit.".into());
        }
        Ok(CommitPlan { message, all: !staged, push })
    }

    /// The question asked before discarding: (message, detail).
    pub fn discard_question(paths: &[String]) -> (String, String) {
        let what = match paths {
            [one] => one.rsplit('/').next().unwrap_or(one).to_string(),
            many => format!("{} files", many.len()),
        };
        (format!("Discard changes in {what}?"), "This cannot be undone. Untracked files are deleted.".into())
    }

    /// The paths of one group (for "Stage All" / "Unstage All").
    pub fn paths(&self, g: Group) -> Vec<String> {
        self.status.files(g).iter().map(|f| f.path.clone()).collect()
    }
}

#[cfg(test)]
#[path = "model_tests.rs"]
mod tests;
