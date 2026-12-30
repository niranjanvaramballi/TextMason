//! Run and Debug view-model: breakpoints (persisted in the `debug` store, same shape as the web UI), launch
//! configurations, debug sessions fed by `debug:event`, the call stack, the lazily loaded variables tree, watch
//! expressions and the Debug Console. Plain Rust; requests to the adapter are made by `ui::debug_view`.
use crate::editor::EditorModel;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DebugField {
    Watch,
    Repl,
    FunctionBreakpoint,
}

/// Lines kept in the Debug Console.
pub const CONSOLE_MAX: usize = 5000;
/// A partial line is continued by the next output only up to this length.
const PARTIAL_MAX: usize = 64 * 1024;

fn text_of(v: &Value) -> Option<String> {
    v.as_str().filter(|s| !s.is_empty()).map(String::from)
}

/// Paths are compared case-insensitively on Windows, where the file system is.
pub fn same_path(a: &str, b: &str, windows: bool) -> bool {
    a == b || (windows && a.replace('/', "\\").eq_ignore_ascii_case(&b.replace('/', "\\")))
}

// ---- breakpoints

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Breakpoint {
    /// 1-based line.
    pub line: usize,
    pub enabled: bool,
    pub condition: Option<String>,
    pub hit_condition: Option<String>,
    pub log_message: Option<String>,
    /// What the adapter said in the last `breakpoints` event (None before any session saw it).
    pub verified: Option<bool>,
}

impl Breakpoint {
    pub fn at(line: usize) -> Self {
        Self { line, enabled: true, condition: None, hit_condition: None, log_message: None, verified: None }
    }

    /// "if x > 1 · hits >= 5 · logs {x}": what is special about it.
    pub fn details(&self) -> String {
        let parts = [("if", &self.condition), ("hits", &self.hit_condition), ("logs", &self.log_message)];
        parts.iter().filter_map(|(k, v)| Some(format!("{k} {}", v.as_ref()?))).collect::<Vec<_>>().join(" · ")
    }

    fn wire(&self) -> Value {
        let mut m = Map::new();
        m.insert("line".into(), json!(self.line));
        for (k, v) in [("condition", &self.condition), ("hitCondition", &self.hit_condition), ("logMessage", &self.log_message)] {
            if let Some(t) = v {
                m.insert(k.into(), json!(t));
            }
        }
        Value::Object(m)
    }

    fn stored(&self) -> Value {
        let mut v = self.wire();
        v["enabled"] = json!(self.enabled);
        v
    }

    fn parse(v: &Value) -> Option<Self> {
        let line = v["line"].as_u64().filter(|l| *l >= 1)? as usize;
        Some(Self { line, enabled: v["enabled"] != false, condition: text_of(&v["condition"]), hit_condition: text_of(&v["hitCondition"]), log_message: text_of(&v["logMessage"]), verified: None })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FunctionBreakpoint {
    pub name: String,
    pub enabled: bool,
    pub condition: Option<String>,
}

#[derive(Default, Debug, PartialEq)]
pub struct Breakpoints {
    pub by_file: BTreeMap<String, Vec<Breakpoint>>,
    pub windows: bool,
}

impl Breakpoints {
    fn key(&self, path: &str) -> String {
        self.by_file.keys().find(|k| same_path(k, path, self.windows)).cloned().unwrap_or_else(|| path.to_string())
    }

    pub fn of(&self, path: &str) -> &[Breakpoint] {
        self.by_file.get(&self.key(path)).map_or(&[], Vec::as_slice)
    }

    /// Add or remove the breakpoint on a line; returns the file's key (send its list with [`Breakpoints::wire`]).
    pub fn toggle(&mut self, path: &str, line: usize) -> String {
        let key = self.key(path);
        let list = self.by_file.entry(key.clone()).or_default();
        match list.iter().position(|b| b.line == line) {
            Some(i) => {
                list.remove(i);
            }
            None => {
                list.push(Breakpoint::at(line));
                list.sort_by_key(|b| b.line);
            }
        }
        self.tidy(&key);
        key
    }

    pub fn set_enabled(&mut self, path: &str, line: usize, on: bool) -> String {
        let key = self.key(path);
        if let Some(b) = self.by_file.get_mut(&key).and_then(|l| l.iter_mut().find(|b| b.line == line)) {
            b.enabled = on;
        }
        key
    }

    /// Condition, hit count and log message of a breakpoint, which is set when there is none on the line yet.
    pub fn update(&mut self, path: &str, b: Breakpoint) -> String {
        let key = self.key(path);
        let list = self.by_file.entry(key.clone()).or_default();
        list.retain(|x| x.line != b.line);
        list.push(b);
        list.sort_by_key(|x| x.line);
        key
    }

    pub fn remove(&mut self, path: &str, line: usize) -> String {
        let key = self.key(path);
        if let Some(l) = self.by_file.get_mut(&key) {
            l.retain(|b| b.line != line);
        }
        self.tidy(&key);
        key
    }

    /// Move every breakpoint of a file to where `f` puts its (0-based) line; `None` removes it. Returns the file's key
    /// when that changed anything.
    pub fn move_lines(&mut self, path: &str, f: impl Fn(usize) -> Option<usize>) -> Option<String> {
        let key = self.key(path);
        let list = self.by_file.get_mut(&key)?;
        let before: Vec<usize> = list.iter().map(|b| b.line).collect();
        list.retain_mut(|b| match f(b.line - 1) {
            Some(l) => {
                b.line = l + 1;
                true
            }
            None => false,
        });
        list.sort_by_key(|b| b.line);
        list.dedup_by_key(|b| b.line);
        let changed = !list.iter().map(|b| b.line).eq(before);
        self.tidy(&key);
        changed.then_some(key)
    }

    /// Remove everything; returns the files whose lists must be sent (empty) to running sessions.
    pub fn clear(&mut self) -> Vec<String> {
        std::mem::take(&mut self.by_file).into_keys().collect()
    }

    fn tidy(&mut self, key: &str) {
        if self.by_file.get(key).is_some_and(Vec::is_empty) {
            self.by_file.remove(key);
        }
    }

    /// The enabled breakpoints of a file as `debug:setBreakpoints` takes them.
    pub fn wire(&self, path: &str) -> Value {
        Value::Array(self.of(path).iter().filter(|b| b.enabled).map(Breakpoint::wire).collect())
    }

    /// `{ path: [breakpoint] }` of the enabled breakpoints, for `debug:start`.
    pub fn enabled_map(&self) -> Value {
        Value::Object(self.by_file.keys().map(|k| (k.clone(), self.wire(k))).collect())
    }

    /// The adapter's answer for a file: one entry per enabled breakpoint, in the order they were sent.
    pub fn apply_verified(&mut self, path: &str, answer: &Value) {
        let key = self.key(path);
        let Some(list) = self.by_file.get_mut(&key) else { return };
        let results = answer.as_array().cloned().unwrap_or_default();
        for (b, r) in list.iter_mut().filter(|b| b.enabled).zip(results.iter()) {
            b.verified = Some(r["verified"] == true);
        }
    }

    pub fn count(&self) -> usize {
        self.by_file.values().map(Vec::len).sum()
    }
}

// ---- console

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConsoleKind {
    Out,
    Err,
    Meta,
    Input,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConsoleLine {
    pub text: String,
    pub kind: ConsoleKind,
    /// The adapter has not ended this line yet; the next output of the same kind continues it.
    pub partial: bool,
}

#[derive(Default)]
pub struct Console {
    pub lines: VecDeque<ConsoleLine>,
}

impl Console {
    pub fn kind_of(category: &str) -> ConsoleKind {
        match category {
            "stderr" => ConsoleKind::Err,
            "console" | "important" | "meta" => ConsoleKind::Meta,
            _ => ConsoleKind::Out,
        }
    }

    /// Adapters send partial lines: the first piece continues an unfinished line of the same kind.
    pub fn push(&mut self, text: &str, kind: ConsoleKind) {
        let parts: Vec<&str> = text.split('\n').collect();
        let last = parts.len() - 1;
        for (i, part) in parts.into_iter().enumerate() {
            if i == last && part.is_empty() {
                break;
            }
            let partial = i == last;
            if i == 0 {
                if let Some(prev) = self.lines.back_mut().filter(|l| l.partial && l.kind == kind && l.text.len() < PARTIAL_MAX) {
                    prev.text.push_str(part.trim_end_matches('\r'));
                    prev.partial = partial;
                    continue;
                }
            }
            self.lines.push_back(ConsoleLine { text: part.trim_end_matches('\r').to_string(), kind, partial });
        }
        if let Some(prev) = self.lines.back_mut().filter(|_| text.ends_with('\n')) {
            prev.partial = false;
        }
        while self.lines.len() > CONSOLE_MAX {
            self.lines.pop_front();
        }
    }
}

// ---- sessions, stack and variables

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    pub id: i64,
    pub name: String,
    pub path: Option<String>,
    /// 1-based line and column.
    pub line: usize,
    pub column: usize,
}

impl Frame {
    pub fn parse(v: &Value) -> Option<Self> {
        Some(Self {
            id: v["id"].as_i64()?,
            name: v["name"].as_str().unwrap_or("?").to_string(),
            path: text_of(&v["source"]["path"]),
            line: v["line"].as_u64().unwrap_or(1).max(1) as usize,
            column: v["column"].as_u64().unwrap_or(1).max(1) as usize,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Var {
    pub name: String,
    pub value: String,
    pub ty: Option<String>,
    /// > 0: has children, fetched with a `variables` request.
    pub reference: i64,
}

impl Var {
    pub fn parse(v: &Value) -> Option<Self> {
        Some(Self { name: v["name"].as_str()?.to_string(), value: value_text(&v["value"]), ty: text_of(&v["type"]), reference: v["variablesReference"].as_i64().unwrap_or(0) })
    }
}

fn value_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Scope {
    pub name: String,
    pub reference: i64,
    pub expensive: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SessionView {
    pub id: u64,
    pub name: String,
    pub state: String,
    pub parent: Option<u64>,
    pub capabilities: Value,
    pub threads: Vec<(i64, String)>,
    pub stopped_thread: Option<i64>,
    pub frames: Vec<Frame>,
}

/// A row of the variables tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VarRow {
    pub depth: usize,
    /// Names from the scope down, joined by '\u{1f}': stays the same across stops, so expansion survives stepping.
    pub key: String,
    pub name: String,
    pub value: String,
    pub reference: i64,
    /// The scope or value this one is in; 0 for a scope.
    pub parent: i64,
    pub expanded: bool,
    pub is_scope: bool,
}

/// Work the view must do after an event.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Follow {
    /// A thread stopped: load threads, the stack, scopes and variables.
    Stopped { session: u64, thread: Option<i64> },
    /// The adapter announced exception filters and the user never chose any: send its defaults.
    ExceptionFilters(Vec<String>),
    /// Breakpoint or filter state changed: save the `debug` store.
    Persist,
}

/// What F5 / Run starts: a launch.json configuration by name, or a built-in preset for the open file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Config(String),
    Preset(String),
}

#[derive(Default)]
pub struct DebugState {
    pub breakpoints: Breakpoints,
    pub function_bps: Vec<FunctionBreakpoint>,
    /// None until the user (or the first adapter's defaults) chose filters.
    pub exception_filters: Option<Vec<String>>,
    /// (filter, label) pairs the adapter offers.
    pub known_filters: Vec<(String, String)>,
    pub watches: Vec<String>,
    pub watch_results: HashMap<String, Result<String, String>>,
    pub configs: Vec<Value>,
    pub config_error: Option<String>,
    pub last_config: String,
    pub sessions: Vec<SessionView>,
    pub current: Option<u64>,
    pub frame: Option<Frame>,
    pub scopes: Vec<Scope>,
    pub children: HashMap<i64, Vec<Var>>,
    pub expanded: HashSet<String>,
    pub in_flight: HashSet<i64>,
    pub console: Console,
    pub console_open: bool,
    pub watch_input: EditorModel,
    pub repl_input: EditorModel,
    pub function_input: EditorModel,
}

const SEP: char = '\u{1f}';

impl DebugState {
    pub fn field(&self, f: DebugField) -> &EditorModel {
        match f {
            DebugField::Watch => &self.watch_input,
            DebugField::Repl => &self.repl_input,
            DebugField::FunctionBreakpoint => &self.function_input,
        }
    }

    pub fn field_mut(&mut self, f: DebugField) -> &mut EditorModel {
        match f {
            DebugField::Watch => &mut self.watch_input,
            DebugField::Repl => &mut self.repl_input,
            DebugField::FunctionBreakpoint => &mut self.function_input,
        }
    }

    // ---- persistence (store "debug", same keys as the web UI)

    pub fn to_store(&self) -> Value {
        let bps: Map<String, Value> = self.breakpoints.by_file.iter().map(|(p, l)| (p.clone(), Value::Array(l.iter().map(Breakpoint::stored).collect()))).collect();
        let fns: Vec<Value> = self.function_bps.iter().map(|f| json!({"name": f.name, "enabled": f.enabled, "condition": f.condition})).collect();
        json!({"breakpoints": bps, "functionBreakpoints": fns, "exceptionFilters": self.exception_filters, "watches": self.watches, "lastConfig": self.last_config})
    }

    pub fn load_store(&mut self, v: &Value) {
        self.breakpoints.by_file = v["breakpoints"]
            .as_object()
            .map(|m| {
                m.iter()
                    .filter_map(|(p, l)| {
                        let mut list: Vec<Breakpoint> = l.as_array()?.iter().filter_map(Breakpoint::parse).collect();
                        list.sort_by_key(|b| b.line);
                        list.dedup_by_key(|b| b.line);
                        (!list.is_empty()).then(|| (p.clone(), list))
                    })
                    .collect()
            })
            .unwrap_or_default();
        self.function_bps = v["functionBreakpoints"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|f| Some(FunctionBreakpoint { name: text_of(&f["name"])?, enabled: f["enabled"] != false, condition: text_of(&f["condition"]) }))
            .collect();
        self.exception_filters = v["exceptionFilters"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect());
        self.watches = v["watches"].as_array().into_iter().flatten().filter_map(text_of).collect();
        self.last_config = v["lastConfig"].as_str().unwrap_or_default().to_string();
    }

    pub fn function_wire(&self) -> Value {
        Value::Array(self.function_bps.iter().filter(|f| f.enabled).map(|f| if let Some(c) = &f.condition { json!({"name": f.name, "condition": c}) } else { json!({"name": f.name}) }).collect())
    }

    // ---- launch configurations

    /// Parse `.textmason/launch.json` with the debug service's own parser (comments and trailing commas allowed).
    pub fn set_launch_json(&mut self, text: Option<&str>) {
        match text.map(tm_dap::config::parse_launch_json) {
            None => (self.configs, self.config_error) = (vec![], None),
            Some(Ok(c)) => (self.configs, self.config_error) = (c, None),
            Some(Err(e)) => (self.configs, self.config_error) = (vec![], Some(e)),
        }
    }

    pub fn config_names(&self) -> Vec<String> {
        self.configs.iter().filter_map(|c| c["name"].as_str().map(String::from)).collect()
    }

    /// The configuration F5 starts: the last one used, else the only one; None means the user must pick or create one.
    pub fn default_config(&self) -> Option<String> {
        let names = self.config_names();
        names.iter().find(|n| **n == self.last_config).cloned().or_else(|| (names.len() == 1).then(|| names[0].clone()))
    }

    /// `debug:start` options.
    pub fn start_args(&self, target: &Target, folder: &str, file: &str) -> Value {
        let mut v = json!({
            "folder": folder,
            "file": file,
            "breakpoints": self.breakpoints.enabled_map(),
            "functionBreakpoints": self.function_wire(),
            "exceptionFilters": self.exception_filters.clone().unwrap_or_default(),
        });
        match target {
            Target::Config(n) => v["name"] = json!(n),
            Target::Preset(p) => v["preset"] = json!(p),
        }
        v
    }

    // ---- sessions

    pub fn session(&self, id: u64) -> Option<&SessionView> {
        self.sessions.iter().find(|s| s.id == id)
    }

    fn session_mut(&mut self, id: u64) -> Option<&mut SessionView> {
        self.sessions.iter_mut().find(|s| s.id == id)
    }

    pub fn current_session(&self) -> Option<&SessionView> {
        self.current.and_then(|id| self.session(id))
    }

    /// The thread to step when the current session is stopped.
    pub fn stopped_thread(&self) -> Option<i64> {
        self.current_session().filter(|s| s.state == "stopped").and_then(|s| s.stopped_thread.or_else(|| s.threads.first().map(|t| t.0)))
    }

    pub fn top_sessions(&self) -> Vec<u64> {
        self.sessions.iter().filter(|s| s.parent.is_none()).map(|s| s.id).collect()
    }

    pub fn is_running(&self) -> bool {
        !self.sessions.is_empty()
    }

    fn clear_frame(&mut self) {
        self.frame = None;
        self.scopes.clear();
        self.children.clear();
        self.in_flight.clear();
        self.watch_results.clear();
    }

    /// A `debug:event` payload.
    pub fn on_event(&mut self, m: &Value) -> Vec<Follow> {
        let session = m["session"].as_u64().unwrap_or(0);
        match m["kind"].as_str() {
            Some("session") => self.on_session(&m["info"]),
            Some("breakpoints") => {
                if let Some(p) = m["path"].as_str() {
                    self.breakpoints.apply_verified(p, &m["breakpoints"]);
                }
                vec![]
            }
            Some("event") => {
                let b = &m["body"];
                match m["event"].as_str() {
                    Some("output") => {
                        let cat = b["category"].as_str().unwrap_or("console");
                        if let Some(text) = b["output"].as_str().filter(|t| !t.is_empty() && cat != "telemetry") {
                            self.console.push(text, Console::kind_of(cat));
                        }
                        vec![]
                    }
                    Some("stopped") => {
                        if b["reason"] == "exception" {
                            let detail = [&b["text"], &b["description"]].iter().filter_map(|v| text_of(v)).collect::<Vec<_>>().join(" — ");
                            self.console.push(&format!("Paused on exception{}{}\n", if detail.is_empty() { "" } else { ": " }, detail), ConsoleKind::Err);
                        }
                        let thread = b["threadId"].as_i64();
                        if let Some(s) = self.session_mut(session) {
                            s.stopped_thread = thread.or(s.stopped_thread);
                        }
                        self.current = Some(session);
                        vec![Follow::Stopped { session, thread }]
                    }
                    Some("continued") => {
                        if self.current == Some(session) {
                            self.clear_frame();
                        }
                        vec![]
                    }
                    Some("exited") => {
                        self.console.push(&format!("Process exited with code {}.\n", value_text(&b["exitCode"])), ConsoleKind::Meta);
                        vec![]
                    }
                    Some("thread") if b["reason"] == "exited" => {
                        let tid = b["threadId"].as_i64();
                        if let Some(s) = self.session_mut(session) {
                            s.threads.retain(|t| Some(t.0) != tid);
                        }
                        vec![]
                    }
                    _ => vec![],
                }
            }
            _ => vec![],
        }
    }

    fn on_session(&mut self, info: &Value) -> Vec<Follow> {
        let Some(id) = info["id"].as_u64() else { return vec![] };
        let state = info["state"].as_str().unwrap_or("").to_string();
        let name = info["name"].as_str().unwrap_or("debug").to_string();
        if state == "ended" {
            self.sessions.retain(|s| s.id != id);
            if self.current == Some(id) {
                self.current = self.sessions.last().map(|s| s.id);
                self.clear_frame();
            }
            self.console.push(&format!("Session \"{name}\" ended.\n"), ConsoleKind::Meta);
            return vec![];
        }
        let mut follow = vec![];
        let filters = info["capabilities"]["exceptionBreakpointFilters"].as_array().cloned().unwrap_or_default();
        if !filters.is_empty() {
            self.known_filters = filters.iter().filter_map(|f| Some((f["filter"].as_str()?.to_string(), f["label"].as_str().unwrap_or("?").to_string()))).collect();
            if self.exception_filters.is_none() {
                let defaults: Vec<String> = filters.iter().filter(|f| f["default"] == true).filter_map(|f| f["filter"].as_str().map(String::from)).collect();
                self.exception_filters = Some(defaults.clone());
                follow.extend([Follow::ExceptionFilters(defaults), Follow::Persist]);
            }
        }
        let parent = info["parent"].as_u64();
        match self.session_mut(id) {
            Some(s) => {
                s.state = state.clone();
                s.capabilities = info["capabilities"].clone();
                if state == "running" {
                    s.frames.clear();
                }
            }
            None => self.sessions.push(SessionView { id, name, state: state.clone(), parent, capabilities: info["capabilities"].clone(), threads: vec![], stopped_thread: None, frames: vec![] }),
        }
        if self.current.is_none_or(|c| self.session(c).is_none()) {
            self.current = Some(id);
        }
        if state == "running" && self.current == Some(id) {
            self.clear_frame();
        }
        follow
    }

    pub fn set_threads(&mut self, session: u64, answer: &Value) {
        let threads: Vec<(i64, String)> = answer["threads"].as_array().into_iter().flatten().filter_map(|t| Some((t["id"].as_i64()?, t["name"].as_str().unwrap_or("thread").to_string()))).collect();
        if let Some(s) = self.session_mut(session) {
            if s.stopped_thread.is_none() {
                s.stopped_thread = threads.first().map(|t| t.0);
            }
            s.threads = threads;
        }
    }

    /// Store a `stackTrace` answer; returns the frame to focus (the first one with a source path, else the first).
    pub fn set_frames(&mut self, session: u64, answer: &Value) -> Option<Frame> {
        let frames: Vec<Frame> = answer["stackFrames"].as_array().into_iter().flatten().filter_map(Frame::parse).collect();
        let top = frames.iter().find(|f| f.path.is_some()).or(frames.first()).cloned();
        if let Some(s) = self.session_mut(session) {
            s.frames = frames;
        }
        top
    }

    /// Focus a frame: its scopes and variables are loaded next.
    pub fn focus_frame(&mut self, session: u64, frame: Frame) {
        self.current = Some(session);
        self.clear_frame();
        self.frame = Some(frame);
    }

    /// Store a `scopes` answer; the first cheap scope opens by default the first time.
    pub fn set_scopes(&mut self, answer: &Value) {
        self.scopes = answer["scopes"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|s| Some(Scope { name: s["name"].as_str()?.to_string(), reference: s["variablesReference"].as_i64().unwrap_or(0), expensive: s["expensive"] == true }))
            .collect();
        if !self.scopes.iter().any(|s| self.expanded.contains(&s.name)) {
            if let Some(s) = self.scopes.iter().find(|s| !s.expensive) {
                self.expanded.insert(s.name.clone());
            }
        }
    }

    pub fn set_children(&mut self, reference: i64, answer: &Value) {
        self.in_flight.remove(&reference);
        self.children.insert(reference, answer["variables"].as_array().into_iter().flatten().filter_map(Var::parse).collect());
    }

    /// A failed `variables` request shows as an empty node rather than being asked for again and again.
    pub fn children_failed(&mut self, reference: i64) {
        self.in_flight.remove(&reference);
        self.children.insert(reference, vec![]);
    }

    pub fn variable_rows(&self) -> Vec<VarRow> {
        let mut out = vec![];
        for s in &self.scopes {
            let expanded = self.expanded.contains(&s.name);
            out.push(VarRow { depth: 0, key: s.name.clone(), name: s.name.clone(), value: String::new(), reference: s.reference, parent: 0, expanded, is_scope: true });
            if expanded {
                self.push_children(&mut out, s.reference, &s.name, 1);
            }
        }
        out
    }

    fn push_children(&self, out: &mut Vec<VarRow>, reference: i64, key: &str, depth: usize) {
        // cyclic object graphs nest without end; the view stops far below anything a person expands by hand
        if depth > 32 {
            return;
        }
        for v in self.children.get(&reference).into_iter().flatten() {
            let k = format!("{key}{SEP}{}", v.name);
            let expanded = v.reference > 0 && self.expanded.contains(&k);
            out.push(VarRow { depth, key: k.clone(), name: v.name.clone(), value: v.value.clone(), reference: v.reference, parent: reference, expanded, is_scope: false });
            if expanded {
                self.push_children(out, v.reference, &k, depth + 1);
            }
        }
    }

    pub fn toggle_expanded(&mut self, key: &str) {
        if !self.expanded.remove(key) {
            self.expanded.insert(key.to_string());
        }
    }

    /// References of expanded nodes whose children are not loaded or loading; marks them as loading.
    pub fn take_wanted(&mut self) -> Vec<i64> {
        let wanted: Vec<i64> = self.variable_rows().iter().filter(|r| r.expanded && r.reference > 0 && !self.children.contains_key(&r.reference) && !self.in_flight.contains(&r.reference)).map(|r| r.reference).collect();
        self.in_flight.extend(wanted.iter().copied());
        wanted
    }

    // ---- watches and the console

    pub fn add_watch(&mut self, expr: &str) -> bool {
        let e = expr.trim();
        if e.is_empty() || self.watches.iter().any(|w| w == e) {
            return false;
        }
        self.watches.push(e.to_string());
        true
    }

    pub fn remove_watch(&mut self, i: usize) {
        if i < self.watches.len() {
            let w = self.watches.remove(i);
            self.watch_results.remove(&w);
        }
    }

    pub fn set_watch_result(&mut self, expr: &str, r: Result<&Value, String>) {
        self.watch_results.insert(expr.to_string(), r.map(|v| value_text(&v["result"])));
    }

    pub fn add_function_breakpoint(&mut self, name: &str) -> bool {
        let n = name.trim();
        if n.is_empty() || self.function_bps.iter().any(|f| f.name == n) {
            return false;
        }
        self.function_bps.push(FunctionBreakpoint { name: n.to_string(), enabled: true, condition: None });
        true
    }

    pub fn toggle_filter(&mut self, filter: &str) -> Vec<String> {
        let list = self.exception_filters.get_or_insert_with(Vec::new);
        match list.iter().position(|f| f == filter) {
            Some(i) => {
                list.remove(i);
            }
            None => list.push(filter.to_string()),
        }
        list.clone()
    }

    /// The editor line (0-based) where execution is paused in `path`.
    pub fn current_line(&self, path: &str, windows: bool) -> Option<usize> {
        let f = self.frame.as_ref()?;
        f.path.as_deref().filter(|p| same_path(p, path, windows)).map(|_| f.line - 1)
    }
}

/// The built-in preset for a language (debugging a single file without launch.json); labels from tm-dap's presets.
pub fn preset_for(language: &str) -> &'static str {
    match language {
        "JavaScript" | "TypeScript" | "TypeScript JSX" => "Node.js (js-debug)",
        "Rust" => "C/C++/Rust (lldb-dap)",
        "Java" => "Java (jdtls + java-debug)",
        _ => "Python (debugpy)",
    }
}

/// The templates for a launch configuration, the ones for this language first. `presets` are those that can debug a
/// single file without a launch.json.
pub fn templates(language: &str, presets: bool) -> Vec<(&'static str, Value)> {
    let mut out: Vec<_> = tm_dap::config::launch_templates().into_iter().filter(|(_, c)| !presets || c["adapter"].is_null()).collect();
    let first = preset_for(language);
    out.sort_by_key(|(l, _)| *l != first);
    out
}

pub fn launch_file(config: &Value) -> String {
    format!("{}\n", serde_json::to_string_pretty(&json!({"version": "0.2.0", "configurations": [config]})).unwrap_or_default())
}

/// The text of a launch.json with one more configuration at the end of its list; comments and layout stay.
/// `None` when the text has no list.
pub fn add_config(text: &str, config: &Value) -> Option<String> {
    let end = text.rfind(']')?;
    let before = text[..end].trim_end();
    let empty = before.ends_with('[');
    let body = serde_json::to_string_pretty(config).ok()?.lines().map(|l| format!("    {l}")).collect::<Vec<_>>().join("\n");
    // a comma that is already there is not doubled
    let comma = if empty || before.ends_with(',') { "" } else { "," };
    Some(format!("{before}{comma}\n{body}\n  {}", &text[end..]))
}

/// The dotted expression under character `col` of a line, ending at the name there: `a.b` on the b of `a.b.c`. A caret
/// just behind a name counts as on it. Returns the characters it covers.
pub fn expression_at(line: &str, col: usize) -> Option<std::ops::Range<usize>> {
    let c: Vec<char> = line.chars().collect();
    let name = |i: usize| c.get(i).is_some_and(|x| x.is_alphanumeric() || *x == '_' || *x == '$');
    let at = if name(col) { col } else { col.checked_sub(1).filter(|i| name(*i))? };
    let end = (at..c.len()).find(|i| !name(*i)).unwrap_or(c.len());
    let word = |mut i: usize| {
        while i > 0 && name(i - 1) {
            i -= 1;
        }
        i
    };
    let mut start = word(at);
    loop {
        let link = if start >= 1 && c[start - 1] == '.' { 1 } else if start >= 2 && c[start - 2..start] == ['-', '>'] { 2 } else { break };
        let before = word(start - link);
        if before == start - link {
            break;
        }
        start = before;
    }
    // a number is not an expression to look up
    (!c[start].is_ascii_digit()).then_some(start..end)
}

#[cfg(test)]
#[path = "debug_tests.rs"]
mod tests;
